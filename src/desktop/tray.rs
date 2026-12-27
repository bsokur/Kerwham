//! One notification icon on the UI thread. Keep its owner window alive until
//! Drop. Version 4 sends the event in LOWORD(lParam) and ID in HIWORD(lParam).
//! Handle NIN_SELECT, NIN_KEYSELECT (NIN_SELECT | NINF_KEY) and WM_CONTEXTMENU
//! in the owner. Call restore after Explorer broadcasts TaskbarCreated.
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, POINT, WPARAM},
        UI::{
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{Error, HSTRING, Result},
};

pub(super) const CALLBACK: u32 = WM_APP + 10;
const ID: u32 = 1;

fn tooltip(text: &str) -> [u16; 128] {
    let mut tip = [0; 128];
    let mut end = 0;
    for c in text.chars() {
        if c == '\0' || end + c.len_utf16() >= tip.len() {
            break;
        }
        end += c.encode_utf16(&mut tip[end..]).len();
    }
    tip
}

// Pixel-aligned mint K on a clipped charcoal tile. Transparent corners
// have zero color as well as alpha. The AND mask uses word-aligned rows.
const MINT: u32 = 0xff58_f5b5;
const CHARCOAL: u32 = 0xff15_171c;

fn bitmap(metric: i32) -> (usize, [u8; 128], [u32; 1024]) {
    let side: usize = match metric {
        ..=17 => 16,
        18..=21 => 20,
        22..=27 => 24,
        _ => 32,
    };
    let mut mask = [0; 128];
    let mut color = [0; 1024];
    let stride = side.div_ceil(16) * 2;
    let stem = side / 5;
    let joint = side / 2;
    for y in 0..side {
        let edge = y.min(side - 1 - y);
        for x in 0..side {
            if x.min(side - 1 - x) + edge < side / 6 {
                mask[y * stride + x / 8] |= 0x80 >> (x % 8);
                continue;
            }
            let diagonal = joint + joint / 2 - edge;
            let ink = edge >= stem
                && ((stem..2 * stem).contains(&x) || (diagonal..diagonal + stem).contains(&x));
            color[y * side + x] = if ink { MINT } else { CHARCOAL };
        }
    }
    (side, mask, color)
}

pub(super) struct Tray {
    data: NOTIFYICONDATAW,
    registered: bool,
}

