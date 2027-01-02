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
        self.media(data, estimate);
    }

    fn media(&mut self, data: Option<Sample>, estimate: Option<u16>) {
        self.rows[1..].fill_with(String::new);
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
        self.rows[12] = d.last_save.map_or("Last save    —".into(), |save| {
            format!("Last save    {} ms", save.total.as_millis())
        });
        self.rows[13] = format!("Frames submitted    {}", stats.inputs);
    }

    fn report(
        &mut self,
        mut out: impl Write,
        data: Option<Sample>,
        estimate: Option<u16>,
    ) -> std::io::Result<()> {
        self.media(data, estimate);
        writeln!(out, "Kerwham · Local diagnostics")?;
        for row in &self.rows {
            writeln!(out, "{row}")?;
        }
        let Some(d) = data else { return Ok(()) };
        for (label, save) in [("Last", d.last_save), ("Slowest", d.slowest_save)] {
            let Some(save) = save else { continue };
            let s = save.stages;
            let overhead = save.total.saturating_sub(s.elapsed());
            writeln!(
                out,
                "{label} save (ms)    total={} setup={} packets={} finish={} sync={} \
                 verify={} publish={} overhead={}",
                save.total.as_millis(),
                s.setup.as_millis(),
                s.packets.as_millis(),
                s.finish.as_millis(),
                s.sync.as_millis(),
                s.verify.as_millis(),
                s.publish.as_millis(),
                overhead.as_millis(),
            )?;
        }
        Ok(())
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

    pub(super) fn export_diagnostics(&mut self) -> Result<(), Error> {
        if self.page != DIAGNOSTICS || !self.view.active {
            return Ok(());
        }
        // The recorder can change between page refreshes. Use its latest
        // snapshot without requesting another sample or exporting old rows.
        let data = self
            .worker
            .as_ref()
            .filter(|w| !w.finished())
            .and_then(|w| w.status().metrics);
        let (temp, mut file) = crate::output::Temp::create(&self.draft.folder)?;
        self.view
            .report(&mut file, data, self.estimate_seconds().ok())?;
        file.sync_all()?;
        drop(file);
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| Error::Clock)?;
        temp.publish_diagnostics(time.as_millis())?;
        self.form
            .text(NOTICE, "Redacted diagnostics saved in the clips folder.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{live::metrics::SaveTiming, replay_writer::Stages};

    #[test]
    fn export_uses_only_current_save_timings() -> std::io::Result<()> {
        let ms = Duration::from_millis;
        let sample = Sample {
            last_save: Some(SaveTiming {
                total: ms(25),
                stages: Stages {
                    setup: ms(1),
                    packets: ms(2),
                    finish: ms(3),
                    sync: ms(4),
                    verify: ms(5),
                    publish: ms(6),
                },
            }),
            slowest_save: Some(SaveTiming {
                total: ms(700),
                stages: Stages {
                    sync: ms(701),
                    ..Stages::default()
                },
            }),
            ..Sample::default()
        };
        let mut view = View::default();
        view.rows[0] = "CPU   1.00%".into();
        let mut out = Vec::new();
        view.report(&mut out, Some(sample), None)?;
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Last save    25 ms"));
        assert!(text.contains(
            "Last save (ms)    total=25 setup=1 packets=2 finish=3 sync=4 \
             verify=5 publish=6 overhead=4"
        ));
        assert!(text.contains("Slowest save (ms)    total=700"));
        assert!(text.contains("sync=701 verify=0 publish=0 overhead=0"));

        for empty in [Some(Sample::default()), None] {
            view.media(Some(sample), None);
            out.clear();
            view.report(&mut out, empty, None)?;
            let text = String::from_utf8_lossy(&out);
            assert!(text.contains("CPU   1.00%"));
            assert!(!text.contains("25 ms") && !text.contains("save (ms)"));
        }
        Ok(())
    }
}
