//! A transient, owner-drawn LISTBOX. Windows supplies the accessible
//! strings and keyboard search. Only this STA tracks a tentative choice.
use super::*;

pub(super) const ROW: i32 = 36;
const MAX_ROWS: i32 = 8;
const UNAVAILABLE: Error = Error::Settings("Cannot display these choices.");

struct Dropdown {
    list: HWND,
    anchor: HWND,
    panel: RECT,
    visible: i32,
    count: i32,
    dpi: i32,
}

impl Drop for Dropdown {
    fn drop(&mut self) {
        // SAFETY: destroy only our own child, before its parent and borrowed
        // font retire. Never steal focus back from a different window.
        unsafe {
            if GetCapture() == self.list {
                let _ = ReleaseCapture();
            }
            if GetFocus() == self.list {
                let _ = SetFocus(Some(self.anchor));
            }
            let _ = DestroyWindow(self.list);
            let flags = GetWindowLongPtrW(self.anchor, GWLP_USERDATA);
            SetWindowLongPtrW(self.anchor, GWLP_USERDATA, flags & !4);
            let _ = InvalidateRect(Some(self.anchor), None, false);
        }
    }
}

fn place(anchor: RECT, width: i32, count: i32, dpi: i32) -> RECT {
    let px = |units| scale(units, dpi);
    let gap = px(5);
    let inset = px(10);
    let width = width
        .max(anchor.right - anchor.left)
        .min(px(WIDTH) - 2 * inset);
    let left = anchor.left.min(px(WIDTH) - inset - width).max(inset);
    let above = anchor.top - gap - inset;
    let below = px(HEIGHT) - inset - anchor.bottom - gap;
    let row = px(ROW);
    let height = count.min(MAX_ROWS).min(above.max(below) / row) * row;
    let top = if height <= below {
        anchor.bottom + gap
    } else {
        anchor.top - gap - height
    };
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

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
        popup.track(self)
    }
}

impl Form {
    fn dropdown(
        &self,
        id: u16,
        labels: &[String],
        current: Option<usize>,
    ) -> Result<Dropdown, Error> {
        let anchor = self.control(id)?;
        let count = i32::try_from(labels.len()).map_err(|_| UNAVAILABLE)?;
        let px = |units| scale(units, self.dpi);
        let rows: Vec<_> = labels.iter().map(HSTRING::from).collect();
        let width = self.choice_width(anchor, &rows)?;
        // SAFETY: the child is created hidden and guarded immediately.
        // The system class copies each terminated string before return.
        // No pointer into application state reaches the window procedure.
        unsafe {
            let mut r = RECT::default();
            GetWindowRect(anchor, &mut r)?;
            let mut origin = POINT::default();
            if !ClientToScreen(self.hwnd, &mut origin).as_bool() {
                return Err(UNAVAILABLE);
            }
            let _ = OffsetRect(&mut r, -origin.x, -origin.y);
            let area = place(r, width + px(60), count, self.dpi);
            let (w, h) = (area.right - area.left, area.bottom - area.top);
            let style = LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT;
            let list = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("LISTBOX"),
                w!("Choices"),
                WS_CHILD | WS_CLIPSIBLINGS | WINDOW_STYLE(style as u32),
                0,
                0,
                0,
                0,
                Some(self.hwnd),
                Some(HMENU(usize::from(DROPDOWN) as *mut _)),
                None,
                None,
            )?;
            let popup = Dropdown {
                list,
                anchor,
                panel: RECT {
                    right: w,
                    bottom: h,
                    ..Default::default()
                },
                count,
                visible: h / px(ROW),
                dpi: self.dpi,
            };
            self.fonts.assign(list, 0);
            for (i, text) in rows.iter().enumerate() {
                if SendMessageW(
                    list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(text.as_ptr() as isize)),
                )
                .0 != i as isize
                {
                    return Err(UNAVAILABLE);
                }
            }
            // SetWindowRgn takes ownership only on success.
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, px(19), px(19));
            if region.is_invalid() {
                return Err(UNAVAILABLE);
            }
            if SetWindowRgn(list, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
                return Err(UNAVAILABLE);
            }
            SetWindowPos(
                list,
                Some(HWND_TOP),
                area.left,
                area.top,
                w,
                h,
                SWP_NOACTIVATE,
            )?;
            if let Some(index) = current.filter(|&i| i < labels.len()) {
                SetWindowLongPtrW(list, GWLP_USERDATA, (index + 1) as isize);
                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(index)), None);
                let top = (index as i32 - h / px(ROW) / 2).max(0);
                SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            }
            let flags = GetWindowLongPtrW(anchor, GWLP_USERDATA);
            SetWindowLongPtrW(anchor, GWLP_USERDATA, flags | 4);
            let _ = InvalidateRect(Some(anchor), None, false);
            let _ = ShowWindow(list, SW_SHOWNOACTIVATE);
            let _ = SetFocus(Some(list));
            Ok(popup)
        }
    }

    fn choice_width(&self, anchor: HWND, rows: &[HSTRING]) -> Result<i32, Error> {
        // SAFETY: borrow the form font synchronously and restore it before
        // releasing the DC. No application state is retained.
        unsafe {
            let dc = GetDC(Some(anchor));
            if dc.is_invalid() {
                return Err(UNAVAILABLE);
            }
            let old = SelectObject(dc, self.fonts.handle(0).into());
            let width = rows.iter().try_fold(0, |width: i32, text| {
                let mut size = SIZE::default();
                if text.len() >= theme::CHOICE_CAPACITY
                    || !GetTextExtentPoint32W(dc, text, &mut size).as_bool()
                {
                    return Err(UNAVAILABLE);
                }
                Ok(width.max(size.cx))
            });
            SelectObject(dc, old);
            ReleaseDC(Some(anchor), dc);
            width
        }
    }
}

