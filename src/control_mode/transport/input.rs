use std::collections::VecDeque;
use std::io::{self, Read};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::task::Waker;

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
    state: Mutex<BudgetState>,
}

#[derive(Debug, Default)]
struct BudgetState {
    used: usize,
    waiting: bool,
    wake_pending: bool,
    waker: Option<Waker>,
}

impl ChunkBudget {
    pub(crate) fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            limit,
            state: Mutex::new(BudgetState::default()),
        })
    }

    pub(crate) fn try_acquire(
        self: &Arc<Self>,
        capacity: usize,
    ) -> Result<Option<ChunkLease>, InputError> {
        if capacity > self.limit {
            return Err(InputError::AllocationTooLarge {
                capacity,
                limit: self.limit,
            });
        }
        let mut state = self.state.lock().unwrap();
        let Some(next) = state.used.checked_add(capacity) else {
            state.waiting = true;
            return Ok(None);
        };
        if next > self.limit {
            state.waiting = true;
            return Ok(None);
        }
        state.used = next;
        state.waiting = false;
        state.wake_pending = false;
        state.waker = None;
        Ok(Some(ChunkLease {
            budget: Arc::clone(self),
            capacity,
        }))
    }

    /// Registers the latest task interested in retrying a failed acquisition.
    pub(crate) fn register_waker(&self, waker: &Waker) {
        let wake_now = {
            let mut state = self.state.lock().unwrap();
            if state.wake_pending {
                state.wake_pending = false;
                Some(waker.clone())
            } else if state.waiting {
                state.waker = Some(waker.clone());
                None
            } else {
                None
            }
        };
        if let Some(waker) = wake_now {
            waker.wake();
        }
    }

    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        self.state.lock().unwrap().used
    }
}

#[derive(Debug)]
pub(crate) struct ChunkLease {
    budget: Arc<ChunkBudget>,
    capacity: usize,
}

