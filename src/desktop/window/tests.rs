//! A hidden Settings window, no tray icon, media or user preferences.
use super::*;

#[test]
fn activation_age_survives_message_time_rollover() {
    let wrap = 1_u64 << 32;
    assert!(queued_at_or_before(u32::MAX - 2, wrap - 1, wrap + 3));
    assert!(queued_at_or_before(u32::MAX, wrap - 1, wrap + 3));
    assert!(!queued_at_or_before(0, wrap - 1, wrap + 3));
    assert!(queued_at_or_before(u32::MAX, wrap + 1, wrap + 4));
    assert!(!queued_at_or_before(3, wrap + 1, wrap + 4));
    assert!(!queued_at_or_before(1, 1, wrap + 2));
}

fn click(form: &Form, id: u16) -> Result<(), Error> {
    let button = form.control(id)?;
    // SAFETY: deliver BN_CLICKED to the fixture's owner with its own child.
    unsafe {
        SendMessageW(
            form.hwnd,
            WM_COMMAND,
            Some(WPARAM(id.into())),
            Some(LPARAM(button.0 as isize)),
        );
    }
    Ok(())
}

#[test]
#[ignore = "hidden Settings form and local button notifications"]
fn queued_replay_click_cannot_save_all_settings() -> Result<(), Error> {
    let form = Form::new()?;
    form.timer(true)?;
    form.apply_mode(true)?;
    click(&form, APPLY)?;
    form.apply_mode(false)?;
    click(&form, RECORDING)?;
    click(&form, APPLY)?;
    assert!(matches!(form.next()?, Action::Command(RECORDING)));
    assert!(matches!(form.next()?, Action::Command(APPLY)));
    Ok(())
}

#[test]
#[ignore = "hidden native Settings form, synthetic lock and suspend signals"]
fn privacy_stop_invalidates_pending_capture_commands_but_keeps_quit() -> Result<(), Error> {
    let form = Form::new()?;
    form.timer(true)?;
    for (message, value) in [
        (WM_POWERBROADCAST, 4), // PBT_APMSUSPEND
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOGOFF),
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_DISCONNECT),
        (WM_WTSSESSION_CHANGE, WTS_REMOTE_DISCONNECT),
    ] {
        // A queued Pause automatic detection must never become Resume
        // just because the lock stopped the watcher before dispatch.
        for id in [RESUME, START, VIDEO, AUDIO] {
            click(&form, id)?;
        }
        // SAFETY: all messages are local to our hidden window. No actual
        // session, display or power state is changed. Quit bounds the wait.
        unsafe {
            SendMessageW(form.hwnd, INSPECT, None, None);
            SendMessageW(form.hwnd, message, Some(WPARAM(value as usize)), None);
            PostMessageW(Some(form.hwnd), COMMAND, WPARAM(QUIT.into()), LPARAM(0))?;
        }
        assert!(!form.command_allowed(RESUME, None));
        assert!(form.command_allowed(QUIT, None));
        assert!(matches!(form.next()?, Action::Suspend));
        assert!(matches!(form.next()?, Action::Command(QUIT)));
        click(&form, RESUME)?;
        assert!(matches!(form.next()?, Action::Command(RESUME)));
    }
    Ok(())
}

#[test]
#[ignore = "hidden form, queued native input and a synthetic lock notification"]
fn lock_discards_input_waiting_for_button_dispatch() -> Result<(), Error> {
    let form = Form::new()?;
    let resume = form.control(RESUME)?;
    let start = form.control(START)?;
    // SAFETY: send only scalar messages to this thread's hidden test form
    // and its two buttons. No system input or actual lock is generated.
    unsafe {
        PostMessageW(
            Some(resume),
            WM_KEYDOWN,
            WPARAM(VK_RETURN.0.into()),
            LPARAM(0),
        )?;
        PostMessageW(Some(start), BM_CLICK, WPARAM(0), LPARAM(0))?;
        SendMessageW(
            form.hwnd,
            WM_WTSSESSION_CHANGE,
            Some(WPARAM(WTS_SESSION_LOCK as usize)),
            None,
        );
        PostMessageW(Some(form.hwnd), REOPEN, WPARAM(0), LPARAM(0))?;
    }
    assert!(matches!(form.next()?, Action::Suspend));
    assert!(matches!(form.next()?, Action::Show));
    // A deferred native click would now be in front of this new Enter.
    std::thread::sleep(std::time::Duration::from_millis(50));
    // SAFETY: the same STA still owns the two windows. REOPEN bounds the wait.
    unsafe {
        PostMessageW(
            Some(resume),
            WM_KEYDOWN,
            WPARAM(VK_RETURN.0.into()),
            LPARAM(0),
        )?;
        PostMessageW(Some(form.hwnd), REOPEN, WPARAM(0), LPARAM(0))?;
    }
    assert!(matches!(form.next()?, Action::Command(RESUME)));
    assert!(matches!(form.next()?, Action::Show));
    Ok(())
}

#[test]
#[ignore = "hidden native Settings form, posted lock behind a pending command"]
fn posted_lock_precedes_queued_discovery_resume_and_save() -> Result<(), Error> {
    let form = Form::new()?;
    form.timer(true)?;
    for hint in [Some((INSPECT, 0)), Some((WM_TIMER, 3)), None] {
        if let Some((message, value)) = hint {
            // SAFETY: queue scalar hints for this test's own hidden window.
            unsafe {
                PostMessageW(Some(form.hwnd), message, WPARAM(value), LPARAM(0))?;
            }
        }
        click(&form, RESUME)?;
        click(&form, AUDIO)?;
        // SAFETY: test notifications only. No broadcast or actual lock.
        unsafe {
            for value in [WTS_SESSION_UNLOCK, WTS_SESSION_LOCK] {
                PostMessageW(
                    Some(form.hwnd),
                    WM_WTSSESSION_CHANGE,
                    WPARAM(value as usize),
                    LPARAM(0),
                )?;
            }
            PostMessageW(Some(form.hwnd), REOPEN, WPARAM(0), LPARAM(0))?;
        }
        assert!(matches!(form.next()?, Action::Suspend));
        assert!(matches!(form.next()?, Action::Show));
    }
    click(&form, VIDEO)?;
    // SAFETY: WM_QUIT belongs only to this test thread. The privacy
    // check's filtered peek must leave it for the outer pump.
    unsafe { PostQuitMessage(0) };
    assert!(matches!(form.next()?, Action::Quit));
    Ok(())
}

#[test]
#[ignore = "hidden native Settings form, synthetic Explorer restart"]
fn a_modal_dispatch_cannot_swallow_tray_restoration() -> Result<(), Error> {
    let form = Form::new()?;
    form.timer(true)?;
    let restart = EXPLORER.get();
    assert!(restart >= 0xc000);
    // SAFETY: simulate a nested system dialog dispatching the pending
    // messages of this window only. No broadcast, shell access or input.
    unsafe {
        for _ in 0..2 {
            SendMessageW(form.hwnd, restart, None, None);
        }
        let mut msg = MSG::default();
        for _ in 0..16 {
            if !PeekMessageW(&mut msg, Some(form.hwnd), 0, 0, PM_REMOVE).as_bool() {
                break;
            }
            DispatchMessageW(&msg);
        }
        PostMessageW(Some(form.hwnd), REOPEN, WPARAM(0), LPARAM(0))?;
    }
    assert!(matches!(form.next()?, Action::Restore));
    assert!(matches!(form.next()?, Action::Show));
    Ok(())
}
