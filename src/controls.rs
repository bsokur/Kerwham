//! One hidden top-level notification window on the capture MTA. No hooks.
use crate::{Error, stop};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Error as Native, w},
};

const CLASS: windows::core::PCWSTR = w!("KerwhamReplayNotifications");
static STOP: AtomicBool = AtomicBool::new(false);
const SUSPEND: usize = 4; // PBT_APMSUSPEND

pub(crate) fn privacy(message: u32, parameter: usize) -> bool {
    match message {
        WM_WTSSESSION_CHANGE => matches!(
            parameter as u32,
            WTS_SESSION_LOCK | WTS_SESSION_LOGOFF | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT
        ),
        WM_POWERBROADCAST => parameter == SUSPEND,
        WM_CLOSE | WM_QUERYENDSESSION | WM_ENDSESSION => true,
        _ => false,
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // No references into session memory, allocation, panics or locks on reentry.
    if privacy(msg, wp.0) {
        STOP.store(true, Ordering::Release);
        return LRESULT(1);
    }
    // SAFETY: forward the original message on the window's thread.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Stop,
    Video,
    Audio,
}

// These are fixed WM_HOTKEY command IDs and individual registration bits.
const VIDEO: i32 = 1;
const AUDIO: i32 = 2;

fn register_keys(
    video: u8,
    audio: Option<u8>,
    mut register: impl FnMut(i32, u8) -> Result<(), Native>,
) -> (i32, Option<Error>) {
    let mut keys = 0;
    let mut failure = None;
    for (id, key) in [(VIDEO, Some(video)), (AUDIO, audio)] {
        if let Some(n) = key {
            match register(id, n) {
                Ok(()) => keys |= id,
                Err(e) if failure.is_none() => failure = Some(Error::Shortcut(n, e)),
                Err(_) => {}
            }
        }
    }
    (keys, failure)
}

pub(crate) struct Controls {
    instance: HINSTANCE,
    window: Option<HWND>,
    subscribed: bool,
    keys: i32,
    #[cfg(test)]
    pub(crate) message_time: std::cell::Cell<u32>,
}

impl Controls {
    pub(crate) fn open(video: u8, audio: Option<u8>) -> Result<Self, Error> {
        Self::listen(Some(video), audio)
    }

    pub(crate) fn notifications_only() -> Result<Self, Error> {
        Self::listen(None, None)
    }

    fn listen(video: Option<u8>, audio: Option<u8>) -> Result<Self, Error> {
        // SAFETY: the module handle is borrowed for the process lifetime.
        // The registered callback and class name are static. This thread owns
        // the hidden top-level window and reverses each successful step on Drop.
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let desc = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&desc) == 0 {
                return Err(Native::from_thread().into());
            }
            STOP.store(false, Ordering::Release);
            let mut owner = Self {
                instance,
                window: None,
                subscribed: false,
                keys: 0,
                #[cfg(test)]
                message_time: std::cell::Cell::new(0),
            };
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )?;
            owner.window = Some(window);
            WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION)?;
            owner.subscribed = true;
            if let Some(video) = video {
                owner.bind(video, audio)?;
            }
            Ok(owner)
        }
    }

    pub(crate) fn bind(&mut self, video: u8, audio: Option<u8>) -> Result<(), Error> {
        if self.keys != 0
            || ![Some(video), audio]
                .into_iter()
                .flatten()
                .all(|n| (1..=11).contains(&n))
        {
            return Err(Error::Usage);
        }
        // SAFETY: this owner thread holds the live notification HWND.
        // Each successful registration is retained until its matching Drop.
        let (keys, failure) = register_keys(video, audio, |id, n| unsafe {
            RegisterHotKey(
                self.window,
                id,
                MOD_NOREPEAT,
                u32::from(VK_F1.0) + u32::from(n) - 1,
            )
        });
        self.keys = keys;
        failure.map_or(Ok(()), Err)
    }

    pub(crate) fn shortcuts_enabled(&self) -> bool {
        self.keys != 0
    }

    pub(crate) fn discard_hotkeys(&self) {
        let mut msg = MSG::default();
        for n in 0..=16 {
            // SAFETY: only the notification window's queued shortcuts are
            // removed. WM_QUIT bypasses the filter and must still stop capture.
            if !unsafe { PeekMessageW(&mut msg, self.window, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }
                .as_bool()
            {
                return;
            }
            if msg.message == WM_QUIT || n == 16 {
                STOP.store(true, Ordering::Release);
                return;
            }
        }
    }

    pub(crate) fn stopped(&self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: pump queued privacy events first, including posted WTS
        // notifications. Sent power broadcasts run procedure during Peek.
        unsafe {
            for id in [
                WM_WTSSESSION_CHANGE,
                WM_POWERBROADCAST,
                WM_CLOSE,
                WM_QUERYENDSESSION,
                WM_ENDSESSION,
            ] {
                for n in 0..16 {
                    if !PeekMessageW(&mut msg, self.window, id, id, PM_REMOVE).as_bool() {
                        break;
                    }
                    if n == 15 || msg.message == WM_QUIT {
                        STOP.store(true, Ordering::Release);
                    } else {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        stop::cancelled() || STOP.load(Ordering::Acquire)
    }

    pub(crate) fn poll(&self) -> Option<Event> {
        if self.stopped() {
            return Some(Event::Stop);
        }
        let mut msg = MSG::default();
        // SAFETY: only consume this thread's messages on the owner. Bound
        // the dispatch burst so message traffic cannot starve media clocks.
        unsafe {
            for _ in 0..16 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT || stop::cancelled() || STOP.load(Ordering::Acquire) {
                    return Some(Event::Stop);
                }
                if Some(msg.hwnd) == self.window && msg.message == WM_HOTKEY {
                    #[cfg(test)]
                    self.message_time.set(msg.time);
                    return match msg.wParam.0 {
                        1 if self.keys & VIDEO != 0 => Some(Event::Video),
                        2 if self.keys & AUDIO != 0 => Some(Event::Audio),
                        _ => None,
                    };
                }
                DispatchMessageW(&msg);
                if STOP.load(Ordering::Acquire) {
                    return Some(Event::Stop);
                }
            }
        }
        None
    }

    #[cfg(test)]
    pub(crate) fn post_privacy_stop(&self, suspend: bool) -> Result<(), Error> {
        let (message, parameter) = if suspend {
            (WM_POWERBROADCAST, SUSPEND)
        } else {
            (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize)
        };
        // SAFETY: only the recorder's own live test window receives this
        // message. No broadcast, session lock or change to the power plan.
        unsafe { PostMessageW(self.window, message, WPARAM(parameter), LPARAM(0))? };
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn press(&self, audio: bool) -> Result<(), Error> {
        // SAFETY: test posts only to its own live window. No keyboard input.
        unsafe {
            PostMessageW(
                self.window,
                WM_HOTKEY,
                WPARAM(1 + usize::from(audio)),
                LPARAM(0),
            )?;
        }
        Ok(())
    }
}
impl Drop for Controls {
    fn drop(&mut self) {
        // SAFETY: each registration is exclusive to this instance. No window
        // callback holds Rust state. The class must outlive its window.
        unsafe {
            if let Some(hwnd) = self.window {
                for id in [VIDEO, AUDIO] {
                    if self.keys & id != 0 {
                        let _ = UnregisterHotKey(Some(hwnd), id);
                    }
                }
                if self.subscribed {
                    let _ = WTSUnRegisterSessionNotification(hwnd);
                }
                let _ = DestroyWindow(hwnd);
            }
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflict_preserves_the_other_command_id() {
        for failed in [VIDEO, AUDIO] {
            let mut attempts = Vec::new();
            let (keys, failure) = register_keys(8, Some(9), |id, n| {
                attempts.push((id, n));
                if id == failed {
                    Err(Native::empty())
                } else {
                    Ok(())
                }
            });
            assert_eq!(attempts, [(VIDEO, 8), (AUDIO, 9)]);
            assert_eq!(keys, (VIDEO | AUDIO) & !failed);
            assert!(matches!(failure, Some(Error::Shortcut(n,_)) if i32::from(n)==failed+7));
        }
    }
    #[test]
    fn lock_sleep_and_disconnect_outrank_saves() {
        for id in [
            WTS_SESSION_LOCK,
            WTS_SESSION_LOGOFF,
            WTS_REMOTE_DISCONNECT,
            WTS_CONSOLE_DISCONNECT,
        ] {
            assert!(privacy(WM_WTSSESSION_CHANGE, id as usize));
        }
        assert!(privacy(WM_POWERBROADCAST, SUSPEND));
        assert!(!privacy(WM_HOTKEY, 1));
    }

    #[test]
    #[ignore = "uses an interactive Windows notification window without shortcut registration"]
    fn notifications_alone_cannot_start_a_save() -> Result<(), Error> {
        let c = Controls::notifications_only()?;
        for audio in [false, true] {
            c.press(audio)?;
            assert_eq!(c.poll(), None);
        }
        Ok(())
    }

    #[test]
    #[ignore = "temporarily registers F8 and F9 on an interactive desktop"]
    fn bindings_fail_closed_and_release() -> Result<(), Error> {
        assert!(matches!(
            Controls::open(8, Some(8)),
            Err(Error::Shortcut(8, _))
        ));
        let c = Controls::open(8, Some(9))?;
        c.press(true)?;
        c.press(false)?;
        c.discard_hotkeys();
        assert_eq!(c.poll(), None);
        c.press(false)?;
        c.press(true)?;
        assert_eq!(c.poll(), Some(Event::Video));
        assert_eq!(c.poll(), Some(Event::Audio));
        c.press(false)?;
        // SAFETY: send a simulated lock only to the test notification window.
        unsafe {
            PostMessageW(
                c.window,
                WM_WTSSESSION_CHANGE,
                WPARAM(WTS_SESSION_UNLOCK as usize),
                LPARAM(0),
            )?;
            PostMessageW(
                c.window,
                WM_WTSSESSION_CHANGE,
                WPARAM(WTS_SESSION_LOCK as usize),
                LPARAM(0),
            )?;
        }
        assert_eq!(c.poll(), Some(Event::Stop));
        Ok(())
    }
}