impl Dropdown {
    fn top(&self) -> i32 {
        // SAFETY: the list belongs to this STA and remains live until Drop.
        unsafe { SendMessageW(self.list, LB_GETTOPINDEX, None, None).0 as i32 }
    }

    fn selected(&self) -> Option<usize> {
        // SAFETY: synchronous scalar query on our private listbox.
        let i = unsafe { SendMessageW(self.list, LB_GETCURSEL, None, None).0 } as usize;
        (i < self.count as usize).then_some(i)
    }

    fn scroll(&self, target: i32) {
        let top = target.clamp(0, self.count - self.visible);
        if top == self.top() {
            return;
        }
        // SAFETY: keep the tentative keyboard choice visible. All indices
        // refer to the fixed rows of this live list.
        unsafe {
            if let Some(i) = self.selected() {
                let next = i.clamp(top as usize, (top + self.visible - 1) as usize);
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(next)), None);
            }
            SendMessageW(self.list, LB_SETTOPINDEX, Some(WPARAM(top as usize)), None);
            let _ = InvalidateRect(Some(self.list), None, false);
        }
    }

    fn scrollbar(&self, msg: &MSG, drag: &mut Option<i32>) -> bool {
        let Some(thumb) =
            theme::choice_thumb(self.panel, self.dpi, self.visible, self.count, self.top())
        else {
            return false;
        };
        let x = msg.lParam.0 as i16 as i32;
        let y = (msg.lParam.0 >> 16) as i16 as i32;
        let inset = scale(9, self.dpi);
        let height = thumb.bottom - thumb.top;
        // SAFETY: capture only while dragging this list's thumb. Both mouse
        // release and dismissal release it if still held by our child.
        unsafe {
            if GetCapture() != self.list {
                *drag = None;
            }
            if drag.is_none() {
                if x < self.panel.right - scale(11, self.dpi) {
                    return false;
                }
                if msg.message != WM_LBUTTONDOWN {
                    return true;
                }
                let _ = SetCapture(self.list);
                *drag = Some(if (thumb.top..thumb.bottom).contains(&y) {
                    y - thumb.top
                } else {
                    height / 2
                });
            }
            if let Some(offset) = *drag {
                let travel = (self.panel.bottom - 2 * inset - height).max(1);
                let pos = (y - inset - offset).clamp(0, travel);
                self.scroll((pos * (self.count - self.visible) + travel / 2) / travel);
            }
            if msg.message == WM_LBUTTONUP {
                *drag = None;
                let _ = ReleaseCapture();
            }
        }
        true
    }

    fn track(&self, app: &mut App) -> Result<Option<usize>, Error> {
        let owner = app.form.hwnd;
        let list = self.list;
        let mut msg = MSG::default();
        let mut wheel = 0i32;
        let mut down = None;
        let mut drag = None;
        // SAFETY: all controls remain owned by this STA. No window procedure
        // borrows App. Defer commands to the main loop after dropping the list.
        unsafe {
            while GetFocus() == list && !SUSPENDED.get() && IsWindowVisible(owner).as_bool() {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(Native::from_thread().into()),
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        break;
                    }
                    _ => {}
                }
                // GetMessage can dispatch a focus change before returning a
                // queued discovery hint. The watcher coalesces further hints
                // until the main loop handles this one or suspends capture.
                if msg.hwnd == owner && msg.message == INSPECT {
                    INSPECTION.set(true);
                    continue;
                }
                if msg.hwnd == owner
                    && matches!(msg.message, COMMAND | REOPEN | RESTORE | POPUP | CHECK_TRAY)
                {
                    PostMessageW(Some(owner), msg.message, msg.wParam, msg.lParam)?;
                    break;
                }
                if SUSPENDED.get() || GetFocus() != list {
                    break;
                }
                if msg.hwnd == owner && msg.message == WM_TIMER && msg.wParam.0 == 1 {
                    // A pending edit can itself open a list on worker shutdown.
                    if app.after_stop.is_some() {
                        PostMessageW(Some(owner), WM_TIMER, msg.wParam, msg.lParam)?;
                        break;
                    }
                    app.tick()?;
                    continue;
                }
                if matches!(
                    msg.message,
                    WM_LBUTTONDOWN | WM_NCLBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                ) && msg.hwnd != list
                {
                    break;
                }
                if msg.hwnd == list {
                    if repeated_activation(&msg) {
                        continue;
                    }
                    match msg.message {
                        WM_KEYDOWN => match VIRTUAL_KEY(msg.wParam.0 as u16) {
                            VK_ESCAPE => break,
                            VK_TAB => {
                                PostMessageW(
                                    Some(self.anchor),
                                    WM_KEYDOWN,
                                    msg.wParam,
                                    msg.lParam,
                                )?;
                                break;
                            }
                            VK_Q if GetKeyState(i32::from(VK_CONTROL.0)) < 0 => {
                                PostMessageW(
                                    Some(owner),
                                    COMMAND,
                                    WPARAM(usize::from(QUIT)),
                                    LPARAM(0),
                                )?;
                                break;
                            }
                            VK_RETURN | VK_SPACE => return Ok(self.selected()),
                            _ => {}
                        },
                        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                            if self.scrollbar(&msg, &mut drag) {
                                down = None;
                                continue;
                            }
                            let hit = SendMessageW(list, LB_ITEMFROMPOINT, None, Some(msg.lParam)).0
                                as usize;
                            if hit >= self.count as usize {
                                continue;
                            }
                            if msg.message == WM_LBUTTONDOWN {
                                down = Some(hit);
                            }
                            if msg.message == WM_LBUTTONUP && down.take() == Some(hit) {
                                return Ok(Some(hit));
                            }
                            if self.selected() != Some(hit) {
                                SendMessageW(list, LB_SETCURSEL, Some(WPARAM(hit)), None);
                            }
                            continue;
                        }
                        WM_MOUSEWHEEL => {
                            wheel += (msg.wParam.0 >> 16) as i16 as i32;
                            let lines = wheel / 120;
                            wheel %= 120;
                            if lines != 0 {
                                self.scroll(self.top() - lines * 3);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if msg.hwnd == list && matches!(msg.message, WM_KEYDOWN | WM_CHAR) {
                    let _ = InvalidateRect(Some(list), None, false);
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_fit_whole_rows_on_either_side_of_the_field() {
        for dpi in [72, 96, 120, 144, 192, 384] {
            let px = |value| scale(value, dpi);
            for y in [90, 315, 490, 592] {
                let field = RECT {
                    left: px(708),
                    right: px(895),
                    top: px(y),
                    bottom: px(y + 38),
                };
                for count in [1, 5, 8, 32, 400] {
                    for width in [px(80), px(1200)] {
                        let area = place(field, width, count, dpi);
                        assert!(area.top >= 0 && area.bottom <= px(HEIGHT));
                        assert!(area.left >= 0 && area.right <= px(WIDTH));
                        assert!(area.bottom < field.top || area.top > field.bottom);
                        assert_eq!(area.bottom - area.top, count.min(MAX_ROWS) * px(ROW));
                        assert!(area.right - area.left >= field.right - field.left);
                    }
                }
            }
        }
    }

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
            assert_eq!(menu.track(&mut app)?, None);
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
        assert_eq!(menu.track(&mut app)?, Some(1));
        drop(menu);
        // SAFETY: the parent still owns the anchor after closing the list.
        assert_eq!(unsafe { GetFocus() }, app.form.control(BITRATE)?);

        let menu = open(&app, labels.len() - 1)?;
        assert_eq!(menu.top() + menu.visible, menu.count);
        key(menu.list, VK_HOME)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(menu.track(&mut app)?, None);
        drop(menu);

        let menu = open(&app, 0)?;
        let wheel = usize::from((-120i16) as u16) << 16;
        post(menu.list, WM_MOUSEWHEEL, wheel, 0)?;
        key(menu.list, VK_RETURN)?;
        assert_eq!(menu.track(&mut app)?, Some(3));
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
            menu.track(&mut app)?,
            Some((menu.count - menu.visible) as usize)
        );
        drop(menu);

        let menu = open(&app, 0)?;
        post(app.form.hwnd, WM_LBUTTONDOWN, 0, 0)?;
        key(menu.list, VK_ESCAPE)?;
        assert_eq!(menu.track(&mut app)?, None);
        drop(menu);
        let menu = open(&app, 0)?;
        key(menu.list, VK_TAB)?;
        assert_eq!(menu.track(&mut app)?, None);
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
        assert_eq!(menu.track(&mut app)?, None);
        drop(menu);
        assert_eq!(app.draft.quality, Quality::Standard);
        drop(app);
        std::fs::remove_dir(root)?;
        Ok(())
    }
}
