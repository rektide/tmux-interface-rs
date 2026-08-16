use std::io::{self, Read};
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use bytes::{BufMut, Bytes, BytesMut};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReaderLimits {
    pub(crate) initial_capacity: usize,
    pub(crate) read_chunk_capacity: usize,
    pub(crate) max_line_bytes: usize,
    pub(crate) max_retained_bytes: usize,
    /// Bounds accepted replay fragments while retained chunks apply pressure.
    pub(crate) max_buffered_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct ChunkBudget {
    limit: usize,
    used: AtomicUsize,
}

impl ChunkBudget {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: AtomicUsize::new(0),
        })
    }

    pub(crate) fn try_acquire(self: &Arc<Self>, capacity: usize) -> Option<ChunkLease> {
        let mut used = self.used.load(Ordering::Acquire);
        loop {
            let next = used.checked_add(capacity)?;
            if next > self.limit {
                return None;
            }
            match self
                .used
                .compare_exchange_weak(used, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => {
                    return Some(ChunkLease {
                        budget: Arc::clone(self),
                        capacity,
                    });
                }
                Err(current) => used = current,
            }
        }
    }

    #[cfg(test)]
    fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub(crate) struct ChunkLease {
    budget: Arc<ChunkBudget>,
    capacity: usize,
}

impl Drop for ChunkLease {
    fn drop(&mut self) {
        self.budget
            .used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_sub(self.capacity)
            })
            .expect("chunk lease cannot release more than the acquired capacity");
    }
}

#[derive(Debug)]
struct TrackedChunk {
    bytes: Bytes,
    _lease: ChunkLease,
}

#[derive(Clone, Debug)]
pub(crate) struct TrackedLine {
    chunk: Arc<TrackedChunk>,
    range: Range<usize>,
}

impl TrackedLine {
    pub(crate) fn as_str(&self) -> &str {
        let bytes = &self.chunk.bytes[self.range.clone()];
        // The decoder establishes this invariant before constructing the chunk,
        // and `slice` only permits UTF-8 character boundaries. This crate
        // forbids unsafe code, so retain a defensive safe check at this seam.
        std::str::from_utf8(bytes).expect("tracked line preserves validated UTF-8")
    }

    pub(crate) fn slice(&self, range: Range<usize>) -> Result<Self, InputError> {
        let text = self.as_str();
        if range.start > range.end
            || range.end > text.len()
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            return Err(InputError::InvalidSlice);
        }
        Ok(Self {
            chunk: Arc::clone(&self.chunk),
            range: (self.range.start + range.start)..(self.range.start + range.end),
        })
    }

    #[cfg(test)]
    fn allocation_capacity(&self) -> usize {
        self.chunk._lease.capacity
    }
}