impl Drop for ChunkLease {
    fn drop(&mut self) {
        let waker = {
            let mut state = self.budget.state.lock().unwrap();
            state.used = state
                .used
                .checked_sub(self.capacity)
                .expect("chunk lease cannot release more than the acquired capacity");
            if state.waiting {
                state.waiting = false;
                match state.waker.take() {
                    Some(waker) => Some(waker),
                    None => {
                        state.wake_pending = true;
                        None
                    }
                }
            } else {
                None
            }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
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

    #[cfg(test)]
    pub(crate) fn allocation_retainers(&self) -> usize {
        Arc::strong_count(&self.chunk)
    }
}

#[derive(Debug)]
pub(crate) struct DecodeOutcome {
    pub(crate) emitted: usize,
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
            emitted: 0,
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
    #[error("input backing allocation of {capacity} bytes exceeds retained byte limit {limit}")]
    AllocationTooLarge { capacity: usize, limit: usize },
    #[error("input line exceeds {limit} bytes")]
    LineTooLarge { limit: usize },
    #[error("input is not UTF-8 at byte {valid_up_to}")]
    InvalidUtf8 { valid_up_to: usize },
    #[error("tracked line slice is out of bounds or not on UTF-8 boundaries")]
    InvalidSlice,
    #[error("cannot push nonempty input after EOF")]
    InputAfterEof,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub(crate) struct LineDecoder {
    limits: ReaderLimits,
    budget: Arc<ChunkBudget>,
    buffer: BytesMut,
    spare: BytesMut,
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
        let buffer = Self::bounded_buffer(limits.initial_capacity, limits.max_retained_bytes)?;
        let spare = Self::bounded_buffer(limits.initial_capacity, limits.max_retained_bytes)?;
        Ok(Self {
            limits,
            budget: ChunkBudget::new(limits.max_retained_bytes),
            buffer,
            spare,
            read_scratch: Vec::with_capacity(limits.read_chunk_capacity),
            eof: false,
        })
    }

    pub(crate) fn budget(&self) -> Arc<ChunkBudget> {
        Arc::clone(&self.budget)
    }

    #[cfg(test)]
    pub(crate) fn test_line(text: &str) -> (TrackedLine, Arc<ChunkBudget>) {
        let capacity = text.len().saturating_add(1).max(2);
        let mut decoder = Self::new(ReaderLimits {
            initial_capacity: capacity,
            read_chunk_capacity: capacity,
            max_line_bytes: text.len().max(1),
            max_retained_bytes: capacity,
            max_buffered_bytes: capacity,
        })
        .expect("test line limits are valid");
        let budget = decoder.budget();
        let mut output = VecDeque::new();
        let mut terminated = Vec::with_capacity(capacity);
        terminated.extend_from_slice(text.as_bytes());
        terminated.push(b'\n');
        decoder
            .push(&terminated, &mut output)
            .expect("test line is valid UTF-8 input");
        assert_eq!(output.len(), 1);
        (output.pop_back().unwrap(), budget)
    }

    pub(crate) fn push(
        &mut self,
        fragment: &[u8],
        output: &mut VecDeque<TrackedLine>,
    ) -> Result<DecodeOutcome, InputError> {
        if self.eof && !fragment.is_empty() {
            return Err(InputError::InputAfterEof);
        }
        if self.eof {
            return self.emit_into(output);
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
        self.ensure_capacity(buffered)?;
        self.buffer.extend_from_slice(fragment);
        self.emit_into(output)
    }

    pub(crate) fn finish(
        &mut self,
        output: &mut VecDeque<TrackedLine>,
    ) -> Result<DecodeOutcome, InputError> {
        self.eof = true;
        self.emit_into(output)
    }

    pub(crate) fn read_once<R: Read>(
        &mut self,
        reader: &mut R,
        output: &mut VecDeque<TrackedLine>,
    ) -> Result<DecodeOutcome, InputError> {
        let pending = self.emit_into(output)?;
        if pending.status != DecodeStatus::Progress || pending.emitted != 0 {
            return Ok(pending);
        }

        let remaining = self.limits.max_buffered_bytes - self.buffer.len();
        if remaining == 0 {
            return Err(InputError::LineTooLarge {
                limit: self.limits.max_line_bytes,
            });
        }
        let offered = self.limits.read_chunk_capacity.min(remaining);
        self.read_scratch.resize(offered, 0);
        let read = reader.read(&mut self.read_scratch)?;
        if read == 0 {
            return self.finish(output);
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
        self.ensure_capacity(buffered)?;
        self.buffer.put_slice(&self.read_scratch[..read]);
        self.emit_into(output)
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

    fn bounded_buffer(capacity: usize, limit: usize) -> Result<BytesMut, InputError> {
        let buffer = BytesMut::with_capacity(capacity);
        if buffer.capacity() > limit {
            return Err(InputError::AllocationTooLarge {
                capacity: buffer.capacity(),
                limit,
            });
        }
        Ok(buffer)
    }

    fn ensure_capacity(&mut self, needed: usize) -> Result<(), InputError> {
        if needed <= self.buffer.capacity() {
            return Ok(());
        }
        let mut replacement = Self::bounded_buffer(needed, self.limits.max_retained_bytes)?;
        replacement.extend_from_slice(&self.buffer);
        self.buffer = replacement;
        Ok(())
    }

    fn emit_into(
        &mut self,
        output: &mut VecDeque<TrackedLine>,
    ) -> Result<DecodeOutcome, InputError> {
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
        let Some(lease) = self.budget.try_acquire(capacity)? else {
            return Ok(DecodeOutcome {
                emitted: 0,
                status: DecodeStatus::Backpressured,
            });
        };

        let tail = &self.buffer[complete_end..];
        let next_capacity = self.limits.initial_capacity.max(tail.len());
        let mut next = std::mem::take(&mut self.spare);
        next.clear();
        if next.capacity() < next_capacity {
            next = Self::bounded_buffer(next_capacity, self.limits.max_retained_bytes)?;
        }
        next.extend_from_slice(tail);
        let mut completed = std::mem::replace(&mut self.buffer, next);
        // The completed backing allocation is retained by the output lines, so
        // the decoder cannot recycle it yet. A future released-chunk pool can
        // refill this allocation-free spare seam; until then later rotations
        // may allocate while earlier chunks remain retained.
        self.spare = BytesMut::new();
        completed.truncate(complete_end);
        let chunk = Arc::new(TrackedChunk {
            bytes: completed.freeze(),
            _lease: lease,
        });

        let output_start = output.len();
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
            output.push_back(TrackedLine {
                chunk: Arc::clone(&chunk),
                range: start..end,
            });
            start = index + 1;
        }
        if start < chunk.bytes.len() {
            output.push_back(TrackedLine {
                chunk,
                range: start..complete_end,
            });
        }

        Ok(DecodeOutcome {
            emitted: output.len() - output_start,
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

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

    fn text(lines: &VecDeque<TrackedLine>) -> Vec<&str> {
        lines.iter().map(TrackedLine::as_str).collect()
    }

    #[test]
    fn fragmented_and_multi_line_input_preserves_tail() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let mut lines = VecDeque::new();
        assert_eq!(decoder.push(b"al", &mut lines).unwrap().emitted, 0);
        let first = decoder.push(b"pha\nbeta\ngam", &mut lines).unwrap();
        assert_eq!(first.emitted, 2);
        assert_eq!(text(&lines), ["alpha", "beta"]);
        lines.clear();
        let second = decoder.push(b"ma\n", &mut lines).unwrap();
        assert_eq!(second.emitted, 1);
        assert_eq!(text(&lines), ["gamma"]);
    }

    #[test]
    fn empty_lines_and_crlf_are_stripped() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let mut lines = VecDeque::new();
        decoder.push(b"\n\r\nvalue\r\n", &mut lines).unwrap();
        assert_eq!(text(&lines), ["", "", "value"]);
    }

    #[test]
    fn final_unterminated_eof_line_is_emitted() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let mut lines = VecDeque::new();
        assert_eq!(decoder.push(b"tail", &mut lines).unwrap().emitted, 0);
        let outcome = decoder.finish(&mut lines).unwrap();
        assert_eq!(text(&lines), ["tail"]);
        assert_eq!(outcome.status, DecodeStatus::Eof);

        let mut empty = LineDecoder::new(limits()).unwrap();
        assert_eq!(empty.finish(&mut VecDeque::new()).unwrap().emitted, 0);
    }

    #[test]
    fn oversized_line_is_rejected_before_buffer_growth() {
        let mut configured = limits();
        configured.max_line_bytes = 4;
        let mut decoder = LineDecoder::new(configured).unwrap();
        let mut lines = VecDeque::new();
        decoder.push(b"1234", &mut lines).unwrap();
        let length = decoder.buffer.len();
        let capacity = decoder.buffer.capacity();

        assert!(matches!(
            decoder.push(b"5", &mut lines),
            Err(InputError::LineTooLarge { limit: 4 })
        ));
        assert_eq!(decoder.buffer.len(), length);
        assert_eq!(decoder.buffer.capacity(), capacity);
    }

    #[test]
    fn invalid_utf8_is_typed() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let mut lines = VecDeque::new();
        assert!(matches!(
            decoder.push(&[0xff, b'\n'], &mut lines),
            Err(InputError::InvalidUtf8 { valid_up_to: 0 })
        ));
        assert!(lines.is_empty());
    }

    #[test]
    fn one_chunk_is_charged_once_for_all_lines_and_slices() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let budget = decoder.budget();
        let mut lines = VecDeque::new();
        decoder.push(b"alpha\nbeta\n", &mut lines).unwrap();
        let capacity = lines[0].allocation_capacity();
        assert_eq!(budget.used(), capacity);
        assert_eq!(lines[1].allocation_capacity(), capacity);

        let slice = lines[0].slice(1..4).unwrap();
        assert_eq!(slice.as_str(), "lph");
        assert_eq!(budget.used(), capacity);
        drop(lines);
        assert_eq!(budget.used(), capacity);
        drop(slice);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn last_line_drop_releases_chunk_lease() {
        let mut decoder = LineDecoder::new(limits()).unwrap();
        let budget = decoder.budget();
        let mut lines = VecDeque::new();
        decoder.push(b"a\nb\n", &mut lines).unwrap();
        let capacity = lines[0].allocation_capacity();
        let last = lines.pop_back().unwrap();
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
        let mut first = VecDeque::new();
        decoder.push(b"first\n", &mut first).unwrap();
        assert_eq!(text(&first), ["first"]);

        let mut second = VecDeque::new();
        let blocked = decoder.push(b"second\n", &mut second).unwrap();
        assert_eq!(blocked.status, DecodeStatus::Backpressured);
        assert!(second.is_empty());
        let wake_count = Arc::new(WakeCount::default());
        decoder
            .budget()
            .register_waker(&Waker::from(Arc::clone(&wake_count)));
        drop(first);
        assert_eq!(wake_count.0.load(Ordering::SeqCst), 1);

        let retried = decoder.push(b"", &mut second).unwrap();
        assert_eq!(retried.status, DecodeStatus::Progress);
        assert_eq!(text(&second), ["second"]);
    }

    #[test]
    fn non_power_of_two_limit_never_creates_an_unleasable_allocation() {
        let mut decoder = LineDecoder::new(ReaderLimits {
            initial_capacity: 32,
            read_chunk_capacity: 50,
            max_line_bytes: 49,
            max_retained_bytes: 50,
            max_buffered_bytes: 50,
        })
        .unwrap();
        let mut first = VecDeque::new();
        let mut fragment = b"a\n".to_vec();
        fragment.extend_from_slice(&[b'x'; 48]);

        decoder.push(&fragment, &mut first).unwrap();
        assert_eq!(text(&first), ["a"]);
        assert!(decoder.buffer.capacity() <= 50);
        drop(first);

        let mut tail = VecDeque::new();
        let outcome = decoder.push(b"\n", &mut tail).unwrap();
        assert_eq!(outcome.status, DecodeStatus::Progress);
        assert_eq!(tail[0].as_str(), "x".repeat(48));
        assert!(tail[0].allocation_capacity() <= 50);
    }

    #[test]
    fn reader_limit_arithmetic_boundaries_are_checked() {
        let boundary = ReaderLimits {
            initial_capacity: 1,
            read_chunk_capacity: 1,
            max_line_bytes: usize::MAX - 1,
            max_retained_bytes: usize::MAX,
            max_buffered_bytes: usize::MAX,
        };
        LineDecoder::new(boundary).unwrap();

        assert!(matches!(
            LineDecoder::new(ReaderLimits {
                max_line_bytes: usize::MAX,
                ..boundary
            }),
            Err(InputError::InvalidLimits(_))
        ));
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
        let mut lines = VecDeque::new();
        loop {
            lines.clear();
            let outcome = decoder.read_once(&mut reader, &mut lines).unwrap();
            found.extend(lines.iter().map(|line| line.as_str().to_owned()));
            if outcome.status == DecodeStatus::Eof {
                break;
            }
        }
        assert_eq!(found, ["one", "two"]);
    }

    #[test]
    fn read_never_consumes_past_buffer_capacity() {
        let mut configured = limits();
        configured.initial_capacity = 4;
        configured.read_chunk_capacity = 64;
        configured.max_line_bytes = 3;
        configured.max_buffered_bytes = 4;
        let mut decoder = LineDecoder::new(configured).unwrap();
        let mut reader = Cursor::new(b"a\nb\nc\n".to_vec());
        let mut lines = VecDeque::new();
        let mut found = Vec::new();

        loop {
            lines.clear();
            let outcome = decoder.read_once(&mut reader, &mut lines).unwrap();
            found.extend(lines.iter().map(|line| line.as_str().to_owned()));
            if outcome.status == DecodeStatus::Eof {
                break;
            }
        }

        assert_eq!(found, ["a", "b", "c"]);
        assert_eq!(reader.position(), 6);
    }

    #[test]
    fn eof_backpressure_retries_final_unterminated_line() {
        let mut configured = limits();
        configured.max_retained_bytes = configured.initial_capacity;
        configured.max_buffered_bytes = configured.initial_capacity;
        let mut decoder = LineDecoder::new(configured).unwrap();
        let mut retained = VecDeque::new();
        decoder.push(b"first\n", &mut retained).unwrap();

        let mut tail = VecDeque::new();
        decoder.push(b"tail", &mut tail).unwrap();
        assert_eq!(
            decoder.finish(&mut tail).unwrap().status,
            DecodeStatus::Backpressured
        );
        assert!(tail.is_empty());
        assert!(matches!(
            decoder.push(b"discarded", &mut tail),
            Err(InputError::InputAfterEof)
        ));

        drop(retained);
        let retried = decoder.finish(&mut tail).unwrap();
        assert_eq!(retried.status, DecodeStatus::Eof);
        assert_eq!(text(&tail), ["tail"]);
        tail.clear();
        assert_eq!(
            decoder.push(b"", &mut tail).unwrap().status,
            DecodeStatus::Eof
        );
        assert!(tail.is_empty());
    }

    #[test]
    fn read_once_retries_eof_backpressure_without_reading_again() {
        let mut configured = limits();
        configured.max_retained_bytes = configured.initial_capacity;
        configured.max_buffered_bytes = configured.initial_capacity;
        let mut decoder = LineDecoder::new(configured).unwrap();
        let mut retained = VecDeque::new();
        decoder.push(b"first\n", &mut retained).unwrap();
        let mut reader = Cursor::new(b"tail".to_vec());
        let mut tail = VecDeque::new();

        assert_eq!(
            decoder.read_once(&mut reader, &mut tail).unwrap().status,
            DecodeStatus::Progress
        );
        assert_eq!(
            decoder.read_once(&mut reader, &mut tail).unwrap().status,
            DecodeStatus::Backpressured
        );
        drop(retained);
        let retried = decoder.read_once(&mut reader, &mut tail).unwrap();

        assert_eq!(retried.status, DecodeStatus::Eof);
        assert_eq!(text(&tail), ["tail"]);
        assert_eq!(reader.position(), 4);
    }

    #[derive(Debug, Default)]
    struct WakeCount(AtomicUsize);

    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn lease_release_wakes_latest_registered_waiter() {
        let budget = ChunkBudget::new(4);
        let lease = budget.try_acquire(4).unwrap().unwrap();
        assert!(budget.try_acquire(1).unwrap().is_none());
        let first = Arc::new(WakeCount::default());
        let latest = Arc::new(WakeCount::default());
        budget.register_waker(&Waker::from(Arc::clone(&first)));
        budget.register_waker(&Waker::from(Arc::clone(&latest)));

        drop(lease);

        assert_eq!(first.0.load(Ordering::SeqCst), 0);
        assert_eq!(latest.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn lease_release_before_registration_is_sticky() {
        let budget = ChunkBudget::new(4);
        let lease = budget.try_acquire(4).unwrap().unwrap();
        assert!(budget.try_acquire(1).unwrap().is_none());
        drop(lease);
        let count = Arc::new(WakeCount::default());
        let waker = Waker::from(Arc::clone(&count));

        budget.register_waker(&waker);
        budget.register_waker(&waker);

        assert_eq!(count.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn allocation_larger_than_entire_budget_is_fatal() {
        let budget = ChunkBudget::new(4);

        assert!(matches!(
            budget.try_acquire(5),
            Err(InputError::AllocationTooLarge {
                capacity: 5,
                limit: 4
            })
        ));
    }
}
