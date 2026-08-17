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
    pub(crate) api_ingress_bytes: usize,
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
    Thread {
        name: &'static str,
        source: io::Error,
    },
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
    ByteFull,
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

type Interrupt = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
struct SyncInterrupts {
    reader: Arc<Mutex<Option<Interrupt>>>,
    writer: Arc<Mutex<Option<Interrupt>>>,
}

impl SyncInterrupts {
    fn new(reader: Interrupt, writer: Interrupt) -> Self {
        Self {
            reader: Arc::new(Mutex::new(Some(reader))),
            writer: Arc::new(Mutex::new(Some(writer))),
        }
    }

    fn interrupt(&self) {
        Self::invoke(&self.reader);
        Self::invoke(&self.writer);
    }

    fn invoke(slot: &Mutex<Option<Interrupt>>) {
        let interrupt = slot.lock().unwrap().take();
        if let Some(interrupt) = interrupt {
            interrupt();
        }
    }
}

trait SyncThreadSpawner {
    fn spawn(
        &mut self,
        name: &'static str,
        task: Box<dyn FnOnce() + Send>,
    ) -> io::Result<JoinHandle<()>>;
}

struct SystemThreadSpawner;

type ThreadHandles = (
    Option<JoinHandle<()>>,
    Option<JoinHandle<()>>,
    Option<JoinHandle<()>>,
);

impl SyncThreadSpawner for SystemThreadSpawner {
    fn spawn(
        &mut self,
        name: &'static str,
        task: Box<dyn FnOnce() + Send>,
    ) -> io::Result<JoinHandle<()>> {
        thread::Builder::new().name(name.into()).spawn(task)
    }
}

struct SyncStartup {
    stop: Arc<AtomicBool>,
    driver_wake: Arc<ThreadWake>,
    reader_wake: Arc<ThreadWake>,
    interrupts: SyncInterrupts,
    reader: Option<JoinHandle<()>>,
    driver: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    armed: bool,
}

impl SyncStartup {
    fn new(
        stop: Arc<AtomicBool>,
        driver_wake: Arc<ThreadWake>,
        reader_wake: Arc<ThreadWake>,
        interrupts: SyncInterrupts,
    ) -> Self {
        Self {
            stop,
            driver_wake,
            reader_wake,
            interrupts,
            reader: None,
            driver: None,
            writer: None,
            armed: true,
        }
    }

    fn disarm(&mut self) -> ThreadHandles {
        self.armed = false;
        (self.reader.take(), self.driver.take(), self.writer.take())
    }

    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.interrupts.interrupt();
        self.reader_wake.advance();
        self.driver_wake.advance();
        Self::join(self.reader.take());
        Self::join(self.driver.take());
        Self::join(self.writer.take());
    }

    fn join(handle: Option<JoinHandle<()>>) {
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for SyncStartup {
    fn drop(&mut self) {
        if self.armed {
            self.stop_and_join();
        }
    }
}

struct ThreadWake {
    epoch: Mutex<u64>,
    changed: Condvar,
}

struct DriverLifecycle {
    stop: Arc<AtomicBool>,
    wake: Arc<ThreadWake>,
    reader_wake: Arc<ThreadWake>,
    interrupts: SyncInterrupts,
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
    _permit: ApiIngressPermit,
}

struct ApiIngressBudget {
    max_bytes: usize,
    used_bytes: Mutex<usize>,
}

impl ApiIngressBudget {
    fn new(max_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            max_bytes,
            used_bytes: Mutex::new(0),
        })
    }

    fn try_acquire(self: &Arc<Self>, bytes: usize) -> Result<ApiIngressPermit, SyncAdmitError> {
        let mut used_bytes = self.used_bytes.lock().unwrap();
        let next = used_bytes
            .checked_add(bytes)
            .ok_or(SyncAdmitError::ByteFull)?;
        if next > self.max_bytes {
            return Err(SyncAdmitError::ByteFull);
        }
        *used_bytes = next;
        Ok(ApiIngressPermit {
            budget: Arc::clone(self),
            bytes,
        })
    }

    #[cfg(test)]
    fn usage(&self) -> usize {
        *self.used_bytes.lock().unwrap()
    }
}

struct ApiIngressPermit {
    budget: Arc<ApiIngressBudget>,
    bytes: usize,
}

impl Drop for ApiIngressPermit {
    fn drop(&mut self) {
        let mut used_bytes = self.budget.used_bytes.lock().unwrap();
        *used_bytes = used_bytes
            .checked_sub(self.bytes)
            .expect("API ingress permit usage underflow");
    }
}

#[derive(Clone)]
pub(crate) struct SyncIngress {
    sender: SyncSender<ApiRequest>,
    wake: Arc<ThreadWake>,
    budget: Arc<ApiIngressBudget>,
    max_command_bytes: usize,
}

