//! Only the visible Diagnostics page samples this process. The report is
//! constructed exclusively from counters and fixed text, never UI labels,
//! window titles, device names, selections, notifications or filenames.
use super::*;
use crate::live::metrics::Sample;
use std::{
    io::Write,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::System::{
    ProcessStatus::*,
    Threading::{GetCurrentProcess, GetProcessTimes},
};

const MB: f64 = 1_000_000.;
const MIB: f64 = 1_048_576.;

pub(super) fn process() -> Result<(u64, usize), Error> {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let [mut start, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: current-process pseudo handle stays borrowed. The EX layout
    // contains the base structure at offset zero. Each stack output is unique.
    unsafe {
        let handle = GetCurrentProcess();
        GetProcessTimes(handle, &mut start, &mut exit, &mut kernel, &mut user)?;
        GetProcessMemoryInfo(handle, (&raw mut memory).cast(), memory.cb)?;
    }
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Ok((
        ticks(kernel).saturating_add(ticks(user)),
        memory.PrivateUsage,
    ))
}

#[derive(Default)]
pub(super) struct View {
    previous: Option<(Instant, u64)>,
    rows: [String; ROWS.len()],
    pub(super) active: bool,
    last: Option<Instant>,
}

impl View {
    #[cfg(test)]
    pub(super) fn has_media(&self) -> bool {
        self.rows[7].starts_with("Video mean")
    }
    fn update(&mut self, data: Option<Sample>, estimate: Option<u16>) {
        let now = Instant::now();
        self.last = Some(now);
        self.rows = std::array::from_fn(|_| String::new());
        self.rows[0] = "Process counters unavailable".into();
        if let Ok((ticks, ram)) = process() {
            let cpu = self
                .previous
                .replace((now, ticks))
                .and_then(|(start, old)| {
                    let dt = now.duration_since(start).as_secs_f64();
                    let threads = std::thread::available_parallelism().ok()?.get();
                    (dt > 0.).then(|| {
                        (ticks.saturating_sub(old) as f64 / 100_000.) / (dt * threads as f64)
                    })
                });
            let cpu = cpu.map_or("—".into(), |v| format!("{v:.2}%"));
            self.rows[0] = format!("CPU   {cpu}    ·    Private   {:.1} MB", ram as f64 / MB);
        }
        self.rows[1] = "Encoder idle or starting".into();
        self.rows[7] = "Waiting for a recording".into();
        self.rows[8] = estimate.map_or("Estimate unavailable".into(), |n| {
            format!("Estimated replay    {n} s")
        });
        let Some(d) = data else {
            return;
        };
        let stats = d.stats;
        self.rows[1] = format!("H.264 hardware   ·   {} s elapsed", d.elapsed.as_secs());
        self.rows[2] = match stats.encoder {
            Some(clsid) => format!("{clsid:?}"),
            None if stats.size == [0, 0] => "Starting".into(),
            None => "Display GPU · Direct3D 12 H.264".into(),
        };
        self.rows[3] = format!(
            "Buffer   {:.2} MiB    ·    Save payload   {:.2} MiB",
            d.total as f64 / MIB,
            d.pinned as f64 / MIB
        );
        self.rows[4] = format!("{} packets    ·    NV12 peak   {}", d.records, stats.peak);
        self.rows[5] = format!(
            "Encoder queue peak   {}    ·    Skips   {}",
            stats.queue_peak, stats.skips
        );
        self.rows[6] = format!(
            "Paced {}   ·   Stale {}   ·   Repeats {}",
            stats.paced, stats.stale, stats.repeats
        );
        self.rows[7] = d
            .rates
            .map_or("Video rate unavailable".into(), |(fps, mbps)| {
                format!("Video mean   {fps:.1} fps    ·    {mbps:.2} Mb/s")
            });
        self.rows[8] = format!(
            "Playable   {:.1} s    ·    Estimate   {} s",
            d.retained as f64 / kerwham::SECOND as f64,
            estimate.map_or("—".into(), |n| n.to_string())
        );
        for (i, offset) in d.offsets.into_iter().enumerate() {
            let value = offset.map_or("unavailable".into(), |ticks| {
                format!("{:+.1} ms", ticks as f64 / 10_000.)
            });
            let row = if i < 3 { 9 + i } else { 11 + i };
            let label = if i == 0 && d.system_audio {
                Source::SYSTEM_LABEL
            } else if d.automatic_audio && i >= 2 {
                ["Auto 1", "Auto 2", "Auto 3"][i - 2]
            } else {
                TRACKS[i]
            };
            self.rows[row] = format!("{label} − video    {value}");
        }
        self.rows[12] = d.last_save.map_or("Last save    —".into(), |elapsed| {
            format!("Last save    {} ms", elapsed.as_millis())
        });
        self.rows[13] = format!("Frames submitted    {}", stats.inputs);
    }

    fn export(&self, folder: &std::path::Path) -> Result<(), Error> {
        let (temp, mut file) = crate::output::Temp::create(folder)?;
        writeln!(file, "Kerwham · Local diagnostics")?;
        for row in &self.rows {
            writeln!(file, "{row}")?;
        }
        file.sync_all()?;
        drop(file);
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Error::Clock)?;
        temp.publish_diagnostics(time.as_millis())
    }
}

impl App {
    pub(super) fn diagnostics(&mut self) -> Result<(), Error> {
        // SAFETY: borrowed window on the UI thread. Recheck visibility even
        // for messages left in the queue after KillTimer or during menus.
        let visible = self.page == DIAGNOSTICS
            && !self.quitting
            && unsafe {
                IsWindowVisible(self.form.hwnd).as_bool() && !IsIconic(self.form.hwnd).as_bool()
            };
        if visible != self.view.active {
            self.form.diagnostics_timer(visible)?;
            self.view.active = visible;
            if !visible {
                self.view.previous = None;
                if let Some(w) = &self.worker {
                    w.sample(false);
                }
            }
        }
        if !visible
            || self
                .view
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return Ok(());
        }
        let data = self.worker.as_ref().and_then(|w| {
            w.sample(true);
            w.status().metrics
        });
        self.view.update(data, self.estimate_seconds().ok());
        for (&id, row) in ROWS.iter().zip(&self.view.rows) {
            self.form.text(id, row)?;
        }
        Ok(())
    }

    pub(super) fn export_diagnostics(&self) -> Result<(), Error> {
        if self.page != DIAGNOSTICS || !self.view.active {
            return Ok(());
        }
        self.view.export(&self.draft.folder)?;
        self.form
            .text(NOTICE, "Redacted diagnostics saved in the clips folder.")
    }
}
