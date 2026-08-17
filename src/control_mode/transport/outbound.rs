use std::collections::VecDeque;
use std::io::{self, IoSlice, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::task::Waker;

use crate::control_mode::request::{CommandEnvelope, DriverWaker, OutboundReservation, RequestId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutboundLimits {
    pub(crate) max_items: usize,
    pub(crate) max_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveError {
    ItemFull,
    ByteFull,
    Closed,
    ArithmeticOverflow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OutboundUsage {
    pub(crate) items: usize,
    pub(crate) bytes: usize,
    pub(crate) queued: usize,
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
    feedback: Arc<WriterFeedback>,
}

struct State {
    limits: OutboundLimits,
    usage: OutboundUsage,
    queue: VecDeque<QueuedCommand>,
    closed: bool,
    receiver_alive: bool,
    producers: usize,
    wake_pending: bool,
    consumer_waker: Option<Waker>,
    capacity_waiting: bool,
    capacity_wake_pending: bool,
    capacity_waker: Option<Waker>,
}

pub(crate) struct OutboundProducer {
    shared: Arc<Shared>,
}

pub(crate) struct OutboundConsumer {
    shared: Arc<Shared>,
}

pub(crate) struct QueueReservation {
    shared: Arc<Shared>,
    bytes: usize,
    active: bool,
}

struct QueuePermit {
    shared: Arc<Shared>,
    bytes: usize,
}

struct QueuedCommand {
    envelope: CommandEnvelope,
    _permit: QueuePermit,
}

pub(crate) fn outbound_queue(
    limits: OutboundLimits,
) -> (OutboundProducer, OutboundConsumer, Arc<WriterFeedback>) {
    let feedback = WriterFeedback::new();
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            limits,
            usage: OutboundUsage::default(),
            queue: VecDeque::new(),
            closed: false,
            receiver_alive: true,
            producers: 1,
            wake_pending: false,
            consumer_waker: None,
            capacity_waiting: false,
            capacity_wake_pending: false,
            capacity_waker: None,
        }),
        ready: Condvar::new(),
        feedback: Arc::clone(&feedback),
    });
    (
        OutboundProducer {
            shared: Arc::clone(&shared),
        },
        OutboundConsumer { shared },
        feedback,
    )
}

