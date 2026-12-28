//! The gallery indexes the last scan. Filtering, paging and sorting never
//! inspect media, and only the current five rows can request thumbnails.
use super::*;
use gallery::{Filter, Matches};

#[derive(Default)]
pub(super) struct Library {
    matches: Matches,
    filter: Filter,
    order: usize,
    query: String,
    loaded: bool,
    visible: [Option<gallery::Stamp>; COUNT],
}

pub(super) fn size(bytes: u64) -> String {
    let mib = bytes as f64 / 1_048_576.;
    if mib >= 1024. {
        format!("{:.2} GiB", mib / 1024.)
    } else if mib >= 1. {
        format!("{mib:.1} MiB")
    } else if bytes >= 1024 {
        format!("{:.0} KiB", mib * 1024.)
    } else {
        format!("{bytes} B")
    }
}

impl App {
    pub(super) fn status(&self, notice: &str, cancel: bool) -> Result<()> {
        let f = &self.form;
        f.visible(BUDGET, notice.is_empty())?;
        f.visible(CANCEL, cancel)?;
        f.text(NOTICE, notice)?;
        f.visible(NOTICE, !notice.is_empty())
    }

    pub(super) fn submit(&mut self, task: Task, notice: &str) -> Result<()> {
        self.worker.submit(task)?;
        self.form.timer(true)?;
        if !notice.is_empty() {
            self.status(notice, true)?;
        }
        Ok(())
    }

    pub(super) fn gallery(&mut self) -> Result<()> {
        if self.session.take().is_some() || !self.library.loaded {
            self.form.switch(false)?;
        }
        self.library.loaded = false;
        self.rows.clear();
        self.form.text(TITLE, "Gallery")?;
        self.page_view()?;
        self.submit(Task::Scan(self.folder.clone()), "Reading local clips…")
    }

    pub(super) fn loaded(
        &mut self,
        rows: Vec<Entry>,
        budget: Result<(u64, Option<u64>)>,
    ) -> Result<()> {
        self.rows = rows;
        let label = match budget {
            Ok((used, Some(limit))) => format!("{} of {limit} GiB used", size(used)),
            Ok((used, None)) => format!("{} used    ·    No storage limit", size(used)),
            Err(_) => "Check storage settings".to_owned(),
        };
        self.form.text(BUDGET, &label)?;
        self.library.loaded = true;
        self.status("", false)?;
        self.order(self.library.order)
    }

    pub(super) fn order(&mut self, index: usize) -> Result<()> {
        let (sort, descending, label) = ORDER[index];
        self.library.order = index;
        gallery::sort(&mut self.rows, sort, descending);
        self.form.text(SORT, label)?;
        self.filter()
    }

    fn filter(&mut self) -> Result<()> {
        let b = &mut self.library;
        b.matches.rebuild(&self.rows, b.filter, &b.query);
        if b.loaded {
            let total = self.rows.len();
            let shown = b.matches.len(&self.rows);
            let noun = if total == 1 { "clip" } else { "clips" };
            let label = if shown == total {
                format!("Gallery    {total} {noun}")
            } else {
                format!("Gallery    {shown} of {total} {noun}")
            };
            self.form.text(TITLE, &label)?;
        }
        for (id, kind) in [
            (ALL, Filter::All),
            (VIDEO, Filter::Video),
            (AUDIO, Filter::Audio),
        ] {
            self.form.active(id, b.filter == kind)?;
        }
        self.page_view()
    }

    fn row(&self, slot: usize) -> Option<&Entry> {
        self.library
            .matches
            .get(&self.rows, self.page * COUNT + slot)
    }

