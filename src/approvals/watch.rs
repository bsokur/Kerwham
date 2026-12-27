//! Notification-only, out-of-context window visibility events on the form STA.
use crate::Error;
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        System::{RemoteDesktop::*, StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PWSTR},
};

/// Require the thread's desktop to receive input and WTS to explicitly report
/// an active, unlocked session. Access failures never imply permission.
pub(crate) fn unlocked() -> bool {
    let mut input = BOOL::default();
    let mut data = PWSTR::null();
    let mut bytes = 0;
    // SAFETY: GetThreadDesktop lends our current desktop. UOI_IO writes one
    // BOOL and never changes the desktop. The session query returns an owned
    // WTS buffer which is read only under its size and level contract and
    // released with WTSFreeMemory. No user or domain text leaves this call.
    unsafe {
        let Ok(desktop) = GetThreadDesktop(GetCurrentThreadId()) else {
            return false;
        };
        if GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_IO,
            Some((&raw mut input).cast()),
            size_of::<BOOL>() as u32,
            None,
        )
        .is_err()
            || !input.as_bool()
        {
            return false;
        }
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        )
        .is_err()
            || data.is_null()
        {
            return false;
        }
        let ok = if bytes as usize >= size_of::<WTSINFOEXW>() {
            let info = &*data.0.cast::<WTSINFOEXW>();
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionState == WTSActive
                && info.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
        } else {
            false
        };
        WTSFreeMemory(data.0.cast());
        ok
    }
}

#[derive(Clone, Copy)]
struct Target {
    hook: HWINEVENTHOOK,
    form: HWND,
    message: u32,
    pending: bool,
}

thread_local! {
    // WinEvent delivers out-of-context notifications only on the installing
    // thread. No callback borrows application state or owns the form.
    static TARGET: Cell<Option<Target>> = const { Cell::new(None) };
}

unsafe extern "system" fn shown(
    hook: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    let _ = std::panic::catch_unwind(|| {
        if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
            return;
        }
        // SAFETY: borrowed event HWND checked by USER32. Inspect no title,
        // keyboard or client data. Queue at most one pointer-free wakeup.
        if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
            return;
        }
        let _ = TARGET.try_with(|slot| {
            if let Some(mut target) = slot.get()
                && target.hook == hook
                && !target.pending
            {
                target.pending = true;
                slot.set(Some(target));
                // SAFETY: this STA registered its own target. The message is
                // a hint only. The recipient must revalidate every candidate.
                if unsafe { PostMessageW(Some(target.form), target.message, WPARAM(0), LPARAM(0)) }
                    .is_err()
                {
                    target.pending = false;
                    slot.set(Some(target));
                }
            }
        });
    });
}

pub(crate) struct Watch(HWINEVENTHOOK);

impl Watch {
    pub(crate) fn new(form: HWND, message: u32) -> Result<Self, Error> {
        if TARGET.get().is_some() || form.is_invalid() || message < WM_APP {
            return Err(Error::Identity);
        }
        // SAFETY: callback has process lifetime. OUTOFCONTEXT installs no
        // code in another process. This STA exclusively owns the returned hook.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                None,
                Some(shown),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            return Err(Error::Settings(
                "Automatic detection unavailable. Choose a window manually.",
            ));
        }
        let watcher = Self(hook);
        TARGET.set(Some(Target {
            hook,
            form,
            message,
            pending: true,
        }));
        // SAFETY: scalar-only initial wakeup for already-visible windows.
        unsafe {
            PostMessageW(Some(form), message, WPARAM(0), LPARAM(0))?;
        }
        Ok(watcher)
    }

    pub(crate) fn acknowledge(&self) {
        if let Some(mut target) = TARGET.get()
            && target.hook == self.0
        {
            target.pending = false;
            TARGET.set(Some(target));
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        TARGET.set(None);
        // SAFETY: called once by the owner on the installing thread. Delayed
        // events no longer have a target, even if native removal fails.
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;

    struct Host(HWND);
    impl Drop for Host {
        fn drop(&mut self) {
            // SAFETY: test-owned invisible top-level HWND on this thread.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn visibility_notifications_coalesce_and_late_events_have_no_target() -> Result<(), Error> {
        // SAFETY: predefined window class, static name, no user data.
        let host = Host(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )?
        });
        let message = WM_APP + 90;
        let watch = Watch::new(host.0, message)?;
        let hook = watch.0;
        let pop = || {
            // SAFETY: retrieve only our scalar test notification. No dispatch.
            unsafe {
                PeekMessageW(
                    &mut MSG::default(),
                    Some(host.0),
                    message,
                    message,
                    PM_REMOVE,
                )
                .as_bool()
            }
        };
        // SAFETY: native callback uses only handle comparisons. After drop
        // the stale hook token no longer has a corresponding message target.
        let notify = || unsafe { shown(hook, EVENT_OBJECT_SHOW, host.0, 0, 0, 0, 0) };
        assert!(pop());
        notify();
        assert!(!pop());
        watch.acknowledge();
        notify();
        notify();
        assert!(pop());
        assert!(!pop());
        drop(watch);
        notify();
        assert!(!pop());
        Ok(())
    }
}
