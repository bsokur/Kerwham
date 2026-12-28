//! Dialog-specific events while the shared choice control is open.
use super::*;
use choices::{Dropdown, Route};

impl App {
    pub(in crate::desktop) fn pick(
        &mut self,
        id: u16,
        labels: &[String],
        current: Option<usize>,
    ) -> Result<Option<usize>, Error> {
        if labels.is_empty() {
            return Ok(None);
        }
        let popup = self.form.dropdown(id, labels, current)?;
        popup.track_settings(self)
    }
}

impl Form {
    fn dropdown(
        &self,
        id: u16,
        labels: &[String],
        current: Option<usize>,
    ) -> Result<Dropdown, Error> {
        Dropdown::open(
            self.hwnd,
            self.control(id)?,
            &self.fonts,
            self.dpi,
            labels,
            current,
        )
    }
}

impl Dropdown {
    fn track_settings(&self, app: &mut App) -> Result<Option<usize>, Error> {
        let owner = app.form.hwnd;
        self.track(
            owner,
            || SUSPENDED.get(),
            |msg, focused| {
                // The watcher coalesces discovery until we handle this hint or suspend.
                if msg.hwnd == owner && msg.message == INSPECT {
                    INSPECTION.set(true);
                    return Ok(Route::Handled);
                }
                if msg.hwnd == owner
                    && matches!(msg.message, COMMAND | REOPEN | RESTORE | POPUP | CHECK_TRAY)
                {
                    return Ok(Route::Defer);
                }
                if !focused {
                    return Ok(Route::Dismiss);
                }
                if msg.hwnd == owner && msg.message == WM_TIMER && msg.wParam.0 == 1 {
                    // A pending edit can itself open a list on worker shutdown.
                    if app.after_stop.is_some() {
                        return Ok(Route::Defer);
                    }
                    app.tick()?;
                    return Ok(Route::Handled);
                }
                if msg.hwnd == self.list
                    && msg.message == WM_KEYDOWN
                    && msg.wParam.0 == usize::from(VK_Q.0)
                {
                    // SAFETY: query this queue's key state and post only a scalar
                    // command to the still-live form on the same STA.
                    unsafe {
                        if GetKeyState(i32::from(VK_CONTROL.0)) < 0 {
                            PostMessageW(
                                Some(owner),
                                COMMAND,
                                WPARAM(usize::from(QUIT)),
                                LPARAM(0),
                            )?;
                            return Ok(Route::Dismiss);
                        }
                    }
                }
                Ok(Route::Dispatch)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(hwnd: HWND, msg: u32, value: usize, point: isize) -> Result<(), Error> {
        // SAFETY: scalar input to our own disposable test controls only.
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(value), LPARAM(point))? };
        Ok(())
    }

    fn key(list: HWND, vk: VIRTUAL_KEY) -> Result<(), Error> {
        post(list, WM_KEYDOWN, usize::from(vk.0), 0)
    }

    #[test]
    #[ignore = "private Settings form and queued input, no game or input devices"]
    fn held_keys_do_not_confirm_or_reopen_and_discovery_survives_dismissal() -> Result<(), Error> {
        let (_sta, root, mut app) = crate::desktop::tests::fixture()?;
        crate::desktop::tests::click(&mut app, ADVANCED)?;
        let (labels, _) = video_choices(BITRATE, Quality::Standard);
        let repeat = |hwnd, vk: VIRTUAL_KEY| post(hwnd, WM_KEYDOWN, usize::from(vk.0), 1 << 30);
        for vk in [VK_RETURN, VK_SPACE] {
            let menu = app.form.dropdown(BITRATE, &labels, Some(0))?;
            post(app.form.hwnd, INSPECT, 0, 0)?;
            key(menu.list, VK_DOWN)?;
            repeat(menu.list, vk)?;
            key(menu.list, VK_ESCAPE)?;
            assert_eq!(menu.track_settings(&mut app)?, None);
            let button = menu.anchor;
            drop(menu);
            assert!(matches!(app.form.next()?, Action::Inspect));
            repeat(button, vk)?;
            post(app.form.hwnd, COMMAND, usize::from(ADVANCED), 0)?;
            assert!(matches!(app.form.next()?, Action::Command(ADVANCED)));
        }
        drop(app);
        std::fs::remove_dir(root)?;
        Ok(())
    }

    #[test]
    #[ignore = "native Settings listbox with a disposable profile"]
    fn keyboard_pointer_scroll_and_dismissal() -> Result<(), Error> {
        let (_sta, root, mut app) = crate::desktop::tests::fixture()?;
        crate::desktop::tests::click(&mut app, ADVANCED)?;
        let (labels, _) = video_choices(BITRATE, Quality::Standard);
        let open = |app: &App, current| app.form.dropdown(BITRATE, &labels, Some(current));
        let menu = open(&app, 0)?;
        key(menu.list, VK_DOWN)?;
        key(menu.list, VK_RETURN)?;
        assert_eq!(menu.track_settings(&mut app)?, Some(1));
        drop(menu);
        // SAFETY: the parent still owns the anchor after closing the list.
        assert_eq!(unsafe { GetFocus() }, app.form.control(BITRATE)?);

        let menu = open(&app, labels.len() - 1)?;
        assert_eq!(menu.top() + menu.visible, menu.count);
        key(menu.list, VK_HOME)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(menu.track_settings(&mut app)?, None);
        drop(menu);

        let menu = open(&app, 0)?;
        let wheel = usize::from((-120i16) as u16) << 16;
        post(menu.list, WM_MOUSEWHEEL, wheel, 0)?;
        key(menu.list, VK_RETURN)?;
        assert_eq!(menu.track_settings(&mut app)?, Some(3));
        drop(menu);

        let menu = open(&app, 0)?;
        let point = |x: i32, y: i32| ((y as isize) << 16) | x as isize;
        let bar = menu.panel.right - scale(6, menu.dpi);
        let end = point(bar, menu.panel.bottom - 2);
        post(
            menu.list,
            WM_LBUTTONDOWN,
            0,
            point(bar, scale(11, menu.dpi)),
        )?;
        post(menu.list, WM_MOUSEMOVE, 0, end)?;
        post(menu.list, WM_LBUTTONUP, 0, end)?;
        post(menu.list, WM_LBUTTONDOWN, 0, point(24, 12))?;
        post(menu.list, WM_LBUTTONUP, 0, point(24, 12))?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(
            menu.track_settings(&mut app)?,
            Some((menu.count - menu.visible) as usize)
        );
        drop(menu);

        let menu = open(&app, 0)?;
        post(app.form.hwnd, WM_LBUTTONDOWN, 0, 0)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(menu.track_settings(&mut app)?, None);
        drop(menu);
        let menu = open(&app, 0)?;
        key(menu.list, VK_TAB)?;
        assert_eq!(menu.track_settings(&mut app)?, None);
        drop(menu);
        post(app.form.hwnd, COMMAND, usize::from(ADVANCED), 0)?;
        assert!(matches!(app.form.next()?, Action::Command(ADVANCED)));
        // SAFETY: both controls are owned by this fixture's live form.
        unsafe {
            let anchor = app.form.control(BITRATE)?;
            assert_eq!(
                GetFocus(),
                GetNextDlgTabItem(app.form.hwnd, Some(anchor), false)?
            );
        }

        let long = format!("{}\\example.exe", "game\\".repeat(540));
        let menu = app.form.dropdown(BITRATE, &[long], None)?;
        assert!(menu.panel.right < scale(WIDTH, menu.dpi));
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(menu.track_settings(&mut app)?, None);
        drop(menu);
        assert_eq!(app.draft.quality, Quality::Standard);
        drop(app);
        std::fs::remove_dir(root)?;
        Ok(())
    }
}