impl Clone for OutboundProducer {
    fn clone(&self) -> Self {
        self.shared.state.lock().unwrap().producers += 1;
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl OutboundProducer {
    pub(crate) fn try_reserve(&self, bytes: usize) -> Result<QueueReservation, ReserveError> {
        let mut state = self.shared.state.lock().unwrap();
        if state.closed || !state.receiver_alive {
            return Err(ReserveError::Closed);
        }
        let items = state
            .usage
            .items
            .checked_add(1)
            .ok_or(ReserveError::ArithmeticOverflow)?;
        if items > state.limits.max_items {
            state.capacity_waiting = true;
            return Err(ReserveError::ItemFull);
        }
        let used_bytes = state
            .usage
            .bytes
            .checked_add(bytes)
            .ok_or(ReserveError::ArithmeticOverflow)?;
        if used_bytes > state.limits.max_bytes {
            state.capacity_waiting = true;
            return Err(ReserveError::ByteFull);
        }
        state.usage.items = items;
        state.usage.bytes = used_bytes;
        Ok(QueueReservation {
            shared: Arc::clone(&self.shared),
            bytes,
            active: true,
        })
    }

    pub(crate) fn close(&self) {
        close_shared(&self.shared);
    }

    pub(crate) fn register_capacity_waker(&self, waker: Waker) {
        let wake = {
            let mut state = self.shared.state.lock().unwrap();
            state.capacity_waker = Some(waker);
            if state.capacity_wake_pending {
                state.capacity_wake_pending = false;
                state.capacity_waker.clone()
            } else {
                None
            }
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }

    /// Stops admission and discards commands not yet owned by the writer.
    /// Entries are dropped after releasing the queue lock because dropping an
    /// envelope returns command-memory permits through the same shared state.
    pub(crate) fn abort(&self) {
        let (queued, wake) = {
            let mut state = self.shared.state.lock().unwrap();
            state.closed = true;
            state.wake_pending = true;
            state.usage.queued = 0;
            (
                std::mem::take(&mut state.queue),
                state.consumer_waker.clone(),
            )
        };
        self.shared.ready.notify_all();
        drop(queued);
        if let Some(waker) = wake {
            waker.wake();
        }
    }

    #[cfg(test)]
    pub(crate) fn usage(&self) -> OutboundUsage {
        self.shared.state.lock().unwrap().usage
    }
}

impl Drop for OutboundProducer {
    fn drop(&mut self) {
        let should_close = {
            let mut state = self.shared.state.lock().unwrap();
            state.producers -= 1;
            state.producers == 0
        };
        if should_close {
            close_shared(&self.shared);
        }
    }
}

impl OutboundReservation for QueueReservation {
    fn publish(mut self, envelope: CommandEnvelope) {
        assert_eq!(
            envelope.wire_len(),
            self.bytes,
            "outbound reservation must match encoded command bytes"
        );
        let entry = QueuedCommand {
            envelope,
            _permit: QueuePermit {
                shared: Arc::clone(&self.shared),
                bytes: self.bytes,
            },
        };
        self.active = false;

        let (wake, retained) = {
            let mut state = self.shared.state.lock().unwrap();
            if state.receiver_alive && !state.closed {
                state.queue.push_back(entry);
                state.usage.queued += 1;
                state.wake_pending = true;
                (state.consumer_waker.clone(), None)
            } else {
                (None, Some(entry))
            }
        };
        self.shared.ready.notify_one();
        drop(retained);
        if let Some(waker) = wake {
            waker.wake();
        }
    }
}

impl Drop for QueueReservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        release(&self.shared, self.bytes);
        self.active = false;
    }
}

impl Drop for QueuePermit {
    fn drop(&mut self) {
        release(&self.shared, self.bytes);
    }
}

enum Pop {
    Entry(QueuedCommand),
    Empty,
    Closed,
}

const DEFAULT_WRITE_BATCH: usize = 64;

impl OutboundConsumer {
    fn try_pop(&self) -> Pop {
        let mut state = self.shared.state.lock().unwrap();
        if let Some(entry) = state.queue.pop_front() {
            state.usage.queued -= 1;
            Pop::Entry(entry)
        } else if state.closed {
            Pop::Closed
        } else {
            Pop::Empty
        }
    }

    fn blocking_pop(&self) -> Pop {
        let mut state = self.shared.state.lock().unwrap();
        loop {
            if let Some(entry) = state.queue.pop_front() {
                state.usage.queued -= 1;
                return Pop::Entry(entry);
            }
            if state.closed {
                return Pop::Closed;
            }
            state = self.shared.ready.wait(state).unwrap();
        }
    }

    fn drain_into(&self, batch: &mut VecDeque<QueuedCommand>, limit: usize, block: bool) -> bool {
        let mut state = self.shared.state.lock().unwrap();
        while block && state.queue.is_empty() && !state.closed {
            state = self.shared.ready.wait(state).unwrap();
        }
        while batch.len() < limit {
            let Some(entry) = state.queue.pop_front() else {
                break;
            };
            state.usage.queued -= 1;
            batch.push_back(entry);
        }
        state.closed && batch.is_empty()
    }

