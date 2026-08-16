use std::collections::VecDeque;
use std::marker::PhantomData;

use crate::control_mode::request::RequestId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProtocolLimits {
    pub(crate) max_accepted: usize,
    pub(crate) max_wire: usize,
    pub(crate) max_body_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiscardReason {
    Cancelled,
    ResponseTooLarge,
    ConsumerTooSlow,
    MalformedBody,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeliveryState {
    Deliver,
    Discard(DiscardReason),
}

#[derive(Debug)]
struct PermitPool<Tag> {
    limit: usize,
    used: usize,
    tag: PhantomData<fn() -> Tag>,
}

impl<Tag> PermitPool<Tag> {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            used: 0,
            tag: PhantomData,
        }
    }

    fn acquire(&mut self) -> Option<Permit<Tag>> {
        if self.used == self.limit {
            return None;
        }
        self.used += 1;
        Some(Permit { tag: PhantomData })
    }

    fn release(&mut self, _permit: Permit<Tag>) {
        self.used -= 1;
    }

    fn used(&self) -> usize {
        self.used
    }

    fn has_capacity(&self) -> bool {
        self.used < self.limit
    }
}

#[derive(Debug)]
struct Permit<Tag> {
    tag: PhantomData<fn() -> Tag>,
}

#[derive(Debug)]
enum Accepted {}

#[derive(Debug)]
enum Wire {}

#[derive(Debug)]
enum WireCredit {
    Budgeted(Permit<Wire>),
    Bootstrap,
}

#[derive(Debug)]
struct WaitingRequest {
    id: RequestId,
    accepted: Permit<Accepted>,
}

