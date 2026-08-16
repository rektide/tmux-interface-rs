use super::framing::{FramingCore, FramingError, FramingEvent, NumberDiscontinuity, TerminalKind};
#[cfg(test)]
use super::ledger::CreditUsage;
use super::ledger::{
    AdmitError, BeginError, BodyResult, BootstrapError, CancelResult, CloseResult, DeliveryState,
    DiscardReason, DispatchError, ProtocolLimits, RequestLedger, RetireResult, TerminalResult,
};
use crate::control_mode::request::RequestId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompletionKind {
    End,
    Error,
    Cancelled,
    ResponseTooLarge,
    ConsumerTooSlow,
    MalformedBody,
    Closed(CloseCause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TerminalRecord {
    pub(crate) command_number: Option<u64>,
    pub(crate) kind: CompletionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseCause {
    Eof,
    Exit,
    WriterFailure,
    ProtocolError,
    DriverDropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProtocolDiagnostic {
    CommandNumberDiscontinuity(NumberDiscontinuity),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProtocolEffect<'line> {
    Dispatch(RequestId),
    RouteBody {
        request: RequestId,
        line: &'line str,
    },
    Complete {
        request: RequestId,
        terminal: TerminalRecord,
    },
    RetireLocal(RequestId),
    CancelAcknowledged(RequestId),
    OutsideLine(&'line str),
    Diagnostic(ProtocolDiagnostic),
    Close(CloseCause),
}

pub(crate) trait EffectVisitor {
    fn visit(&mut self, effect: ProtocolEffect<'_>);

    fn take_route_retirement(&mut self) -> Option<DeliveryRetirement> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeliveryRetirement {
    pub(crate) request: RequestId,
    pub(crate) reason: DiscardReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubmitError {
    Closed,
    Ledger(AdmitError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartupError {
    Closed,
    Ledger(BootstrapError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommitDispatchError {
    Closed,
    Ledger(DispatchError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProtocolError {
    Closed,
    Framing(FramingError),
    Begin(BeginError),
}

#[derive(Debug)]
pub(crate) struct ProtocolCore {
    framing: FramingCore,
    ledger: RequestLedger,
    closed: bool,
}

impl ProtocolCore {
    pub(crate) fn new(limits: ProtocolLimits) -> Self {
        Self {
            framing: FramingCore::new(),
            ledger: RequestLedger::new(limits),
            closed: false,
        }
    }

    pub(crate) fn bootstrap_startup(&mut self, id: RequestId) -> Result<(), StartupError> {
        if self.closed {
            return Err(StartupError::Closed);
        }
        self.ledger
            .bootstrap_startup(id)
            .map_err(StartupError::Ledger)
    }

    pub(crate) fn submit(&mut self, id: RequestId) -> Result<(), SubmitError> {
        if self.closed {
            return Err(SubmitError::Closed);
        }
        self.ledger.admit(id).map_err(SubmitError::Ledger)
    }

    pub(crate) fn commit_dispatch(
        &mut self,
        id: RequestId,
        visitor: &mut impl EffectVisitor,
    ) -> Result<(), CommitDispatchError> {
        if self.closed {
            return Err(CommitDispatchError::Closed);
        }
        self.ledger
            .commit_dispatch(id)
            .map_err(CommitDispatchError::Ledger)?;
        visitor.visit(ProtocolEffect::Dispatch(id));
        Ok(())
    }

    pub(crate) fn dispatch_candidate(&self) -> Option<RequestId> {
        (!self.closed)
            .then(|| self.ledger.dispatch_candidate())
            .flatten()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    pub(crate) fn cancel(&mut self, id: RequestId, visitor: &mut impl EffectVisitor) {
        if self.closed {
            return;
        }
        match self.ledger.cancel(id) {
            CancelResult::NotFound => {}
            CancelResult::WaitingRemoved => {
                visitor.visit(ProtocolEffect::CancelAcknowledged(id));
                visitor.visit(ProtocolEffect::Complete {
                    request: id,
                    terminal: TerminalRecord {
                        command_number: None,
                        kind: CompletionKind::Cancelled,
                    },
                });
                visitor.visit(ProtocolEffect::RetireLocal(id));
            }
            CancelResult::WireRetained => {
                visitor.visit(ProtocolEffect::CancelAcknowledged(id));
            }
            CancelResult::AlreadyCancelled | CancelResult::AlreadyRetired => {}
        }
    }

    pub(crate) fn push_line(
        &mut self,
        line: &str,
        visitor: &mut impl EffectVisitor,
    ) -> Result<Option<DeliveryRetirement>, ProtocolError> {
        if self.closed {
            return Err(ProtocolError::Closed);
        }

        let inspected = self.framing.inspect(line).map_err(ProtocolError::Framing)?;
        let event = inspected.event;
        let diagnostic = inspected.diagnostic;
        let mut retirement = None;
        match event {
            FramingEvent::Begin(_) => {
                // Ledger ownership is validated before framing commits. A begin
                // with no dispatched FIFO head therefore leaves both unchanged.
                self.ledger.begin().map_err(ProtocolError::Begin)?;
                self.framing.commit(inspected);
                if let Some(discontinuity) = diagnostic {
                    visitor.visit(ProtocolEffect::Diagnostic(
                        ProtocolDiagnostic::CommandNumberDiscontinuity(discontinuity),
                    ));
                }
            }
            FramingEvent::Body(body) => match self.ledger.body(body.len()) {
                BodyResult::Deliver => {
                    visitor.visit(ProtocolEffect::RouteBody {
                        request: self
                            .ledger
                            .active_id()
                            .expect("body framing has an active ledger owner"),
                        line: body,
                    });
                    retirement = visitor.take_route_retirement();
                }
                BodyResult::Discard(_) | BodyResult::DiscardCompleted => {}
                BodyResult::Overflowed(request) => {
                    visitor.visit(ProtocolEffect::Complete {
                        request,
                        terminal: TerminalRecord {
                            command_number: None,
                            kind: CompletionKind::ResponseTooLarge,
                        },
                    });
                    visitor.visit(ProtocolEffect::RetireLocal(request));
                }
            },
            FramingEvent::Terminal { kind, header } => {
                let completed = self.ledger.terminal();
                self.framing.commit(inspected);
                let TerminalResult::Complete(completed) = completed else {
                    return Ok(None);
                };
                let completion = match completed.delivery {
                    DeliveryState::Deliver => match kind {
                        TerminalKind::End => CompletionKind::End,
                        TerminalKind::Error => CompletionKind::Error,
                    },
                    DeliveryState::Discard(DiscardReason::Cancelled) => CompletionKind::Cancelled,
                    DeliveryState::Discard(DiscardReason::ResponseTooLarge) => {
                        CompletionKind::ResponseTooLarge
                    }
                    DeliveryState::Discard(DiscardReason::ConsumerTooSlow) => {
                        CompletionKind::ConsumerTooSlow
                    }
                    DeliveryState::Discard(DiscardReason::MalformedBody) => {
                        CompletionKind::MalformedBody
                    }
                };
                visitor.visit(ProtocolEffect::Complete {
                    request: completed.id,
                    terminal: TerminalRecord {
                        command_number: Some(header.command_number),
                        kind: completion,
                    },
                });
                visitor.visit(ProtocolEffect::RetireLocal(completed.id));
            }
            FramingEvent::Exit { reason: _ } => {
                self.close(CloseCause::Exit, visitor);
            }
            FramingEvent::Outside(outside) => {
                self.framing.commit(inspected);
                visitor.visit(ProtocolEffect::OutsideLine(outside));
            }
        }
        Ok(retirement)
    }

    pub(crate) fn retire_delivery(
        &mut self,
        retirement: DeliveryRetirement,
        visitor: &mut impl EffectVisitor,
    ) {
        if self
            .ledger
            .retire_delivery(retirement.request, retirement.reason)
            != RetireResult::Retired
        {
            return;
        }
        visitor.visit(ProtocolEffect::Complete {
            request: retirement.request,
            terminal: TerminalRecord {
                command_number: None,
                kind: completion_for_discard(retirement.reason),
            },
        });
        visitor.visit(ProtocolEffect::RetireLocal(retirement.request));
    }

    pub(crate) fn close(&mut self, cause: CloseCause, visitor: &mut impl EffectVisitor) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.framing.reset();
        while let Some(result) = self.ledger.pop_for_close() {
            let CloseResult::Complete(request) = result else {
                continue;
            };
            visitor.visit(ProtocolEffect::Complete {
                request: request.id,
                terminal: TerminalRecord {
                    command_number: None,
                    kind: CompletionKind::Closed(cause),
                },
            });
            visitor.visit(ProtocolEffect::RetireLocal(request.id));
        }
        visitor.visit(ProtocolEffect::Close(cause));
    }

    #[cfg(test)]
    pub(crate) fn credit_usage(&self) -> CreditUsage {
        self.ledger.credit_usage()
    }
}

fn completion_for_discard(reason: DiscardReason) -> CompletionKind {
    match reason {
        DiscardReason::Cancelled => CompletionKind::Cancelled,
        DiscardReason::ResponseTooLarge => CompletionKind::ResponseTooLarge,
        DiscardReason::ConsumerTooSlow => CompletionKind::ConsumerTooSlow,
        DiscardReason::MalformedBody => CompletionKind::MalformedBody,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    enum OwnedEffect {
        Dispatch(RequestId),
        Body(RequestId, String),
        Complete(RequestId, TerminalRecord),
        Retire(RequestId),
        Cancelled(RequestId),
        Outside(String),
        Diagnostic(ProtocolDiagnostic),
        Close(CloseCause),
    }

    #[derive(Default)]
    struct Recorder(Vec<OwnedEffect>);

    impl EffectVisitor for Recorder {
        fn visit(&mut self, effect: ProtocolEffect<'_>) {
            self.0.push(match effect {
                ProtocolEffect::Dispatch(id) => OwnedEffect::Dispatch(id),
                ProtocolEffect::RouteBody { request, line } => {
                    OwnedEffect::Body(request, line.to_owned())
                }
                ProtocolEffect::Complete { request, terminal } => {
                    OwnedEffect::Complete(request, terminal)
                }
                ProtocolEffect::RetireLocal(id) => OwnedEffect::Retire(id),
                ProtocolEffect::CancelAcknowledged(id) => OwnedEffect::Cancelled(id),
                ProtocolEffect::OutsideLine(line) => OwnedEffect::Outside(line.to_owned()),
                ProtocolEffect::Diagnostic(diagnostic) => OwnedEffect::Diagnostic(diagnostic),
                ProtocolEffect::Close(cause) => OwnedEffect::Close(cause),
            });
        }
    }

    fn limits() -> ProtocolLimits {
        ProtocolLimits {
            max_accepted: 4,
            max_wire: 2,
            max_body_bytes: 8,
        }
    }

    fn dispatch(core: &mut ProtocolCore, id: u64, recorder: &mut Recorder) {
        core.submit(RequestId::new(id)).unwrap();
        core.commit_dispatch(RequestId::new(id), recorder).unwrap();
    }

    #[test]
    fn replay_routes_by_fifo_and_treats_number_skip_as_diagnostic() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        dispatch(&mut core, 2, &mut effects);

        for line in ["%begin 1 40 0", "alpha", "%end 1 40 0"] {
            core.push_line(line, &mut effects).unwrap();
        }
        for line in ["%begin 2 45 0", "beta", "%end 2 45 0"] {
            core.push_line(line, &mut effects).unwrap();
        }

        assert!(effects
            .0
            .contains(&OwnedEffect::Body(RequestId::new(1), "alpha".into())));
        assert!(effects
            .0
            .contains(&OwnedEffect::Body(RequestId::new(2), "beta".into())));
        assert!(effects.0.contains(&OwnedEffect::Diagnostic(
            ProtocolDiagnostic::CommandNumberDiscontinuity(NumberDiscontinuity {
                previous: 40,
                current: 45
            })
        )));
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn ownerless_begin_does_not_mutate_framing() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        assert_eq!(
            core.push_line("%begin 1 1 0", &mut effects),
            Err(ProtocolError::Begin(BeginError::NoDispatchedOwner))
        );
        core.push_line("%window-add @1", &mut effects).unwrap();
        assert_eq!(
            effects.0,
            vec![OwnedEffect::Outside("%window-add @1".into())]
        );
    }

    #[test]
    fn malformed_terminal_keeps_owner_and_credits_for_valid_terminal() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        core.push_line("%begin 1 7 0", &mut effects).unwrap();
        assert!(matches!(
            core.push_line("%end 1 8 0", &mut effects),
            Err(ProtocolError::Framing(
                FramingError::MismatchedTerminal { .. }
            ))
        ));
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 1,
                wire: 1
            }
        );
        core.push_line("body", &mut effects).unwrap();
        core.push_line("%end 1 7 0", &mut effects).unwrap();
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn bootstrap_owns_first_block_without_consuming_credits() {
        let mut core = ProtocolCore::new(ProtocolLimits {
            max_accepted: 1,
            max_wire: 1,
            max_body_bytes: 8,
        });
        let mut effects = Recorder::default();
        core.bootstrap_startup(RequestId::new(0)).unwrap();
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
        core.push_line("%begin 1 10 0", &mut effects).unwrap();
        core.push_line("%end 1 10 0", &mut effects).unwrap();
        assert!(effects.0.contains(&OwnedEffect::Complete(
            RequestId::new(0),
            TerminalRecord {
                command_number: Some(10),
                kind: CompletionKind::End
            }
        )));
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn cancellation_and_overflow_discard_until_terminal() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        dispatch(&mut core, 2, &mut effects);
        core.cancel(RequestId::new(2), &mut effects);

        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        core.push_line("12345", &mut effects).unwrap();
        core.push_line("6789", &mut effects).unwrap();
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 2
            }
        );
        core.push_line("ignored", &mut effects).unwrap();
        core.push_line("%end 1 1 0", &mut effects).unwrap();

        core.push_line("%begin 2 2 0", &mut effects).unwrap();
        core.push_line("discarded", &mut effects).unwrap();
        core.push_line("%end 2 2 0", &mut effects).unwrap();
        assert!(effects.0.contains(&OwnedEffect::Complete(
            RequestId::new(1),
            TerminalRecord {
                command_number: None,
                kind: CompletionKind::ResponseTooLarge
            }
        )));
        assert!(effects.0.contains(&OwnedEffect::Complete(
            RequestId::new(2),
            TerminalRecord {
                command_number: Some(2),
                kind: CompletionKind::Cancelled
            }
        )));
        assert!(!effects
            .0
            .contains(&OwnedEffect::Body(RequestId::new(2), "discarded".into())));
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn cancel_middle_dispatched_request_preserves_fifo_and_body_isolation() {
        let mut core = ProtocolCore::new(ProtocolLimits {
            max_accepted: 3,
            max_wire: 3,
            max_body_bytes: 100,
        });
        let mut effects = Recorder::default();
        for id in 1..=3 {
            dispatch(&mut core, id, &mut effects);
        }
        core.cancel(RequestId::new(2), &mut effects);

        for (number, body) in [(11, "first"), (12, "middle"), (13, "last")] {
            core.push_line(&format!("%begin 1 {number} 0"), &mut effects)
                .unwrap();
            core.push_line(body, &mut effects).unwrap();
            core.push_line(&format!("%end 1 {number} 0"), &mut effects)
                .unwrap();
        }

        let bodies: Vec<_> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                OwnedEffect::Body(id, body) => Some((*id, body.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            bodies,
            vec![(RequestId::new(1), "first"), (RequestId::new(3), "last")]
        );
        assert!(effects.0.contains(&OwnedEffect::Complete(
            RequestId::new(2),
            TerminalRecord {
                command_number: Some(12),
                kind: CompletionKind::Cancelled
            }
        )));
    }

    #[test]
    fn error_terminal_completes_only_the_active_request() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        dispatch(&mut core, 2, &mut effects);

        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        core.push_line("%error 1 1 0", &mut effects).unwrap();

        let completions: Vec<_> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                OwnedEffect::Complete(id, terminal) => Some((*id, *terminal)),
                _ => None,
            })
            .collect();
        assert_eq!(
            completions,
            vec![(
                RequestId::new(1),
                TerminalRecord {
                    command_number: Some(1),
                    kind: CompletionKind::Error
                }
            )]
        );
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 1,
                wire: 1
            }
        );
    }

    #[test]
    fn long_open_block_keeps_ownership_while_next_request_is_dispatched() {
        let mut core = ProtocolCore::new(ProtocolLimits {
            max_accepted: 4,
            max_wire: 2,
            max_body_bytes: 100,
        });
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        dispatch(&mut core, 2, &mut effects);

        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        for body in ["a", "still a", "%exit"] {
            core.push_line(body, &mut effects).unwrap();
        }
        core.push_line("%end 1 1 0", &mut effects).unwrap();
        core.push_line("%begin 2 2 0", &mut effects).unwrap();
        core.push_line("b", &mut effects).unwrap();
        core.push_line("%end 2 2 0", &mut effects).unwrap();

        let bodies: Vec<_> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                OwnedEffect::Body(id, body) => Some((*id, body.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            bodies,
            vec![
                (RequestId::new(1), "a"),
                (RequestId::new(1), "still a"),
                (RequestId::new(1), "%exit"),
                (RequestId::new(2), "b")
            ]
        );
    }

    #[test]
    fn accepted_saturation_leaves_protocol_state_unchanged() {
        let mut core = ProtocolCore::new(ProtocolLimits {
            max_accepted: 1,
            max_wire: 1,
            max_body_bytes: 8,
        });
        let mut effects = Recorder::default();
        core.submit(RequestId::new(1)).unwrap();
        assert_eq!(
            core.submit(RequestId::new(2)),
            Err(SubmitError::Ledger(AdmitError::AcceptedFull))
        );
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 1,
                wire: 0
            }
        );
        core.commit_dispatch(RequestId::new(1), &mut effects)
            .unwrap();
        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        core.push_line("%end 1 1 0", &mut effects).unwrap();
        assert_eq!(core.submit(RequestId::new(2)), Ok(()));
    }

    #[test]
    fn exit_close_cause_closes_active_dispatched_and_waiting_requests_exactly_once() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        dispatch(&mut core, 2, &mut effects);
        core.submit(RequestId::new(3)).unwrap();
        core.push_line("%begin 1 1 0", &mut effects).unwrap();

        core.close(CloseCause::Exit, &mut effects);
        core.close(CloseCause::Eof, &mut effects);

        let completions: Vec<_> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                OwnedEffect::Complete(id, terminal) => Some((*id, *terminal)),
                _ => None,
            })
            .collect();
        assert_eq!(completions.len(), 3);
        assert_eq!(
            completions.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![RequestId::new(1), RequestId::new(2), RequestId::new(3)]
        );
        assert!(completions
            .iter()
            .all(|(_, terminal)| terminal.kind == CompletionKind::Closed(CloseCause::Exit)));
        assert_eq!(
            effects
                .0
                .iter()
                .filter(|effect| matches!(effect, OwnedEffect::Close(CloseCause::Exit)))
                .count(),
            1
        );
    }

    #[test]
    fn only_exact_outside_exit_token_closes_protocol() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        core.push_line("%exit-status 1", &mut effects).unwrap();
        assert_eq!(
            effects.0,
            vec![OwnedEffect::Outside("%exit-status 1".into())]
        );
        core.push_line("%exit", &mut effects).unwrap();
        assert_eq!(
            effects.0.last(),
            Some(&OwnedEffect::Close(CloseCause::Exit))
        );
        assert_eq!(
            core.push_line("outside", &mut effects),
            Err(ProtocolError::Closed)
        );
    }

    #[test]
    fn overflow_completes_immediately_and_terminal_only_drains_wire() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        core.push_line("1234567", &mut effects).unwrap();

        let before_overflow = effects.0.len();
        core.push_line("x", &mut effects).unwrap();
        assert_eq!(
            &effects.0[before_overflow..],
            &[
                OwnedEffect::Complete(
                    RequestId::new(1),
                    TerminalRecord {
                        command_number: None,
                        kind: CompletionKind::ResponseTooLarge
                    }
                ),
                OwnedEffect::Retire(RequestId::new(1))
            ]
        );
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 1
            }
        );

        core.cancel(RequestId::new(1), &mut effects);
        core.push_line("%end 1 1 0", &mut effects).unwrap();
        assert_eq!(effects.0.len(), before_overflow + 2);
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn repeated_cancellation_emits_one_acknowledgement() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        core.cancel(RequestId::new(1), &mut effects);
        core.cancel(RequestId::new(1), &mut effects);

        assert_eq!(
            effects
                .0
                .iter()
                .filter(|effect| { **effect == OwnedEffect::Cancelled(RequestId::new(1)) })
                .count(),
            1
        );
    }

    #[test]
    fn close_completes_all_locations_once_and_rejects_more_work() {
        let mut core = ProtocolCore::new(limits());
        let mut effects = Recorder::default();
        dispatch(&mut core, 1, &mut effects);
        core.submit(RequestId::new(2)).unwrap();
        core.push_line("%begin 1 1 0", &mut effects).unwrap();
        core.close(CloseCause::Eof, &mut effects);
        core.close(CloseCause::WriterFailure, &mut effects);

        let closed: Vec<_> = effects
            .0
            .iter()
            .filter_map(|effect| match effect {
                OwnedEffect::Complete(
                    id,
                    TerminalRecord {
                        kind: CompletionKind::Closed(_),
                        ..
                    },
                ) => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(closed, vec![RequestId::new(1), RequestId::new(2)]);
        assert_eq!(
            effects
                .0
                .iter()
                .filter(|effect| matches!(effect, OwnedEffect::Close(_)))
                .count(),
            1
        );
        assert_eq!(
            core.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
        assert_eq!(core.submit(RequestId::new(3)), Err(SubmitError::Closed));
        assert_eq!(
            core.push_line("outside", &mut effects),
            Err(ProtocolError::Closed)
        );
    }
}
