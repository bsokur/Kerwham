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

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: The unattached popup is owned here and modal tracking has
        // ended. This also handles errors while building the menu.
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

impl form::Form {
    pub(super) fn choose_order(&self, active: usize) -> Result<Option<usize>> {
        let button = self.child(SORT)?;
        let mut bounds = RECT::default();
        // SAFETY: The window thread owns both HWNDs throughout modal tracking.
        // AppendMenuW copies each label. The procedure posts close requests,
        // and TPM_NONOTIFY keeps selection dispatch outside this modal loop.
        let choice = unsafe {
            GetWindowRect(button, &mut bounds)?;
            let menu = Popup(CreatePopupMenu()?);
            for (i, &(_, _, label)) in ORDER.iter().enumerate() {
                if i > 0 && i.is_multiple_of(2) {
                    AppendMenuW(menu.0, MF_SEPARATOR, 0, None)?;
                }
                let mark = if i == active {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
                AppendMenuW(menu.0, MF_STRING | mark, i + 1, &HSTRING::from(label))?;
            }
            TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
                bounds.right,
                bounds.bottom,
                None,
                self.hwnd,
                None,
            )
            .0
        };
        // IDs start at one. Zero indicates dismissal.
        Ok((1..=ORDER.len() as i32)
            .contains(&choice)
            .then(|| choice as usize - 1))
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