#[derive(Debug)]
struct WireRequest {
    id: RequestId,
    accepted: Option<Permit<Accepted>>,
    wire: WireCredit,
    local: LocalState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalState {
    Live {
        delivery: DeliveryState,
        body_bytes: usize,
    },
    DiscardCompleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmitError {
    AcceptedFull,
    DuplicateId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BootstrapError {
    AlreadyInstalled,
    LedgerNotEmpty,
    DuplicateId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DispatchError {
    NoWaitingRequest,
    NotWaitingHead {
        expected: RequestId,
        actual: RequestId,
    },
    WireFull,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BeginError {
    NoDispatchedOwner,
    ActiveBlockExists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CancelResult {
    NotFound,
    WaitingRemoved,
    WireRetained,
    AlreadyCancelled,
    AlreadyRetired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BodyResult {
    Deliver,
    Discard(DiscardReason),
    Overflowed(RequestId),
    DiscardCompleted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RetireResult {
    Retired,
    NotActive,
    AlreadyRetired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CompletedRequest {
    pub(super) id: RequestId,
    pub(super) delivery: DeliveryState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TerminalResult {
    Complete(CompletedRequest),
    Drained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseResult {
    Complete(CompletedRequest),
    Drained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CreditUsage {
    pub(crate) accepted: usize,
    pub(crate) wire: usize,
}

#[derive(Debug)]
pub(super) struct RequestLedger {
    limits: ProtocolLimits,
    waiting: VecDeque<WaitingRequest>,
    dispatched: VecDeque<WireRequest>,
    active: Option<WireRequest>,
    accepted: PermitPool<Accepted>,
    wire: PermitPool<Wire>,
    bootstrap_installed: bool,
}

impl RequestLedger {
    pub(super) fn new(limits: ProtocolLimits) -> Self {
        Self {
            limits,
            waiting: VecDeque::new(),
            dispatched: VecDeque::new(),
            active: None,
            accepted: PermitPool::new(limits.max_accepted),
            wire: PermitPool::new(limits.max_wire),
            bootstrap_installed: false,
        }
    }

    pub(super) fn admit(&mut self, id: RequestId) -> Result<(), AdmitError> {
        if self.contains(id) {
            return Err(AdmitError::DuplicateId);
        }
        let accepted = self.accepted.acquire().ok_or(AdmitError::AcceptedFull)?;
        self.waiting.push_back(WaitingRequest { id, accepted });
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
            accepted: None,
            wire: WireCredit::Bootstrap,
            local: LocalState::Live {
                delivery: DeliveryState::Deliver,
                body_bytes: 0,
            },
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
        let wire = self.wire.acquire().ok_or(DispatchError::WireFull)?;

        let waiting = self
            .waiting
            .pop_front()
            .expect("waiting head was inspected");
        self.dispatched.push_back(WireRequest {
            id: waiting.id,
            accepted: Some(waiting.accepted),
            wire: WireCredit::Budgeted(wire),
            local: LocalState::Live {
                delivery: DeliveryState::Deliver,
                body_bytes: 0,
            },
        });
        Ok(())
    }

    pub(super) fn dispatch_candidate(&self) -> Option<RequestId> {
        self.wire
            .has_capacity()
            .then(|| self.waiting.front().map(|request| request.id))
            .flatten()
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
        self.active.as_ref().map(|request| request.id)
    }

    pub(super) fn body(&mut self, visible_bytes: usize) -> BodyResult {
        let max_body_bytes = self.limits.max_body_bytes;
        let request = self
            .active
            .as_mut()
            .expect("framing requires an active owner");
        let LocalState::Live {
            delivery,
            body_bytes,
        } = &mut request.local
        else {
            return BodyResult::DiscardCompleted;
        };
        if let DeliveryState::Discard(reason) = *delivery {
            return BodyResult::Discard(reason);
        }
        // Framing strips the newline before this call, but the body budget
        // includes that delimiter for every complete line.
        let new_size = visible_bytes
            .checked_add(1)
            .and_then(|line_bytes| body_bytes.checked_add(line_bytes));
        if !matches!(new_size, Some(size) if size <= max_body_bytes) {
            request.local = LocalState::DiscardCompleted;
            Self::release_accepted(request, &mut self.accepted);
            return BodyResult::Overflowed(request.id);
        }
        *body_bytes = new_size.expect("checked above");
        BodyResult::Deliver
    }

    pub(super) fn terminal(&mut self) -> TerminalResult {
        let mut request = self
            .active
            .take()
            .expect("framing requires an active owner");
        Self::release_accepted(&mut request, &mut self.accepted);
        Self::release_wire(request.wire, &mut self.wire);
        match request.local {
            LocalState::Live { delivery, .. } => TerminalResult::Complete(CompletedRequest {
                id: request.id,
                delivery,
            }),
            LocalState::DiscardCompleted => TerminalResult::Drained,
        }
    }

    pub(super) fn retire_delivery(
        &mut self,
        id: RequestId,
        _reason: DiscardReason,
    ) -> RetireResult {
        let Some(request) = self.active.as_mut() else {
            return RetireResult::NotActive;
        };
        if request.id != id {
            return RetireResult::NotActive;
        }
        if request.local == LocalState::DiscardCompleted {
            return RetireResult::AlreadyRetired;
        }
        request.local = LocalState::DiscardCompleted;
        Self::release_accepted(request, &mut self.accepted);
        RetireResult::Retired
    }

    pub(super) fn cancel(&mut self, id: RequestId) -> CancelResult {
        if let Some(index) = self.waiting.iter().position(|request| request.id == id) {
            let waiting = self
                .waiting
                .remove(index)
                .expect("waiting index was inspected");
            self.accepted.release(waiting.accepted);
            return CancelResult::WaitingRemoved;
        }
        if let Some(index) = self.dispatched.iter().position(|request| request.id == id) {
            let request = &mut self.dispatched[index];
            return Self::cancel_wire(request, &mut self.accepted);
        }
        if self.active_id() == Some(id) {
            let request = self.active.as_mut().expect("active ID was inspected");
            return Self::cancel_wire(request, &mut self.accepted);
        }
        CancelResult::NotFound
    }

    pub(super) fn pop_for_close(&mut self) -> Option<CloseResult> {
        let mut request = if let Some(active) = self.active.take() {
            active
        } else if let Some(dispatched) = self.dispatched.pop_front() {
            dispatched
        } else {
            let waiting = self.waiting.pop_front()?;
            self.accepted.release(waiting.accepted);
            return Some(CloseResult::Complete(CompletedRequest {
                id: waiting.id,
                delivery: DeliveryState::Deliver,
            }));
        };

        Self::release_accepted(&mut request, &mut self.accepted);
        Self::release_wire(request.wire, &mut self.wire);
        Some(match request.local {
            LocalState::Live { delivery, .. } => CloseResult::Complete(CompletedRequest {
                id: request.id,
                delivery,
            }),
            LocalState::DiscardCompleted => CloseResult::Drained,
        })
    }

    pub(super) fn credit_usage(&self) -> CreditUsage {
        CreditUsage {
            accepted: self.accepted.used(),
            wire: self.wire.used(),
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

    fn release_accepted(request: &mut WireRequest, pool: &mut PermitPool<Accepted>) {
        if let Some(permit) = request.accepted.take() {
            pool.release(permit);
        }
    }

    fn release_wire(credit: WireCredit, pool: &mut PermitPool<Wire>) {
        if let WireCredit::Budgeted(permit) = credit {
            pool.release(permit);
        }
    }

    fn cancel_wire(request: &mut WireRequest, accepted: &mut PermitPool<Accepted>) -> CancelResult {
        match request.local {
            LocalState::Live {
                delivery: DeliveryState::Deliver,
                body_bytes,
            } => {
                request.local = LocalState::Live {
                    delivery: DeliveryState::Discard(DiscardReason::Cancelled),
                    body_bytes,
                };
                Self::release_accepted(request, accepted);
                CancelResult::WireRetained
            }
            LocalState::Live {
                delivery: DeliveryState::Discard(DiscardReason::Cancelled),
                ..
            } => CancelResult::AlreadyCancelled,
            LocalState::Live {
                delivery: DeliveryState::Discard(_),
                ..
            }
            | LocalState::DiscardCompleted => CancelResult::AlreadyRetired,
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
            TerminalResult::Complete(CompletedRequest {
                id: RequestId::new(99),
                delivery: DeliveryState::Deliver
            })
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
            ledger.cancel(RequestId::new(2)),
            CancelResult::AlreadyCancelled
        );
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
            ledger.terminal(),
            TerminalResult::Complete(CompletedRequest {
                id: RequestId::new(1),
                delivery: DeliveryState::Discard(DiscardReason::Cancelled)
            })
        );
        assert_eq!(ledger.begin(), Ok(RequestId::new(2)));
        assert_eq!(
            ledger.terminal(),
            TerminalResult::Complete(CompletedRequest {
                id: RequestId::new(2),
                delivery: DeliveryState::Discard(DiscardReason::Cancelled)
            })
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
    fn body_overflow_retires_local_state_but_holds_wire_until_terminal() {
        let mut ledger = RequestLedger::new(limits(1, 1, 5));
        ledger.admit(RequestId::new(1)).unwrap();
        ledger.commit_dispatch(RequestId::new(1)).unwrap();
        ledger.begin().unwrap();
        assert_eq!(ledger.body(3), BodyResult::Deliver);
        assert_eq!(ledger.body(3), BodyResult::Overflowed(RequestId::new(1)));
        assert_eq!(ledger.body(1), BodyResult::DiscardCompleted);
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 1
            }
        );
        assert_eq!(
            ledger.cancel(RequestId::new(1)),
            CancelResult::AlreadyRetired
        );
        assert_eq!(ledger.terminal(), TerminalResult::Drained);
        assert_eq!(
            ledger.credit_usage(),
            CreditUsage {
                accepted: 0,
                wire: 0
            }
        );
    }

    #[test]
    fn route_retirement_releases_accepted_and_drains_wire_at_terminal() {
        for reason in [DiscardReason::ConsumerTooSlow, DiscardReason::MalformedBody] {
            let mut ledger = RequestLedger::new(limits(1, 1, 100));
            let request = RequestId::new(1);
            ledger.admit(request).unwrap();
            ledger.commit_dispatch(request).unwrap();
            ledger.begin().unwrap();

            assert_eq!(
                ledger.retire_delivery(request, reason),
                RetireResult::Retired
            );
            assert_eq!(ledger.body(1), BodyResult::DiscardCompleted);
            assert_eq!(
                ledger.credit_usage(),
                CreditUsage {
                    accepted: 0,
                    wire: 1
                }
            );
            assert_eq!(ledger.terminal(), TerminalResult::Drained);
            assert_eq!(
                ledger.credit_usage(),
                CreditUsage {
                    accepted: 0,
                    wire: 0
                }
            );
        }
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
        while let Some(result) = ledger.pop_for_close() {
            if let CloseResult::Complete(request) = result {
                closed.push(request.id);
            }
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