impl Tray {
    pub(super) fn new(hwnd: HWND, tip: &str) -> Result<Self> {
        // SAFETY: the caller owns this live window on the UI thread.
        let metric = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd)) };
        let (side, mask, color) = bitmap(metric);
        // SAFETY: side is 16, 20, 24 or 32. CreateIcon copies one 1-bit
        // mask and one tightly packed BGRA image before returning. This
        // non-shared icon belongs to Tray even if Shell registration fails.
        let icon = unsafe {
            CreateIcon(
                None,
                side as i32,
                side as i32,
                1,
                32,
                mask.as_ptr(),
                color.as_ptr().cast(),
            )?
        };
        let mut tray = Self {
            registered: false,
            data: NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: ID,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                uCallbackMessage: CALLBACK,
                hIcon: icon,
                szTip: tooltip(tip),
                Anonymous: NOTIFYICONDATAW_0 {
                    uVersion: NOTIFYICON_VERSION_4,
                },
                ..Default::default()
            },
        };
        tray.restore()?;
        Ok(tray)
    }

    /// Borrowed until Tray is dropped. Do not destroy the returned handle.
    pub(super) fn icon(&self) -> HICON {
        self.data.hIcon
    }

    fn notify(&self, op: NOTIFY_ICON_MESSAGE) -> bool {
        // SAFETY: synchronous call with the initialized descriptor, live
        // window and owned icon. No Rust pointer is placed in a message.
        unsafe { Shell_NotifyIconW(op, &self.data).as_bool() }
    }

    pub(super) fn available(&self) -> bool {
        self.registered
    }

    pub(super) fn restore(&mut self) -> Result<()> {
        self.registered = false;
        // Explorer can also broadcast TaskbarCreated with the icon still
        // present. In that case refresh the existing registration in place.
        if !self.notify(NIM_ADD) && !self.notify(NIM_MODIFY) {
            return Err(Error::new(
                E_FAIL,
                "Could not register the Kerwham tray icon",
            ));
        }
        if !self.notify(NIM_SETVERSION) {
            self.notify(NIM_DELETE);
            return Err(Error::new(
                E_FAIL,
                "Could not enable tray keyboard controls",
            ));
        }
        self.registered = true;
        Ok(())
    }

    /// A failed or suppressed shell notification never changes publication.
    /// The settings window retains the text independently of Explorer.
    pub(super) fn notice(&self, message: &str) {
        let mut info = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.data.hWnd,
            uID: ID,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO | NIIF_NOSOUND,
            ..Default::default()
        };
        for (slot, unit) in info.szInfoTitle.iter_mut().zip("Kerwham".encode_utf16()) {
            *slot = unit;
        }
        info.szInfo[..128].copy_from_slice(&tooltip(message));
        // SAFETY: the message and owned HWND stay valid during this copy.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &info);
        }
    }

    pub(super) fn update(&mut self, tip: &str) -> Result<()> {
        let text = tooltip(tip);
        if self.registered && self.data.szTip == text {
            return Ok(());
        }
        self.data.szTip = text;
        if self.registered {
            // A status change does not require Explorer to copy the icon.
            let flags = self.data.uFlags;
            self.data.uFlags = NIF_TIP | NIF_SHOWTIP;
            let changed = self.notify(NIM_MODIFY);
            self.data.uFlags = flags;
            if changed {
                return Ok(());
            }
        }
        self.restore()
    }

    /// TrackPopupMenu pumps messages. The owner must permit reentry and
    /// defer window destruction until this call returns.
    pub(super) fn menu(&self, entries: &[(u16, &str, bool)]) -> Result<Option<u16>> {
        let hwnd = self.data.hWnd;
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: hwnd,
            uID: ID,
            ..Default::default()
        };
        // SAFETY: this UI thread owns the popup through the entire modal
        // loop. AppendMenuW copies each label before its HSTRING drops.
        // The shell reads the stack identifier only during the query.
        unsafe {
            let menu = Popup(CreatePopupMenu()?);
            for &(command, label, enabled) in entries {
                if (command, label, enabled) == (0, "", false) {
                    AppendMenuW(menu.0, MF_SEPARATOR, 0, None)?;
                } else {
                    if command == 0 || label.contains('\0') {
                        return Err(E_INVALIDARG.into());
                    }
                    let flags = if enabled { MF_ENABLED } else { MF_GRAYED };
                    AppendMenuW(
                        menu.0,
                        flags | MF_STRING,
                        usize::from(command),
                        &HSTRING::from(label),
                    )?;
                }
            }
            // Keyboard invocation must not depend on the last mouse position.
            let mut anchor = POINT::default();
            if let Ok(rect) = Shell_NotifyIconGetRect(&id) {
                anchor.x = rect.left.midpoint(rect.right);
                anchor.y = rect.top;
            } else {
                GetCursorPos(&mut anchor)?;
            }
            let _ = SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_CENTERALIGN | TPM_BOTTOMALIGN,
                anchor.x,
                anchor.y,
                None,
                hwnd,
                None,
            )
            .0;
            // Let a dismissed popup close on an outside click next time too.
            PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0))?;
            self.notify(NIM_SETFOCUS);
            if command == 0 {
                return Ok(None);
            }
            Ok(Some(
                u16::try_from(command).map_err(|_| Error::from(E_INVALIDARG))?,
            ))
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.notify(NIM_DELETE);
        // SAFETY: CreateIcon returned the sole private handle. No new
        // notifications can be requested through this owner after Drop.
        unsafe {
            let _ = DestroyIcon(self.data.hIcon);
        }
    }
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: the private popup was never attached to a window and
        // the UI thread has finished tracking it, including on errors.
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_retains_only_complete_characters_and_a_terminator() {
        let exact = format!("{}🎮", "x".repeat(125));
        let tip = tooltip(&exact);
        assert!(String::from_utf16(&tip[..127]).is_ok_and(|s| s == exact));
        assert_eq!(tip[127], 0);
        let long = format!("{}🎮x", "x".repeat(126));
        assert_eq!(&tooltip(&long)[126..], &[0, 0]);
        assert_eq!(tooltip("Ready\0hidden"), tooltip("Ready"));
    }

    #[test]
    fn icon_masks_and_contrasting_pixels_agree_at_every_size() {
        for metric in [16, 20, 24, 32] {
            let (side, mask, pixels) = bitmap(metric);
            assert_eq!(side, metric as usize);
            let stride = side.div_ceil(16) * 2;
            let mut strokes = 0;
            for (i, &pixel) in pixels[..side * side].iter().enumerate() {
                let (x, y) = (i % side, i / side);
                let clear = mask[y * stride + x / 8] & (0x80 >> (x % 8)) != 0;
                assert_eq!(clear, pixel == 0);
                assert!(matches!(pixel, 0 | CHARCOAL | MINT));
                strokes += usize::from(pixel == MINT);
                assert_eq!(pixel, pixels[(side - y - 1) * side + x]);
            }
            assert!(strokes >= side * side / 6);
            assert_eq!(pixels[0], 0);
            assert_eq!(pixels[side / 2], CHARCOAL);
            assert_eq!(pixels[side / 2 * side + side / 5], MINT);
        }
    }
}
