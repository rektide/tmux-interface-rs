use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use crate::control_mode::protocol::TerminalRecord;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MailboxLimits {
    pub(crate) max_items: usize,
    pub(crate) max_bytes: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PushError<T> {
    ItemLimit(T),
    ByteLimit(T),
    Terminal(T),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ConsumerModeConflict;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsumerMode {
    Unclaimed,
    Sync,
    Async,
}

struct Queued<T> {
    item: T,
    bytes: usize,
}

struct RequestState<T> {
    queue: VecDeque<Queued<T>>,
    queued_bytes: usize,
    terminal: Option<TerminalRecord>,
    stream_waker: Option<Waker>,
    completion_waker: Option<Waker>,
    consumer_mode: ConsumerMode,
}

struct RequestCell<T> {
    limits: MailboxLimits,
    state: Mutex<RequestState<T>>,
    ready: Condvar,
}

pub(crate) struct RequestProducer<T> {
    cell: Arc<RequestCell<T>>,
}

impl<T> Clone for RequestProducer<T> {
    fn clone(&self) -> Self {
        Self {
            cell: Arc::clone(&self.cell),
        }
    }
}

pub(crate) struct ConsumerClaim<T> {
    cell: Arc<RequestCell<T>>,
}

pub(crate) struct SyncReceiver<T> {
    cell: Arc<RequestCell<T>>,
}

pub(crate) struct AsyncReceiver<T> {
    cell: Arc<RequestCell<T>>,
}

trait CompletionView: Send + Sync {
    fn terminal(&self) -> Option<TerminalRecord>;
    fn recv(&self) -> TerminalRecord;
    fn poll_terminal(&self, cx: &mut Context<'_>) -> Poll<TerminalRecord>;
}

#[derive(Clone)]
pub(crate) struct CompletionReceipt {
    view: Arc<dyn CompletionView>,
}

impl<T: Send + 'static> RequestProducer<T> {
    pub(crate) fn new(limits: MailboxLimits) -> (Self, ConsumerClaim<T>, CompletionReceipt) {
        let cell = Arc::new(RequestCell {
            limits,
            state: Mutex::new(RequestState {
                queue: VecDeque::new(),
                queued_bytes: 0,
                terminal: None,
                stream_waker: None,
                completion_waker: None,
                consumer_mode: ConsumerMode::Unclaimed,
            }),
            ready: Condvar::new(),
        });
        let receipt = CompletionReceipt {
            view: Arc::clone(&cell) as Arc<dyn CompletionView>,
        };
        (
            Self {
                cell: Arc::clone(&cell),
            },
            ConsumerClaim {
                cell: Arc::clone(&cell),
            },
            receipt,
        )
    }
}

impl<T> RequestProducer<T> {
    pub(crate) fn push(&self, item: T, bytes: usize) -> Result<(), PushError<T>> {
        let wake = {
            let mut state = self.cell.lock();
            if state.terminal.is_some() {
                return Err(PushError::Terminal(item));
            }
            if state.queue.len() >= self.cell.limits.max_items {
                return Err(PushError::ItemLimit(item));
            }
            let Some(queued_bytes) = state.queued_bytes.checked_add(bytes) else {
                return Err(PushError::ByteLimit(item));
            };
            if queued_bytes > self.cell.limits.max_bytes {
                return Err(PushError::ByteLimit(item));
            }
            state.queue.push_back(Queued { item, bytes });
            state.queued_bytes = queued_bytes;
            state.stream_waker.take()
        };
        self.cell.ready.notify_all();
        if let Some(waker) = wake {
            waker.wake();
        }
        Ok(())
    }

    pub(crate) fn complete(&self, terminal: TerminalRecord) -> Result<(), TerminalRecord> {
        let (stream_waker, completion_waker) = {
            let mut state = self.cell.lock();
            if let Some(first) = state.terminal {
                return Err(first);
            }
            state.terminal = Some(terminal);
            (state.stream_waker.take(), state.completion_waker.take())
        };
        self.cell.ready.notify_all();
        if let Some(waker) = stream_waker {
            waker.wake();
        }
        if let Some(waker) = completion_waker {
            waker.wake();
        }
        Ok(())
    }
}

impl<T> ConsumerClaim<T> {
    pub(crate) fn into_sync(self) -> Result<SyncReceiver<T>, ConsumerModeConflict> {
        self.claim(ConsumerMode::Sync)?;
        Ok(SyncReceiver { cell: self.cell })
    }

    pub(crate) fn into_async(self) -> Result<AsyncReceiver<T>, ConsumerModeConflict> {
        self.claim(ConsumerMode::Async)?;
        Ok(AsyncReceiver { cell: self.cell })
    }

    fn claim(&self, mode: ConsumerMode) -> Result<(), ConsumerModeConflict> {
        let mut state = self.cell.lock();
        if state.consumer_mode != ConsumerMode::Unclaimed {
            return Err(ConsumerModeConflict);
        }
        state.consumer_mode = mode;
        Ok(())
    }
}

impl<T> SyncReceiver<T> {
    pub(crate) fn try_recv(&self) -> Option<Result<T, TerminalRecord>> {
        let mut state = self.cell.lock();
        take_delivery(&mut state)
    }

    pub(crate) fn recv(&self) -> Result<T, TerminalRecord> {
        let mut state = self.cell.lock();
        loop {
            if let Some(delivery) = take_delivery(&mut state) {
                return delivery;
            }
            state = self
                .cell
                .ready
                .wait(state)
                .expect("request cell lock poisoned");
        }
    }
}

impl<T> AsyncReceiver<T> {
    /// Registers one stream waiter. A later poll replaces the prior waker.
    pub(crate) fn poll_next(&self, cx: &mut Context<'_>) -> Poll<Result<T, TerminalRecord>> {
        let mut state = self.cell.lock();
        if let Some(delivery) = take_delivery(&mut state) {
            return Poll::Ready(delivery);
        }
        state.stream_waker = Some(cx.waker().clone());
        if let Some(delivery) = take_delivery(&mut state) {
            state.stream_waker = None;
            Poll::Ready(delivery)
        } else {
            Poll::Pending
        }
    }
}

impl CompletionReceipt {
    pub(crate) fn terminal(&self) -> Option<TerminalRecord> {
        self.view.terminal()
    }

    pub(crate) fn recv(&self) -> TerminalRecord {
        self.view.recv()
    }

    /// Registers one completion waiter. A later poll, including from a clone,
    /// replaces the prior waker. Blocking receipt clones all use the condvar.
    pub(crate) fn poll_terminal(&self, cx: &mut Context<'_>) -> Poll<TerminalRecord> {
        self.view.poll_terminal(cx)
    }
}

impl<T: Send> CompletionView for RequestCell<T> {
    fn terminal(&self) -> Option<TerminalRecord> {
        self.lock().terminal
    }

    fn recv(&self) -> TerminalRecord {
        let mut state = self.lock();
        loop {
            if let Some(terminal) = state.terminal {
                return terminal;
            }
            state = self.ready.wait(state).expect("request cell lock poisoned");
        }
    }

    fn poll_terminal(&self, cx: &mut Context<'_>) -> Poll<TerminalRecord> {
        let mut state = self.lock();
        if let Some(terminal) = state.terminal {
            return Poll::Ready(terminal);
        }
        state.completion_waker = Some(cx.waker().clone());
        if let Some(terminal) = state.terminal {
            state.completion_waker = None;
            Poll::Ready(terminal)
        } else {
            Poll::Pending
        }
    }
}

impl<T> RequestCell<T> {
    fn lock(&self) -> MutexGuard<'_, RequestState<T>> {
        self.state.lock().expect("request cell lock poisoned")
    }
}

fn take_delivery<T>(state: &mut RequestState<T>) -> Option<Result<T, TerminalRecord>> {
    if let Some(queued) = state.queue.pop_front() {
        state.queued_bytes = state
            .queued_bytes
            .checked_sub(queued.bytes)
            .expect("queued byte accounting underflow");
        return Some(Ok(queued.item));
    }
    state.terminal.map(Err)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;
    use std::thread;
    use std::time::Duration;

    use super::*;
    use crate::control_mode::protocol::CompletionKind;

    fn terminal(kind: CompletionKind) -> TerminalRecord {
        TerminalRecord {
            command_number: Some(1),
            kind,
        }
    }

    fn cell<T: Send + 'static>(
        max_items: usize,
        max_bytes: usize,
    ) -> (RequestProducer<T>, ConsumerClaim<T>, CompletionReceipt) {
        RequestProducer::new(MailboxLimits {
            max_items,
            max_bytes,
        })
    }

    #[test]
    fn item_and_byte_limits_leave_accounting_unchanged() {
        let (producer, claim, _) = cell(1, 5);
        let receiver = claim.into_sync().unwrap();
        producer.push("abc", 3).unwrap();
        assert_eq!(
            producer.push("items", 1),
            Err(PushError::ItemLimit("items"))
        );
        assert_eq!(receiver.recv(), Ok("abc"));
        producer.push("five", 5).unwrap();
        assert_eq!(receiver.recv(), Ok("five"));

        let (producer, claim, _) = cell(2, 5);
        let receiver = claim.into_sync().unwrap();
        producer.push("abc", 3).unwrap();
        assert_eq!(
            producer.push("bytes", 3),
            Err(PushError::ByteLimit("bytes"))
        );
        assert_eq!(receiver.recv(), Ok("abc"));
        producer.push("five", 5).unwrap();
        assert_eq!(receiver.recv(), Ok("five"));
    }

    #[test]
    fn checked_byte_overflow_is_a_byte_limit() {
        let (producer, _, _) = cell(2, usize::MAX);
        producer.push(1, usize::MAX).unwrap();
        assert_eq!(producer.push(2, 1), Err(PushError::ByteLimit(2)));
    }

    #[test]
    fn first_terminal_wins_and_items_drain_first() {
        let (producer, claim, receipt) = cell(1, 1);
        let receiver = claim.into_sync().unwrap();
        let first = terminal(CompletionKind::End);
        let second = terminal(CompletionKind::Error);
        producer.push(7, 1).unwrap();
        producer.complete(first).unwrap();
        assert_eq!(producer.complete(second), Err(first));
        assert_eq!(producer.push(8, 1), Err(PushError::Terminal(8)));
        assert_eq!(receiver.recv(), Ok(7));
        assert_eq!(receiver.recv(), Err(first));
        assert_eq!(receipt.terminal(), Some(first));
    }

    #[test]
    fn sync_receiver_and_receipt_wake() {
        let (producer, claim, receipt) = cell(1, 1);
        let receiver = claim.into_sync().unwrap();
        let receipt_clone = receipt.clone();
        let item_thread = thread::spawn(move || receiver.recv());
        let terminal_thread = thread::spawn(move || receipt_clone.recv());
        thread::sleep(Duration::from_millis(10));
        producer.push(9, 1).unwrap();
        assert_eq!(item_thread.join().unwrap(), Ok(9));
        let done = terminal(CompletionKind::End);
        producer.complete(done).unwrap();
        assert_eq!(terminal_thread.join().unwrap(), done);
    }

    struct CountWake {
        wakes: AtomicUsize,
    }

    impl Wake for CountWake {
        fn wake(self: Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn async_registers_then_observes_push_and_completion() {
        let (producer, claim, receipt) = cell(1, 1);
        let receiver = claim.into_async().unwrap();
        let stream_count = Arc::new(CountWake {
            wakes: AtomicUsize::new(0),
        });
        let completion_count = Arc::new(CountWake {
            wakes: AtomicUsize::new(0),
        });
        let stream_waker = Waker::from(Arc::clone(&stream_count));
        let completion_waker = Waker::from(Arc::clone(&completion_count));
        let mut stream_cx = Context::from_waker(&stream_waker);
        let mut completion_cx = Context::from_waker(&completion_waker);
        assert!(receiver.poll_next(&mut stream_cx).is_pending());
        assert!(receipt.poll_terminal(&mut completion_cx).is_pending());
        producer.push(4, 1).unwrap();
        assert_eq!(stream_count.wakes.load(Ordering::SeqCst), 1);
        assert_eq!(completion_count.wakes.load(Ordering::SeqCst), 0);
        assert_eq!(receiver.poll_next(&mut stream_cx), Poll::Ready(Ok(4)));
        let done = terminal(CompletionKind::End);
        producer.complete(done).unwrap();
        assert_eq!(completion_count.wakes.load(Ordering::SeqCst), 1);
        assert_eq!(receipt.poll_terminal(&mut completion_cx), Poll::Ready(done));
    }

    struct ReentrantWake<T> {
        receiver: Arc<AsyncReceiver<T>>,
        polls: AtomicUsize,
    }

    impl<T: Send + 'static> Wake for ReentrantWake<T> {
        fn wake(self: Arc<Self>) {
            self.polls.fetch_add(1, Ordering::SeqCst);
            let noop = Waker::noop();
            let mut cx = Context::from_waker(noop);
            let _ = self.receiver.poll_next(&mut cx);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.polls.fetch_add(1, Ordering::SeqCst);
            let noop = Waker::noop();
            let mut cx = Context::from_waker(noop);
            let _ = self.receiver.poll_next(&mut cx);
        }
    }

    #[test]
    fn wake_happens_after_unlock_and_may_reenter() {
        let (producer, claim, _) = cell(1, 1);
        let receiver = Arc::new(claim.into_async().unwrap());
        let state = Arc::new(ReentrantWake {
            receiver: Arc::clone(&receiver),
            polls: AtomicUsize::new(0),
        });
        let waker = Waker::from(Arc::clone(&state));
        let mut cx = Context::from_waker(&waker);
        assert!(receiver.poll_next(&mut cx).is_pending());
        producer.push(1, 1).unwrap();
        assert_eq!(state.polls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sync_and_async_claims_conflict() {
        let (_, claim, _) = cell::<u8>(1, 1);
        let duplicate = ConsumerClaim {
            cell: Arc::clone(&claim.cell),
        };
        assert!(claim.into_sync().is_ok());
        assert!(duplicate.into_async().is_err());
    }

    #[test]
    fn receipt_survives_producer_and_consumer_drop() {
        let (producer, claim, receipt) = cell::<u8>(1, 1);
        let retained = receipt.clone();
        drop(claim);
        let done = terminal(CompletionKind::Closed(
            crate::control_mode::protocol::CloseCause::Eof,
        ));
        producer.complete(done).unwrap();
        drop(producer);
        drop(receipt);
        assert_eq!(retained.terminal(), Some(done));
    }
}
