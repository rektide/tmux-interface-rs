//! Private synchronous transport foundation.
//!
//! Literal `%output` routing (F31) and the complete allocation-pool gate (F53)
//! remain deferred; this adapter preserves tracked input lines and bounded
//! ownership without claiming those later policy and allocation guarantees.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Wake, Waker};
use std::thread::{self, JoinHandle};

use bytes::Bytes;

use crate::control_mode::driver::{
    DriverError, SessionDriverLimits, SessionDriverState, TurnOutcome,
};
use crate::control_mode::protocol::CloseCause;
use crate::control_mode::request::{RequestRoute, SubmittedRequest};

use super::input::{DecodeStatus, InputError, LineDecoder, ReaderLimits, TrackedLine};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SyncTransportLimits {
    pub(crate) reader: ReaderLimits,
    pub(crate) driver: SessionDriverLimits,
    pub(crate) reader_events: usize,
    pub(crate) api_ingress: usize,
    pub(crate) reader_events_per_turn: usize,
    pub(crate) api_requests_per_turn: usize,
    pub(crate) write_batch: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncLimitsError {
    Zero(&'static str),
    WriteBatchTooLarge,
}

#[derive(Debug)]
pub(crate) enum SyncSpawnError {
    Limits(SyncLimitsError),
    Input(InputError),
    Driver(DriverError),
}

#[derive(Debug)]
pub(crate) enum SyncTransportError {
    Input(InputError),
    Driver(DriverError),
    Writer(io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncAdmitError {
    Full,
    Closed,
    Driver(DriverError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SyncShutdownError {
    pub(crate) thread: &'static str,
}

#[derive(Default)]
struct ErrorSlot {
    seen: bool,
    error: Option<SyncTransportError>,
}

struct ThreadWake {
    epoch: Mutex<u64>,
    changed: Condvar,
}

impl ThreadWake {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            epoch: Mutex::new(0),
            changed: Condvar::new(),
        })
    }

    fn snapshot(&self) -> u64 {
        *self.epoch.lock().unwrap()
    }

    fn advance(&self) {
        let mut epoch = self.epoch.lock().unwrap();
        *epoch = epoch.wrapping_add(1);
        self.changed.notify_all();
    }

    fn wait_unchanged(&self, snapshot: u64, stop: &AtomicBool) {
        let mut epoch = self.epoch.lock().unwrap();
        while *epoch == snapshot && !stop.load(Ordering::Acquire) {
            epoch = self.changed.wait(epoch).unwrap();
        }
    }
}

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.advance();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.advance();
    }
}

enum ReaderEvent {
    Line(TrackedLine),
    Eof,
    Fatal(InputError),
}

struct ApiRequest {
    wire: Bytes,
    route: Box<dyn RequestRoute>,
    response: SyncSender<Result<SubmittedRequest, DriverError>>,
}

#[derive(Clone)]
pub(crate) struct SyncIngress {
    sender: SyncSender<ApiRequest>,
    wake: Arc<ThreadWake>,
}

impl SyncIngress {
    pub(crate) fn admit(
        &self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<SubmittedRequest, SyncAdmitError> {
        let (response, receiver) = mpsc::sync_channel(1);
        let request = ApiRequest {
            wire,
            route,
            response,
        };
        match self.sender.try_send(request) {
            Ok(()) => self.wake.advance(),
            Err(TrySendError::Full(_)) => return Err(SyncAdmitError::Full),
            Err(TrySendError::Disconnected(_)) => return Err(SyncAdmitError::Closed),
        }
        match receiver.recv() {
            Ok(Ok(submitted)) => Ok(submitted),
            Ok(Err(error)) => Err(SyncAdmitError::Driver(error)),
            Err(_) => Err(SyncAdmitError::Closed),
        }
    }
}

pub(crate) struct SyncTransport {
    ingress: Option<SyncIngress>,
    stop: Arc<AtomicBool>,
    driver_wake: Arc<ThreadWake>,
    reader_wake: Arc<ThreadWake>,
    interrupt: Option<Box<dyn FnOnce() + Send>>,
    reader: Option<JoinHandle<()>>,
    driver: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    error: Arc<Mutex<ErrorSlot>>,
    shutdown: bool,
}

impl SyncTransport {
    pub(crate) fn spawn<R, W, I>(
        input: R,
        output: W,
        limits: SyncTransportLimits,
        startup_route: Option<Box<dyn RequestRoute>>,
        interrupt: I,
    ) -> Result<Self, SyncSpawnError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
        I: FnOnce() + Send + 'static,
    {
        validate_limits(limits)?;
        let decoder = LineDecoder::new(limits.reader).map_err(SyncSpawnError::Input)?;
        let (mut state, writer_resources) =
            SessionDriverState::new(limits.driver).map_err(SyncSpawnError::Driver)?;
        if let Some(route) = startup_route {
            state
                .bootstrap_startup(route)
                .map_err(SyncSpawnError::Driver)?;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let driver_wake = ThreadWake::new();
        let reader_wake = ThreadWake::new();
        state.replace_waker(Waker::from(Arc::clone(&driver_wake)));
        let (reader_sender, reader_receiver) = mpsc::sync_channel(limits.reader_events);
        let (api_sender, api_receiver) = mpsc::sync_channel(limits.api_ingress);
        let error = Arc::new(Mutex::new(ErrorSlot::default()));

        let reader = thread::Builder::new()
            .name("tmux-control-reader".into())
            .spawn({
                let stop = Arc::clone(&stop);
                let driver_wake = Arc::clone(&driver_wake);
                let reader_wake = Arc::clone(&reader_wake);
                move || {
                    reader_main(
                        input,
                        decoder,
                        reader_sender,
                        stop,
                        driver_wake,
                        reader_wake,
                    )
                }
            })
            .expect("control reader thread spawn failed");
        let writer = thread::Builder::new()
            .name("tmux-control-writer".into())
            .spawn({
                let driver_wake = Arc::clone(&driver_wake);
                move || {
                    writer_resources
                        .writer(output)
                        .with_batch_limit(limits.write_batch)
                        .run(|_| driver_wake.advance());
                    driver_wake.advance();
                }
            })
            .expect("control writer thread spawn failed");
        let driver = thread::Builder::new()
            .name("tmux-control-driver".into())
            .spawn({
                let stop = Arc::clone(&stop);
                let wake = Arc::clone(&driver_wake);
                let error = Arc::clone(&error);
                move || {
                    driver_main(
                        state,
                        reader_receiver,
                        api_receiver,
                        limits,
                        stop,
                        wake,
                        error,
                    )
                }
            })
            .expect("control driver thread spawn failed");

        Ok(Self {
            ingress: Some(SyncIngress {
                sender: api_sender,
                wake: Arc::clone(&driver_wake),
            }),
            stop,
            driver_wake,
            reader_wake,
            interrupt: Some(Box::new(interrupt)),
            reader: Some(reader),
            driver: Some(driver),
            writer: Some(writer),
            error,
            shutdown: false,
        })
    }

    pub(crate) fn ingress(&self) -> SyncIngress {
        self.ingress
            .as_ref()
            .expect("transport is shut down")
            .clone()
    }

    pub(crate) fn take_error(&self) -> Option<SyncTransportError> {
        self.error.lock().unwrap().error.take()
    }

    pub(crate) fn shutdown(&mut self) -> Result<(), SyncShutdownError> {
        if self.shutdown {
            return Ok(());
        }
        self.shutdown = true;
        self.stop.store(true, Ordering::Release);
        self.ingress.take();
        if let Some(interrupt) = self.interrupt.take() {
            interrupt();
        }
        self.reader_wake.advance();
        self.driver_wake.advance();

        let mut failure = None;
        for (name, handle) in [
            ("reader", self.reader.take()),
            ("driver", self.driver.take()),
            ("writer", self.writer.take()),
        ] {
            if handle.is_some_and(|handle| handle.join().is_err()) && failure.is_none() {
                failure = Some(SyncShutdownError { thread: name });
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

impl Drop for SyncTransport {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn validate_limits(limits: SyncTransportLimits) -> Result<(), SyncSpawnError> {
    for (name, value) in [
        ("reader_events", limits.reader_events),
        ("api_ingress", limits.api_ingress),
        ("reader_events_per_turn", limits.reader_events_per_turn),
        ("api_requests_per_turn", limits.api_requests_per_turn),
        ("write_batch", limits.write_batch),
    ] {
        if value == 0 {
            return Err(SyncSpawnError::Limits(SyncLimitsError::Zero(name)));
        }
    }
    if limits.write_batch > 64 {
        return Err(SyncSpawnError::Limits(SyncLimitsError::WriteBatchTooLarge));
    }
    Ok(())
}

fn reader_main<R: Read>(
    mut input: R,
    mut decoder: LineDecoder,
    sender: SyncSender<ReaderEvent>,
    stop: Arc<AtomicBool>,
    driver_wake: Arc<ThreadWake>,
    reader_wake: Arc<ThreadWake>,
) {
    let budget = decoder.budget();
    let budget_waker = Waker::from(Arc::clone(&reader_wake));
    let mut lines = VecDeque::new();
    while !stop.load(Ordering::Acquire) {
        let outcome = match decoder.read_once(&mut input, &mut lines) {
            Ok(outcome) => outcome,
            Err(error) => {
                send_reader_event(ReaderEvent::Fatal(error), &sender, &stop, &driver_wake);
                return;
            }
        };
        while let Some(line) = lines.pop_front() {
            if !send_reader_event(ReaderEvent::Line(line), &sender, &stop, &driver_wake) {
                return;
            }
        }
        match outcome.status {
            DecodeStatus::Progress => {}
            DecodeStatus::Eof => {
                send_reader_event(ReaderEvent::Eof, &sender, &stop, &driver_wake);
                return;
            }
            DecodeStatus::Backpressured => {
                let snapshot = reader_wake.snapshot();
                budget.register_waker(&budget_waker);
                reader_wake.wait_unchanged(snapshot, &stop);
            }
        }
    }
}

fn send_reader_event(
    mut event: ReaderEvent,
    sender: &SyncSender<ReaderEvent>,
    stop: &AtomicBool,
    driver_wake: &ThreadWake,
) -> bool {
    loop {
        match sender.try_send(event) {
            Ok(()) => {
                driver_wake.advance();
                return true;
            }
            Err(TrySendError::Full(returned)) => {
                event = returned;
                let snapshot = driver_wake.snapshot();
                driver_wake.wait_unchanged(snapshot, stop);
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
        if stop.load(Ordering::Acquire) {
            return false;
        }
    }
}

fn driver_main(
    mut state: SessionDriverState,
    reader: Receiver<ReaderEvent>,
    api: Receiver<ApiRequest>,
    limits: SyncTransportLimits,
    stop: Arc<AtomicBool>,
    wake: Arc<ThreadWake>,
    error: Arc<Mutex<ErrorSlot>>,
) {
    while !stop.load(Ordering::Acquire) && !state.is_closed() {
        let snapshot = wake.snapshot();
        let mut progress = false;
        if let Err(driver_error) = state.on_wake() {
            retain_driver_error(&mut state, &error, driver_error);
            break;
        }

        for _ in 0..limits.reader_events_per_turn {
            match reader.try_recv() {
                Ok(ReaderEvent::Line(line)) => {
                    progress = true;
                    wake.advance();
                    if let Err(driver_error) = state.on_line(line) {
                        retain_driver_error(&mut state, &error, driver_error);
                        break;
                    }
                }
                Ok(ReaderEvent::Eof) => {
                    progress = true;
                    state.close(CloseCause::Eof);
                    break;
                }
                Ok(ReaderEvent::Fatal(input_error)) => {
                    progress = true;
                    retain_error(&error, SyncTransportError::Input(input_error));
                    state.close(CloseCause::ProtocolError);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    state.close(CloseCause::Eof);
                    break;
                }
            }
        }

        for _ in 0..limits.api_requests_per_turn {
            match api.try_recv() {
                Ok(request) => {
                    progress = true;
                    wake.advance();
                    let result = state.admit(request.wire, request.route);
                    if let Err(driver_error @ DriverError::WriterFailure) = result {
                        retain_driver_error(&mut state, &error, driver_error);
                    }
                    let _ = request.response.send(result);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        if state.is_closed() {
            break;
        }
        if let Err(driver_error) = state.on_wake() {
            retain_driver_error(&mut state, &error, driver_error);
            break;
        }
        match state.finish_turn() {
            Ok(TurnOutcome::Dispatched(_)) => progress = true,
            Ok(TurnOutcome::Idle | TurnOutcome::Backpressured) => {}
            Ok(TurnOutcome::Closed(_)) => break,
            Err(driver_error) => {
                retain_driver_error(&mut state, &error, driver_error);
                break;
            }
        }
        if !progress {
            wake.wait_unchanged(snapshot, &stop);
        }
    }
    state.close(CloseCause::DriverDropped);
}

fn retain_error(slot: &Mutex<ErrorSlot>, error: SyncTransportError) {
    let mut slot = slot.lock().unwrap();
    if !slot.seen {
        slot.seen = true;
        slot.error = Some(error);
    }
}

fn retain_driver_error(
    state: &mut SessionDriverState,
    slot: &Mutex<ErrorSlot>,
    error: DriverError,
) {
    if error == DriverError::WriterFailure {
        if let Some(error) = state.take_writer_error() {
            retain_error(slot, SyncTransportError::Writer(error));
            return;
        }
    }
    retain_error(slot, SyncTransportError::Driver(error));
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::control_mode::protocol::{ProtocolLimits, TerminalRecord};
    use crate::control_mode::request::{RequestRuntimeLimits, RouteFeedback};
    use crate::control_mode::transport::outbound::OutboundLimits;

    struct RecordingRoute {
        bodies: Arc<Mutex<Vec<String>>>,
        terminals: Arc<(Mutex<usize>, Condvar)>,
    }

    impl RequestRoute for RecordingRoute {
        fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
            self.bodies.lock().unwrap().push(line.as_str().to_owned());
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, _: TerminalRecord) {
            let (count, changed) = &*self.terminals;
            *count.lock().unwrap() += 1;
            changed.notify_all();
        }
    }

    fn limits() -> SyncTransportLimits {
        SyncTransportLimits {
            reader: ReaderLimits {
                initial_capacity: 32,
                read_chunk_capacity: 32,
                max_line_bytes: 64,
                max_retained_bytes: 128,
                max_buffered_bytes: 128,
            },
            driver: SessionDriverLimits {
                requests: RequestRuntimeLimits {
                    protocol: ProtocolLimits {
                        max_accepted: 8,
                        max_wire: 8,
                        max_body_bytes: 64,
                    },
                    max_command_bytes: 128,
                },
                outbound: OutboundLimits {
                    max_items: 8,
                    max_bytes: 128,
                },
            },
            reader_events: 4,
            api_ingress: 4,
            reader_events_per_turn: 2,
            api_requests_per_turn: 2,
            write_batch: 8,
        }
    }

    fn wait_terminal(terminals: &Arc<(Mutex<usize>, Condvar)>) {
        let (count, changed) = &**terminals;
        let count = count.lock().unwrap();
        let (count, timeout) = changed
            .wait_timeout_while(count, Duration::from_secs(2), |count| *count == 0)
            .unwrap();
        assert!(!timeout.timed_out() && *count == 1);
    }

    #[test]
    fn startup_route_is_installed_before_reader_publication() {
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new((Mutex::new(0), Condvar::new()));
        let route = RecordingRoute {
            bodies: Arc::clone(&bodies),
            terminals: Arc::clone(&terminals),
        };
        let input = Cursor::new(b"%begin 1 1 0\nstartup\n%end 1 1 0\n".to_vec());
        let mut transport =
            SyncTransport::spawn(input, Vec::new(), limits(), Some(Box::new(route)), || {})
                .unwrap();

        wait_terminal(&terminals);
        assert_eq!(&*bodies.lock().unwrap(), &["startup"]);
        transport.shutdown().unwrap();
    }

    #[test]
    fn invalid_utf8_is_retained_as_the_first_transport_error() {
        let mut transport = SyncTransport::spawn(
            Cursor::new(vec![0xff, b'\n']),
            Vec::new(),
            limits(),
            None,
            || {},
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let error = loop {
            if let Some(error) = transport.take_error() {
                break error;
            }
            assert!(Instant::now() < deadline, "input failure was not retained");
            thread::yield_now();
        };
        assert!(matches!(
            error,
            SyncTransportError::Input(InputError::InvalidUtf8 { .. })
        ));
        transport.shutdown().unwrap();
    }

    struct BlockingReader {
        state: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Read for BlockingReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            let (closed, changed) = &*self.state;
            let mut closed = closed.lock().unwrap();
            while !*closed {
                closed = changed.wait(closed).unwrap();
            }
            Ok(0)
        }
    }

    #[test]
    fn shutdown_invokes_interrupt_and_joins_a_blocked_reader() {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let interrupted = Arc::new(AtomicUsize::new(0));
        let mut transport = SyncTransport::spawn(
            BlockingReader {
                state: Arc::clone(&state),
            },
            Vec::new(),
            limits(),
            None,
            {
                let state = Arc::clone(&state);
                let interrupted = Arc::clone(&interrupted);
                move || {
                    interrupted.fetch_add(1, Ordering::SeqCst);
                    let (closed, changed) = &*state;
                    *closed.lock().unwrap() = true;
                    changed.notify_all();
                }
            },
        )
        .unwrap();

        transport.shutdown().unwrap();
        transport.shutdown().unwrap();
        assert_eq!(interrupted.load(Ordering::SeqCst), 1);
    }

    struct FailWriter;

    impl Write for FailWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(
                ErrorKind::BrokenPipe,
                "scripted writer failure",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writer_failure_is_retained_and_shutdown_joins() {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let mut transport = SyncTransport::spawn(
            BlockingReader {
                state: Arc::clone(&state),
            },
            FailWriter,
            limits(),
            None,
            {
                let state = Arc::clone(&state);
                move || {
                    let (closed, changed) = &*state;
                    *closed.lock().unwrap() = true;
                    changed.notify_all();
                }
            },
        )
        .unwrap();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new((Mutex::new(0), Condvar::new()));
        let _submitted = transport
            .ingress()
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    bodies,
                    terminals: Arc::clone(&terminals),
                }),
            )
            .unwrap();

        wait_terminal(&terminals);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(SyncTransportError::Writer(error)) = transport.take_error() {
                assert_eq!(error.kind(), ErrorKind::BrokenPipe);
                break;
            }
            assert!(Instant::now() < deadline, "writer failure was not retained");
            thread::yield_now();
        }
        transport.shutdown().unwrap();
    }
}
