use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::task::Waker;

use super::RequestId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum RequestLifecycle {
    Open = 0,
    Requested = 1,
    Acknowledged = 2,
    Terminal = 3,
}

pub(crate) struct RequestControl {
    lifecycle: AtomicU8,
}

impl RequestControl {
    pub(crate) fn new() -> Self {
        Self {
            lifecycle: AtomicU8::new(RequestLifecycle::Open as u8),
        }
    }

    pub(crate) fn lifecycle(&self) -> RequestLifecycle {
        match self.lifecycle.load(Ordering::Acquire) {
            0 => RequestLifecycle::Open,
            1 => RequestLifecycle::Requested,
            2 => RequestLifecycle::Acknowledged,
            3 => RequestLifecycle::Terminal,
            _ => unreachable!("request lifecycle contains an invalid value"),
        }
    }

    fn request(&self) -> bool {
        self.lifecycle
            .compare_exchange(
                RequestLifecycle::Open as u8,
                RequestLifecycle::Requested as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(crate) fn acknowledge(&self) -> bool {
        self.lifecycle
            .compare_exchange(
                RequestLifecycle::Requested as u8,
                RequestLifecycle::Acknowledged as u8,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(crate) fn terminalize(&self) -> RequestLifecycle {
        match self
            .lifecycle
            .swap(RequestLifecycle::Terminal as u8, Ordering::AcqRel)
        {
            0 => RequestLifecycle::Open,
            1 => RequestLifecycle::Requested,
            2 => RequestLifecycle::Acknowledged,
            3 => RequestLifecycle::Terminal,
            _ => unreachable!("request lifecycle contains an invalid value"),
        }
    }
}

pub(crate) struct DriverWaker {
    state: Mutex<DriverWakeState>,
}

struct DriverWakeState {
    waker: Option<Waker>,
    pending: bool,
}

impl DriverWaker {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(DriverWakeState {
                waker: None,
                pending: false,
            }),
        }
    }

    pub(crate) fn replace(&self, waker: Waker) {
        let wake = {
            let mut state = self.state.lock().expect("driver waker lock poisoned");
            state.waker = Some(waker);
            state.pending.then(|| {
                state
                    .waker
                    .as_ref()
                    .expect("driver waker was just installed")
                    .clone()
            })
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }

    pub(crate) fn wake(&self) {
        let waker = {
            let mut state = self.state.lock().expect("driver waker lock poisoned");
            state.pending = true;
            state.waker.clone()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) fn clear_pending(&self) {
        self.state
            .lock()
            .expect("driver waker lock poisoned")
            .pending = false;
    }
}

pub(crate) struct CancelHandle {
    request: RequestId,
    control: Arc<RequestControl>,
    sender: SyncSender<RequestId>,
    scan_needed: Arc<AtomicBool>,
    driver_waker: Arc<DriverWaker>,
}

impl CancelHandle {
    pub(crate) fn new(
        request: RequestId,
        control: Arc<RequestControl>,
        sender: SyncSender<RequestId>,
        scan_needed: Arc<AtomicBool>,
        driver_waker: Arc<DriverWaker>,
    ) -> Self {
        Self {
            request,
            control,
            sender,
            scan_needed,
            driver_waker,
        }
    }

    pub(crate) fn cancel(&self) {
        if !self.control.request() {
            return;
        }

        if let Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) =
            self.sender.try_send(self.request)
        {
            self.scan_needed.store(true, Ordering::Release);
        }
        self.driver_waker.wake();
    }
}

impl Drop for CancelHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(crate) struct SubmittedRequest {
    id: RequestId,
    cancel: CancelHandle,
}

impl SubmittedRequest {
    pub(crate) fn new(id: RequestId, cancel: CancelHandle) -> Self {
        Self { id, cancel }
    }

    pub(crate) fn id(&self) -> RequestId {
        self.id
    }

    #[cfg(test)]
    pub(crate) fn into_parts(self) -> (RequestId, CancelHandle) {
        (self.id, self.cancel)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::sync_channel;
    use std::task::Wake;

    use super::*;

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
    fn disconnected_lane_marks_scan_and_wakes_once() {
        let (sender, receiver) = sync_channel(1);
        drop(receiver);
        let control = Arc::new(RequestControl::new());
        let scan_needed = Arc::new(AtomicBool::new(false));
        let driver_waker = Arc::new(DriverWaker::new());
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        driver_waker.replace(Waker::from(Arc::clone(&wake)));
        let handle = CancelHandle::new(
            RequestId::new(1),
            Arc::clone(&control),
            sender,
            Arc::clone(&scan_needed),
            driver_waker,
        );

        handle.cancel();
        handle.cancel();

        assert_eq!(control.lifecycle(), RequestLifecycle::Requested);
        assert!(scan_needed.load(Ordering::Acquire));
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn wake_before_register_is_delivered_when_waker_is_installed() {
        let driver = DriverWaker::new();
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));

        driver.wake();
        driver.replace(Waker::from(Arc::clone(&wake)));

        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn pending_replacement_wakes_stale_and_latest_wakers() {
        let driver = DriverWaker::new();
        let stale = Arc::new(CountWake(AtomicUsize::new(0)));
        let latest = Arc::new(CountWake(AtomicUsize::new(0)));

        driver.wake();
        driver.replace(Waker::from(Arc::clone(&stale)));
        driver.replace(Waker::from(Arc::clone(&latest)));
        driver.clear_pending();
        driver.wake();

        assert_eq!(stale.0.load(Ordering::SeqCst), 1);
        assert_eq!(latest.0.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn terminal_control_rejects_late_drop() {
        let (sender, receiver) = sync_channel(1);
        let control = Arc::new(RequestControl::new());
        assert_eq!(control.terminalize(), RequestLifecycle::Open);
        let scan_needed = Arc::new(AtomicBool::new(false));
        let driver_waker = Arc::new(DriverWaker::new());
        let handle = CancelHandle::new(
            RequestId::new(1),
            Arc::clone(&control),
            sender,
            Arc::clone(&scan_needed),
            driver_waker,
        );

        drop(handle);

        assert_eq!(control.lifecycle(), RequestLifecycle::Terminal);
        assert!(!scan_needed.load(Ordering::Acquire));
        assert!(receiver.try_recv().is_err());
    }
}
