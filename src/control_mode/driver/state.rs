use std::io;
use std::task::Waker;

use bytes::Bytes;

use crate::control_mode::protocol::{CloseCause, ProtocolError};
use crate::control_mode::request::{
    AdmitRequestError, BootstrapStartupError, DispatchRequestError, RequestId, RequestRoute,
    RequestRuntime, RequestRuntimeLimits, SubmittedRequest,
};
use crate::control_mode::transport::input::TrackedLine;
use crate::control_mode::transport::outbound::{
    outbound_queue, OutboundConsumer, OutboundLimits, OutboundProducer, OutboundWriter, PumpResult,
    ReserveError, WriterFeedback,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SessionDriverLimits {
    pub(crate) requests: RequestRuntimeLimits,
    pub(crate) outbound: OutboundLimits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriverLimitsError {
    OutboundItemsBelowWire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DriverLifecycle {
    Live,
    Closed(CloseCause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TurnOutcome {
    Idle,
    Dispatched(RequestId),
    Backpressured,
    Closed(CloseCause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DriverError {
    InvalidLimits(DriverLimitsError),
    Bootstrap(BootstrapStartupError),
    Admit(AdmitRequestError),
    Protocol(ProtocolError),
    Dispatch(DispatchRequestError),
    WriterFailure,
    CommandTooLarge { bytes: usize, max_bytes: usize },
    OutboundArithmeticOverflow,
    Closed(CloseCause),
}

pub(crate) struct DriverWriterResources {
    consumer: OutboundConsumer,
}

impl DriverWriterResources {
    pub(crate) fn writer<W: io::Write>(self, output: W) -> OutboundWriter<W> {
        OutboundWriter::new(output, self.consumer)
    }
}

pub(crate) struct SessionDriverState {
    requests: RequestRuntime,
    outbound: OutboundProducer,
    max_outbound_bytes: usize,
    writer_feedback: std::sync::Arc<WriterFeedback>,
    writer_error: Option<io::Error>,
    lifecycle: DriverLifecycle,
}

impl SessionDriverState {
    pub(crate) fn new(
        limits: SessionDriverLimits,
    ) -> Result<(Self, DriverWriterResources), DriverError> {
        if limits.outbound.max_items < limits.requests.protocol.max_wire {
            return Err(DriverError::InvalidLimits(
                DriverLimitsError::OutboundItemsBelowWire,
            ));
        }
        let (outbound, consumer, writer_feedback) = outbound_queue(limits.outbound);
        Ok((
            Self {
                requests: RequestRuntime::new(limits.requests),
                outbound,
                max_outbound_bytes: limits.outbound.max_bytes,
                writer_feedback: std::sync::Arc::clone(&writer_feedback),
                writer_error: None,
                lifecycle: DriverLifecycle::Live,
            },
            DriverWriterResources { consumer },
        ))
    }

    pub(crate) fn replace_waker(&self, waker: Waker) {
        self.requests.replace_driver_waker(waker.clone());
        self.writer_feedback.replace_waker(waker.clone());
        self.outbound.register_capacity_waker(waker);
    }

    pub(crate) fn bootstrap_startup(
        &mut self,
        route: Box<dyn RequestRoute>,
    ) -> Result<RequestId, DriverError> {
        self.check_fatal()?;
        self.requests.on_wake();
        self.ensure_live()?;
        self.requests
            .bootstrap_startup(route)
            .map_err(DriverError::Bootstrap)
    }

    pub(crate) fn admit(
        &mut self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<SubmittedRequest, DriverError> {
        self.check_fatal()?;
        self.requests.on_wake();
        self.ensure_live()?;
        if wire.len() > self.max_outbound_bytes {
            return Err(DriverError::CommandTooLarge {
                bytes: wire.len(),
                max_bytes: self.max_outbound_bytes,
            });
        }
        self.requests.admit(wire, route).map_err(DriverError::Admit)
    }

    pub(crate) fn on_line(&mut self, line: TrackedLine) -> Result<(), DriverError> {
        self.check_fatal()?;
        self.requests.on_wake();
        self.ensure_live()?;
        if let Err(error) = self.requests.on_line(line) {
            self.close(CloseCause::ProtocolError);
            return Err(DriverError::Protocol(error));
        }
        if self.requests.is_closed() {
            self.close(CloseCause::Exit);
        }
        Ok(())
    }

    pub(crate) fn on_writer_result(&mut self, _result: PumpResult) -> Result<(), DriverError> {
        self.check_fatal()
    }

    pub(crate) fn on_wake(&mut self) -> Result<(), DriverError> {
        self.check_fatal()?;
        self.requests.on_wake();
        self.ensure_live()
    }

    /// The only transition that can publish a command to the writer queue.
    pub(crate) fn finish_turn(&mut self) -> Result<TurnOutcome, DriverError> {
        self.check_fatal()?;
        self.requests.on_wake();
        self.ensure_live()?;

        let Some((request, bytes)) = self
            .requests
            .next_dispatch()
            .map(|candidate| (candidate.request(), candidate.wire().len()))
        else {
            return Ok(TurnOutcome::Idle);
        };
        let reservation = match self.outbound.try_reserve(bytes) {
            Ok(reservation) => reservation,
            Err(ReserveError::ItemFull | ReserveError::ByteFull) => {
                return Ok(TurnOutcome::Backpressured);
            }
            Err(ReserveError::Closed) => {
                self.close(CloseCause::WriterFailure);
                return Err(DriverError::WriterFailure);
            }
            Err(ReserveError::ArithmeticOverflow) => {
                self.close(CloseCause::WriterFailure);
                return Err(DriverError::OutboundArithmeticOverflow);
            }
        };

        // dispatch_into_reserved performs the final cancellation reconciliation.
        match self.requests.dispatch_into_reserved(request, reservation) {
            Ok(()) => Ok(TurnOutcome::Dispatched(request)),
            Err(DispatchRequestError::Cancelled | DispatchRequestError::NotCandidate) => {
                Ok(TurnOutcome::Idle)
            }
            Err(error @ DispatchRequestError::Protocol(_)) => {
                self.close(CloseCause::ProtocolError);
                Err(DriverError::Dispatch(error))
            }
            Err(error @ DispatchRequestError::Command(_)) => {
                self.close(CloseCause::ProtocolError);
                Err(DriverError::Dispatch(error))
            }
        }
    }

    pub(crate) fn close(&mut self, cause: CloseCause) {
        if !matches!(self.lifecycle, DriverLifecycle::Live) {
            return;
        }
        self.requests.close(cause);
        self.outbound.abort();
        self.lifecycle = DriverLifecycle::Closed(cause);
    }

    pub(crate) fn take_writer_error(&mut self) -> Option<io::Error> {
        self.writer_error.take()
    }

    pub(crate) fn is_closed(&self) -> bool {
        !matches!(self.lifecycle, DriverLifecycle::Live)
    }

    pub(crate) fn close_cause(&self) -> Option<CloseCause> {
        match self.lifecycle {
            DriverLifecycle::Live => None,
            DriverLifecycle::Closed(cause) => Some(cause),
        }
    }

    fn check_fatal(&mut self) -> Result<(), DriverError> {
        if let Some(error) = self.writer_feedback.take_fatal() {
            self.writer_error = Some(error);
            self.close(CloseCause::WriterFailure);
            return Err(DriverError::WriterFailure);
        }
        Ok(())
    }

    fn ensure_live(&self) -> Result<(), DriverError> {
        match self.lifecycle {
            DriverLifecycle::Live => Ok(()),
            DriverLifecycle::Closed(cause) => Err(DriverError::Closed(cause)),
        }
    }

    #[cfg(test)]
    pub(crate) fn usage(&self) -> crate::control_mode::request::RuntimeUsage {
        self.requests.usage()
    }

    #[cfg(test)]
    pub(crate) fn outbound_usage(&self) -> crate::control_mode::transport::outbound::OutboundUsage {
        self.outbound.usage()
    }
}

impl Drop for SessionDriverState {
    fn drop(&mut self) {
        self.close(CloseCause::DriverDropped);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::Wake;

    use super::*;
    use crate::control_mode::protocol::{CompletionKind, ProtocolLimits, TerminalRecord};
    use crate::control_mode::request::{RouteFeedback, RuntimeUsage};
    use crate::control_mode::transport::input::LineDecoder;
    use crate::control_mode::transport::outbound::OutboundUsage;

    struct Route(Arc<Mutex<Vec<TerminalRecord>>>);

    impl RequestRoute for Route {
        fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, terminal: TerminalRecord) {
            self.0.lock().unwrap().push(terminal);
        }
    }

    fn route() -> (Box<dyn RequestRoute>, Arc<Mutex<Vec<TerminalRecord>>>) {
        let terminals = Arc::new(Mutex::new(Vec::new()));
        (Box::new(Route(Arc::clone(&terminals))), terminals)
    }

    fn limits(max_accepted: usize, max_wire: usize) -> SessionDriverLimits {
        SessionDriverLimits {
            requests: RequestRuntimeLimits {
                protocol: ProtocolLimits {
                    max_accepted,
                    max_wire,
                    max_body_bytes: 64,
                },
                max_command_bytes: 64,
            },
            outbound: OutboundLimits {
                max_items: max_wire,
                max_bytes: 64,
            },
        }
    }

    fn line(text: &str) -> TrackedLine {
        LineDecoder::test_line(text).0
    }

    #[derive(Default)]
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
    fn applications_do_not_dispatch_before_finish_turn() {
        let (mut driver, writer) = SessionDriverState::new(limits(1, 1)).unwrap();
        let (route, _) = route();
        let request = driver.admit(Bytes::from_static(b"cmd"), route).unwrap();
        let mut writer = writer.writer(Vec::new());

        assert_eq!(writer.pump_once(), PumpResult::Idle);
        assert_eq!(
            driver.finish_turn(),
            Ok(TurnOutcome::Dispatched(request.id()))
        );
        assert_eq!(writer.pump_once(), PumpResult::Wrote(request.id()));
        assert_eq!(writer.into_inner(), b"cmd");
    }

    #[test]
    fn cancellation_at_turn_start_prevents_dispatch() {
        let (mut driver, resources) = SessionDriverState::new(limits(1, 1)).unwrap();
        let (route, terminals) = route();
        let (_, cancel) = driver
            .admit(Bytes::from_static(b"cmd"), route)
            .unwrap()
            .into_parts();
        cancel.cancel();

        assert_eq!(driver.finish_turn(), Ok(TurnOutcome::Idle));
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        assert_eq!(driver.usage(), RuntimeUsage::default());
        let mut writer = resources.writer(Vec::new());
        assert_eq!(writer.pump_once(), PumpResult::Idle);
    }

    #[test]
    fn queued_backpressure_preserves_fifo_until_writer_pumps() {
        let (mut driver, resources) = SessionDriverState::new(limits(3, 2)).unwrap();
        let mut requests = Vec::new();
        for wire in [b'a', b'b', b'c'] {
            let (route, _) = route();
            requests.push(driver.admit(Bytes::from(vec![wire]), route).unwrap());
        }
        assert!(matches!(
            driver.finish_turn(),
            Ok(TurnOutcome::Dispatched(_))
        ));
        assert!(matches!(
            driver.finish_turn(),
            Ok(TurnOutcome::Dispatched(_))
        ));
        driver.on_line(line("%begin 1 1 0")).unwrap();
        driver.on_line(line("%end 1 1 0")).unwrap();

        assert_eq!(driver.finish_turn(), Ok(TurnOutcome::Backpressured));
        let mut writer = resources.writer(Vec::new());
        assert_eq!(writer.pump_once(), PumpResult::Wrote(requests[0].id()));
        assert_eq!(
            driver.finish_turn(),
            Ok(TurnOutcome::Dispatched(requests[2].id()))
        );
        assert_eq!(writer.pump_once(), PumpResult::Wrote(requests[1].id()));
        assert_eq!(writer.pump_once(), PumpResult::Wrote(requests[2].id()));
        assert_eq!(writer.into_inner(), b"abc");
    }

    #[test]
    fn writer_capacity_release_wakes_backpressured_driver() {
        let (mut driver, resources) = SessionDriverState::new(limits(3, 2)).unwrap();
        let mut requests = Vec::new();
        for wire in [b'a', b'b', b'c'] {
            let (route, _) = route();
            requests.push(driver.admit(Bytes::from(vec![wire]), route).unwrap());
        }
        driver.finish_turn().unwrap();
        driver.finish_turn().unwrap();
        driver.on_line(line("%begin 1 1 0")).unwrap();
        driver.on_line(line("%end 1 1 0")).unwrap();
        assert_eq!(driver.finish_turn(), Ok(TurnOutcome::Backpressured));

        let wake = Arc::new(CountWake::default());
        driver.replace_waker(Waker::from(Arc::clone(&wake)));
        let mut writer = resources.writer(Vec::new());
        assert_eq!(writer.pump_once(), PumpResult::Wrote(requests[0].id()));

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            driver.finish_turn(),
            Ok(TurnOutcome::Dispatched(requests[2].id()))
        );
        driver.close(CloseCause::DriverDropped);
    }

    #[test]
    fn oversized_command_is_rejected_before_runtime_mutation() {
        let mut configured = limits(2, 1);
        configured.requests.max_command_bytes = 128;
        configured.outbound.max_bytes = 3;
        let (mut driver, _resources) = SessionDriverState::new(configured).unwrap();
        let (route, terminals) = route();

        assert!(matches!(
            driver.admit(Bytes::from_static(b"four"), route),
            Err(DriverError::CommandTooLarge {
                bytes: 4,
                max_bytes: 3,
            })
        ));
        assert_eq!(driver.usage(), RuntimeUsage::default());
        assert_eq!(driver.outbound_usage(), OutboundUsage::default());
        assert!(terminals.lock().unwrap().is_empty());
    }

    #[test]
    fn dropping_live_writer_wakes_and_fatally_closes_active_requests() {
        let (mut driver, resources) = SessionDriverState::new(limits(2, 1)).unwrap();
        let wake = Arc::new(CountWake::default());
        driver.replace_waker(Waker::from(Arc::clone(&wake)));
        let (route, terminals) = route();
        let _request = driver.admit(Bytes::from_static(b"cmd"), route).unwrap();
        drop(resources.writer(Vec::new()));

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(driver.on_wake(), Err(DriverError::WriterFailure));
        assert_eq!(
            driver.take_writer_error().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        driver.close(CloseCause::Eof);
        assert_eq!(driver.close_cause(), Some(CloseCause::WriterFailure));
        assert_eq!(driver.usage(), RuntimeUsage::default());
        assert_eq!(driver.outbound_usage(), OutboundUsage::default());
        assert_eq!(terminals.lock().unwrap().len(), 1);
        assert_eq!(
            terminals.lock().unwrap()[0].kind,
            CompletionKind::Closed(CloseCause::WriterFailure)
        );
    }

    #[test]
    fn exact_exit_and_protocol_failure_converge_all_accounting() {
        for input in ["%exit", "%begin 1 1 0"] {
            let (mut driver, _writer) = SessionDriverState::new(limits(2, 1)).unwrap();
            let mut terminals = Vec::new();
            let mut requests = Vec::new();
            for wire in [b'a', b'b'] {
                let (route, route_terminals) = route();
                terminals.push(route_terminals);
                requests.push(driver.admit(Bytes::from(vec![wire]), route).unwrap());
            }
            if input.starts_with("%begin") {
                let error = driver.on_line(line(input)).unwrap_err();
                assert!(matches!(error, DriverError::Protocol(_)));
            } else {
                driver.on_line(line(input)).unwrap();
            }

            assert!(driver.is_closed());
            assert_eq!(driver.usage(), RuntimeUsage::default());
            assert_eq!(driver.outbound_usage(), OutboundUsage::default());
            assert!(terminals
                .iter()
                .all(|value| value.lock().unwrap().len() == 1));
            let expected = if input == "%exit" {
                CloseCause::Exit
            } else {
                CloseCause::ProtocolError
            };
            assert!(terminals.iter().all(|value| {
                value.lock().unwrap()[0].kind == CompletionKind::Closed(expected)
            }));
        }
    }

    #[test]
    fn fatal_matrix_completes_mixed_request_locations_once() {
        for failure in ["eof", "exit", "writer", "protocol"] {
            let mut configured = limits(4, 3);
            configured.requests.protocol.max_accepted = 4;
            configured.outbound.max_items = 3;
            let (mut driver, resources) = SessionDriverState::new(configured).unwrap();
            let (startup, startup_terminals) = route();
            driver.bootstrap_startup(startup).unwrap();
            let mut terminals = vec![startup_terminals];
            driver.on_line(line("%begin 1 1 0")).unwrap();
            driver.on_line(line("%end 1 1 0")).unwrap();
            let mut requests = Vec::new();
            for wire in [b'a', b'b', b'c', b'd'] {
                let (route, route_terminals) = route();
                terminals.push(route_terminals);
                requests.push(driver.admit(Bytes::from(vec![wire]), route).unwrap());
            }
            for index in 0..2 {
                let outcome = driver.finish_turn();
                assert!(
                    matches!(outcome, Ok(TurnOutcome::Dispatched(_))),
                    "unexpected dispatch outcome at {index}: {:?}",
                    outcome
                );
            }

            let expected = match failure {
                "eof" => {
                    driver.on_line(line("%begin 2 2 0")).unwrap();
                    driver.close(CloseCause::Eof);
                    CloseCause::Eof
                }
                "exit" => {
                    driver.on_line(line("%exit")).unwrap();
                    CloseCause::Exit
                }
                "writer" => {
                    driver.on_line(line("%begin 2 2 0")).unwrap();
                    let mut writer = resources.writer(FailWriter);
                    let result = writer.pump_once();
                    assert_eq!(result, PumpResult::Fatal);
                    assert_eq!(
                        driver.on_writer_result(result),
                        Err(DriverError::WriterFailure)
                    );
                    CloseCause::WriterFailure
                }
                "protocol" => {
                    driver.on_line(line("%begin 2 2 0")).unwrap();
                    assert!(matches!(
                        driver.on_line(line("%begin 3 3 0")),
                        Err(DriverError::Protocol(_))
                    ));
                    CloseCause::ProtocolError
                }
                _ => unreachable!(),
            };

            driver.close(CloseCause::DriverDropped);
            assert_eq!(driver.close_cause(), Some(expected));
            assert_eq!(driver.usage(), RuntimeUsage::default());
            assert_eq!(driver.outbound_usage(), OutboundUsage::default());
            assert!(terminals
                .iter()
                .all(|route_terminals| route_terminals.lock().unwrap().len() == 1));
            drop(requests);
        }
    }

    #[test]
    fn close_aborts_queued_writes_and_is_idempotent() {
        let (mut driver, resources) = SessionDriverState::new(limits(2, 2)).unwrap();
        let mut requests = Vec::new();
        for wire in [b'a', b'b'] {
            let (route, _) = route();
            requests.push(driver.admit(Bytes::from(vec![wire]), route).unwrap());
            driver.finish_turn().unwrap();
        }
        driver.close(CloseCause::Eof);
        driver.close(CloseCause::WriterFailure);

        assert_eq!(driver.usage(), RuntimeUsage::default());
        assert_eq!(driver.outbound_usage(), OutboundUsage::default());
        let mut writer = resources.writer(Vec::new());
        assert_eq!(writer.pump_once(), PumpResult::Closed);
        assert!(writer.into_inner().is_empty());
    }

    struct FailWriter;

    impl Write for FailWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "test failure"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writer_failure_is_retained_and_closes_every_owner() {
        let (mut driver, resources) = SessionDriverState::new(limits(1, 1)).unwrap();
        let (route, terminals) = route();
        let _request = driver.admit(Bytes::from_static(b"cmd"), route).unwrap();
        driver.finish_turn().unwrap();
        let mut writer = resources.writer(FailWriter);

        let result = writer.pump_once();
        assert_eq!(result, PumpResult::Fatal);
        assert_eq!(
            driver.on_writer_result(result),
            Err(DriverError::WriterFailure)
        );
        assert_eq!(
            driver.take_writer_error().unwrap().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(driver.usage(), RuntimeUsage::default());
        assert_eq!(driver.outbound_usage(), OutboundUsage::default());
        assert_eq!(
            terminals.lock().unwrap()[0].kind,
            CompletionKind::Closed(CloseCause::WriterFailure)
        );
    }
}
