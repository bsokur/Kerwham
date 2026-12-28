//! One process, one selection. The console handler only touches static storage.
//! The WinRT delegates share a session gate even after revocation.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_EVENT, WAIT_FAILED},
        System::{
            Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
            Threading::{CreateEventW, SetEvent},
        },
        UI::WindowsAndMessaging::{
            MsgWaitForMultipleObjectsEx, QS_HOTKEY, QS_POSTMESSAGE, QS_SENDMESSAGE,
        },
    },
    core::BOOL,
};

static CANCEL: AtomicBool = AtomicBool::new(false);

extern "system" fn control(event: u32) -> BOOL {
    // No allocations, user callbacks, COM, locks or fallible work on the OS thread.
    let stop = matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT);
    if stop {
        CANCEL.store(true, Ordering::SeqCst);
    }
    stop.into()
}

thread_local! {
    // Media owners observe this selection's cancellation on their own MTAs.
    // A sealed writer keeps its own permits and can finish independently.
    static SESSION: std::cell::RefCell<Option<std::sync::Arc<AtomicBool>>> = const {std::cell::RefCell::new(None)};
}

pub(crate) fn scoped<T>(flag: std::sync::Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<std::sync::Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SESSION.set(self.0.take());
        }
    }
    let _restore = Restore(SESSION.replace(Some(flag)));
    work()
}

pub(crate) fn cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
        || SESSION.with_borrow(|flag| flag.as_ref().is_some_and(|f| f.load(Ordering::Acquire)))
}

pub(crate) struct Console;
impl Console {
    pub(crate) fn install() -> windows::core::Result<Self> {
        // SAFETY: static code and storage outlive any in-flight console notification.
        unsafe { SetConsoleCtrlHandler(Some(control), true)? };
        Ok(Self)
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: revoke precisely the handler installed by this guard.
        let _ = unsafe { SetConsoleCtrlHandler(Some(control), false) };
    }
}

const CLOSED: usize = 1 << (usize::BITS - 1);

pub(crate) enum Notice {
    Frame,
    Closed,
}

pub(crate) struct Gate {
    state: AtomicUsize,
    lost: AtomicBool,
    ready: OwnedHandle,
}

struct Visit<'a>(&'a Gate);
impl Drop for Visit<'_> {
    fn drop(&mut self) {
        self.0.state.fetch_sub(1, Ordering::Release);
    }
}

impl Gate {
    pub(crate) fn new() -> windows::core::Result<Self> {
        // SAFETY: the unnamed, initially clear auto-reset event transfers to
        // one OwnedHandle. The last Arc releases it after all callback uses.
        let ready =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0) };
        Ok(Self {
            state: AtomicUsize::new(0),
            lost: AtomicBool::new(false),
            ready,
        })
    }

    fn enter(&self) -> Option<Visit<'_>> {
        self.state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
                (s < CLOSED - 1).then(|| s + 1)
            })
            .ok()
            .map(|_| Visit(self))
    }
    pub(crate) fn signal(&self, notice: Notice) -> windows::core::Result<()> {
        if let Some(_admitted) = self.enter() {
            if matches!(notice, Notice::Closed) {
                self.lost.store(true, Ordering::Release);
            }
            // SAFETY: the callback owns an Arc to the live event. SetEvent
            // never waits for the media thread or touches a WGC resource.
            unsafe { SetEvent(HANDLE(self.ready.as_raw_handle()))? };
        }
        Ok(())
    }

    /// A notification between an empty dequeue and this wait stays latched.
    /// Recheck the pool after any wake. Only *new* messages interrupt the
    /// wait, so a message left queued by the control pump cannot spin it.
    pub(crate) fn wait(&self, timeout_ms: u32) -> windows::core::Result<WAIT_EVENT> {
        // SAFETY: this MTA borrows the live event and local handle array
        // only for this bounded call. Message dispatch stays with Controls.
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&[HANDLE(self.ready.as_raw_handle())]),
                timeout_ms,
                QS_HOTKEY | QS_POSTMESSAGE | QS_SENDMESSAGE,
                Default::default(),
            )
        };
        if result == WAIT_FAILED {
            return Err(windows::core::Error::from_thread());
        }
        Ok(result)
    }
    pub(crate) fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }
    pub(crate) fn stop(&self) {
        self.state.fetch_or(CLOSED, Ordering::AcqRel);
    }
    pub(crate) fn retire(&self) {
        while self.state.load(Ordering::Acquire) != CLOSED {
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};

    #[test]
    fn stop_rejects_late_delivery_and_waits_for_admitted_one() -> windows::core::Result<()> {
        let gate = Gate::new()?;
        let pause = Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let visit = gate.enter();
                pause.wait();
                pause.wait();
                drop(visit);
            });
            pause.wait();
            gate.stop();
            gate.signal(Notice::Closed)?;
            let state = gate.state.load(Ordering::Acquire);
            pause.wait();
            gate.retire();
            assert_eq!(state, CLOSED + 1);
            assert!(!gate.lost());
            Ok(())
        })
    }
    #[test]
    fn source_close_is_latched() -> windows::core::Result<()> {
        let gate = Gate::new()?;
        gate.signal(Notice::Closed)?;
        assert_eq!(gate.wait(0)?, WAIT_OBJECT_0);
        gate.stop();
        gate.retire();
        assert!(gate.lost());
        Ok(())
    }

    #[test]
    fn frame_notices_coalesce_and_never_wake_a_retired_session() -> windows::core::Result<()> {
        let gate = Gate::new()?;
        gate.signal(Notice::Frame)?;
        gate.signal(Notice::Frame)?;
        assert_eq!(gate.wait(0)?, WAIT_OBJECT_0);
        assert_eq!(gate.wait(0)?, WAIT_TIMEOUT);
        assert!(!gate.lost());
        gate.stop();
        gate.retire();
        gate.signal(Notice::Frame)?;
        assert_eq!(gate.wait(0)?, WAIT_TIMEOUT);
        Ok(())
    }

    #[test]
    fn a_seen_but_queued_message_does_not_spin_the_media_owner() -> windows::core::Result<()> {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            System::Threading::GetCurrentThreadId,
            UI::WindowsAndMessaging::{
                MSG, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW, WM_APP,
            },
        };
        let gate = Gate::new()?;
        let mut msg = MSG::default();
        let id = WM_APP + 27;
        // SAFETY: create this test thread's queue, then post, inspect and
        // remove its own payload-free thread message. No HWND is targeted.
        unsafe {
            let _ = PeekMessageW(&mut msg, None, id, id, PM_NOREMOVE);
            PostThreadMessageW(GetCurrentThreadId(), id, WPARAM(0), LPARAM(0))?;
            assert_eq!(gate.wait(0)?, WAIT_EVENT(WAIT_OBJECT_0.0 + 1));
            assert!(PeekMessageW(&mut msg, None, id, id, PM_NOREMOVE).as_bool());
            assert_eq!(gate.wait(0)?, WAIT_TIMEOUT);
            assert!(PeekMessageW(&mut msg, None, id, id, PM_REMOVE).as_bool());
        }
        Ok(())
    }
}