#[derive(Debug)]
pub(crate) struct DecodeOutcome {
    pub(crate) lines: Vec<TrackedLine>,
    pub(crate) status: DecodeStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecodeStatus {
    Progress,
    Backpressured,
    Eof,
}

impl DecodeOutcome {
    fn idle(eof: bool) -> Self {
        Self {
            lines: Vec::new(),
            status: if eof {
                DecodeStatus::Eof
            } else {
                DecodeStatus::Progress
            },
        }
    }
}

#[derive(Debug, Error)]
pub(crate) enum InputError {
    #[error("reader limit must be nonzero: {0}")]
    ZeroLimit(&'static str),
    #[error("invalid reader limits: {0}")]
    InvalidLimits(&'static str),
    #[error("buffered input would exceed {limit} bytes")]
    BufferTooLarge { limit: usize },
    #[error("input line exceeds {limit} bytes")]
    LineTooLarge { limit: usize },
    #[error("input is not UTF-8 at byte {valid_up_to}")]
    InvalidUtf8 { valid_up_to: usize },
    #[error("tracked line slice is out of bounds or not on UTF-8 boundaries")]
    InvalidSlice,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub(crate) struct LineDecoder {
    limits: ReaderLimits,
    budget: Arc<ChunkBudget>,
    buffer: BytesMut,
    read_scratch: Vec<u8>,
    eof: bool,
}

impl LineDecoder {
    pub(crate) fn new(limits: ReaderLimits) -> Result<Self, InputError> {
        for (name, value) in [
            ("initial_capacity", limits.initial_capacity),
            ("read_chunk_capacity", limits.read_chunk_capacity),
            ("max_line_bytes", limits.max_line_bytes),
            ("max_retained_bytes", limits.max_retained_bytes),
            ("max_buffered_bytes", limits.max_buffered_bytes),
        ] {
            if value == 0 {
                return Err(InputError::ZeroLimit(name));
            }
        }
        if limits.initial_capacity > limits.max_retained_bytes {
            return Err(InputError::InvalidLimits(
                "initial capacity exceeds retained allocation budget",
            ));
        }
        match limits.max_line_bytes.checked_add(1) {
            Some(delimited_line) if delimited_line <= limits.max_buffered_bytes => {}
            _ => {
                return Err(InputError::InvalidLimits(
                    "buffered input limit cannot hold a maximum line and delimiter",
                ));
            }
        }
        if limits.max_buffered_bytes > limits.max_retained_bytes {
            return Err(InputError::InvalidLimits(
                "buffered input limit exceeds retained allocation budget",
            ));
        }
        Ok(Self {
            limits,
            budget: ChunkBudget::new(limits.max_retained_bytes),
            buffer: BytesMut::with_capacity(limits.initial_capacity),
            read_scratch: Vec::with_capacity(limits.read_chunk_capacity),
            eof: false,
        })
    }

    pub(crate) fn budget(&self) -> Arc<ChunkBudget> {
        Arc::clone(&self.budget)
    }

    pub(crate) fn push(&mut self, fragment: &[u8]) -> Result<DecodeOutcome, InputError> {
        if self.eof {
            return Ok(DecodeOutcome::idle(true));
        }
        self.check_fragment(fragment)?;
        let buffered =
            self.buffer
                .len()
                .checked_add(fragment.len())
                .ok_or(InputError::BufferTooLarge {
                    limit: self.limits.max_buffered_bytes,
                })?;
        if buffered > self.limits.max_buffered_bytes {
            return Err(InputError::BufferTooLarge {
                limit: self.limits.max_buffered_bytes,
            });
        }
        self.ensure_capacity(buffered);
        self.buffer.extend_from_slice(fragment);
        self.emit_ready()
    }

    pub(crate) fn finish(&mut self) -> Result<DecodeOutcome, InputError> {
        self.eof = true;
        self.emit_ready()
    }

    pub(crate) fn read_once<R: Read>(
        &mut self,
        reader: &mut R,
    ) -> Result<DecodeOutcome, InputError> {
        let pending = self.emit_ready()?;
        if pending.status != DecodeStatus::Progress || !pending.lines.is_empty() {
            return Ok(pending);
        }

        self.read_scratch.resize(self.limits.read_chunk_capacity, 0);
        let read = reader.read(&mut self.read_scratch)?;
        if read == 0 {
            return self.finish();
        }
        self.check_fragment(&self.read_scratch[..read])?;
        let buffered = self
            .buffer
            .len()
            .checked_add(read)
            .ok_or(InputError::BufferTooLarge {
                limit: self.limits.max_buffered_bytes,
            })?;
        if buffered > self.limits.max_buffered_bytes {
            return Err(InputError::BufferTooLarge {
                limit: self.limits.max_buffered_bytes,
            });
        }
        self.ensure_capacity(buffered);
        self.buffer.put_slice(&self.read_scratch[..read]);
        self.emit_ready()
    }

    fn check_fragment(&self, fragment: &[u8]) -> Result<(), InputError> {
        let mut line_bytes = self
            .buffer
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(self.buffer.len(), |newline| self.buffer.len() - newline - 1);
        for byte in fragment {
            if *byte == b'\n' {
                line_bytes = 0;
            } else {
                line_bytes = line_bytes.checked_add(1).ok_or(InputError::LineTooLarge {
                    limit: self.limits.max_line_bytes,
                })?;
                if line_bytes > self.limits.max_line_bytes {
                    return Err(InputError::LineTooLarge {
                        limit: self.limits.max_line_bytes,
                    });
                }
            }
        }
        Ok(())
    }

    fn ensure_capacity(&mut self, needed: usize) {
        if needed <= self.buffer.capacity() {
            return;
        }
        let mut replacement = BytesMut::with_capacity(needed);
        replacement.extend_from_slice(&self.buffer);
        self.buffer = replacement;
    }

    fn emit_ready(&mut self) -> Result<DecodeOutcome, InputError> {
        let complete_end = match self.buffer.iter().rposition(|byte| *byte == b'\n') {
            Some(newline) => newline + 1,
            None if self.eof && !self.buffer.is_empty() => self.buffer.len(),
            None => return Ok(DecodeOutcome::idle(self.eof)),
        };

        if let Err(error) = std::str::from_utf8(&self.buffer[..complete_end]) {
            return Err(InputError::InvalidUtf8 {
                valid_up_to: error.valid_up_to(),
            });
        }

        let capacity = self.buffer.capacity();
        let Some(lease) = self.budget.try_acquire(capacity) else {
            return Ok(DecodeOutcome {
                lines: Vec::new(),
                status: DecodeStatus::Backpressured,
            });
        };

        let tail = &self.buffer[complete_end..];
        let next_capacity = self.limits.initial_capacity.max(tail.len());
        let mut next = BytesMut::with_capacity(next_capacity);
        next.extend_from_slice(tail);
        let mut completed = std::mem::replace(&mut self.buffer, next);
        completed.truncate(complete_end);
        let chunk = Arc::new(TrackedChunk {
            bytes: completed.freeze(),
            _lease: lease,
        });

        let mut lines = Vec::new();
        let mut start = 0;
        for (index, byte) in chunk.bytes.iter().enumerate() {
            if *byte != b'\n' {
                continue;
            }
            let end = if index > start && chunk.bytes[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            lines.push(TrackedLine {
                chunk: Arc::clone(&chunk),
                range: start..end,
            });
            start = index + 1;
        }
        if start < chunk.bytes.len() {
            lines.push(TrackedLine {
                chunk,
                range: start..complete_end,
            });
        }

        Ok(DecodeOutcome {
            lines,
            status: if self.eof && self.buffer.is_empty() {
                DecodeStatus::Eof
            } else {
                DecodeStatus::Progress
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn limits() -> ReaderLimits {
        ReaderLimits {
            initial_capacity: 32,
            read_chunk_capacity: 4,
            max_line_bytes: 16,
            max_retained_bytes: 128,
            max_buffered_bytes: 128,
        }
    }

    fn text(outcome: &DecodeOutcome) -> Vec<&str> {
        outcome.lines.iter().map(TrackedLine::as_str).collect()
    }

    #[test]
    fn fragmented_and_multi_line_input_preserves_tail() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        assert!(decoder.push(b"al").unwrap().lines.is_empty());
        let first = decoder.push(b"pha\nbeta\ngam").unwrap();
        assert_eq!(text(&first), ["alpha", "beta"]);
        let second = decoder.push(b"ma\n").unwrap();
        assert_eq!(text(&second), ["gamma"]);
    }

    #[test]
    fn empty_lines_and_crlf_are_stripped() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let outcome = decoder.push(b"\n\r\nvalue\r\n").unwrap();
        assert_eq!(text(&outcome), ["", "", "value"]);
    }

    #[test]
    fn final_unterminated_eof_line_is_emitted() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        assert!(decoder.push(b"tail").unwrap().lines.is_empty());
        let outcome = decoder.finish().unwrap();
        assert_eq!(text(&outcome), ["tail"]);
        assert_eq!(outcome.status, DecodeStatus::Eof);

        let mut empty = LineDecoder::new(limits()).unwrap();
        assert!(empty.finish().unwrap().lines.is_empty());
    }

    #[test]
    fn oversized_line_is_rejected_before_buffer_growth() {
        let mut configured = limits();
        configured.max_line_bytes = 4;
        let mut decoder = LineDecoder::new(configured).unwrap();
        decoder.push(b"1234").unwrap();
        let length = decoder.buffer.len();
        let capacity = decoder.buffer.capacity();

        assert!(matches!(
            decoder.push(b"5"),
            Err(InputError::LineTooLarge { limit: 4 })
        ));
        assert_eq!(decoder.buffer.len(), length);
        assert_eq!(decoder.buffer.capacity(), capacity);
    }

    #[test]
    fn invalid_utf8_is_typed() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        assert!(matches!(
            decoder.push(&[0xff, b'\n']),
            Err(InputError::InvalidUtf8 { valid_up_to: 0 })
        ));
    }

    #[test]
    fn one_chunk_is_charged_once_for_all_lines_and_slices() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let budget = decoder.budget();
        let outcome = decoder.push(b"alpha\nbeta\n").unwrap();
        let capacity = outcome.lines[0].allocation_capacity();
        assert_eq!(budget.used(), capacity);
        assert_eq!(outcome.lines[1].allocation_capacity(), capacity);

        let slice = outcome.lines[0].slice(1..4).unwrap();
        assert_eq!(slice.as_str(), "lph");
        assert_eq!(budget.used(), capacity);
        drop(outcome);
        assert_eq!(budget.used(), capacity);
        drop(slice);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn last_line_drop_releases_chunk_lease() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let budget = decoder.budget();
        let mut lines = decoder.push(b"a\nb\n").unwrap().lines;
        let capacity = lines[0].allocation_capacity();
        let last = lines.pop().unwrap();
        drop(lines);
        assert_eq!(budget.used(), capacity);
        drop(last);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn retained_line_backpressures_next_chunk_then_retries_without_loss() {
        let mut configured = limits();
        configured.max_retained_bytes = configured.initial_capacity;
        configured.max_buffered_bytes = configured.initial_capacity;
        let mut decoder = LineDecoder::new(configured).unwrap();
        let first = decoder.push(b"first\n").unwrap();
        assert_eq!(text(&first), ["first"]);

        let blocked = decoder.push(b"second\n").unwrap();
        assert_eq!(blocked.status, DecodeStatus::Backpressured);
        assert!(blocked.lines.is_empty());
        drop(first);

        let retried = decoder.push(b"").unwrap();
        assert_eq!(retried.status, DecodeStatus::Progress);
        assert_eq!(text(&retried), ["second"]);
    }

    struct PartialReader {
        inner: Cursor<Vec<u8>>,
        max_read: usize,
    }

    impl Read for PartialReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let limit = buffer.len().min(self.max_read);
            self.inner.read(&mut buffer[..limit])
        }
    }

    #[test]
    fn read_adapter_handles_partial_reads_and_eof_tail() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let mut reader = PartialReader {
            inner: Cursor::new(b"one\ntwo".to_vec()),
            max_read: 2,
        };
        let mut found = Vec::new();
        loop {
            let outcome = decoder.read_once(&mut reader).unwrap();
            found.extend(outcome.lines.iter().map(|line| line.as_str().to_owned()));
            if outcome.status == DecodeStatus::Eof {
                break;
            }
        }
        assert_eq!(found, ["one", "two"]);
    }
}