    pub(super) fn page_view(&mut self) -> Result<()> {
        let f = &self.form;
        self.worker.hide_images();
        let len = self.library.matches.len(&self.rows);
        let pages = len.div_ceil(COUNT).max(1);
        if self.library.loaded {
            self.page = self.page.min(pages - 1);
        }
        f.enable(PREV, self.page > 0)?;
        f.enable(NEXT, self.page + 1 < pages)?;
        f.text(
            PAGE,
            &format!(
                "{}–{} of {len}",
                self.page * COUNT + 1,
                ((self.page + 1) * COUNT).min(len)
            ),
        )?;
        for id in [PAGE, PREV, NEXT] {
            f.visible(id, len > COUNT)?;
        }
        // Reuse only pictures that remain visible after a sort or search.
        // Move their allocations into the new order, dropping the rest.
        let visible = std::array::from_fn(|i| self.row(i).map(Entry::stamp));
        let previous = std::mem::replace(&mut self.library.visible, visible);
        PICTURES.with_borrow_mut(|images| {
            let mut old = std::mem::take(images);
            for (image, key) in images.iter_mut().zip(visible) {
                if key.is_some()
                    && let Some(index) = previous.iter().position(|&k| k == key)
                {
                    *image = old[index].take();
                }
            }
        });
        for i in 0..COUNT as u16 {
            let row = self.row(usize::from(i));
            f.row(i, row)?;
        }
        let empty = len == 0 && self.library.loaded;
        if empty {
            f.active(EMPTY, !self.rows.is_empty())?;
            f.text(
                EMPTY,
                if self.rows.is_empty() {
                    "No clips yet"
                } else {
                    "No matching clips"
                },
            )?;
        }
        f.visible(EMPTY, empty)?;
        f.visible(CLEAR, empty && !self.rows.is_empty())?;
        self.image(0)
    }

    pub(super) fn image(&mut self, start: usize) -> Result<()> {
        if !self.minimized {
            for i in start..COUNT {
                if let Some(row) = self.row(i)
                    && row.kind() == "mp4"
                    && PICTURES.with_borrow(|images| images[i].is_none())
                {
                    return self.submit(Task::Image(i, row.clone()), "");
                }
            }
        }
        Ok(())
    }

    pub(super) fn browse(&mut self, id: u16) -> Result<()> {
        match id {
            SEARCH_FRAME => return self.form.focus_search(),
            REFRESH => return self.gallery(),
            FOLDER => return self.open_folder(),
            SORT => {
                if let Some(i) = self.form.choose_order(self.library.order)? {
                    self.page = 0;
                    return self.order(i);
                }
                return Ok(());
            }
            ALL | VIDEO | AUDIO | CLEAR | APPLY_QUERY | SEARCH | CANCEL => {
                if id == CANCEL && self.form.query()?.is_empty() {
                    return Ok(());
                }
                if matches!(id, CLEAR | CANCEL) {
                    self.form.text(SEARCH, "")?;
                    self.form.focus_search()?;
                }
                let filter = match id {
                    ALL | CLEAR => Filter::All,
                    VIDEO => Filter::Video,
                    AUDIO => Filter::Audio,
                    _ => self.library.filter,
                };
                let query = self.form.query()?;
                if filter != self.library.filter || query != self.library.query {
                    self.library.filter = filter;
                    self.library.query = query;
                    self.page = 0;
                    self.filter()?;
                }
                if id == SEARCH && self.row(0).is_some() {
                    self.form.focus_row()?;
                }
                return Ok(());
            }
            NEXT if (self.page + 1) * COUNT < self.library.matches.len(&self.rows) => {
                self.page += 1
            }
            PREV if self.page > 0 => self.page -= 1,
            OPEN..=54 | DELETE..=64 => {
                let Some(entry) = self.row(usize::from(id % 10)).cloned() else {
                    return Ok(());
                };
                if id < DELETE {
                    return self.submit(Task::Open(entry), "Checking clip and independent frames…");
                }
                let question = format!(
                    "Permanently delete this clip?\n\n{}\n\nThis cannot be undone.",
                    name(&entry.path)
                );
                // SAFETY: the modal question borrows a live owner and text.
                // Only Yes admits the exact row copied before the prompt.
                let answer = unsafe {
                    MessageBoxW(
                        Some(self.form.hwnd),
                        &HSTRING::from(question),
                        w!("Delete clip"),
                        MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2,
                    )
                };
                if answer == IDYES {
                    return self.submit(Task::Delete(entry), "Deleting selected clip…");
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.page_view()
    }
}
