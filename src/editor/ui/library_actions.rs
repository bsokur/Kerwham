//! Native gallery actions on the owning window thread.
use super::*;
use windows::Win32::{
    System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    },
    UI::{Controls::EM_SETSEL, Input::KeyboardAndMouse::SetFocus, Shell::ShellExecuteW},
};

impl App {
    pub(super) fn open_folder(&self) -> Result<()> {
        let _pin = gallery::open_folder(&self.folder)?;
        let path = HSTRING::from(self.folder.as_path());
        // SAFETY: The owner and pinned, terminated local path outlive the call.
        // No arguments or command line. Balance each successful COM init on
        // this thread, including S_FALSE. ShellExecuteW returns only a status.
        let status = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?;
            let result = ShellExecuteW(
                Some(self.form.hwnd),
                w!("open"),
                &path,
                None,
                None,
                SW_SHOWNORMAL,
            );
            CoUninitialize();
            result
        };
        if status.0 as isize <= 32 {
            return Err(Error::Settings("Windows could not open the clips folder."));
        }
        Ok(())
    }
}

#[path = "../../desktop/choices.rs"]
pub(super) mod choices;

use choices::{Dropdown, Route};

impl form::Form {
    fn order_list(&self, active: usize) -> Result<Dropdown> {
        let labels = ORDER.map(|(_, _, label)| label);
        Dropdown::open(
            self.hwnd,
            self.child(SORT)?,
            &self.fonts,
            self.dpi,
            &labels,
            Some(active),
        )
    }

    pub(super) fn choose_order(&self, active: usize) -> Result<Option<usize>> {
        self.track_order(self.order_list(active)?)
    }

    fn track_order(&self, popup: Dropdown) -> Result<Option<usize>> {
        // Thumbnail polling resumes on the next ordinary timer tick. If a
        // search delay expires in this loop, apply it once after dismissal.
        let mut pending_search = false;
        let choice = popup.track(
            self.hwnd,
            || false,
            |msg, focused| {
                if msg.hwnd == self.hwnd {
                    match msg.message {
                        form::COMMAND | WM_CLOSE => return Ok(Route::Defer),
                        WM_TIMER if msg.wParam.0 == form::SEARCH_DELAY => {
                            // SAFETY: this timer belongs to the live owner window.
                            unsafe {
                                let _ = KillTimer(Some(self.hwnd), form::SEARCH_DELAY);
                            }
                            pending_search = true;
                            return Ok(Route::Handled);
                        }
                        _ => {}
                    }
                }
                if !focused {
                    return Ok(Route::Dismiss);
                }
                Ok(Route::Dispatch)
            },
        );
        drop(popup);
        if pending_search {
            // SAFETY: scalar command for the owner's outer dispatch loop.
            unsafe {
                PostMessageW(
                    Some(self.hwnd),
                    form::COMMAND,
                    WPARAM(usize::from(APPLY_QUERY)),
                    LPARAM(0),
                )?;
            }
        }
        choice
    }

    pub(super) fn query(&self) -> Result<String> {
        let edit = self.child(SEARCH)?;
        let mut text = [0u16; 129];
        // SAFETY: A live child copies at most 128 code units and a terminator
        // into this stack buffer. The returned count excludes the terminator.
        let count = unsafe { GetWindowTextW(edit, &mut text) };
        Ok(String::from_utf16_lossy(&text[..count as usize]))
    }

    pub(super) fn focus_search(&self) -> Result<()> {
        let edit = self.child(SEARCH)?;
        // SAFETY: The child belongs to this thread. EM_SETSEL takes scalar
        // positions only, with -1 indicating the end of the current text.
        unsafe {
            let _ = SetFocus(Some(edit));
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    fn post(hwnd: HWND, message: u32, value: usize, point: isize) -> Result<()> {
        // SAFETY: scalar test input to controls on this thread only.
        unsafe { PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(point))? };
        Ok(())
    }

    #[test]
    #[ignore = "native Gallery popup and queued input, no library scan or media"]
    fn gallery_sort_popup() -> Result<()> {
        let form = Form::new()?;
        form.switch(false)?;
        let button = form.child(SORT)?;
        // SAFETY: the disposable window is owned by this test thread.
        unsafe {
            let _ = ShowWindow(form.hwnd, SW_SHOW);
        }
        // Drain any initial WM_SIZE commands before opening the popup.
        post(form.hwnd, form::COMMAND, REFRESH.into(), 0)?;
        while form.next(None, None)? == Event::Command(VISIBILITY) {}

        let key = |list, key: VIRTUAL_KEY| post(list, WM_KEYDOWN, key.0.into(), 0);
        let menu = form.order_list(0)?;
        assert_eq!(menu.visible, ORDER.len() as i32);
        // SAFETY: our list is live and the query has only scalar arguments.
        let row = unsafe { SendMessageW(menu.list, LB_GETITEMHEIGHT, None, None).0 };
        assert_eq!(row, scale(choices::ROW, form.dpi) as isize);
        key(menu.list, VK_DOWN)?;
        key(menu.list, VK_RETURN)?;
        assert_eq!(form.track_order(menu)?, Some(1));
        // SAFETY: the form still owns the anchor after the list is destroyed.
        unsafe {
            assert_eq!(GetFocus(), button);
            assert_eq!(GetWindowLongPtrW(button, GWLP_USERDATA) & 4, 0);
            assert!(GetDlgItem(Some(form.hwnd), choices::ID.into()).is_err());
        }

        let menu = form.order_list(1)?;
        let point = ((row * 6 + row / 2) << 16) | 20;
        for message in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            post(menu.list, message, 0, point)?;
        }
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(form.track_order(menu)?, Some(6));

        let menu = form.order_list(6)?;
        post(form.hwnd, WM_TIMER, form::SEARCH_DELAY, 0)?;
        key(menu.list, VK_HOME)?;
        post(menu.list, WM_KEYDOWN, VK_RETURN.0.into(), 1 << 30)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(form.track_order(menu)?, None);
        post(button, WM_KEYDOWN, VK_RETURN.0.into(), 1 << 30)?;
        post(form.hwnd, form::COMMAND, REFRESH.into(), 0)?;
        assert_eq!(form.next(None, None)?, Event::Command(APPLY_QUERY));
        assert_eq!(form.next(None, None)?, Event::Command(REFRESH));

        let menu = form.order_list(6)?;
        post(form.hwnd, WM_LBUTTONDOWN, 0, 0)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(form.track_order(menu)?, None);
        let menu = form.order_list(6)?;
        post(form.hwnd, WM_CLOSE, 0, 0)?;
        assert_eq!(form.track_order(menu)?, None);
        assert_eq!(form.next(None, None)?, Event::Command(CLOSE));
        Ok(())
    }
}
