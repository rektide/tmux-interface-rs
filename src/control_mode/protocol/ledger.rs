use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct RequestId(u64);

impl RequestId {
    pub(super) fn new(value: u64) -> Self {
        Self(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ProtocolLimits {
    pub(super) max_accepted: usize,
    pub(super) max_wire: usize,
    pub(super) max_body_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiscardReason {
    Cancelled,
    ResponseTooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeliveryState {
    Deliver,
    Discard(DiscardReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireCredit {
    Budgeted,
    Bootstrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WaitingRequest {
    id: RequestId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WireRequest {
    id: RequestId,
    accepted: bool,
    wire: WireCredit,
    delivery: DeliveryState,
    body_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AdmitError {
    AcceptedFull,
    DuplicateId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BootstrapError {
    AlreadyInstalled,
    LedgerNotEmpty,
    DuplicateId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DispatchError {
    NoWaitingRequest,
    NotWaitingHead {
        expected: RequestId,
        actual: RequestId,
    },
    WireFull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BeginError {
    NoDispatchedOwner,
    ActiveBlockExists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CancelResult {
    NotFound,
    WaitingRemoved,
    WireRetained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BodyResult {
    Deliver,
    Discard(DiscardReason),
    Overflowed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CompletedRequest {
    pub(super) id: RequestId,
    pub(super) delivery: DeliveryState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CreditUsage {
    pub(super) accepted: usize,
    pub(super) wire: usize,
}

#[derive(Debug)]
pub(super) struct RequestLedger {
    limits: ProtocolLimits,
    waiting: VecDeque<WaitingRequest>,
    dispatched: VecDeque<WireRequest>,
    active: Option<WireRequest>,
    accepted_used: usize,
    wire_used: usize,
    bootstrap_installed: bool,
}

impl RequestLedger {
    pub(super) fn new(limits: ProtocolLimits) -> Self {
        Self {
            limits,
            waiting: VecDeque::new(),
            dispatched: VecDeque::new(),
            active: None,
            accepted_used: 0,
            wire_used: 0,
            bootstrap_installed: false,
        }
    }

    pub(super) fn admit(&mut self, id: RequestId) -> Result<(), AdmitError> {
        if self.contains(id) {
            return Err(AdmitError::DuplicateId);
        }
        if self.accepted_used == self.limits.max_accepted {
            return Err(AdmitError::AcceptedFull);
        }
        self.waiting.push_back(WaitingRequest { id });
        self.accepted_used += 1;
        Ok(())
    }

    pub(super) fn bootstrap_startup(&mut self, id: RequestId) -> Result<(), BootstrapError> {
        if self.bootstrap_installed {
            return Err(BootstrapError::AlreadyInstalled);
        }
        if self.contains(id) {
            return Err(BootstrapError::DuplicateId);
        }
        if !self.waiting.is_empty() || !self.dispatched.is_empty() || self.active.is_some() {
            return Err(BootstrapError::LedgerNotEmpty);
        }
        self.dispatched.push_back(WireRequest {
            id,
            accepted: false,
            wire: WireCredit::Bootstrap,
            delivery: DeliveryState::Deliver,
            body_bytes: 0,
        });
        self.bootstrap_installed = true;
        Ok(())
    }

    pub(super) fn commit_dispatch(&mut self, id: RequestId) -> Result<(), DispatchError> {
        let head = self
            .waiting
            .front()
            .ok_or(DispatchError::NoWaitingRequest)?;
        if head.id != id {
            return Err(DispatchError::NotWaitingHead {
                expected: head.id,
                actual: id,
            });
        }
        if self.wire_used == self.limits.max_wire {
            return Err(DispatchError::WireFull);
        }

        let waiting = self
            .waiting
            .pop_front()
            .expect("waiting head was inspected");
        self.dispatched.push_back(WireRequest {
            id: waiting.id,
            accepted: true,
            wire: WireCredit::Budgeted,
            delivery: DeliveryState::Deliver,
            body_bytes: 0,
        });
        self.wire_used += 1;
        Ok(())
    }

    pub(super) fn begin(&mut self) -> Result<RequestId, BeginError> {
        if self.active.is_some() {
            return Err(BeginError::ActiveBlockExists);
        }
        let request = self
            .dispatched
            .pop_front()
            .ok_or(BeginError::NoDispatchedOwner)?;
        let id = request.id;
        self.active = Some(request);
        Ok(id)
    }

    pub(super) fn active_id(&self) -> Option<RequestId> {
        self.active.map(|request| request.id)
    }

    pub(super) fn body(&mut self, bytes: usize) -> BodyResult {
        let max_body_bytes = self.limits.max_body_bytes;
        let request = self
            .active
            .as_mut()
            .expect("framing requires an active owner");
        if let DeliveryState::Discard(reason) = request.delivery {
            return BodyResult::Discard(reason);
        }
        let new_size = request.body_bytes.checked_add(bytes);
        if !matches!(new_size, Some(size) if size <= max_body_bytes) {
            request.delivery = DeliveryState::Discard(DiscardReason::ResponseTooLarge);
            Self::release_accepted(request, &mut self.accepted_used);
            return BodyResult::Overflowed;
        }
        request.body_bytes = new_size.expect("checked above");
        BodyResult::Deliver
    }

    pub(super) fn terminal(&mut self) -> CompletedRequest {
        let mut request = self
            .active
            .take()
            .expect("framing requires an active owner");
        Self::release_accepted(&mut request, &mut self.accepted_used);
        if request.wire == WireCredit::Budgeted {
            self.wire_used -= 1;
        }
        CompletedRequest {
            id: request.id,
            delivery: request.delivery,
        }
    }

    pub(super) fn cancel(&mut self, id: RequestId) -> CancelResult {
        if let Some(index) = self.waiting.iter().position(|request| request.id == id) {
            self.waiting.remove(index);
            self.accepted_used -= 1;
            return CancelResult::WaitingRemoved;
        }
        if let Some(index) = self.dispatched.iter().position(|request| request.id == id) {
            let request = &mut self.dispatched[index];
            request.delivery = DeliveryState::Discard(DiscardReason::Cancelled);
            Self::release_accepted(request, &mut self.accepted_used);
            return CancelResult::WireRetained;
        }
        if self.active_id() == Some(id) {
            let request = self.active.as_mut().expect("active ID was inspected");
            request.delivery = DeliveryState::Discard(DiscardReason::Cancelled);
            Self::release_accepted(request, &mut self.accepted_used);
            return CancelResult::WireRetained;
        }
        CancelResult::NotFound
    }

    pub(super) fn pop_for_close(&mut self) -> Option<CompletedRequest> {
        let mut request = if let Some(active) = self.active.take() {
            active
        } else if let Some(dispatched) = self.dispatched.pop_front() {
            dispatched
        } else {
            let waiting = self.waiting.pop_front()?;
            self.accepted_used -= 1;
            return Some(CompletedRequest {
                id: waiting.id,
                delivery: DeliveryState::Deliver,
            });
        };

        Self::release_accepted(&mut request, &mut self.accepted_used);
        if request.wire == WireCredit::Budgeted {
            self.wire_used -= 1;
        }
        Some(CompletedRequest {
            id: request.id,
            delivery: request.delivery,
        })
    }

    pub(super) fn credit_usage(&self) -> CreditUsage {
        CreditUsage {
            accepted: self.accepted_used,
            wire: self.wire_used,
        }
    }

    pub(super) fn depths(&self) -> (usize, usize, usize) {
        (
            self.waiting.len(),
            self.dispatched.len(),
            usize::from(self.active.is_some()),
        )
    }

    fn contains(&self, id: RequestId) -> bool {
        self.waiting.iter().any(|request| request.id == id)
            || self.dispatched.iter().any(|request| request.id == id)
            || self.active_id() == Some(id)
    }

    fn release_accepted(request: &mut WireRequest, accepted_used: &mut usize) {
        if request.accepted {
            request.accepted = false;
            *accepted_used -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(max_accepted: usize, max_wire: usize, max_body_bytes: usize) -> ProtocolLimits {
        ProtocolLimits {
            max_accepted,
            max_wire,
            max_body_bytes,
        }
    }

    #[test]
    fn accepted_and_wire_credits_follow_distinct_lifetimes() {
        let mut ledger = RequestLedger::new(limits(2, 1, 100));
        ledger.admit(RequestId::new(1)).unwrap();
        ledger.admit(RequestId::new(2)).unwrap();
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 2,
                wire: 0
            }
        );
        assert_eq!(
            ledger.admit(RequestId::new(3)),
            Err(AdmitError::AcceptedFull)
        );

        ledger.commit_dispatch(RequestId::new(1)).unwrap();
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 2,
                wire: 1
            }
        );
        assert_eq!(
            ledger.commit_dispatch(RequestId::new(2)),
            Err(DispatchError::WireFull)
        );
        ledger.begin().unwrap();
        ledger.terminal();
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 1,
                wire: 0
            }
        );
    }

    #[test]
    fn dispatch_is_head_only_and_fifo_remains_authoritative() {
        let mut ledger = RequestLedger::new(limits(8, 8, 100));
        for id in 1..=8 {
            ledger.admit(RequestId::new(id)).unwrap();
        }
        assert_eq!(
            ledger.commit_dispatch(RequestId::new(2)),
            Err(DispatchError::NotWaitingHead {
                expected: RequestId::new(1),
                actual: RequestId::new(2)
            })
        );
        for id in 1..=8 {
            ledger.commit_dispatch(RequestId::new(id)).unwrap();
        }
        assert_eq!(ledger.depths(), (0, 8, 0));
        for id in 1..=8 {
            assert_eq!(ledger.begin(), Ok(RequestId::new(id)));
            ledger.terminal();
        }
        assert_eq!(ledger.depths(), (0, 0, 0));
    }

    #[test]
    fn startup_has_explicit_owner_without_budgeted_credit() {
        let mut ledger = RequestLedger::new(limits(0, 0, 100));
        ledger.bootstrap_startup(RequestId::new(99)).unwrap();
        assert_eq!(ledger.depths(), (0, 1, 0));
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
        assert_eq!(ledger.begin(), Ok(RequestId::new(99)));
        assert_eq!(
            ledger.terminal(),
            CompletedRequest {
                id: RequestId::new(99),
                delivery: DeliveryState::Deliver
            }
        );
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
        assert_eq!(
            ledger.bootstrap_startup(RequestId::new(100)),
            Err(BootstrapError::AlreadyInstalled)
        );
    }

    #[test]
    fn cancellation_obeys_request_location() {
        let mut ledger = RequestLedger::new(limits(3, 2, 100));
        for id in 1..=3 {
            ledger.admit(RequestId::new(id)).unwrap();
        }
        ledger.commit_dispatch(RequestId::new(1)).unwrap();
        ledger.commit_dispatch(RequestId::new(2)).unwrap();

        assert_eq!(
            ledger.cancel(RequestId::new(3)),
            CancelResult::WaitingRemoved
        );
        assert_eq!(ledger.depths(), (0, 2, 0));
        assert_eq!(ledger.cancel(RequestId::new(2)), CancelResult::WireRetained);
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 1,
                wire: 2
            }
        );

        assert_eq!(ledger.begin(), Ok(RequestId::new(1)));
        assert_eq!(ledger.cancel(RequestId::new(1)), CancelResult::WireRetained);
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 2
            }
        );
        assert_eq!(
            ledger.terminal().delivery,
            DeliveryState::Discard(DiscardReason::Cancelled)
        );
        assert_eq!(ledger.begin(), Ok(RequestId::new(2)));
        assert_eq!(
            ledger.terminal().delivery,
            DeliveryState::Discard(DiscardReason::Cancelled)
        );
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn body_overflow_discards_but_holds_wire_until_terminal() {
        let mut ledger = RequestLedger::new(limits(1, 1, 5));
        ledger.admit(RequestId::new(1)).unwrap();
        ledger.commit_dispatch(RequestId::new(1)).unwrap();
        ledger.begin().unwrap();
        assert_eq!(ledger.body(3), BodyResult::Deliver);
        assert_eq!(ledger.body(3), BodyResult::Overflowed);
        assert_eq!(
            ledger.body(1),
            BodyResult::Discard(DiscardReason::ResponseTooLarge)
        );
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 1
            }
        );
        assert_eq!(
            ledger.terminal().delivery,
            DeliveryState::Discard(DiscardReason::ResponseTooLarge)
        );
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn close_drains_every_location_and_releases_all_credits() {
        let mut ledger = RequestLedger::new(limits(4, 3, 100));
        for id in 1..=4 {
            ledger.admit(RequestId::new(id)).unwrap();
        }
        for id in 1..=3 {
            ledger.commit_dispatch(RequestId::new(id)).unwrap();
        }
        ledger.begin().unwrap();

        let mut closed = Vec::new();
        while let Some(request) = ledger.pop_for_close() {
            closed.push(request.id);
        }
        assert_eq!(
            closed,
            vec![
                RequestId::new(1),
                RequestId::new(2),
                RequestId::new(3),
                RequestId::new(4)
            ]
        );
        assert_eq!(ledger.depths(), (0, 0, 0));
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }
}