impl SyncIngress {
    pub(crate) fn admit(
        &self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<SubmittedRequest, SyncAdmitError> {
        let receiver = self.enqueue(wire, route)?;
        match receiver.recv() {
            Ok(Ok(submitted)) => Ok(submitted),
            Ok(Err(error)) => Err(SyncAdmitError::Driver(error)),
            Err(_) => Err(SyncAdmitError::Closed),
        }
    }

    fn enqueue(
        &self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<Receiver<Result<SubmittedRequest, DriverError>>, SyncAdmitError> {
        if wire.len() > self.max_command_bytes {
            return Err(SyncAdmitError::Driver(DriverError::CommandTooLarge {
                bytes: wire.len(),
                max_bytes: self.max_command_bytes,
            }));
        }
        let permit = self.budget.try_acquire(wire.len())?;
        let (response, receiver) = mpsc::sync_channel(1);
        let request = ApiRequest {
            wire,
            route,
            response,
            _permit: permit,
        };
        match self.sender.try_send(request) {
            Ok(()) => self.wake.advance(),
            Err(TrySendError::Full(_)) => return Err(SyncAdmitError::Full),
            Err(TrySendError::Disconnected(_)) => return Err(SyncAdmitError::Closed),
        }
        Ok(receiver)
    }

    #[cfg(test)]
    fn byte_usage(&self) -> usize {
        self.budget.usage()
    }
}

pub(crate) struct SyncTransport {
    ingress: Option<SyncIngress>,
    stop: Arc<AtomicBool>,
    driver_wake: Arc<ThreadWake>,
    reader_wake: Arc<ThreadWake>,
    interrupts: SyncInterrupts,
    reader: Option<JoinHandle<()>>,
    driver: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    error: Arc<Mutex<ErrorSlot>>,
    shutdown: bool,
}

impl SyncTransport {
    pub(crate) fn spawn<R, W, RI, WI>(
        input: R,
        output: W,
        limits: SyncTransportLimits,
        startup_route: Option<Box<dyn RequestRoute>>,
        reader_interrupt: RI,
        writer_interrupt: WI,
    ) -> Result<Self, SyncSpawnError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
        RI: FnOnce() + Send + 'static,
        WI: FnOnce() + Send + 'static,
    {
        Self::spawn_with(
            input,
            output,
            limits,
            startup_route,
            reader_interrupt,
            writer_interrupt,
            &mut SystemThreadSpawner,
        )
    }

    fn spawn_with<R, W, RI, WI>(
        input: R,
        output: W,
        limits: SyncTransportLimits,
        startup_route: Option<Box<dyn RequestRoute>>,
        reader_interrupt: RI,
        writer_interrupt: WI,
        spawner: &mut impl SyncThreadSpawner,
    ) -> Result<Self, SyncSpawnError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
        RI: FnOnce() + Send + 'static,
        WI: FnOnce() + Send + 'static,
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
        let api_ingress_budget = ApiIngressBudget::new(limits.api_ingress_bytes);
        let error = Arc::new(Mutex::new(ErrorSlot::default()));
        let interrupts =
            SyncInterrupts::new(Box::new(reader_interrupt), Box::new(writer_interrupt));
        let mut startup = SyncStartup::new(
            Arc::clone(&stop),
            Arc::clone(&driver_wake),
            Arc::clone(&reader_wake),
            interrupts.clone(),
        );

        startup.writer = Some(
            spawner
                .spawn(
                    "tmux-control-writer",
                    Box::new({
                        let driver_wake = Arc::clone(&driver_wake);
                        let error = Arc::clone(&error);
                        move || {
                            let writer_error = writer_resources
                                .writer(output)
                                .with_batch_limit(limits.write_batch)
                                .run(|_| driver_wake.advance());
                            if let Some(writer_error) = writer_error {
                                retain_error(&error, SyncTransportError::Writer(writer_error));
                            }
                            driver_wake.advance();
                        }
                    }),
                )
                .map_err(|source| SyncSpawnError::Thread {
                    name: "tmux-control-writer",
                    source,
                })?,
        );
        startup.driver = Some(
            spawner
                .spawn(
                    "tmux-control-driver",
                    Box::new({
                        let stop = Arc::clone(&stop);
                        let wake = Arc::clone(&driver_wake);
                        let reader_wake = Arc::clone(&reader_wake);
                        let interrupts = interrupts.clone();
                        let error = Arc::clone(&error);
                        move || {
                            driver_main(
                                state,
                                reader_receiver,
                                api_receiver,
                                limits,
                                DriverLifecycle {
                                    stop,
                                    wake,
                                    reader_wake,
                                    interrupts,
                                },
                                error,
                            )
                        }
                    }),
                )
                .map_err(|source| SyncSpawnError::Thread {
                    name: "tmux-control-driver",
                    source,
                })?,
        );
        startup.reader = Some(
            spawner
                .spawn(
                    "tmux-control-reader",
                    Box::new({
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
                    }),
                )
                .map_err(|source| SyncSpawnError::Thread {
                    name: "tmux-control-reader",
                    source,
                })?,
        );

        let (reader, driver, writer) = startup.disarm();

        Ok(Self {
            ingress: Some(SyncIngress {
                sender: api_sender,
                wake: Arc::clone(&driver_wake),
                budget: api_ingress_budget,
                max_command_bytes: limits
                    .driver
                    .requests
                    .max_command_bytes
                    .min(limits.driver.outbound.max_bytes),
            }),
            stop,
            driver_wake,
            reader_wake,
            interrupts,
            reader,
            driver,
            writer,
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
        // The output interrupt must release an in-progress Write so its thread
        // can join. Bytes already accepted by the OS cannot be withdrawn.
        self.interrupts.interrupt();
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
        ("api_ingress_bytes", limits.api_ingress_bytes),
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
    event: ReaderEvent,
    sender: &SyncSender<ReaderEvent>,
    stop: &AtomicBool,
    driver_wake: &ThreadWake,
) -> bool {
    send_reader_event_with(event, sender, stop, driver_wake, || {})
}

fn send_reader_event_with(
    mut event: ReaderEvent,
    sender: &SyncSender<ReaderEvent>,
    stop: &AtomicBool,
    driver_wake: &ThreadWake,
    mut after_full: impl FnMut(),
) -> bool {
    loop {
        let snapshot = driver_wake.snapshot();
        match sender.try_send(event) {
            Ok(()) => {
                driver_wake.advance();
                return true;
            }
            Err(TrySendError::Full(returned)) => {
                event = returned;
                after_full();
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
    lifecycle: DriverLifecycle,
    error: Arc<Mutex<ErrorSlot>>,
) {
    let DriverLifecycle {
        stop,
        wake,
        reader_wake,
        interrupts,
    } = lifecycle;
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
                    let ApiRequest {
                        wire,
                        route,
                        response,
                        _permit: permit,
                    } = request;
                    drop(permit);
                    let result = state.admit(wire, route);
                    if let Err(driver_error @ DriverError::WriterFailure) = result {
                        retain_driver_error(&mut state, &error, driver_error);
                    }
                    let _ = response.send(result);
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
    stop.store(true, Ordering::Release);
    interrupts.interrupt();
    reader_wake.advance();
    wake.advance();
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
    use crate::control_mode::protocol::{CompletionKind, ProtocolLimits, TerminalRecord};
    use crate::control_mode::request::{
        MailboxLimits, RawRoute, RequestProducer, RequestRuntimeLimits, RouteFeedback,
    };
    use crate::control_mode::transport::outbound::OutboundLimits;

    struct RecordingRoute {
        bodies: Arc<Mutex<Vec<String>>>,
        terminals: Arc<(Mutex<usize>, Condvar)>,
    }

    struct IndexedRoute {
        index: usize,
        terminals: Arc<(Mutex<Vec<usize>>, Condvar)>,
    }

    struct TerminalRoute(Arc<(Mutex<Vec<TerminalRecord>>, Condvar)>);

    impl RequestRoute for TerminalRoute {
        fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, terminal: TerminalRecord) {
            let (terminals, changed) = &*self.0;
            terminals.lock().unwrap().push(terminal);
            changed.notify_all();
        }
    }

    fn wait_terminal_record(
        terminals: &Arc<(Mutex<Vec<TerminalRecord>>, Condvar)>,
    ) -> TerminalRecord {
        let (terminals, changed) = &**terminals;
        let terminals = terminals.lock().unwrap();
        let (terminals, timeout) = changed
            .wait_timeout_while(terminals, Duration::from_secs(2), |terminals| {
                terminals.is_empty()
            })
            .unwrap();
        assert!(!timeout.timed_out(), "request did not complete");
        terminals[0]
    }

    impl RequestRoute for IndexedRoute {
        fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, _: TerminalRecord) {
            let (terminals, changed) = &*self.terminals;
            terminals.lock().unwrap().push(self.index);
            changed.notify_all();
        }
    }

    struct GatedRoute {
        body: Arc<(Mutex<(bool, bool)>, Condvar)>,
        terminal: Arc<(Mutex<(bool, bool)>, Condvar)>,
    }

    impl RequestRoute for GatedRoute {
        fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
            wait_route_gate(&self.body);
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, _: TerminalRecord) {
            wait_route_gate(&self.terminal);
        }
    }

    fn wait_route_gate(gate: &Arc<(Mutex<(bool, bool)>, Condvar)>) {
        let (state, changed) = &**gate;
        let mut state = state.lock().unwrap();
        state.0 = true;
        changed.notify_all();
        let (state, timeout) = changed
            .wait_timeout_while(state, Duration::from_secs(2), |state| !state.1)
            .unwrap();
        assert!(
            !timeout.timed_out() && state.1,
            "route gate was not released"
        );
    }

    fn wait_gate_entered(gate: &Arc<(Mutex<(bool, bool)>, Condvar)>) {
        let (state, changed) = &**gate;
        let state = state.lock().unwrap();
        let (state, timeout) = changed
            .wait_timeout_while(state, Duration::from_secs(2), |state| !state.0)
            .unwrap();
        assert!(!timeout.timed_out() && state.0);
    }

    fn release_gate(gate: &Arc<(Mutex<(bool, bool)>, Condvar)>) {
        let (state, changed) = &**gate;
        state.lock().unwrap().1 = true;
        changed.notify_all();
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

    #[derive(Default)]
    struct InputState {
        chunks: VecDeque<Vec<u8>>,
        offset: usize,
        reads: usize,
        closed: bool,
    }

    #[derive(Clone)]
    struct InputControl(Arc<(Mutex<InputState>, Condvar)>);

    struct ControlledReader(InputControl);

    impl InputControl {
        fn new() -> (ControlledReader, Self) {
            let control = Self(Arc::new((
                Mutex::new(InputState::default()),
                Condvar::new(),
            )));
            (ControlledReader(control.clone()), control)
        }

        fn push(&self, bytes: impl Into<Vec<u8>>) {
            let (state, changed) = &*self.0;
            state.lock().unwrap().chunks.push_back(bytes.into());
            changed.notify_all();
        }

        fn close(&self) {
            let (state, changed) = &*self.0;
            state.lock().unwrap().closed = true;
            changed.notify_all();
        }

        fn wait_reads(&self, expected: usize) {
            let (state, changed) = &*self.0;
            let state = state.lock().unwrap();
            let (state, timeout) = changed
                .wait_timeout_while(state, Duration::from_secs(2), |state| {
                    state.reads < expected
                })
                .unwrap();
            assert!(
                !timeout.timed_out(),
                "reader did not reach {} reads",
                expected
            );
            assert!(state.reads >= expected);
        }
    }

    impl Read for ControlledReader {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            let control = &self.0;
            let (state, changed) = &*control.0;
            let mut state = state.lock().unwrap();
            while state.chunks.is_empty() && !state.closed {
                state = changed.wait(state).unwrap();
            }
            if state.chunks.is_empty() {
                return Ok(0);
            }
            let available = state.chunks.front().unwrap().len() - state.offset;
            let copied = available.min(output.len());
            output[..copied].copy_from_slice(
                &state.chunks.front().unwrap()[state.offset..state.offset + copied],
            );
            state.offset += copied;
            if state.offset == state.chunks.front().unwrap().len() {
                state.chunks.pop_front();
                state.offset = 0;
            }
            state.reads += 1;
            changed.notify_all();
            Ok(copied)
        }
    }

    #[derive(Default)]
    struct WriterState {
        entered: bool,
        released: bool,
        calls: usize,
        largest_batch: usize,
        output: Vec<u8>,
    }

    #[derive(Clone)]
    struct WriterControl(Arc<(Mutex<WriterState>, Condvar)>);

    struct GatedWriter(WriterControl);

    impl WriterControl {
        fn new() -> (GatedWriter, Self) {
            let control = Self(Arc::new((
                Mutex::new(WriterState::default()),
                Condvar::new(),
            )));
            (GatedWriter(control.clone()), control)
        }

        fn wait_entered(&self) {
            let (state, changed) = &*self.0;
            let state = state.lock().unwrap();
            let (state, timeout) = changed
                .wait_timeout_while(state, Duration::from_secs(2), |state| !state.entered)
                .unwrap();
            assert!(!timeout.timed_out() && state.entered);
        }

        fn release(&self) {
            let (state, changed) = &*self.0;
            state.lock().unwrap().released = true;
            changed.notify_all();
        }

        fn wait_output_len(&self, expected: usize) -> Vec<u8> {
            let (state, changed) = &*self.0;
            let state = state.lock().unwrap();
            let (state, timeout) = changed
                .wait_timeout_while(state, Duration::from_secs(2), |state| {
                    state.output.len() < expected
                })
                .unwrap();
            assert!(
                !timeout.timed_out(),
                "writer did not reach {} bytes",
                expected
            );
            state.output.clone()
        }

        fn observed_batches(&self) -> (usize, usize) {
            let state = self.0 .0.lock().unwrap();
            (state.calls, state.largest_batch)
        }
    }

    impl Write for GatedWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.write_vectored(&[io::IoSlice::new(bytes)])
        }

        fn write_vectored(&mut self, buffers: &[io::IoSlice<'_>]) -> io::Result<usize> {
            let control = &self.0;
            let (state, changed) = &*control.0;
            let mut state = state.lock().unwrap();
            state.entered = true;
            state.calls += 1;
            state.largest_batch = state.largest_batch.max(buffers.len());
            changed.notify_all();
            let (next, timeout) = changed
                .wait_timeout_while(state, Duration::from_secs(2), |state| !state.released)
                .unwrap();
            state = next;
            if timeout.timed_out() {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    "test writer gate was not released",
                ));
            }
            let written = buffers.iter().map(|buffer| buffer.len()).sum();
            for buffer in buffers {
                state.output.extend_from_slice(buffer);
            }
            changed.notify_all();
            Ok(written)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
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
            api_ingress_bytes: 128,
            reader_events_per_turn: 2,
            api_requests_per_turn: 2,
            write_batch: 8,
        }
    }

    fn test_ingress(
        item_capacity: usize,
        byte_capacity: usize,
        max_command_bytes: usize,
    ) -> (SyncIngress, Receiver<ApiRequest>) {
        let (sender, receiver) = mpsc::sync_channel(item_capacity);
        (
            SyncIngress {
                sender,
                wake: ThreadWake::new(),
                budget: ApiIngressBudget::new(byte_capacity),
                max_command_bytes,
            },
            receiver,
        )
    }

    fn terminal_route() -> Box<dyn RequestRoute> {
        Box::new(TerminalRoute(Arc::new((
            Mutex::new(Vec::new()),
            Condvar::new(),
        ))))
    }

    #[test]
    fn zero_api_ingress_bytes_is_invalid() {
        let mut configured = limits();
        configured.api_ingress_bytes = 0;

        assert!(matches!(
            validate_limits(configured),
            Err(SyncSpawnError::Limits(SyncLimitsError::Zero(
                "api_ingress_bytes"
            )))
        ));
    }

    #[test]
    fn oversized_api_command_is_rejected_without_ingress_usage() {
        let (ingress, _receiver) = test_ingress(2, 16, 4);

        assert!(matches!(
            ingress.enqueue(Bytes::from_static(b"12345"), terminal_route()),
            Err(SyncAdmitError::Driver(DriverError::CommandTooLarge {
                bytes: 5,
                max_bytes: 4,
            }))
        ));
        assert_eq!(ingress.byte_usage(), 0);
    }

    #[test]
    fn aggregate_api_bytes_saturate_before_item_slots() {
        let (ingress, receiver) = test_ingress(2, 4, 4);
        let response = ingress
            .enqueue(Bytes::from_static(b"1234"), terminal_route())
            .unwrap();

        assert!(matches!(
            ingress.enqueue(Bytes::from_static(b"5"), terminal_route()),
            Err(SyncAdmitError::ByteFull)
        ));
        assert_eq!(ingress.byte_usage(), 4);

        drop(receiver.recv().unwrap());
        drop(response);
        assert_eq!(ingress.byte_usage(), 0);
    }

    #[test]
    fn full_api_channel_rolls_back_byte_permit() {
        let (ingress, receiver) = test_ingress(1, 8, 4);
        let first_response = ingress
            .enqueue(Bytes::from_static(b"1234"), terminal_route())
            .unwrap();

        assert!(matches!(
            ingress.enqueue(Bytes::from_static(b"5678"), terminal_route()),
            Err(SyncAdmitError::Full)
        ));
        assert_eq!(ingress.byte_usage(), 4);

        drop(receiver.recv().unwrap());
        drop(first_response);
        assert_eq!(ingress.byte_usage(), 0);
    }

    #[test]
    fn api_ingress_arithmetic_overflow_preserves_usage() {
        let budget = ApiIngressBudget::new(usize::MAX);
        let baseline = budget.try_acquire(1).unwrap();

        assert!(matches!(
            budget.try_acquire(usize::MAX),
            Err(SyncAdmitError::ByteFull)
        ));
        assert_eq!(budget.usage(), 1);

        drop(baseline);
        assert_eq!(budget.usage(), 0);
    }

    #[test]
    fn driver_dequeue_releases_api_ingress_bytes_before_admission() {
        let (input, input_control) = InputControl::new();
        let body_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let terminal_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let mut transport = SyncTransport::spawn(
            input,
            Vec::new(),
            limits(),
            Some(Box::new(GatedRoute {
                body: Arc::clone(&body_gate),
                terminal: Arc::clone(&terminal_gate),
            })),
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            || {},
        )
        .unwrap();

        input_control.push(b"%begin 1 1 0\nbody\n%end 1 1 0\n".to_vec());
        wait_gate_entered(&body_gate);
        let ingress = transport.ingress();
        let response = ingress
            .enqueue(Bytes::from_static(b"cmd\n"), terminal_route())
            .unwrap();
        assert_eq!(ingress.byte_usage(), 4);

        release_gate(&body_gate);
        wait_gate_entered(&terminal_gate);
        assert_eq!(ingress.byte_usage(), 0);
        release_gate(&terminal_gate);
        drop(
            response
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap(),
        );
        assert_eq!(ingress.byte_usage(), 0);

        transport.shutdown().unwrap();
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
    fn reader_send_observes_dequeue_between_full_and_wait() {
        let (sender, receiver) = mpsc::sync_channel(1);
        sender.send(ReaderEvent::Eof).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let wake = ThreadWake::new();
        let gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let (completed, completion) = mpsc::sync_channel(1);

        let thread = thread::spawn({
            let stop = Arc::clone(&stop);
            let wake = Arc::clone(&wake);
            let gate = Arc::clone(&gate);
            move || {
                let sent = send_reader_event_with(ReaderEvent::Eof, &sender, &stop, &wake, || {
                    let (state, changed) = &*gate;
                    let mut state = state.lock().unwrap();
                    state.0 = true;
                    changed.notify_all();
                    while !state.1 {
                        state = changed.wait(state).unwrap();
                    }
                });
                completed.send(sent).unwrap();
            }
        });

        let (state, changed) = &*gate;
        let state = state.lock().unwrap();
        let (mut state, timeout) = changed
            .wait_timeout_while(state, Duration::from_secs(2), |state| !state.0)
            .unwrap();
        assert!(!timeout.timed_out());
        assert!(matches!(receiver.recv().unwrap(), ReaderEvent::Eof));
        wake.advance();
        state.1 = true;
        changed.notify_all();
        drop(state);

        assert_eq!(completion.recv_timeout(Duration::from_secs(2)), Ok(true));
        assert!(matches!(receiver.recv().unwrap(), ReaderEvent::Eof));
        thread.join().unwrap();
    }

    struct FailingSpawner {
        fail_at: &'static str,
        spawned: usize,
        completed: Arc<AtomicUsize>,
    }

    impl SyncThreadSpawner for FailingSpawner {
        fn spawn(
            &mut self,
            name: &'static str,
            task: Box<dyn FnOnce() + Send>,
        ) -> io::Result<JoinHandle<()>> {
            if name == self.fail_at {
                return Err(io::Error::other("scripted spawn failure"));
            }
            self.spawned += 1;
            let completed = Arc::clone(&self.completed);
            thread::Builder::new().name(name.into()).spawn(move || {
                task();
                completed.fetch_add(1, Ordering::SeqCst);
            })
        }
    }

    struct DropReader(Arc<AtomicUsize>);

    impl Read for DropReader {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }

    impl Drop for DropReader {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct DropWriter(Arc<AtomicUsize>);

    impl Write for DropWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            Ok(buffer.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Drop for DropWriter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn spawn_failure_interrupts_joins_and_releases_every_started_stage() {
        for fail_at in [
            "tmux-control-writer",
            "tmux-control-driver",
            "tmux-control-reader",
        ] {
            let completed = Arc::new(AtomicUsize::new(0));
            let reader_dropped = Arc::new(AtomicUsize::new(0));
            let writer_dropped = Arc::new(AtomicUsize::new(0));
            let reader_interrupted = Arc::new(AtomicUsize::new(0));
            let writer_interrupted = Arc::new(AtomicUsize::new(0));
            let mut spawner = FailingSpawner {
                fail_at,
                spawned: 0,
                completed: Arc::clone(&completed),
            };

            let result = SyncTransport::spawn_with(
                DropReader(Arc::clone(&reader_dropped)),
                DropWriter(Arc::clone(&writer_dropped)),
                limits(),
                None,
                {
                    let interrupted = Arc::clone(&reader_interrupted);
                    move || {
                        interrupted.fetch_add(1, Ordering::SeqCst);
                    }
                },
                {
                    let interrupted = Arc::clone(&writer_interrupted);
                    move || {
                        interrupted.fetch_add(1, Ordering::SeqCst);
                    }
                },
                &mut spawner,
            );

            match result {
                Err(SyncSpawnError::Thread { name, source }) => {
                    assert_eq!(name, fail_at);
                    assert_eq!(source.kind(), ErrorKind::Other);
                }
                _ => panic!("expected scripted failure at {}", fail_at),
            }
            assert_eq!(completed.load(Ordering::SeqCst), spawner.spawned);
            assert_eq!(reader_dropped.load(Ordering::SeqCst), 1);
            assert_eq!(writer_dropped.load(Ordering::SeqCst), 1);
            assert_eq!(reader_interrupted.load(Ordering::SeqCst), 1);
            assert_eq!(writer_interrupted.load(Ordering::SeqCst), 1);
        }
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
        let mut transport = SyncTransport::spawn(
            input,
            Vec::new(),
            limits(),
            Some(Box::new(route)),
            || {},
            || {},
        )
        .unwrap();

        wait_terminal(&terminals);
        assert_eq!(&*bodies.lock().unwrap(), &["startup"]);
        transport.shutdown().unwrap();
    }

    #[test]
    fn gated_writer_bounds_wire_ownership_and_preserves_fifo_progress() {
        let (input, input_control) = InputControl::new();
        let (writer, writer_control) = WriterControl::new();
        let mut configured = limits();
        configured.reader_events = 16;
        configured.api_ingress = 16;
        configured.driver.requests.protocol.max_accepted = 16;
        configured.driver.requests.protocol.max_wire = 8;
        configured.driver.requests.max_command_bytes = 512;
        configured.driver.outbound.max_items = 8;
        configured.driver.outbound.max_bytes = 512;
        configured.write_batch = 8;
        let mut transport = SyncTransport::spawn(
            input,
            writer,
            configured,
            None,
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            || {},
        )
        .unwrap();
        let terminals = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let (result_sender, result_receiver) = mpsc::channel();

        for index in 0..12 {
            let ingress = transport.ingress();
            let result_sender = result_sender.clone();
            let terminals = Arc::clone(&terminals);
            thread::spawn(move || {
                let result = ingress.admit(
                    Bytes::from(format!("c{index:02}\n")),
                    Box::new(IndexedRoute { index, terminals }),
                );
                result_sender.send((index, result)).unwrap();
            });
        }
        drop(result_sender);

        let mut admitted = Vec::new();
        for _ in 0..12 {
            let (index, result) = result_receiver
                .recv_timeout(Duration::from_secs(2))
                .expect("API admission stalled behind the gated writer");
            admitted.push((index, result.unwrap()));
        }
        writer_control.wait_entered();
        let (calls, largest_batch) = writer_control.observed_batches();
        assert_eq!(calls, 1);
        assert!((1..=configured.driver.requests.protocol.max_wire).contains(&largest_batch));

        admitted.sort_by_key(|(_, request)| request.id().slot());
        let expected_output: Vec<u8> = admitted
            .iter()
            .flat_map(|(index, _)| format!("c{index:02}\n").into_bytes())
            .collect();
        writer_control.release();
        let mut responses = String::new();
        assert_eq!(
            writer_control.wait_output_len(8 * 4),
            expected_output[..8 * 4]
        );
        for number in 1..=8 {
            responses.push_str(&format!(
                "%begin {number} {number} 0\n%end {number} {number} 0\n"
            ));
        }
        input_control.push(responses.into_bytes());
        assert_eq!(
            writer_control.wait_output_len(expected_output.len()),
            expected_output
        );
        let mut responses = String::new();
        for number in 9..=12 {
            responses.push_str(&format!(
                "%begin {number} {number} 0\n%end {number} {number} 0\n"
            ));
        }
        input_control.push(responses.into_bytes());
        let (completed, changed) = &*terminals;
        let completed = completed.lock().unwrap();
        let (completed, timeout) = changed
            .wait_timeout_while(completed, Duration::from_secs(2), |completed| {
                completed.len() < 12
            })
            .unwrap();
        assert!(!timeout.timed_out(), "FIFO responses did not complete");
        assert_eq!(
            *completed,
            admitted.iter().map(|(index, _)| *index).collect::<Vec<_>>()
        );
        drop(completed);
        drop(admitted);
        transport.shutdown().unwrap();
    }

    #[test]
    fn sustained_api_ingress_does_not_starve_reader_responses() {
        let (input, input_control) = InputControl::new();
        let body_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let terminal_gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
        let mut configured = limits();
        configured.reader_events = 8;
        configured.api_ingress = 8;
        configured.reader_events_per_turn = 1;
        configured.api_requests_per_turn = 1;
        configured.driver.requests.protocol.max_accepted = 8;
        configured.driver.requests.protocol.max_wire = 8;
        configured.driver.requests.max_command_bytes = 256;
        configured.driver.outbound.max_items = 8;
        configured.driver.outbound.max_bytes = 256;
        let mut transport = SyncTransport::spawn(
            input,
            Vec::new(),
            configured,
            Some(Box::new(GatedRoute {
                body: Arc::clone(&body_gate),
                terminal: Arc::clone(&terminal_gate),
            })),
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            || {},
        )
        .unwrap();

        input_control.push(b"%begin 1 1 0\nbody\n%end 1 1 0\n".to_vec());
        wait_gate_entered(&body_gate);
        let ingress = transport.ingress();
        let mut responses = Vec::new();
        for _ in 0..6 {
            responses.push(
                ingress
                    .enqueue(
                        Bytes::from_static(b"cmd\n"),
                        Box::new(RecordingRoute {
                            bodies: Arc::new(Mutex::new(Vec::new())),
                            terminals: Arc::new((Mutex::new(0), Condvar::new())),
                        }),
                    )
                    .unwrap(),
            );
        }

        release_gate(&body_gate);
        wait_gate_entered(&terminal_gate);
        let mut submitted = vec![responses[0]
            .try_recv()
            .expect("one API request should run after the body turn")
            .unwrap()];
        for response in responses.iter().skip(1) {
            assert!(matches!(response.try_recv(), Err(TryRecvError::Empty)));
        }

        release_gate(&terminal_gate);
        for response in responses.iter().skip(1) {
            submitted.push(
                response
                    .recv_timeout(Duration::from_secs(2))
                    .expect("queued API request was not admitted")
                    .unwrap(),
            );
        }
        drop(submitted);
        transport.shutdown().unwrap();
    }

    #[test]
    fn waiting_and_dispatched_cancellation_wake_an_idle_driver() {
        let (input, input_control) = InputControl::new();
        let (writer, writer_control) = WriterControl::new();
        let mut configured = limits();
        configured.driver.requests.protocol.max_accepted = 2;
        configured.driver.requests.protocol.max_wire = 1;
        configured.driver.outbound.max_items = 1;
        configured.write_batch = 1;
        let mut transport = SyncTransport::spawn(
            input,
            writer,
            configured,
            None,
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            || {},
        )
        .unwrap();
        let dispatched_terminals = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let waiting_terminals = Arc::new((Mutex::new(Vec::new()), Condvar::new()));

        let dispatched = transport
            .ingress()
            .admit(
                Bytes::from_static(b"first\n"),
                Box::new(TerminalRoute(Arc::clone(&dispatched_terminals))),
            )
            .unwrap();
        writer_control.wait_entered();
        let waiting = transport
            .ingress()
            .admit(
                Bytes::from_static(b"second\n"),
                Box::new(TerminalRoute(Arc::clone(&waiting_terminals))),
            )
            .unwrap();
        let (_, waiting_cancel) = waiting.into_parts();
        waiting_cancel.cancel();
        assert_eq!(
            wait_terminal_record(&waiting_terminals).kind,
            CompletionKind::Cancelled
        );

        let (_, dispatched_cancel) = dispatched.into_parts();
        dispatched_cancel.cancel();
        let replacement_terminals = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let replacement = transport
            .ingress()
            .admit(
                Bytes::from_static(b"replacement\n"),
                Box::new(TerminalRoute(Arc::clone(&replacement_terminals))),
            )
            .expect("dispatched cancellation should release accepted capacity");
        let (_, replacement_cancel) = replacement.into_parts();
        replacement_cancel.cancel();
        assert_eq!(
            wait_terminal_record(&replacement_terminals).kind,
            CompletionKind::Cancelled
        );

        writer_control.release();
        transport.shutdown().unwrap();
    }

    #[test]
    fn raw_startup_route_release_resumes_chunk_budget_backpressure() {
        let (input, input_control) = InputControl::new();
        let (writer, writer_control) = WriterControl::new();
        writer_control.release();
        let (producer, claim, receipt) = RequestProducer::new(MailboxLimits {
            max_items: 1,
            max_bytes: 64,
        });
        let receiver = claim.into_sync().unwrap();
        let mut configured = limits();
        configured.reader = ReaderLimits {
            initial_capacity: 64,
            read_chunk_capacity: 64,
            max_line_bytes: 63,
            max_retained_bytes: 64,
            max_buffered_bytes: 64,
        };
        let mut transport = SyncTransport::spawn(
            input,
            writer,
            configured,
            Some(Box::new(RawRoute::new(producer))),
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            || {},
        )
        .unwrap();

        input_control.push(b"%begin 1 1 0\nheld\n%end 1 1 0\n".to_vec());
        let (terminal_sender, terminal_receiver) = mpsc::sync_channel(1);
        thread::spawn(move || terminal_sender.send(receipt.recv()).unwrap());
        assert_eq!(
            terminal_receiver
                .recv_timeout(Duration::from_secs(2))
                .expect("startup response did not complete")
                .kind,
            CompletionKind::End
        );
        let retained = receiver.recv().unwrap();
        assert_eq!(retained.as_str(), "held");

        let terminals = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let request = transport
            .ingress()
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(TerminalRoute(Arc::clone(&terminals))),
            )
            .unwrap();
        assert_eq!(writer_control.wait_output_len(4), b"cmd\n");
        input_control.push(b"%begin 2 2 0\nnext\n%end 2 2 0\n".to_vec());
        input_control.wait_reads(2);
        let (terminal_records, _) = &*terminals;
        assert!(terminal_records.lock().unwrap().is_empty());

        drop(retained);
        assert_eq!(wait_terminal_record(&terminals).kind, CompletionKind::End);
        drop(request);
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
            || {},
        )
        .unwrap();

        transport.shutdown().unwrap();
        transport.shutdown().unwrap();
        assert_eq!(interrupted.load(Ordering::SeqCst), 1);
    }

    #[derive(Default)]
    struct BlockingWriterState {
        entered: bool,
        interrupted: bool,
    }

    struct BlockingWriter {
        state: Arc<(Mutex<BlockingWriterState>, Condvar)>,
    }

    fn wait_writer_state(
        state: &Arc<(Mutex<BlockingWriterState>, Condvar)>,
        ready: impl Fn(&BlockingWriterState) -> bool,
        message: &str,
    ) {
        let (state, changed) = &**state;
        let state = state.lock().unwrap();
        let (state, timeout) = changed
            .wait_timeout_while(state, Duration::from_secs(2), |state| !ready(state))
            .unwrap();
        assert!(!timeout.timed_out() && ready(&state), "{}", message);
    }

    impl Write for BlockingWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            let (state, changed) = &*self.state;
            let mut state = state.lock().unwrap();
            state.entered = true;
            changed.notify_all();
            while !state.interrupted {
                state = changed.wait(state).unwrap();
            }
            Err(io::Error::new(
                ErrorKind::BrokenPipe,
                "scripted output interruption",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn shutdown_interrupts_and_joins_a_blocked_writer() {
        let input_state = Arc::new((Mutex::new(false), Condvar::new()));
        let writer_state = Arc::new((Mutex::new(BlockingWriterState::default()), Condvar::new()));
        let output_interrupts = Arc::new(AtomicUsize::new(0));
        let mut transport = SyncTransport::spawn(
            BlockingReader {
                state: Arc::clone(&input_state),
            },
            BlockingWriter {
                state: Arc::clone(&writer_state),
            },
            limits(),
            None,
            {
                let input_state = Arc::clone(&input_state);
                move || {
                    let (closed, changed) = &*input_state;
                    *closed.lock().unwrap() = true;
                    changed.notify_all();
                }
            },
            {
                let writer_state = Arc::clone(&writer_state);
                let output_interrupts = Arc::clone(&output_interrupts);
                move || {
                    output_interrupts.fetch_add(1, Ordering::SeqCst);
                    let (state, changed) = &*writer_state;
                    state.lock().unwrap().interrupted = true;
                    changed.notify_all();
                }
            },
        )
        .unwrap();
        let terminals = Arc::new((Mutex::new(0), Condvar::new()));
        let _submitted = transport
            .ingress()
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    bodies: Arc::new(Mutex::new(Vec::new())),
                    terminals,
                }),
            )
            .unwrap();
        let (state, changed) = &*writer_state;
        let state = state.lock().unwrap();
        let (state, timeout) = changed
            .wait_timeout_while(state, Duration::from_secs(2), |state| !state.entered)
            .unwrap();
        assert!(!timeout.timed_out(), "writer did not enter blocking write");
        drop(state);

        transport.shutdown().unwrap();
        assert_eq!(output_interrupts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn eof_before_late_writer_failure_retains_the_writer_error() {
        let (input, input_control) = InputControl::new();
        let writer_state = Arc::new((Mutex::new(BlockingWriterState::default()), Condvar::new()));
        let mut transport = SyncTransport::spawn(
            input,
            BlockingWriter {
                state: Arc::clone(&writer_state),
            },
            limits(),
            None,
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            {
                let writer_state = Arc::clone(&writer_state);
                move || {
                    let (state, changed) = &*writer_state;
                    state.lock().unwrap().interrupted = true;
                    changed.notify_all();
                }
            },
        )
        .unwrap();
        let terminals = Arc::new((Mutex::new(0), Condvar::new()));
        let _submitted = transport
            .ingress()
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    bodies: Arc::new(Mutex::new(Vec::new())),
                    terminals,
                }),
            )
            .unwrap();
        wait_writer_state(&writer_state, |state| state.entered, "writer did not block");

        input_control.close();
        wait_writer_state(
            &writer_state,
            |state| state.interrupted,
            "EOF did not interrupt the writer",
        );
        transport.shutdown().unwrap();

        assert!(matches!(
            transport.take_error(),
            Some(SyncTransportError::Writer(error)) if error.kind() == ErrorKind::BrokenPipe
        ));
    }

