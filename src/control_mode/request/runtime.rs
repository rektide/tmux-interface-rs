use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::task::Waker;

use bytes::Bytes;

use crate::control_mode::protocol::{
    CloseCause, CommitDispatchError, DeliveryRetirement, EffectVisitor, ProtocolCore,
    ProtocolEffect, ProtocolError, ProtocolLimits, StartupError, SubmitError,
};

use super::{
    CancelHandle, CommandEnvelope, CommandStore, CommandStoreError, DriverWaker, RegistryError,
    RequestControl, RequestId, RequestLifecycle, RequestRegistry, RequestRoute, SubmittedRequest,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestRuntimeLimits {
    pub(crate) protocol: ProtocolLimits,
    /// Maximum logical encoded command bytes retained across queued and
    /// published commands. The future command encoder will define allocation.
    pub(crate) max_command_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmitRequestError {
    Registry(RegistryError),
    Command(CommandStoreError),
    Protocol(SubmitError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DispatchRequestError {
    Command(CommandStoreError),
    Protocol(CommitDispatchError),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BootstrapStartupError {
    Registry(RegistryError),
    Protocol(StartupError),
}

pub(crate) trait OutboundReservation {
    fn publish(self, envelope: CommandEnvelope);
}

pub(crate) struct RequestRuntime {
    protocol: ProtocolCore,
    commands: CommandStore,
    routes: RequestRegistry,
    retirements: Vec<RequestId>,
    route_retirement: Option<DeliveryRetirement>,
    cancel_observed: Vec<RequestId>,
    cancel_sender: std::sync::mpsc::SyncSender<RequestId>,
    cancel_receiver: Receiver<RequestId>,
    scan_needed: Arc<AtomicBool>,
    driver_waker: Arc<DriverWaker>,
    ordinary_route_capacity: usize,
    startup_request: Option<RequestId>,
}

impl RequestRuntime {
    pub(crate) fn new(limits: RequestRuntimeLimits) -> Self {
        let ordinary_route_capacity = limits
            .protocol
            .max_accepted
            .checked_add(limits.protocol.max_wire)
            .expect("request registry capacity overflow");
        let max_routes = ordinary_route_capacity
            .checked_add(1)
            .expect("request registry capacity overflow");
        let (cancel_sender, cancel_receiver) = sync_channel(limits.protocol.max_accepted.min(8));
        Self {
            protocol: ProtocolCore::new(limits.protocol),
            commands: CommandStore::new(limits.max_command_bytes),
            routes: RequestRegistry::new(max_routes),
            retirements: Vec::new(),
            route_retirement: None,
            cancel_observed: Vec::new(),
            cancel_sender,
            cancel_receiver,
            scan_needed: Arc::new(AtomicBool::new(false)),
            driver_waker: Arc::new(DriverWaker::new()),
            ordinary_route_capacity,
            startup_request: None,
        }
    }

    pub(crate) fn bootstrap_startup(
        &mut self,
        route: Box<dyn RequestRoute>,
    ) -> Result<RequestId, BootstrapStartupError> {
        let request = self
            .routes
            .insert(route, Arc::new(RequestControl::new()))
            .map_err(BootstrapStartupError::Registry)?;
        if let Err(error) = self.protocol.bootstrap_startup(request) {
            self.routes
                .remove(request)
                .expect("startup owns the inserted route");
            return Err(BootstrapStartupError::Protocol(error));
        }
        self.startup_request = Some(request);
        Ok(request)
    }

    pub(crate) fn admit(
        &mut self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<SubmittedRequest, AdmitRequestError> {
        self.reconcile_cancellations();
        let ordinary_routes = self.routes.len() - usize::from(self.startup_request.is_some());
        if ordinary_routes >= self.ordinary_route_capacity {
            return Err(AdmitRequestError::Registry(RegistryError::Full));
        }
        let control = Arc::new(RequestControl::new());
        let request = self
            .routes
            .insert(route, Arc::clone(&control))
            .map_err(AdmitRequestError::Registry)?;
        if let Err(error) = self.commands.insert(request, wire) {
            self.routes
                .remove(request)
                .expect("admission owns the inserted route");
            return Err(AdmitRequestError::Command(error));
        }
        if let Err(error) = self.protocol.submit(request) {
            drop(
                self.commands
                    .remove_for_cancel(request)
                    .expect("admission owns the inserted command"),
            );
            self.routes
                .remove(request)
                .expect("admission owns the inserted route");
            return Err(AdmitRequestError::Protocol(error));
        }
        Ok(SubmittedRequest::new(
            request,
            CancelHandle::new(
                request,
                control,
                self.cancel_sender.clone(),
                Arc::clone(&self.scan_needed),
                Arc::clone(&self.driver_waker),
            ),
        ))
    }

    /// The caller acquires outbound capacity before entering this transition.
    /// Protocol commit is followed by infallible publication; failure restores
    /// the envelope and releases the unconsumed reservation.
    pub(crate) fn dispatch_into_reserved<R: OutboundReservation>(
        &mut self,
        request: RequestId,
        reservation: R,
    ) -> Result<(), DispatchRequestError> {
        self.reconcile_cancellations();
        let envelope = self
            .commands
            .take_for_dispatch(request)
            .map_err(DispatchRequestError::Command)?;
        self.reconcile_cancellations();
        if self.routes.control(request).is_none() {
            drop(envelope);
            return Err(DispatchRequestError::Cancelled);
        }
        let result = {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
                route_retirement: &mut self.route_retirement,
                cancel_observed: &mut self.cancel_observed,
            };
            self.protocol.commit_dispatch(request, &mut visitor)
        };
        if let Err(error) = result {
            self.commands.restore(envelope);
            return Err(DispatchRequestError::Protocol(error));
        }
        reservation.publish(envelope);
        self.reconcile_retirements();
        Ok(())
    }

    pub(crate) fn command_bytes(&self, request: RequestId) -> Result<usize, CommandStoreError> {
        self.commands.command_bytes(request)
    }

    pub(crate) fn on_line(&mut self, line: &str) -> Result<(), ProtocolError> {
        self.reconcile_cancellations();
        let result = {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
                route_retirement: &mut self.route_retirement,
                cancel_observed: &mut self.cancel_observed,
            };
            self.protocol.push_line(line, &mut visitor)
        };
        let retirement = match result {
            Ok(retirement) => retirement,
            Err(error) => {
                self.close(CloseCause::ProtocolError);
                return Err(error);
            }
        };
        self.reconcile_observed_cancellations();
        if let Some(retirement) = retirement {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
                route_retirement: &mut self.route_retirement,
                cancel_observed: &mut self.cancel_observed,
            };
            self.protocol.retire_delivery(retirement, &mut visitor);
        }
        self.reconcile_retirements();
        Ok(())
    }

    pub(crate) fn replace_driver_waker(&self, waker: Waker) {
        self.driver_waker.replace(waker);
    }

    pub(crate) fn on_wake(&mut self) {
        self.driver_waker.clear_pending();
        self.reconcile_cancellations();
    }

    pub(crate) fn close(&mut self, cause: CloseCause) {
        {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
                route_retirement: &mut self.route_retirement,
                cancel_observed: &mut self.cancel_observed,
            };
            self.protocol.close(cause, &mut visitor);
        }
        self.reconcile_retirements();
    }

    fn reconcile_cancellations(&mut self) {
        loop {
            while let Ok(request) = self.cancel_receiver.try_recv() {
                self.reconcile_cancellation(request);
            }

            if self.scan_needed.swap(false, Ordering::AcqRel) {
                for request in self.routes.requested() {
                    self.reconcile_cancellation(request);
                }
                continue;
            }

            match self.cancel_receiver.try_recv() {
                Ok(request) => self.reconcile_cancellation(request),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        self.reconcile_retirements();
    }

    fn reconcile_observed_cancellations(&mut self) {
        let observed = std::mem::take(&mut self.cancel_observed);
        for request in observed {
            self.reconcile_cancellation(request);
        }
        self.reconcile_cancellations();
    }

    fn reconcile_cancellation(&mut self, request: RequestId) {
        let Some(control) = self.routes.control(request) else {
            return;
        };
        if control.lifecycle() != RequestLifecycle::Requested {
            return;
        }
        let mut visitor = RuntimeVisitor {
            routes: &mut self.routes,
            retirements: &mut self.retirements,
            route_retirement: &mut self.route_retirement,
            cancel_observed: &mut self.cancel_observed,
        };
        self.protocol.cancel(request, &mut visitor);
    }

    fn reconcile_retirements(&mut self) {
        for index in 0..self.retirements.len() {
            let request = self.retirements[index];
            self.routes.remove(request);
            if self.startup_request == Some(request) {
                self.startup_request = None;
            }
            if let Ok(envelope) = self.commands.remove_for_cancel(request) {
                drop(envelope);
            }
        }
        self.retirements.clear();
    }

    #[cfg(test)]
    fn usage(&self) -> RuntimeUsage {
        let credit = self.protocol.credit_usage();
        RuntimeUsage {
            routes: self.routes.len(),
            commands: self.commands.len(),
            command_bytes: self.commands.used_bytes(),
            accepted: credit.accepted,
            wire: credit.wire,
        }
    }
}

impl Drop for RequestRuntime {
    fn drop(&mut self) {
        self.close(CloseCause::DriverDropped);
    }
}

struct RuntimeVisitor<'state> {
    routes: &'state mut RequestRegistry,
    retirements: &'state mut Vec<RequestId>,
    route_retirement: &'state mut Option<DeliveryRetirement>,
    cancel_observed: &'state mut Vec<RequestId>,
}

impl EffectVisitor for RuntimeVisitor<'_> {
    fn visit(&mut self, effect: ProtocolEffect<'_>) {
        match effect {
            ProtocolEffect::RouteBody { request, line } => {
                if self
                    .routes
                    .control(request)
                    .is_some_and(|control| control.lifecycle() == RequestLifecycle::Requested)
                {
                    self.cancel_observed.push(request);
                    return;
                }
                if let Some(route) = self.routes.get_mut(request) {
                    if let super::RouteFeedback::Retire(reason) = route.on_body(line) {
                        assert!(
                            self.route_retirement.is_none(),
                            "route retirement scratch was not consumed"
                        );
                        *self.route_retirement = Some(DeliveryRetirement { request, reason });
                    }
                }
            }
            ProtocolEffect::Complete {
                request,
                mut terminal,
            } => {
                let Some(control) = self.routes.control(request) else {
                    return;
                };
                match control.terminalize() {
                    RequestLifecycle::Requested | RequestLifecycle::Acknowledged => {
                        terminal.kind = crate::control_mode::protocol::CompletionKind::Cancelled;
                    }
                    RequestLifecycle::Open => {}
                    RequestLifecycle::Terminal => return,
                }
                if let Some(route) = self.routes.get_mut(request) {
                    route.on_terminal(terminal);
                }
            }
            ProtocolEffect::RetireLocal(request) => self.retirements.push(request),
            ProtocolEffect::CancelAcknowledged(request) => {
                if let Some(control) = self.routes.control(request) {
                    control.acknowledge();
                }
            }
            ProtocolEffect::Dispatch(_)
            | ProtocolEffect::OutsideLine(_)
            | ProtocolEffect::Diagnostic(_)
            | ProtocolEffect::Close(_) => {}
        }
    }

    fn take_route_retirement(&mut self) -> Option<DeliveryRetirement> {
        self.route_retirement.take()
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RuntimeUsage {
    routes: usize,
    commands: usize,
    command_bytes: usize,
    accepted: usize,
    wire: usize,
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::Wake;

    use super::*;
    use crate::control_mode::command::Command;
    use crate::control_mode::protocol::{CompletionKind, DiscardReason, TerminalRecord};
    use crate::control_mode::request::{CollectRoute, RouteFeedback};
    use crate::Error;

    fn limits(max_accepted: usize, max_wire: usize) -> RequestRuntimeLimits {
        RequestRuntimeLimits {
            protocol: ProtocolLimits {
                max_accepted,
                max_wire,
                max_body_bytes: 32,
            },
            max_command_bytes: 16,
        }
    }

    struct RecordingRoute {
        lines: Arc<Mutex<Vec<String>>>,
        terminals: Arc<Mutex<Vec<TerminalRecord>>>,
    }

    type RecordingRouteParts = (
        Box<dyn RequestRoute>,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<Vec<TerminalRecord>>>,
    );

    impl RequestRoute for RecordingRoute {
        fn on_body(&mut self, line: &str) -> RouteFeedback {
            self.lines.lock().unwrap().push(line.to_string());
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, terminal: TerminalRecord) {
            self.terminals.lock().unwrap().push(terminal);
        }
    }

    fn recording_route() -> RecordingRouteParts {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let terminals = Arc::new(Mutex::new(Vec::new()));
        (
            Box::new(RecordingRoute {
                lines: Arc::clone(&lines),
                terminals: Arc::clone(&terminals),
            }),
            lines,
            terminals,
        )
    }

    struct Published(Arc<Mutex<Vec<CommandEnvelope>>>);

    impl OutboundReservation for Published {
        fn publish(self, envelope: CommandEnvelope) {
            self.0.lock().unwrap().push(envelope);
        }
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

    fn dispatch(
        runtime: &mut RequestRuntime,
        request: RequestId,
    ) -> Arc<Mutex<Vec<CommandEnvelope>>> {
        let published = Arc::new(Mutex::new(Vec::new()));
        runtime
            .dispatch_into_reserved(request, Published(Arc::clone(&published)))
            .unwrap();
        published
    }

    #[test]
    fn admission_rolls_back_registry_failure() {
        let mut runtime = RequestRuntime::new(limits(0, 0));
        let (route, _, _) = recording_route();
        assert!(matches!(
            runtime.admit(Bytes::from_static(b"one"), route),
            Err(AdmitRequestError::Registry(RegistryError::Full))
        ));
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn admission_rolls_back_command_failure() {
        let mut configured = limits(2, 1);
        configured.max_command_bytes = 2;
        let mut runtime = RequestRuntime::new(configured);
        let (route, _, _) = recording_route();
        assert!(matches!(
            runtime.admit(Bytes::from_static(b"three"), route),
            Err(AdmitRequestError::Command(
                CommandStoreError::CapacityExceeded
            ))
        ));
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn admission_rolls_back_protocol_failure() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (first_route, _, _) = recording_route();
        let _first = runtime
            .admit(Bytes::from_static(b"one"), first_route)
            .unwrap();
        let baseline = runtime.usage();
        let (second_route, _, _) = recording_route();
        assert!(matches!(
            runtime.admit(Bytes::from_static(b"two"), second_route),
            Err(AdmitRequestError::Protocol(_))
        ));
        assert_eq!(runtime.usage(), baseline);
    }

    #[test]
    fn dispatch_restores_envelope_and_releases_reservation_on_protocol_failure() {
        struct Reservation {
            released: Arc<AtomicUsize>,
            published: Arc<AtomicUsize>,
        }
        impl Drop for Reservation {
            fn drop(&mut self) {
                self.released.fetch_add(1, Ordering::SeqCst);
            }
        }
        impl OutboundReservation for Reservation {
            fn publish(self, _: CommandEnvelope) {
                self.published.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut runtime = RequestRuntime::new(limits(2, 1));
        let (first_route, _, _) = recording_route();
        let first = runtime
            .admit(Bytes::from_static(b"one"), first_route)
            .unwrap();
        let first_envelopes = dispatch(&mut runtime, first.id());
        let (second_route, _, _) = recording_route();
        let second = runtime
            .admit(Bytes::from_static(b"two"), second_route)
            .unwrap();
        let released = Arc::new(AtomicUsize::new(0));
        let published = Arc::new(AtomicUsize::new(0));

        assert!(matches!(
            runtime.dispatch_into_reserved(
                second.id(),
                Reservation {
                    released: Arc::clone(&released),
                    published: Arc::clone(&published),
                }
            ),
            Err(DispatchRequestError::Protocol(_))
        ));
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert_eq!(published.load(Ordering::SeqCst), 0);
        assert_eq!(runtime.usage().commands, 1);
        assert_eq!(runtime.usage().command_bytes, 6);
        first_envelopes.lock().unwrap().clear();
    }

    #[test]
    fn successful_dispatch_publishes_exactly_once() {
        struct Reservation(Arc<AtomicUsize>);
        impl OutboundReservation for Reservation {
            fn publish(self, envelope: CommandEnvelope) {
                assert_eq!(envelope.wire(), &Bytes::from_static(b"cmd"));
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, _) = recording_route();
        let request = runtime.admit(Bytes::from_static(b"cmd"), route).unwrap();
        let published = Arc::new(AtomicUsize::new(0));
        runtime
            .dispatch_into_reserved(request.id(), Reservation(Arc::clone(&published)))
            .unwrap();

        assert_eq!(published.load(Ordering::SeqCst), 1);
        assert_eq!(runtime.usage().commands, 0);
        assert_eq!(runtime.usage().command_bytes, 0);
    }

    #[test]
    fn body_and_terminal_route_statefully_then_cleanup() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, lines, terminals) = recording_route();
        let request = runtime.admit(Bytes::from_static(b"cmd"), route).unwrap();
        let envelopes = dispatch(&mut runtime, request.id());

        for line in ["%begin 1 10 0", "alpha", "beta", "%end 1 10 0"] {
            runtime.on_line(line).unwrap();
        }
        assert_eq!(&*lines.lock().unwrap(), &["alpha", "beta"]);
        assert_eq!(
            &*terminals.lock().unwrap(),
            &[TerminalRecord {
                command_number: Some(10),
                kind: CompletionKind::End,
            }]
        );
        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 0);
        assert_eq!(runtime.usage().command_bytes, 3);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn startup_routes_first_block_without_consuming_budgets_or_commands() {
        let mut runtime = RequestRuntime::new(limits(0, 0));
        let (route, lines, terminals) = recording_route();
        let request = runtime.bootstrap_startup(route).unwrap();

        assert_eq!(runtime.usage().routes, 1);
        assert_eq!(runtime.usage().commands, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 0);
        for line in ["%begin 1 1 0", "startup", "%end 1 1 0"] {
            runtime.on_line(line).unwrap();
        }

        assert_eq!(&*lines.lock().unwrap(), &["startup"]);
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::End);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
        assert_eq!(request.slot(), 0);
    }

    #[test]
    fn startup_route_capacity_is_reused_by_ordinary_admission() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (startup_route, _, _) = recording_route();
        let startup = runtime.bootstrap_startup(startup_route).unwrap();
        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("%end 1 1 0").unwrap();

        let (route, _, terminals) = recording_route();
        let ordinary = runtime.admit(Bytes::from_static(b"x"), route).unwrap();
        assert_eq!(startup.slot(), ordinary.id().slot());
        assert_ne!(startup.generation(), ordinary.id().generation());
        let envelopes = dispatch(&mut runtime, ordinary.id());
        runtime.on_line("%begin 2 2 0").unwrap();
        runtime.on_line("%end 2 2 0").unwrap();

        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::End);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn failed_second_startup_rolls_back_its_route() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (first_route, _, _) = recording_route();
        runtime.bootstrap_startup(first_route).unwrap();
        let baseline = runtime.usage();
        let (second_route, _, _) = recording_route();

        assert!(matches!(
            runtime.bootstrap_startup(second_route),
            Err(BootstrapStartupError::Protocol(_))
        ));
        assert_eq!(runtime.usage(), baseline);
    }

    #[test]
    fn collect_reply_and_receipt_survive_route_removal() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, reply) = CollectRoute::new(LinesCommand(Vec::new()));
        let receipt = reply.completion();
        let request = runtime
            .admit(Bytes::from_static(b"cmd"), Box::new(route))
            .unwrap();
        let envelopes = dispatch(&mut runtime, request.id());

        for line in ["%begin 1 10 0", "alpha", "%end 1 10 0"] {
            runtime.on_line(line).unwrap();
        }

        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(reply.take().unwrap().unwrap(), vec!["alpha"]);
        assert_eq!(
            receipt.terminal(),
            Some(TerminalRecord {
                command_number: Some(10),
                kind: CompletionKind::End,
            })
        );
        envelopes.lock().unwrap().clear();
    }

    struct LinesCommand(Vec<String>);
    impl Command for LinesCommand {
        type Reply = Vec<String>;
        fn render(&self) -> String {
            "lines".to_string()
        }
        fn push_body_line(&mut self, line: &str) {
            self.0.push(line.to_string());
        }
        fn finish(self) -> Result<Self::Reply, Error> {
            Ok(self.0)
        }
    }

    #[test]
    fn overflow_completes_locally_then_terminal_only_cleans_wire() {
        let mut configured = limits(1, 1);
        configured.protocol.max_body_bytes = 8;
        let mut runtime = RequestRuntime::new(configured);
        let (route, reply) = CollectRoute::new(LinesCommand(Vec::new()));
        let request = runtime
            .admit(Bytes::from_static(b"cmd"), Box::new(route))
            .unwrap();
        let envelopes = dispatch(&mut runtime, request.id());
        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("1234567").unwrap();
        runtime.on_line("x").unwrap();

        assert!(matches!(reply.take(), Some(Err(Error::Tmux(_)))));
        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 1);
        runtime.on_line("%end 1 1 0").unwrap();
        assert_eq!(runtime.usage().wire, 0);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn route_rejection_completes_once_and_terminal_only_cleans_wire() {
        struct RejectingRoute {
            reason: DiscardReason,
            terminals: Arc<Mutex<Vec<TerminalRecord>>>,
        }

        impl RequestRoute for RejectingRoute {
            fn on_body(&mut self, _: &str) -> RouteFeedback {
                RouteFeedback::Retire(self.reason)
            }

            fn on_terminal(&mut self, terminal: TerminalRecord) {
                self.terminals.lock().unwrap().push(terminal);
            }
        }

        for (reason, kind) in [
            (
                DiscardReason::ConsumerTooSlow,
                CompletionKind::ConsumerTooSlow,
            ),
            (DiscardReason::MalformedBody, CompletionKind::MalformedBody),
        ] {
            let terminals = Arc::new(Mutex::new(Vec::new()));
            let mut runtime = RequestRuntime::new(limits(1, 1));
            let request = runtime
                .admit(
                    Bytes::from_static(b"cmd"),
                    Box::new(RejectingRoute {
                        reason,
                        terminals: Arc::clone(&terminals),
                    }),
                )
                .unwrap();
            let envelopes = dispatch(&mut runtime, request.id());

            runtime.on_line("%begin 1 1 0").unwrap();
            runtime.on_line("rejected").unwrap();
            assert_eq!(terminals.lock().unwrap()[0].kind, kind);
            assert_eq!(terminals.lock().unwrap().len(), 1);
            assert_eq!(runtime.usage().routes, 0);
            assert_eq!(runtime.usage().accepted, 0);
            assert_eq!(runtime.usage().wire, 1);

            runtime.on_line("ignored").unwrap();
            runtime.on_line("%end 1 1 0").unwrap();
            assert_eq!(terminals.lock().unwrap().len(), 1);
            assert_eq!(runtime.usage().wire, 0);
            envelopes.lock().unwrap().clear();
            assert_eq!(runtime.usage(), RuntimeUsage::default());
        }
    }

    #[test]
    fn repeated_empty_lines_overflow_and_retire_route_once() {
        let mut configured = limits(1, 1);
        configured.protocol.max_body_bytes = 2;
        let mut runtime = RequestRuntime::new(configured);
        let (route, lines, terminals) = recording_route();
        let request = runtime.admit(Bytes::from_static(b"cmd"), route).unwrap();
        let envelopes = dispatch(&mut runtime, request.id());

        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("").unwrap();
        runtime.on_line("").unwrap();
        assert_eq!(&*lines.lock().unwrap(), &["", ""]);

        runtime.on_line("").unwrap();
        assert_eq!(&*lines.lock().unwrap(), &["", ""]);
        assert_eq!(
            &*terminals.lock().unwrap(),
            &[TerminalRecord {
                command_number: None,
                kind: CompletionKind::ResponseTooLarge,
            }]
        );
        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 1);

        runtime.on_line("").unwrap();
        runtime.on_line("%end 1 1 0").unwrap();
        assert_eq!(terminals.lock().unwrap().len(), 1);
        assert_eq!(runtime.usage().wire, 0);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn cancelled_wire_tombstones_do_not_starve_new_admissions() {
        let mut runtime = RequestRuntime::new(limits(2, 2));
        for _ in 0..2 {
            let (route, _, _) = recording_route();
            let (request, cancel) = runtime
                .admit(Bytes::from_static(b"x"), route)
                .unwrap()
                .into_parts();
            drop(dispatch(&mut runtime, request));
            cancel.cancel();
            runtime.on_wake();
        }
        assert_eq!(runtime.usage().wire, 2);
        assert_eq!(runtime.usage().accepted, 0);

        let mut live = Vec::new();
        for _ in 0..2 {
            let (route, _, _) = recording_route();
            live.push(runtime.admit(Bytes::from_static(b"y"), route).unwrap());
        }
        assert_eq!(runtime.usage().routes, 4);
        assert_eq!(runtime.usage().accepted, 2);
        assert_eq!(runtime.usage().wire, 2);
        drop(live);
    }

    #[test]
    fn waiting_cancel_retires_route_command_and_credit_immediately() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, terminals) = recording_route();
        let (_request, cancel) = runtime
            .admit(Bytes::from_static(b"cmd"), route)
            .unwrap()
            .into_parts();
        cancel.cancel();
        runtime.on_wake();

        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn close_reconciles_all_owned_routes_commands_and_credits() {
        let mut runtime = RequestRuntime::new(limits(2, 1));
        for command in [b'a', b'b'] {
            let (route, _, _) = recording_route();
            runtime.admit(Bytes::from(vec![command]), route).unwrap();
        }
        runtime.close(CloseCause::Eof);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn runtime_drop_completes_retained_reply_receipt_and_receiver() {
        let mut runtime = RequestRuntime::new(limits(2, 1));
        let (collect_route, reply) = CollectRoute::new(LinesCommand(Vec::new()));
        let receipt = reply.completion();
        let collect_request = runtime
            .admit(Bytes::from_static(b"collect"), Box::new(collect_route))
            .unwrap();

        let (producer, claim, receiver_receipt) =
            super::super::RequestProducer::new(super::super::MailboxLimits {
                max_items: 1,
                max_bytes: 1,
            });
        let receiver = claim.into_sync().unwrap();
        let stream_request = runtime
            .admit(
                Bytes::from_static(b"stream"),
                Box::new(super::super::CellRoute::new(producer, |line: &str| {
                    (line.to_string(), line.len())
                })),
            )
            .unwrap();
        drop(runtime);

        let closed = TerminalRecord {
            command_number: None,
            kind: CompletionKind::Closed(CloseCause::DriverDropped),
        };
        assert!(matches!(reply.recv(), Err(Error::Tmux(_))));
        assert_eq!(receipt.terminal(), Some(closed));
        assert_eq!(receiver.recv(), Err(closed));
        assert_eq!(receiver_receipt.terminal(), Some(closed));
        drop((collect_request, stream_request));
    }

    #[test]
    fn explicit_close_then_drop_completes_route_once() {
        let terminals = {
            let mut runtime = RequestRuntime::new(limits(1, 1));
            let (route, _, terminals) = recording_route();
            let request = runtime.admit(Bytes::from_static(b"x"), route).unwrap();
            runtime.close(CloseCause::Eof);
            assert_eq!(terminals.lock().unwrap().len(), 1);
            drop(request);
            terminals
        };

        assert_eq!(terminals.lock().unwrap().len(), 1);
        assert_eq!(
            terminals.lock().unwrap()[0].kind,
            CompletionKind::Closed(CloseCause::Eof)
        );
    }

    #[test]
    fn protocol_error_fatally_closes_active_dispatched_and_waiting_routes() {
        let mut runtime = RequestRuntime::new(limits(3, 2));
        let mut requests = Vec::new();
        let mut terminals = Vec::new();
        for _ in 0..3 {
            let (route, _, route_terminals) = recording_route();
            requests.push(runtime.admit(Bytes::from_static(b"x"), route).unwrap());
            terminals.push(route_terminals);
        }
        let first_envelopes = dispatch(&mut runtime, requests[0].id());
        let second_envelopes = dispatch(&mut runtime, requests[1].id());
        runtime.on_line("%begin 1 1 0").unwrap();

        let error = runtime.on_line("%end 2 2 0").unwrap_err();

        assert!(matches!(error, ProtocolError::Framing(_)));
        assert!(terminals.iter().all(|route_terminals| {
            route_terminals.lock().unwrap().as_slice()
                == [TerminalRecord {
                    command_number: None,
                    kind: CompletionKind::Closed(CloseCause::ProtocolError),
                }]
        }));
        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(runtime.usage().commands, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 0);

        let (late_route, _, _) = recording_route();
        assert!(matches!(
            runtime.admit(Bytes::from_static(b"late"), late_route),
            Err(AdmitRequestError::Protocol(SubmitError::Closed))
        ));
        assert_eq!(runtime.on_line("outside"), Err(ProtocolError::Closed));
        assert!(terminals
            .iter()
            .all(|route_terminals| route_terminals.lock().unwrap().len() == 1));

        first_envelopes.lock().unwrap().clear();
        second_envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn priority_lane_overflow_scans_every_live_request() {
        let mut configured = limits(12, 1);
        configured.max_command_bytes = 12;
        let mut runtime = RequestRuntime::new(configured);
        let mut cancels = Vec::new();
        let mut terminals = Vec::new();

        for _ in 0..12 {
            let (route, _, route_terminals) = recording_route();
            let (_, cancel) = runtime
                .admit(Bytes::from_static(b"x"), route)
                .unwrap()
                .into_parts();
            cancels.push(cancel);
            terminals.push(route_terminals);
        }
        for cancel in &cancels {
            cancel.cancel();
        }

        runtime.on_wake();

        assert_eq!(runtime.usage(), RuntimeUsage::default());
        assert!(terminals.iter().all(|terminal| {
            terminal.lock().unwrap().as_slice()
                == [TerminalRecord {
                    command_number: None,
                    kind: CompletionKind::Cancelled,
                }]
        }));
    }

    #[test]
    fn duplicate_cancel_wakes_enqueues_and_completes_once() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        runtime.replace_driver_waker(Waker::from(Arc::clone(&wake)));
        let (route, _, terminals) = recording_route();
        let (_, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();

        cancel.cancel();
        cancel.cancel();
        runtime.on_wake();
        drop(cancel);
        runtime.on_wake();

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(terminals.lock().unwrap().len(), 1);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn cancellation_between_reconciliation_and_registration_wakes_new_driver() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, terminals) = recording_route();
        let (_, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();
        runtime.on_wake();

        cancel.cancel();
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        runtime.replace_driver_waker(Waker::from(Arc::clone(&wake)));

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        runtime.on_wake();
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn terminal_handle_and_stale_id_do_not_cancel_reused_slot() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (first_route, _, first_terminals) = recording_route();
        let (first, first_cancel) = runtime
            .admit(Bytes::from_static(b"x"), first_route)
            .unwrap()
            .into_parts();
        let first_envelopes = dispatch(&mut runtime, first);
        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("%end 1 1 0").unwrap();
        first_envelopes.lock().unwrap().clear();
        first_cancel.cancel();

        let (second_route, _, second_terminals) = recording_route();
        let second = runtime
            .admit(Bytes::from_static(b"y"), second_route)
            .unwrap();
        assert_eq!(first.slot(), second.id().slot());
        assert_ne!(first.generation(), second.id().generation());
        runtime.on_wake();
        let second_envelopes = dispatch(&mut runtime, second.id());
        runtime.on_line("%begin 2 2 0").unwrap();
        runtime.on_line("%end 2 2 0").unwrap();
        second_envelopes.lock().unwrap().clear();

        assert_eq!(first_terminals.lock().unwrap()[0].kind, CompletionKind::End);
        assert_eq!(
            second_terminals.lock().unwrap()[0].kind,
            CompletionKind::End
        );
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn dispatched_no_body_cancel_progresses_on_wake() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, terminals) = recording_route();
        let (request, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();
        let envelopes = dispatch(&mut runtime, request);

        cancel.cancel();
        runtime.on_wake();
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 1);
        assert!(terminals.lock().unwrap().is_empty());

        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("%end 1 1 0").unwrap();
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn cancellation_visible_before_dispatch_prevents_publication() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, terminals) = recording_route();
        let (request, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();
        cancel.cancel();
        let published = Arc::new(Mutex::new(Vec::new()));

        assert!(matches!(
            runtime.dispatch_into_reserved(request, Published(Arc::clone(&published))),
            Err(DispatchRequestError::Command(
                CommandStoreError::MissingEnvelope
            ))
        ));
        assert!(published.lock().unwrap().is_empty());
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn active_fast_path_suppresses_body_before_lane_drain() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, lines, terminals) = recording_route();
        let (request, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();
        let envelopes = dispatch(&mut runtime, request);
        runtime.on_line("%begin 1 1 0").unwrap();
        cancel.cancel();

        let result = {
            let mut visitor = RuntimeVisitor {
                routes: &mut runtime.routes,
                retirements: &mut runtime.retirements,
                route_retirement: &mut runtime.route_retirement,
                cancel_observed: &mut runtime.cancel_observed,
            };
            runtime.protocol.push_line("suppressed", &mut visitor)
        };
        assert!(result.unwrap().is_none());
        assert!(lines.lock().unwrap().is_empty());
        runtime.reconcile_observed_cancellations();
        runtime.on_line("%end 1 1 0").unwrap();

        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn requested_terminal_race_publishes_cancelled_once() {
        let mut runtime = RequestRuntime::new(limits(1, 1));
        let (route, _, terminals) = recording_route();
        let (request, cancel) = runtime
            .admit(Bytes::from_static(b"x"), route)
            .unwrap()
            .into_parts();
        let envelopes = dispatch(&mut runtime, request);
        runtime.on_line("%begin 1 1 0").unwrap();
        cancel.cancel();

        {
            let mut visitor = RuntimeVisitor {
                routes: &mut runtime.routes,
                retirements: &mut runtime.retirements,
                route_retirement: &mut runtime.route_retirement,
                cancel_observed: &mut runtime.cancel_observed,
            };
            runtime
                .protocol
                .push_line("%end 1 1 0", &mut visitor)
                .unwrap();
        }
        runtime.reconcile_retirements();
        runtime.on_wake();

        assert_eq!(terminals.lock().unwrap().len(), 1);
        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        envelopes.lock().unwrap().clear();
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }
}