    pub(crate) fn register_waker(&self, waker: Waker) {
        let wake = {
            let mut state = self.shared.state.lock().unwrap();
            state.consumer_waker = Some(waker);
            if state.wake_pending || !state.queue.is_empty() || state.closed {
                state.wake_pending = false;
                state.consumer_waker.clone()
            } else {
                None
            }
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }
}

impl Drop for OutboundConsumer {
    fn drop(&mut self) {
        let (queued, unexpected) = {
            let mut state = self.shared.state.lock().unwrap();
            if !state.receiver_alive {
                return;
            }
            let unexpected = !state.closed;
            state.receiver_alive = false;
            state.closed = true;
            state.wake_pending = true;
            state.usage.queued = 0;
            (std::mem::take(&mut state.queue), unexpected)
        };
        self.shared.ready.notify_all();
        drop(queued);
        if unexpected {
            self.shared.feedback.report_fatal(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "outbound writer disconnected while queue was live",
            ));
        }
    }
}

fn close_shared(shared: &Shared) {
    let wake = {
        let mut state = shared.state.lock().unwrap();
        if state.closed {
            return;
        }
        state.closed = true;
        state.wake_pending = true;
        state.consumer_waker.clone()
    };
    shared.ready.notify_all();
    if let Some(waker) = wake {
        waker.wake();
    }
}

fn release(shared: &Shared, bytes: usize) {
    let wake = {
        let mut state = shared.state.lock().unwrap();
        state.usage.items = state.usage.items.checked_sub(1).unwrap();
        state.usage.bytes = state.usage.bytes.checked_sub(bytes).unwrap();
        if state.capacity_waiting {
            state.capacity_waiting = false;
            match state.capacity_waker.clone() {
                Some(waker) => {
                    state.capacity_wake_pending = false;
                    Some(waker)
                }
                None => {
                    state.capacity_wake_pending = true;
                    None
                }
            }
        } else {
            None
        }
    };
    if let Some(waker) = wake {
        waker.wake();
    }
}

pub(crate) struct WriterFeedback {
    fatal: Mutex<Option<io::Error>>,
    wake: DriverWaker,
}

impl WriterFeedback {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            fatal: Mutex::new(None),
            wake: DriverWaker::new(),
        })
    }

    pub(crate) fn replace_waker(&self, waker: Waker) {
        self.wake.replace(waker);
    }

    pub(crate) fn take_fatal(&self) -> Option<io::Error> {
        let result = self.fatal.lock().unwrap().take();
        if result.is_some() {
            self.wake.clear_pending();
        }
        result
    }

    fn report_fatal(&self, error: io::Error) {
        let inserted = {
            let mut fatal = self.fatal.lock().unwrap();
            if fatal.is_some() {
                false
            } else {
                *fatal = Some(error);
                true
            }
        };
        if inserted {
            self.wake.wake();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PumpResult {
    Idle,
    Closed,
    Wrote(RequestId),
    Fatal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PumpBatchResult {
    Idle,
    Closed,
    Wrote(usize),
    Fatal,
}

pub(crate) struct OutboundWriter<W: Write> {
    output: W,
    consumer: Option<OutboundConsumer>,
    feedback: Arc<WriterFeedback>,
    terminal_error: Option<io::Error>,
    batch: VecDeque<QueuedCommand>,
    batch_limit: usize,
    consumer_closed: bool,
}

impl<W: Write> OutboundWriter<W> {
    pub(crate) fn new(output: W, consumer: OutboundConsumer) -> Self {
        let feedback = Arc::clone(&consumer.shared.feedback);
        Self {
            output,
            consumer: Some(consumer),
            feedback,
            terminal_error: None,
            batch: VecDeque::with_capacity(DEFAULT_WRITE_BATCH),
            batch_limit: DEFAULT_WRITE_BATCH,
            consumer_closed: false,
        }
    }

    pub(crate) fn with_batch_limit(mut self, batch_limit: usize) -> Self {
        assert!((1..=DEFAULT_WRITE_BATCH).contains(&batch_limit));
        self.batch_limit = batch_limit;
        self
    }

    pub(crate) fn pump_once(&mut self) -> PumpResult {
        let old_limit = self.batch_limit;
        self.batch_limit = 1;
        let mut request = None;
        let result = self.pump_batch(|id| request = Some(id));
        self.batch_limit = old_limit;
        match result {
            PumpBatchResult::Idle => PumpResult::Idle,
            PumpBatchResult::Closed => PumpResult::Closed,
            PumpBatchResult::Wrote(1) => PumpResult::Wrote(request.unwrap()),
            PumpBatchResult::Wrote(_) => unreachable!("single pump writes at most one command"),
            PumpBatchResult::Fatal => PumpResult::Fatal,
        }
    }

    pub(crate) fn pump_batch(&mut self, mut completed: impl FnMut(RequestId)) -> PumpBatchResult {
        self.fill_batch(false);
        self.write_batch(&mut completed)
    }

    pub(crate) fn run(mut self, mut completed: impl FnMut(RequestId)) -> Option<io::Error> {
        loop {
            self.fill_batch(true);
            match self.write_batch(&mut completed) {
                PumpBatchResult::Wrote(_) => {}
                PumpBatchResult::Idle => unreachable!("blocking batch drain cannot be idle"),
                PumpBatchResult::Closed => return None,
                PumpBatchResult::Fatal => return self.terminal_error.take(),
            }
        }
    }

    pub(crate) fn into_inner(self) -> W {
        self.output
    }

    fn fill_batch(&mut self, block: bool) {
        if let Some(consumer) = &self.consumer {
            self.consumer_closed = consumer.drain_into(&mut self.batch, self.batch_limit, block);
        }
    }

    fn write_batch(&mut self, completed: &mut impl FnMut(RequestId)) -> PumpBatchResult {
        if self.batch.is_empty() {
            return if self.consumer_closed || self.consumer.is_none() {
                PumpBatchResult::Closed
            } else {
                PumpBatchResult::Idle
            };
        }

        let count = self.batch.len();
        let mut command = 0;
        let mut offset = 0;
        while command < count {
            while command < count && self.batch[command].envelope.wire_len() == offset {
                command += 1;
                offset = 0;
            }
            if command == count {
                break;
            }
            let mut slices = [IoSlice::new(&[]); DEFAULT_WRITE_BATCH];
            let mut slice_count = 0;
            for (index, entry) in self.batch.iter().enumerate().skip(command) {
                let wire = entry.envelope.wire();
                let start = if index == command { offset } else { 0 };
                slices[slice_count] = IoSlice::new(&wire[start..]);
                slice_count += 1;
            }
            let written = loop {
                match self.output.write_vectored(&slices[..slice_count]) {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(0) => {
                        break Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "failed to write outbound command batch",
                        ))
                    }
                    Ok(written) => break Ok(written),
                    Err(error) => break Err(error),
                }
            };
            let mut remaining = match written {
                Ok(written) => written,
                Err(error) => return self.fail_batch(error),
            };
            while remaining > 0 {
                let available = self.batch[command].envelope.wire_len() - offset;
                if remaining < available {
                    offset += remaining;
                    remaining = 0;
                } else {
                    remaining -= available;
                    command += 1;
                    offset = 0;
                }
            }
        }

        if let Err(error) = self.output.flush() {
            return self.fail_batch(error);
        }
        for entry in self.batch.drain(..) {
            completed(entry.envelope.request());
        }
        PumpBatchResult::Wrote(count)
    }

    fn fail_batch(&mut self, error: io::Error) -> PumpBatchResult {
        if self.terminal_error.is_none() {
            self.feedback
                .report_fatal(io::Error::new(error.kind(), error.to_string()));
            self.terminal_error = Some(error);
        }
        self.batch.clear();
        self.consumer.take();
        PumpBatchResult::Fatal
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    use bytes::Bytes;

    use super::*;
    use crate::control_mode::protocol::{ProtocolLimits, TerminalRecord};
    use crate::control_mode::request::{
        CommandStore, OutboundReservation, RequestRoute, RequestRuntime, RequestRuntimeLimits,
        RouteFeedback,
    };
    use crate::control_mode::transport::input::TrackedLine;

    fn limits(items: usize, bytes: usize) -> OutboundLimits {
        OutboundLimits {
            max_items: items,
            max_bytes: bytes,
        }
    }

    fn publish(
        producer: &OutboundProducer,
        store: &mut CommandStore,
        request: RequestId,
        wire: &'static [u8],
    ) {
        store.insert(request, Bytes::from_static(wire)).unwrap();
        let reservation = producer.try_reserve(wire.len()).unwrap();
        reservation.publish(store.take_for_dispatch(request).unwrap());
    }

    struct IgnoreRoute;

    impl RequestRoute for IgnoreRoute {
        fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, _: TerminalRecord) {}
    }

    #[test]
    fn item_and_byte_saturation_are_typed_and_unchanged() {
        let (producer, _consumer, _feedback) = outbound_queue(limits(1, 3));
        let first = producer.try_reserve(2).unwrap();
        let baseline = producer.usage();
        assert_eq!(producer.try_reserve(1).err(), Some(ReserveError::ItemFull));
        assert_eq!(producer.usage(), baseline);
        drop(first);

        let (producer, _consumer, _feedback) = outbound_queue(limits(2, 3));
        let first = producer.try_reserve(2).unwrap();
        let baseline = producer.usage();
        assert_eq!(producer.try_reserve(2).err(), Some(ReserveError::ByteFull));
        assert_eq!(producer.usage(), baseline);
        drop(first);
        assert_eq!(producer.usage(), OutboundUsage::default());
    }

    #[test]
    fn arithmetic_overflow_is_typed_and_rolls_back() {
        let (producer, _consumer, _feedback) = outbound_queue(limits(2, usize::MAX));
        let first = producer.try_reserve(1).unwrap();
        let baseline = producer.usage();
        assert_eq!(
            producer.try_reserve(usize::MAX).err(),
            Some(ReserveError::ArithmeticOverflow)
        );
        assert_eq!(producer.usage(), baseline);
        drop(first);
    }

    #[test]
    fn unused_reservation_returns_both_capacities_once() {
        let (producer, _consumer, _feedback) = outbound_queue(limits(1, 5));
        let reservation = producer.try_reserve(5).unwrap();
        assert_eq!(
            producer.usage(),
            OutboundUsage {
                items: 1,
                bytes: 5,
                queued: 0,
            }
        );
        drop(reservation);
        assert_eq!(producer.usage(), OutboundUsage::default());
        assert!(producer.try_reserve(5).is_ok());
    }

    #[test]
    fn capacity_release_before_registration_is_sticky() {
        let (producer, _consumer, _feedback) = outbound_queue(limits(1, 1));
        let reservation = producer.try_reserve(1).unwrap();
        assert_eq!(producer.try_reserve(1).err(), Some(ReserveError::ItemFull));
        drop(reservation);

        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        producer.register_capacity_waker(Waker::from(Arc::clone(&wake)));
        producer.register_capacity_waker(Waker::from(Arc::clone(&wake)));

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    }

    #[derive(Default)]
    struct ScriptWriter {
        bytes: Vec<u8>,
        max_write: usize,
        interrupt_once: bool,
        zero: bool,
        flushes: usize,
        calls: usize,
    }

    impl Write for ScriptWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            if self.interrupt_once {
                self.interrupt_once = false;
                return Err(io::Error::new(io::ErrorKind::Interrupted, "retry"));
            }
            if self.zero {
                return Ok(0);
            }
            let written = buffer.len().min(self.max_write.max(1));
            self.bytes.extend_from_slice(&buffer[..written]);
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[derive(Default)]
    struct VectoredWriter {
        bytes: Vec<u8>,
        calls: Vec<Vec<usize>>,
        writes: VecDeque<io::Result<usize>>,
        flush_error: bool,
        flushes: usize,
    }

    impl Write for VectoredWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            panic!("batch tests must exercise write_vectored")
        }

        fn write_vectored(&mut self, buffers: &[IoSlice<'_>]) -> io::Result<usize> {
            self.calls
                .push(buffers.iter().map(|buffer| buffer.len()).collect());
            let offered = buffers.iter().map(|buffer| buffer.len()).sum::<usize>();
            let written = match self.writes.pop_front() {
                Some(result) => result?,
                None => offered,
            };
            let mut remaining = written.min(offered);
            for buffer in buffers {
                let take = remaining.min(buffer.len());
                self.bytes.extend_from_slice(&buffer[..take]);
                remaining -= take;
                if remaining == 0 {
                    break;
                }
            }
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            if self.flush_error {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "flush failed"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn eight_commands_are_one_observed_vectored_batch() {
        let (producer, consumer, _feedback) = outbound_queue(limits(8, 8));
        let mut store = CommandStore::new(8);
        let expected: Vec<_> = (0..8)
            .map(|slot| {
                let request = RequestId::from_parts(slot as u32, 1);
                publish(&producer, &mut store, request, b"x");
                request
            })
            .collect();
        let mut writer = OutboundWriter::new(VectoredWriter::default(), consumer);
        let mut completed = Vec::new();

        assert_eq!(
            writer.pump_batch(|request| completed.push(request)),
            PumpBatchResult::Wrote(8)
        );
        assert_eq!(completed, expected);
        let output = writer.into_inner();
        assert_eq!(output.calls, vec![vec![1; 8]]);
        assert_eq!(output.flushes, 1);
        assert_eq!(output.bytes, b"xxxxxxxx");
        assert_eq!(producer.usage(), OutboundUsage::default());
    }

    #[test]
    fn partial_vectored_write_through_second_slice_resumes_exactly() {
        let (producer, consumer, _feedback) = outbound_queue(limits(3, 9));
        let mut store = CommandStore::new(9);
        let requests: Vec<_> = [b"aaa" as &'static [u8], b"bbb", b"ccc"]
            .iter()
            .enumerate()
            .map(|(slot, wire)| {
                let request = RequestId::from_parts(slot as u32, 1);
                publish(&producer, &mut store, request, wire);
                request
            })
            .collect();
        let mut output = VectoredWriter::default();
        output.writes.push_back(Ok(5));
        let mut writer = OutboundWriter::new(output, consumer);
        let mut completed = Vec::new();

        assert_eq!(
            writer.pump_batch(|request| completed.push(request)),
            PumpBatchResult::Wrote(3)
        );
        let output = writer.into_inner();
        assert_eq!(output.calls, vec![vec![3, 3, 3], vec![1, 3]]);
        assert_eq!(output.bytes, b"aaabbbccc");
        assert_eq!(completed, requests);
    }

    #[test]
    fn vectored_interrupted_retries_and_flush_failure_completes_nothing() {
        let (producer, consumer, feedback) = outbound_queue(limits(2, 2));
        let mut store = CommandStore::new(2);
        publish(&producer, &mut store, RequestId::from_parts(0, 1), b"a");
        publish(&producer, &mut store, RequestId::from_parts(1, 1), b"b");
        let mut output = VectoredWriter {
            flush_error: true,
            ..VectoredWriter::default()
        };
        output
            .writes
            .push_back(Err(io::Error::new(io::ErrorKind::Interrupted, "retry")));
        let mut writer = OutboundWriter::new(output, consumer);
        let mut completed = Vec::new();

        assert_eq!(
            writer.pump_batch(|request| completed.push(request)),
            PumpBatchResult::Fatal
        );
        assert!(completed.is_empty());
        assert_eq!(writer.output.calls.len(), 2);
        assert_eq!(
            feedback.take_fatal().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn observed_vectored_write_zero_is_fatal_and_releases_batch() {
        let (producer, consumer, feedback) = outbound_queue(limits(2, 2));
        let mut store = CommandStore::new(2);
        publish(&producer, &mut store, RequestId::from_parts(0, 1), b"a");
        publish(&producer, &mut store, RequestId::from_parts(1, 1), b"b");
        let mut output = VectoredWriter::default();
        output.writes.push_back(Ok(0));
        let mut writer = OutboundWriter::new(output, consumer);

        assert_eq!(
            writer.pump_batch(|_| panic!("must not complete")),
            PumpBatchResult::Fatal
        );
        assert_eq!(writer.output.calls, vec![vec![1, 1]]);
        assert_eq!(
            feedback.take_fatal().unwrap().kind(),
            io::ErrorKind::WriteZero
        );
        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn empty_commands_complete_in_order_without_false_write_zero() {
        let (producer, consumer, _feedback) = outbound_queue(limits(2, 1));
        let mut store = CommandStore::new(1);
        let empty = RequestId::from_parts(0, 1);
        let nonempty = RequestId::from_parts(1, 1);
        publish(&producer, &mut store, empty, b"");
        publish(&producer, &mut store, nonempty, b"x");
        let mut writer = OutboundWriter::new(VectoredWriter::default(), consumer);
        let mut completed = Vec::new();

        assert_eq!(
            writer.pump_batch(|request| completed.push(request)),
            PumpBatchResult::Wrote(2)
        );
        assert_eq!(completed, [empty, nonempty]);
        assert_eq!(writer.output.calls, vec![vec![1]]);
        assert_eq!(writer.output.bytes, b"x");
    }

    #[test]
    fn accounting_and_envelope_live_through_partial_write_and_flush() {
        let (producer, consumer, _feedback) = outbound_queue(limits(1, 3));
        let mut store = CommandStore::new(3);
        let request = RequestId::from_parts(0, 1);
        publish(&producer, &mut store, request, b"abc");
        assert_eq!(store.used_bytes(), 3);
        assert_eq!(producer.usage().queued, 1);

        let output = ScriptWriter {
            max_write: 1,
            interrupt_once: true,
            ..ScriptWriter::default()
        };
        let mut writer = OutboundWriter::new(output, consumer);
        assert_eq!(writer.pump_once(), PumpResult::Wrote(request));
        assert_eq!(store.used_bytes(), 0);
        assert_eq!(producer.usage(), OutboundUsage::default());
        let output = writer.into_inner();
        assert_eq!(output.bytes, b"abc");
        assert_eq!(output.flushes, 1);
        assert!(output.calls >= 4);
    }

    #[test]
    fn each_publication_is_written_once_in_fifo_order() {
        let (producer, consumer, _feedback) = outbound_queue(limits(2, 4));
        let mut store = CommandStore::new(4);
        let first = RequestId::from_parts(0, 1);
        let second = RequestId::from_parts(1, 1);
        publish(&producer, &mut store, first, b"ab");
        publish(&producer, &mut store, second, b"cd");
        producer.close();

        let mut writer = OutboundWriter::new(
            ScriptWriter {
                max_write: usize::MAX,
                ..ScriptWriter::default()
            },
            consumer,
        );
        assert_eq!(writer.pump_once(), PumpResult::Wrote(first));
        assert_eq!(writer.pump_once(), PumpResult::Wrote(second));
        assert_eq!(writer.pump_once(), PumpResult::Closed);
        assert_eq!(writer.into_inner().bytes, b"abcd");
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn concrete_reservation_publishes_only_after_runtime_dispatch_commit() {
        let mut runtime = RequestRuntime::new(RequestRuntimeLimits {
            protocol: ProtocolLimits {
                max_accepted: 1,
                max_wire: 1,
                max_body_bytes: 8,
            },
            max_command_bytes: 3,
        });
        let submitted = runtime
            .admit(Bytes::from_static(b"cmd"), Box::new(IgnoreRoute))
            .unwrap();
        let (producer, consumer, _feedback) = outbound_queue(limits(1, 3));
        let bytes = runtime.command_bytes(submitted.id()).unwrap();
        let reservation = producer.try_reserve(bytes).unwrap();

        runtime
            .dispatch_into_reserved(submitted.id(), reservation)
            .unwrap();
        assert_eq!(producer.usage().queued, 1);
        let mut writer = OutboundWriter::new(
            ScriptWriter {
                max_write: usize::MAX,
                ..ScriptWriter::default()
            },
            consumer,
        );
        assert_eq!(writer.pump_once(), PumpResult::Wrote(submitted.id()));
        assert_eq!(writer.into_inner().bytes, b"cmd");
    }

    struct CountWake(AtomicUsize);

    impl Wake for CountWake {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn write_zero_is_fatal_sticky_closes_and_drains() {
        let (producer, consumer, feedback) = outbound_queue(limits(2, 6));
        let mut store = CommandStore::new(6);
        publish(&producer, &mut store, RequestId::from_parts(0, 1), b"abc");
        publish(&producer, &mut store, RequestId::from_parts(1, 1), b"def");
        let mut writer = OutboundWriter::new(
            ScriptWriter {
                zero: true,
                ..ScriptWriter::default()
            },
            consumer,
        );

        assert_eq!(writer.pump_once(), PumpResult::Fatal);
        assert_eq!(store.used_bytes(), 0);
        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(producer.try_reserve(1).err(), Some(ReserveError::Closed));

        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        feedback.replace_waker(Waker::from(Arc::clone(&wake)));
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            feedback.take_fatal().unwrap().kind(),
            io::ErrorKind::WriteZero
        );
        assert!(feedback.take_fatal().is_none());
    }

    #[test]
    fn close_and_publish_wakes_are_sticky() {
        let (producer, consumer, _feedback) = outbound_queue(limits(1, 1));
        producer.close();
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        consumer.register_waker(Waker::from(Arc::clone(&wake)));
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(producer.try_reserve(1).err(), Some(ReserveError::Closed));
    }

    #[test]
    fn producer_and_consumer_teardown_are_idempotent_and_release_entries() {
        let (producer, consumer, feedback) = outbound_queue(limits(1, 3));
        let clone = producer.clone();
        drop(producer);
        assert!(clone.try_reserve(1).is_ok());

        let mut store = CommandStore::new(3);
        publish(&clone, &mut store, RequestId::from_parts(0, 1), b"abc");
        drop(consumer);
        assert_eq!(store.used_bytes(), 0);
        assert_eq!(clone.usage(), OutboundUsage::default());
        assert_eq!(clone.try_reserve(1).err(), Some(ReserveError::Closed));
        assert_eq!(
            feedback.take_fatal().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        clone.close();
        clone.close();
    }

    #[test]
    fn reservation_publish_after_concurrent_consumer_drop_reports_fatal_and_releases() {
        let (producer, consumer, feedback) = outbound_queue(limits(1, 3));
        let reservation = producer.try_reserve(3).unwrap();
        let mut store = CommandStore::new(3);
        let request = RequestId::from_parts(0, 1);
        store.insert(request, Bytes::from_static(b"abc")).unwrap();
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        feedback.replace_waker(Waker::from(Arc::clone(&wake)));

        std::thread::spawn(move || drop(consumer)).join().unwrap();
        reservation.publish(store.take_for_dispatch(request).unwrap());

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(store.used_bytes(), 0);
        assert_eq!(
            feedback.take_fatal().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn graceful_close_and_abort_do_not_report_writer_failure() {
        for abort in [false, true] {
            let (producer, consumer, feedback) = outbound_queue(limits(1, 1));
            if abort {
                producer.abort();
            } else {
                producer.close();
            }
            drop(consumer);
            assert!(feedback.take_fatal().is_none());
        }
    }

    #[test]
    fn abort_discards_queued_entries_and_releases_all_capacity() {
        let (producer, consumer, _feedback) = outbound_queue(limits(2, 6));
        let mut store = CommandStore::new(6);
        publish(&producer, &mut store, RequestId::from_parts(0, 1), b"abc");
        publish(&producer, &mut store, RequestId::from_parts(1, 1), b"def");

        producer.abort();
        producer.abort();

        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(store.used_bytes(), 0);
        assert!(matches!(producer.try_reserve(1), Err(ReserveError::Closed)));
        let mut writer = OutboundWriter::new(Vec::new(), consumer);
        assert_eq!(writer.pump_once(), PumpResult::Closed);
        assert!(writer.into_inner().is_empty());
    }

    #[test]
    fn reservation_cannot_publish_after_abort() {
        let (producer, consumer, _feedback) = outbound_queue(limits(1, 3));
        let reservation = producer.try_reserve(3).unwrap();
        let mut store = CommandStore::new(3);
        let request = RequestId::from_parts(0, 1);
        store.insert(request, Bytes::from_static(b"abc")).unwrap();

        producer.abort();
        reservation.publish(store.take_for_dispatch(request).unwrap());

        assert_eq!(producer.usage(), OutboundUsage::default());
        assert_eq!(store.used_bytes(), 0);
        let mut writer = OutboundWriter::new(Vec::new(), consumer);
        assert_eq!(writer.pump_once(), PumpResult::Closed);
    }

    #[test]
    fn last_producer_drop_wakes_blocking_consumer() {
        let (producer, consumer, _feedback) = outbound_queue(limits(1, 1));
        let joined = std::thread::spawn(move || matches!(consumer.blocking_pop(), Pop::Closed));
        drop(producer);
        assert!(joined.join().unwrap());
    }
}
