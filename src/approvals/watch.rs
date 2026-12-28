//! Out-of-context window visibility and optional foreground hints on the form STA.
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
    show: HWINEVENTHOOK,
    foreground: Option<HWINEVENTHOOK>,
    form: HWND,
    message: u32,
    pending: bool,
}

thread_local! {
    // WinEvent delivers out-of-context notifications only on the installing
    // thread. No callback borrows application state or owns the form.
    static TARGET: Cell<Option<Target>> = const { Cell::new(None) };
}

unsafe extern "system" fn hint(
    hook: HWINEVENTHOOK,
    event: u32,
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
                && !target.pending
                && ((event == EVENT_OBJECT_SHOW && hook == target.show)
                    || (event == EVENT_SYSTEM_FOREGROUND && target.foreground == Some(hook)))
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

pub(crate) struct Watch {
    show: HWINEVENTHOOK,
    foreground: Option<HWINEVENTHOOK>,
}

fn subscribe(event: u32) -> Result<HWINEVENTHOOK, Error> {
    // SAFETY: the callback has process lifetime. Each hook subscribes to one
    // event out of context. The installing STA transfers ownership to Watch.
    let hook = unsafe {
        SetWinEventHook(
            event,
            event,
            None,
            Some(hint),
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
    Ok(hook)
}

impl Watch {
    pub(crate) fn new(form: HWND, message: u32) -> Result<Self, Error> {
        Self::install(form, message, false)
    }

    pub(crate) fn detected(form: HWND, message: u32) -> Result<Self, Error> {
        Self::install(form, message, true)
    }

    fn install(form: HWND, message: u32, foreground: bool) -> Result<Self, Error> {
        if TARGET.get().is_some() || form.is_invalid() || message < WM_APP {
            return Err(Error::Identity);
        }
        // Guard the first hook before attempting the second. Publish a
        // single coalescing target only when every required hook is live.
        let mut watcher = Self {
            show: subscribe(EVENT_OBJECT_SHOW)?,
            foreground: None,
        };
        if foreground {
            watcher.foreground = Some(subscribe(EVENT_SYSTEM_FOREGROUND)?);
        }
        TARGET.set(Some(Target {
            show: watcher.show,
            foreground: watcher.foreground,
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
            && target.show == self.show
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
        unsafe {
            if let Some(foreground) = self.foreground {
                let _ = UnhookWinEvent(foreground);
            }
            let _ = UnhookWinEvent(self.show);
        }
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

    fn host() -> Result<Host, Error> {
        // SAFETY: predefined window class, static name, no user data.
        Ok(Host(unsafe {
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
        }))
    }

    const MESSAGE: u32 = WM_APP + 90;

    fn pop(host: &Host) -> bool {
        // SAFETY: retrieve only our scalar test notification. No dispatch.
        unsafe {
            PeekMessageW(
                &mut MSG::default(),
                Some(host.0),
                MESSAGE,
                MESSAGE,
                PM_REMOVE,
            )
            .as_bool()
        }
    }

    #[test]
    fn visibility_notifications_coalesce_and_late_events_have_no_target() -> Result<(), Error> {
        let host = host()?;
        let watch = Watch::new(host.0, MESSAGE)?;
        assert!(watch.foreground.is_none());
        let hook = watch.show;
        // SAFETY: native callback uses only handle comparisons. After drop
        // the stale hook token no longer has a corresponding message target.
        let notify = || unsafe { hint(hook, EVENT_OBJECT_SHOW, host.0, 0, 0, 0, 0) };
        assert!(pop(&host));
        notify();
        assert!(!pop(&host));
        watch.acknowledge();
        notify();
        notify();
        assert!(pop(&host));
        assert!(!pop(&host));
        drop(watch);
        notify();
        assert!(!pop(&host));
        Ok(())
    }

    #[test]
    fn detected_games_share_one_wakeup_across_show_and_focus_events() -> Result<(), Error> {
        let host = host()?;
        let watch = Watch::detected(host.0, MESSAGE)?;
        let foreground = watch.foreground.ok_or(Error::Identity)?;
        let show = watch.show;
        assert!(Watch::new(host.0, MESSAGE).is_err());
        // SAFETY: only the test host and copied hook tokens are passed back
        // to our own callback. The test never changes the foreground window.
        let notify = |hook, event| unsafe { hint(hook, event, host.0, 0, 0, 0, 0) };
        notify(foreground, EVENT_SYSTEM_FOREGROUND);
        assert!(pop(&host));
        assert!(!pop(&host));
        watch.acknowledge();
        notify(show, EVENT_SYSTEM_FOREGROUND);
        assert!(!TARGET.get().ok_or(Error::Identity)?.pending);
        notify(foreground, EVENT_SYSTEM_FOREGROUND);
        assert!(TARGET.get().ok_or(Error::Identity)?.pending);
        notify(show, EVENT_OBJECT_SHOW);
        assert!(pop(&host));
        assert!(!pop(&host));
        watch.acknowledge();
        notify(show, EVENT_OBJECT_SHOW);
        assert!(pop(&host));
        drop(watch);
        notify(show, EVENT_OBJECT_SHOW);
        notify(foreground, EVENT_SYSTEM_FOREGROUND);
        assert!(!pop(&host));
        Ok(())
    }
}
