use bytes::Bytes;

use crate::control_mode::protocol::{
    CloseCause, CommitDispatchError, EffectVisitor, ProtocolCore, ProtocolEffect, ProtocolError,
    ProtocolLimits, SubmitError,
};

use super::{
    CommandEnvelope, CommandStore, CommandStoreError, RegistryError, RequestId, RequestRegistry,
    RequestRoute,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestRuntimeLimits {
    pub(crate) protocol: ProtocolLimits,
    pub(crate) max_routes: usize,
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
}

/// Owns a caller-provided outbound reservation and the command whose memory
/// permit must move into that reserved slot. S5 will define the reservation's
/// concrete queue type and infallible publication operation.
pub(crate) struct DispatchTransfer<R> {
    reservation: R,
    envelope: CommandEnvelope,
}

impl<R> DispatchTransfer<R> {
    pub(crate) fn into_parts(self) -> (R, CommandEnvelope) {
        (self.reservation, self.envelope)
    }
}

pub(crate) struct RequestRuntime {
    protocol: ProtocolCore,
    commands: CommandStore,
    routes: RequestRegistry,
    retirements: Vec<RequestId>,
}

impl RequestRuntime {
    pub(crate) fn new(limits: RequestRuntimeLimits) -> Self {
        Self {
            protocol: ProtocolCore::new(limits.protocol),
            commands: CommandStore::new(limits.max_command_bytes),
            routes: RequestRegistry::new(limits.max_routes),
            retirements: Vec::new(),
        }
    }

    pub(crate) fn admit(
        &mut self,
        wire: Bytes,
        route: Box<dyn RequestRoute>,
    ) -> Result<RequestId, AdmitRequestError> {
        let request = self
            .routes
            .insert(route)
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
        Ok(request)
    }

    /// `reservation` must represent capacity acquired from the future S5
    /// outbound queue. It is dropped on any failure; the envelope is restored
    /// if protocol commit fails and is returned only after FIFO ownership and
    /// wire credit have committed.
    pub(crate) fn dispatch_into_reserved<R>(
        &mut self,
        request: RequestId,
        reservation: R,
    ) -> Result<DispatchTransfer<R>, DispatchRequestError> {
        let envelope = self
            .commands
            .take_for_dispatch(request)
            .map_err(DispatchRequestError::Command)?;
        let result = {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
            };
            self.protocol.commit_dispatch(request, &mut visitor)
        };
        if let Err(error) = result {
            self.commands.restore(envelope);
            return Err(DispatchRequestError::Protocol(error));
        }
        self.reconcile_retirements();
        Ok(DispatchTransfer {
            reservation,
            envelope,
        })
    }

    pub(crate) fn on_line(&mut self, line: &str) -> Result<(), ProtocolError> {
        let result = {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
            };
            self.protocol.push_line(line, &mut visitor)
        };
        self.reconcile_retirements();
        result
    }

    pub(crate) fn cancel(&mut self, request: RequestId) {
        {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
            };
            self.protocol.cancel(request, &mut visitor);
        }
        self.reconcile_retirements();
    }

    pub(crate) fn close(&mut self, cause: CloseCause) {
        {
            let mut visitor = RuntimeVisitor {
                routes: &mut self.routes,
                retirements: &mut self.retirements,
            };
            self.protocol.close(cause, &mut visitor);
        }
        self.reconcile_retirements();
    }

    fn reconcile_retirements(&mut self) {
        for index in 0..self.retirements.len() {
            let request = self.retirements[index];
            self.routes.remove(request);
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

struct RuntimeVisitor<'state> {
    routes: &'state mut RequestRegistry,
    retirements: &'state mut Vec<RequestId>,
}

impl EffectVisitor for RuntimeVisitor<'_> {
    fn visit(&mut self, effect: ProtocolEffect<'_>) {
        match effect {
            ProtocolEffect::RouteBody { request, line } => {
                if let Some(route) = self.routes.get_mut(request) {
                    route.on_body(line);
                }
            }
            ProtocolEffect::Complete { request, terminal } => {
                if let Some(route) = self.routes.get_mut(request) {
                    route.on_terminal(terminal);
                }
            }
            ProtocolEffect::RetireLocal(request) => self.retirements.push(request),
            ProtocolEffect::Dispatch(_)
            | ProtocolEffect::CancelAcknowledged(_)
            | ProtocolEffect::OutsideLine(_)
            | ProtocolEffect::Diagnostic(_)
            | ProtocolEffect::Close(_) => {}
        }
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

    use super::*;
    use crate::control_mode::command::Command;
    use crate::control_mode::protocol::{CompletionKind, TerminalRecord};
    use crate::control_mode::request::{CollectRoute, RouteFeedback};
    use crate::Error;

    fn limits(max_accepted: usize, max_wire: usize, max_routes: usize) -> RequestRuntimeLimits {
        RequestRuntimeLimits {
            protocol: ProtocolLimits {
                max_accepted,
                max_wire,
                max_body_bytes: 32,
            },
            max_routes,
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

        fn on_terminal(&mut self, terminal: TerminalRecord) -> RouteFeedback {
            self.terminals.lock().unwrap().push(terminal);
            RouteFeedback::Completed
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

    fn dispatch(runtime: &mut RequestRuntime, request: RequestId) -> CommandEnvelope {
        runtime
            .dispatch_into_reserved(request, ())
            .unwrap()
            .into_parts()
            .1
    }

    #[test]
    fn admission_rolls_back_registry_failure() {
        let mut runtime = RequestRuntime::new(limits(2, 1, 0));
        let (route, _, _) = recording_route();
        assert!(matches!(
            runtime.admit(Bytes::from_static(b"one"), route),
            Err(AdmitRequestError::Registry(RegistryError::Full))
        ));
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn admission_rolls_back_command_failure() {
        let mut configured = limits(2, 1, 2);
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
        let mut runtime = RequestRuntime::new(limits(1, 1, 2));
        let (first_route, _, _) = recording_route();
        runtime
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
        struct Reservation(Arc<AtomicUsize>);
        impl Drop for Reservation {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let mut runtime = RequestRuntime::new(limits(2, 1, 2));
        let (first_route, _, _) = recording_route();
        let first = runtime
            .admit(Bytes::from_static(b"one"), first_route)
            .unwrap();
        let first_envelope = dispatch(&mut runtime, first);
        let (second_route, _, _) = recording_route();
        let second = runtime
            .admit(Bytes::from_static(b"two"), second_route)
            .unwrap();
        let released = Arc::new(AtomicUsize::new(0));

        assert!(matches!(
            runtime.dispatch_into_reserved(second, Reservation(Arc::clone(&released))),
            Err(DispatchRequestError::Protocol(_))
        ));
        assert_eq!(released.load(Ordering::SeqCst), 1);
        assert_eq!(runtime.usage().commands, 1);
        assert_eq!(runtime.usage().command_bytes, 6);
        drop(first_envelope);
    }

    #[test]
    fn body_and_terminal_route_statefully_then_cleanup() {
        let mut runtime = RequestRuntime::new(limits(1, 1, 1));
        let (route, lines, terminals) = recording_route();
        let request = runtime.admit(Bytes::from_static(b"cmd"), route).unwrap();
        let envelope = dispatch(&mut runtime, request);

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
        drop(envelope);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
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
        let mut configured = limits(1, 1, 1);
        configured.protocol.max_body_bytes = 8;
        let mut runtime = RequestRuntime::new(configured);
        let (route, reply) = CollectRoute::new(LinesCommand(Vec::new()));
        let request = runtime
            .admit(Bytes::from_static(b"cmd"), Box::new(route))
            .unwrap();
        let envelope = dispatch(&mut runtime, request);
        runtime.on_line("%begin 1 1 0").unwrap();
        runtime.on_line("12345678").unwrap();
        runtime.on_line("x").unwrap();

        assert!(matches!(reply.take(), Some(Err(Error::Tmux(_)))));
        assert_eq!(runtime.usage().routes, 0);
        assert_eq!(runtime.usage().accepted, 0);
        assert_eq!(runtime.usage().wire, 1);
        runtime.on_line("%end 1 1 0").unwrap();
        assert_eq!(runtime.usage().wire, 0);
        drop(envelope);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn waiting_cancel_retires_route_command_and_credit_immediately() {
        let mut runtime = RequestRuntime::new(limits(1, 1, 1));
        let (route, _, terminals) = recording_route();
        let request = runtime.admit(Bytes::from_static(b"cmd"), route).unwrap();
        runtime.cancel(request);

        assert_eq!(terminals.lock().unwrap()[0].kind, CompletionKind::Cancelled);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }

    #[test]
    fn close_reconciles_all_owned_routes_commands_and_credits() {
        let mut runtime = RequestRuntime::new(limits(2, 1, 2));
        for command in [b'a', b'b'] {
            let (route, _, _) = recording_route();
            runtime.admit(Bytes::from(vec![command]), route).unwrap();
        }
        runtime.close(CloseCause::Eof);
        assert_eq!(runtime.usage(), RuntimeUsage::default());
    }
}