    #[test]
    fn input_error_before_late_writer_failure_wins() {
        let (input, input_control) = InputControl::new();
        let writer_state = Arc::new((Mutex::new(BlockingWriterState::default()), Condvar::new()));
        let mut transport = SyncTransport::spawn(
            input,
            BlockingWriter {
                state: Arc::clone(&writer_state),
            },
            limits(),
            None,
            {
                let input_control = input_control.clone();
                move || input_control.close()
            },
            {
                let writer_state = Arc::clone(&writer_state);
                move || {
                    let (state, changed) = &*writer_state;
                    state.lock().unwrap().interrupted = true;
                    changed.notify_all();
                }
            },
        )
        .unwrap();
        let terminals = Arc::new((Mutex::new(0), Condvar::new()));
        let _submitted = transport
            .ingress()
            .admit(
                Bytes::from_static(b"cmd\n"),
                Box::new(RecordingRoute {
                    bodies: Arc::new(Mutex::new(Vec::new())),
                    terminals,
                }),
            )
            .unwrap();
        wait_writer_state(&writer_state, |state| state.entered, "writer did not block");

        input_control.push(vec![0xff, b'\n']);
        wait_writer_state(
            &writer_state,
            |state| state.interrupted,
            "input failure did not interrupt the writer",
        );
        transport.shutdown().unwrap();

        assert!(matches!(
            transport.take_error(),
            Some(SyncTransportError::Input(InputError::InvalidUtf8 { .. }))
        ));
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
        let reader_interrupts = Arc::new(AtomicUsize::new(0));
        let writer_interrupts = Arc::new(AtomicUsize::new(0));
        let mut transport = SyncTransport::spawn(
            BlockingReader {
                state: Arc::clone(&state),
            },
            FailWriter,
            limits(),
            None,
            {
                let state = Arc::clone(&state);
                let reader_interrupts = Arc::clone(&reader_interrupts);
                move || {
                    reader_interrupts.fetch_add(1, Ordering::SeqCst);
                    let (closed, changed) = &*state;
                    *closed.lock().unwrap() = true;
                    changed.notify_all();
                }
            },
            {
                let writer_interrupts = Arc::clone(&writer_interrupts);
                move || {
                    writer_interrupts.fetch_add(1, Ordering::SeqCst);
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
        assert_eq!(reader_interrupts.load(Ordering::SeqCst), 1);
        assert_eq!(writer_interrupts.load(Ordering::SeqCst), 1);
    }
}
