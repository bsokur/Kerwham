//! M3 desktop. The STA owns the shell and native controls. One authorized
//! selection at a time runs on a joined MTA, with no UI references.
mod apps;
mod diagnostics;
#[cfg(test)]
pub(crate) fn process_sample() -> Result<(u64, usize), Error> {
    diagnostics::process()
}
mod folders;
mod games;
mod palette;
mod system;
#[cfg(test)]
mod tests;
mod theme;
mod tray;
mod voice;
mod window;

use crate::{
    Error,
    live::desktop::{Recorder, Status},
    quality::{Bitrate, Quality, Resolution},
    settings::{CaptureMode, ClipVerification, Settings},
};
use kerwham::Source;
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::PathBuf,
    process::ExitCode,
};
use window::{Action, Form};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, Console::*, Threading::CreateMutexW},
        UI::{Shell, WindowsAndMessaging::*},
    },
    core::{Error as Native, HSTRING, PCWSTR, w},
};

const WIDTH: i32 = 920;
const STATUS: u16 = 12;
const SOURCE: u16 = 13;
const INPUTS: u16 = 14;
const NOTICE: u16 = 15;
const PATH_TEXT: u16 = 16;
const DETAIL: u16 = 17;
const NOTE: u16 = 19;
const ESTIMATE: u16 = 25;
const START: u16 = 101;
const VIDEO: u16 = 102;
const AUDIO: u16 = 103;
const HISTORY: u16 = 104;
const GRACE: u16 = 105;
const VKEY: u16 = 106;
const AKEY: u16 = 107;
const GAME: u16 = 108;
const DISCORD: u16 = 109;
const MIC: u16 = 110;
const SHARED_MIX: u16 = 111;
const BROWSE: u16 = 112;
const OPEN: u16 = 113;
const GALLERY: u16 = 117;
const MIX_DISCORD: u16 = 118;
const APPLY: u16 = 114;
const SETTINGS: u16 = 115;
const QUIT: u16 = 116;
const RECORDING: u16 = 120;
const STORAGE: u16 = 121;
const ADVANCED: u16 = 122;
const GAMES: u16 = 123;
const DIAGNOSTICS: u16 = 124;
const EXPORT: u16 = 165;
const MIXER: u16 = 125;
// Each column follows Source::ALL, including the two optional app slots.
const APP_GAME: u16 = 188;
const APP_MIC: u16 = 189;
const APP_DISCORD: u16 = 190;
const APP_ONE: u16 = 191;
const APP_TWO: u16 = 192;
const MIX_GAME: u16 = 193;
const MIX_MIC: u16 = 194;
const MIX_PRESET: u16 = 195;
const MIX_ONE: u16 = 196;
const MIX_TWO: u16 = 197;
const LEVEL_GAME: u16 = 198;
const LEVEL_MIC: u16 = 199;
const LEVEL_PRESET: u16 = 200;
const LEVEL_ONE: u16 = 201;
const LEVEL_TWO: u16 = 202;
const AUDIO_MODE: u16 = 210;
const SYSTEM_SCOPE: u16 = 219;
const SYSTEM_MIX: u16 = 220;
const MINIMIZE_SETTINGS: u16 = 221;
const CLOSE_SETTINGS: u16 = 222;
const ROWS: [u16; 16] = [
    171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186,
];
const SIGN_IN: u16 = 153;
const AUTO: u16 = 154;
const REMEMBER: u16 = 155;
const REVIEW: u16 = 156;
const RESUME: u16 = 157;
const EXCLUDE: u16 = 168;
const EXCLUSIONS: u16 = 169;
const WATCH_STATUS: u16 = 158;
const PRESET: u16 = 141;
const HEIGHT_CHOICE: u16 = 142;
const FPS: u16 = 143;
const BITRATE: u16 = 144;
const ADAPTIVE: u16 = 145;
const DISPLAY_GPU: u16 = 224;
const VERIFICATION: u16 = 225;
const PREVIEW: u16 = 146;
const LIMIT: u16 = 130;
const CHIME: u16 = 131;
const RESCAN: u16 = 132;
const USAGE: u16 = 133;
const PAGES: &[(u16, &[u16])] = &[
    (
        MIXER,
        &[
            AUDIO_MODE,
            SYSTEM_SCOPE,
            SYSTEM_MIX,
            211,
            212,
            213,
            214,
            215,
            216,
            217,
            218,
            APP_GAME,
            APP_MIC,
            APP_DISCORD,
            APP_ONE,
            APP_TWO,
            MIX_GAME,
            MIX_MIC,
            MIX_PRESET,
            MIX_ONE,
            MIX_TWO,
            LEVEL_GAME,
            LEVEL_MIC,
            LEVEL_PRESET,
            LEVEL_ONE,
            LEVEL_TWO,
        ],
    ),
    (DIAGNOSTICS, &[EXPORT, 166, 167]),
    (DIAGNOSTICS, &ROWS),
    (
        GAMES,
        &[
            SIGN_IN,
            AUTO,
            REMEMBER,
            REVIEW,
            EXCLUDE,
            EXCLUSIONS,
            RESUME,
            WATCH_STATUS,
            159,
            160,
            161,
            164,
        ],
    ),
    (
        ADVANCED,
        &[
            PRESET,
            HEIGHT_CHOICE,
            FPS,
            BITRATE,
            ADAPTIVE,
            DISPLAY_GPU,
            VERIFICATION,
            PREVIEW,
            147,
            148,
            149,
            150,
            151,
            152,
            226,
            227,
        ],
    ),
    (
        RECORDING,
        &[
            20,
            21,
            22,
            23,
            DETAIL,
            ESTIMATE,
            HISTORY,
            GRACE,
            VKEY,
            AKEY,
            NOTE,
            GAME,
            DISCORD,
            MIC,
            MIX_DISCORD,
            SHARED_MIX,
        ],
    ),
    (
        STORAGE,
        &[
            LIMIT, CHIME, RESCAN, USAGE, 134, 135, 136, 137, 138, 139, 140,
        ],
    ),
];
const EDITABLE: &[u16] = &[
    PRESET,
    HEIGHT_CHOICE,
    FPS,
    BITRATE,
    ADAPTIVE,
    DISPLAY_GPU,
    VERIFICATION,
    LIMIT,
    CHIME,
    HISTORY,
    GRACE,
    VKEY,
    AKEY,
    GAME,
    DISCORD,
    MIC,
    MIX_DISCORD,
    BROWSE,
];
const LIVE_EDITS: &[u16] = &[
    PRESET,
    HEIGHT_CHOICE,
    FPS,
    BITRATE,
    DISPLAY_GPU,
    GAME,
    DISCORD,
    MIC,
    HISTORY,
];
const TRACKS: [&str; 5] = ["Game", "Microphone", "Discord", "App 1", "App 2"];
fn scale(value: i32, dpi: i32) -> i32 {
    (value * dpi + 48) / 96
}

struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: previous successful CoInitializeEx on this same STA,
        // with the window, dialogs and shell objects already released.
        unsafe {
            CoUninitialize();
        }
    }
}

fn instance() -> Result<Option<OwnedHandle>, Error> {
    // SAFETY: a session-local name, default ACL, no inherited or acquired
    // mutex ownership. Only the successful open creates one owned handle.
    let (guard, exists) = unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\Kerwham.Desktop.1"))?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        (OwnedHandle::from_raw_handle(handle.0), exists)
    };
    if !exists {
        return Ok(Some(guard));
    }
    // A second launch can race first-time setup. Never start a second recorder.
    for _ in 0..40 {
        // SAFETY: scalar-only activation request. The first instance remains
        // responsible for its own UI and never receives media or pointers.
        unsafe {
            if let Ok(hwnd) = FindWindowW(window::CLASS, None) {
                PostMessageW(Some(hwnd), window::REOPEN, WPARAM(0), LPARAM(0))?;
                return Ok(None);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Err(Error::Settings(
        "Kerwham is already starting. Open it from the tray.",
    ))
}

fn run(sign_in: bool) -> Result<(), Error> {
    let Some(_instance) = instance()? else {
        return Ok(());
    };
    // SAFETY: STA initialization is balanced for both S_OK and S_FALSE.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _sta = Sta;
    let (file, default) = folders::paths()?;
    App::create(file, default)?.run(sign_in)
}

pub(super) fn launch(sign_in: bool) -> ExitCode {
    // SAFETY: desktop mode runs without a console. Detach only this process,
    // leaving the caller's terminal intact and its Ctrl+C handler independent
    // of the GUI worker's cancellation and writer drain.
    unsafe {
        use windows::Win32::UI::HiDpi::*;
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        let _ = FreeConsole();
    }
    match run(sign_in) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // SAFETY: message text is borrowed synchronously, no user data.
            unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from(format!("Kerwham could not start. {e}")),
                    w!("Kerwham"),
                    MB_ICONERROR | MB_OK,
                );
            }
            ExitCode::FAILURE
        }
    }
}

fn enabled_names(settings: &Settings) -> String {
    if settings.automatic {
        return if settings.enabled[1] {
            "Game  +  Microphone  +  Automatic apps".into()
        } else {
            "Game  +  Automatic apps".into()
        };
    }
    let names = Source::ALL
        .into_iter()
        .zip(settings.recording_sources())
        .filter_map(|(source, on)| on.then_some(source))
        .map(|source| apps::name(settings, source))
        .collect::<Vec<_>>();
    if names.is_empty() {
        String::from("Video only")
    } else {
        names.join("  +  ")
    }
}

fn live_names(settings: &Settings, status: &Status) -> String {
    let names = enabled_names(settings);
    if !settings.automatic {
        names
    } else if status.automatic_full {
        format!("{names}  ·  3/3  ·  Other apps skipped")
    } else {
        format!("{names}  ·  {}/3", status.automatic_apps.len())
    }
}

fn video_choices(id: u16, current: Quality) -> (Vec<String>, Vec<Quality>) {
    let resolution = current.resolution();
    let fps = current.fps();
    let bitrate = current.bitrate();
    let custom = |resolution, fps, bitrate| Quality::Custom {
        resolution,
        fps,
        bitrate,
    };
    match id {
        PRESET => [
            ("Standard · 1080p60 · Auto".to_owned(), Quality::Standard),
            ("Economy · 720p30 · Auto".to_owned(), Quality::Economy),
            (
                "Custom · use current values".into(),
                custom(resolution, fps, bitrate),
            ),
        ]
        .into_iter()
        .unzip(),
        HEIGHT_CHOICE => Resolution::ALL
            .into_iter()
            .map(|size| (size.label().to_owned(), custom(size, fps, bitrate)))
            .unzip(),
        FPS => [30, 60]
            .into_iter()
            .map(|rate| (format!("{rate} fps"), custom(resolution, rate, bitrate)))
            .unzip(),
        BITRATE => std::iter::once(("Auto".into(), custom(resolution, fps, Bitrate::Auto)))
            .chain(
                (1..=20)
                    .chain((25..=u32::from(kerwham::Policy::MAX_VIDEO_MBPS)).step_by(5))
                    .map(|mbps| {
                        (
                            format!("{mbps} Mb/s"),
                            custom(resolution, fps, Bitrate::Manual(mbps)),
                        )
                    }),
            )
            .unzip(),
        _ => (Vec::new(), Vec::new()),
    }
}

fn current_video_choice(id: u16, quality: Quality, choices: &[Quality]) -> Option<usize> {
    // The size, rate and bitrate rows produce Custom choices even when a
    // preset supplies the current value. The preset row must distinguish
    // Custom from Standard and Economy even when their values match.
    choices.iter().position(|&choice| match id {
        PRESET => choice == quality,
        HEIGHT_CHOICE => choice.resolution() == quality.resolution(),
        FPS => choice.fps() == quality.fps(),
        BITRATE => choice.bitrate() == quality.bitrate(),
        _ => false,
    })
}

fn on(value: bool) -> &'static str {
    if value { "On" } else { "Off" }
}

impl ClipVerification {
    fn label(self) -> &'static str {
        match self {
            Self::Fast => "Fast",
            Self::Full => "Full",
        }
    }
}

struct App {
    view: diagnostics::View,
    after_stop: Option<u16>,
    #[cfg(test)]
    fixture: Option<(u32, usize)>,
    watch: Option<games::GameWatch>,
    settling: Option<usize>,
    saved: Settings,
    // Retain the original process across minimize, lost focus and shutdown.
    // Losing the window alone never authorizes a different game.
    auto_target: Option<std::sync::Arc<crate::approvals::ReturnTarget>>,
    rules_unsaved: bool,
    audio_unsaved: bool,
    page: u16,
    scan: Option<std::thread::JoinHandle<(PathBuf, Result<u64, Error>)>>,
    worker: Option<Recorder>,
    tray: tray::Tray,
    form: Form,
    file: PathBuf,
    draft: Settings,
    mic: Option<voice::Endpoint>,
    output_name: Option<String>,
    status: Status,
    // The recorder's status can lag the most recent request during a save.
    requested_history: Option<u16>,
    quitting: bool,
}
impl Drop for App {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.stop();
        }
        if let Some(scan) = self.scan.take() {
            let _ = scan.join();
        }
        // SAFETY: remove both borrowed icon slots before the tray drops
        // its HICON, then destroy the form after removing its tray entry.
        unsafe {
            for slot in [ICON_SMALL, ICON_BIG] {
                SendMessageW(
                    self.form.hwnd,
                    WM_SETICON,
                    Some(WPARAM(slot as usize)),
                    None,
                );
            }
        }
    }
}
impl App {
    fn create(file: PathBuf, default: PathBuf) -> Result<Self, Error> {
        Self::open_profile(file, default, voice::microphones)
    }

    fn open_profile(
        file: PathBuf,
        default: PathBuf,
        devices: impl FnOnce() -> Result<Vec<voice::Endpoint>, Error>,
    ) -> Result<Self, Error> {
        Self::open_with_outputs(file, default, devices, system::outputs)
    }

    fn open_with_outputs(
        file: PathBuf,
        default: PathBuf,
        devices: impl FnOnce() -> Result<Vec<voice::Endpoint>, Error>,
        outputs: impl FnOnce() -> Result<Vec<voice::Endpoint>, Error>,
    ) -> Result<Self, Error> {
        let (draft, notice) = match Settings::load(&file, default.clone()) {
            Ok(s) => (
                s,
                String::from(
                    "Choose one window to start. Closing settings keeps Kerwham in the tray.",
                ),
            ),
            Err(e) => (
                Settings::defaults(default),
                format!("{e} Safe defaults loaded. Review before saving."),
            ),
        };
        let form = Form::new()?;
        let tray = tray::Tray::new(form.hwnd, "Kerwham · Capture off")?;
        let mut app = Self {
            view: diagnostics::View::default(),
            after_stop: None,
            #[cfg(test)]
            fixture: None,
            watch: None,
            settling: None,
            saved: draft.clone(),
            auto_target: None,
            rules_unsaved: false,
            audio_unsaved: false,
            page: RECORDING,
            scan: None,
            form,
            tray,
            file,
            draft,
            worker: None,
            mic: None,
            output_name: None,
            status: Status::default(),
            requested_history: None,
            quitting: false,
        };
        // SAFETY: the form borrows an icon from its tray on this UI thread.
        // App::drop clears both icon slots before the tray releases it.
        unsafe {
            for slot in [ICON_SMALL, ICON_BIG] {
                SendMessageW(
                    app.form.hwnd,
                    WM_SETICON,
                    Some(WPARAM(slot as usize)),
                    Some(LPARAM(app.tray.icon().0 as isize)),
                );
            }
        }
        app.form.text(HISTORY, &app.draft.history.to_string())?;
        app.form.text(GRACE, &app.draft.grace.to_string())?;
        app.form.text(LIMIT, &app.draft.limit_gib.to_string())?;
        app.load_levels()?;
        app.form.page(RECORDING, !app.draft.individual())?;
        let restored = app
            .resolve_output(outputs)
            .and(app.resolve_microphone(devices));
        app.form.text(NOTICE, &notice)?;
        app.preferences()?;
        app.sync()?;
        let armed = match restored {
            Err(error) if app.draft.can_watch() && voice::unavailable(&error) => {
                app.wait_for_saved_audio()
            }
            Err(error) => Err(error),
            Ok(()) => app.arm(),
        };
        if let Err(error) = armed {
            app.games_status()?;
            app.form.text(NOTICE, &error.to_string())?;
        } else if app.watch.is_some() && !app.waiting_for_audio() {
            app.form.text(
                NOTICE,
                "Automatic detection is on. Review recording mode and exclusions in Games.",
            )?;
        }
        Ok(app)
    }

    fn read_numbers(&mut self) -> Result<(), Error> {
        self.draft.limit_gib = self.form.number(LIMIT)?;
        self.draft.history = self.form.number(HISTORY)?;
        self.draft.grace = self
            .form
            .number(GRACE)?
            .try_into()
            .map_err(|_| Error::Settings("Choose 0 to 60 seconds of recovery."))?;
        self.read_levels()
    }

    // Revoking audio updates both in-memory copies immediately, even when
    // the profile is unwritable. Keep Save available until the write succeeds.
    fn save_audio_revocation(&mut self) -> Result<(), Error> {
        let result = self.saved.save(&self.file);
        self.audio_unsaved = result.is_err();
        result
    }

    fn settings_saved(&mut self, next: Settings) -> Result<(), Error> {
        self.saved = next;
        self.audio_unsaved = false;
        if self.rules_unsaved {
            self.rules_unsaved = false;
            self.games_status()?;
        }
        Ok(())
    }

    fn has_unsaved_settings(&self) -> bool {
        if self.rules_unsaved || self.audio_unsaved {
            return true;
        }
        if self.draft == self.saved {
            return false;
        }
        if self.draft.individual() {
            return true;
        }
        // In other audio modes, session-only Discord and app choices cannot
        // be remembered. They become eligible again in Individual apps.
        let mut next = self.draft.clone();
        next.enabled[2] &= next.remembered.discord;
        for (slot, saved) in next.audio.slots.iter_mut().zip(&self.saved.audio.slots) {
            if slot
                .as_ref()
                .is_some_and(|a| a.permission == crate::settings::Permission::Session)
            {
                slot.clone_from(saved);
            }
        }
        next != self.saved
    }

    fn estimate_seconds(&self) -> Result<u16, Error> {
        if self.status.fps == 0 {
            self.draft.estimate_seconds()
        } else {
            self.draft.estimate_at(self.status.mbps, self.status.fps)
        }
    }

    fn can_apply_replay_length(&self) -> bool {
        let seconds = self.draft.history;
        self.status.can_change_history(seconds)
            && match self.requested_history {
                // A failed write can be retried without resending the live change.
                Some(requested) => seconds != requested || seconds != self.saved.history,
                None => seconds != self.status.history,
            }
    }

    fn apply_replay_length(&mut self) -> Result<(), Error> {
        self.read_numbers()?;
        if !self.can_apply_replay_length() {
            return Ok(());
        }
        self.form.clear_saved()?;
        let seconds = self.draft.history;
        if self.requested_history != Some(seconds) {
            self.worker
                .as_ref()
                .ok_or(Error::Device)?
                .history(seconds)?;
            self.requested_history = Some(seconds);
        }
        if self.saved.history != seconds {
            // Leave unrelated edits and session-only audio permissions in the draft.
            let mut next = self.saved.clone();
            next.history = seconds;
            next.save(&self.file).map_err(|_| {
                Error::Settings(
                    "Replay length changed for this recording only. Click Save replay length to try again.",
                )
            })?;
            self.settings_saved(next)?;
        }
        self.form.show_saved(true)?;
        self.form.text(
            NOTICE,
            &format!("Replay length saved at {seconds} seconds."),
        )
    }

    fn estimate(&mut self) -> Result<(), Error> {
        let mbps = if self.status.fps == 0 {
            self.draft.quality.mbps()
        } else {
            self.status.mbps
        };
        let numbers = self.read_numbers();
        let enabled = if self.worker.is_some() {
            numbers.is_ok() && self.can_apply_replay_length()
        } else {
            // An incomplete edit still needs the normal validation feedback.
            numbers.is_err() || self.has_unsaved_settings()
        };
        if enabled || numbers.is_err() || self.draft.history != self.saved.history {
            self.form.clear_saved()?;
        }
        self.form.enable(APPLY, enabled)?;
        let label = match numbers.and_then(|_| self.estimate_seconds()) {
            Ok(n) if n < self.draft.history => format!(
                "Memory limit   ·   ~{n} of {} s at {mbps} Mb/s",
                self.draft.history
            ),
            Ok(n) => format!("Estimated replay   ·   {n} s at {mbps} Mb/s"),
            Err(_) => "Check replay, storage and mixer values.".into(),
        };
        self.form.text(PREVIEW, &label)?;
        self.form.text(ESTIMATE, &label)
    }

    fn preferences(&mut self) -> Result<(), Error> {
        let s = &self.draft;
        let has_audio = s.recording_sources().contains(&true);
        let sound = if has_audio {
            format!("Save sound   F{}", s.audio_key)
        } else {
            "Sound off".into()
        };
        let q = s.quality;
        let size = q.resolution().label();
        let bitrate = match q.bitrate() {
            Bitrate::Auto => format!("Auto (up to {} Mb/s)", q.mbps()),
            Bitrate::Manual(mbps) => format!("{mbps} Mb/s"),
        };
        let preset = match q {
            Quality::Standard => "Standard",
            Quality::Economy => "Economy",
            Quality::Custom { .. } => "Custom",
        };
        for (id, value) in [
            (
                DETAIL,
                format!("{preset}  ·  {size}  ·  {} fps  ·  {bitrate}", q.fps()),
            ),
            (PRESET, format!("Preset    {preset}")),
            (HEIGHT_CHOICE, format!("Size    {size}")),
            (FPS, format!("Rate    {} fps", q.fps())),
            (BITRATE, format!("Video bitrate    {bitrate}")),
            (ADAPTIVE, format!("Auto 60 → 30 fps    {}", on(s.adaptive))),
            (
                DISPLAY_GPU,
                format!("Use display GPU    {}", on(s.display_gpu)),
            ),
            (
                VERIFICATION,
                format!("Clip verification    {}", s.verification.label()),
            ),
            (CHIME, format!("Success sound    {}", on(s.chime))),
            (VIDEO, format!("Save clip   F{}", s.video_key)),
            (AUDIO, sound),
            (VKEY, format!("Clip key    F{}", s.video_key)),
            (AKEY, format!("Sound key    F{}", s.audio_key)),
            (NOTE, self.voice_hint()),
            (
                SHARED_MIX,
                if has_audio {
                    format!(
                        "F{} and F{} share the mix and replay length.",
                        s.video_key, s.audio_key
                    )
                } else {
                    format!("Video only. Enable audio to use F{}.", s.audio_key)
                },
            ),
            (PATH_TEXT, format!("Clips folder\t{}", s.folder.display())),
            (
                INPUTS,
                format!("{}\t{}", enabled_names(s), self.detection()),
            ),
        ] {
            self.form.text(id, &value)?;
        }
        self.mixer_controls()?;
        self.estimate()
    }
    fn sync(&mut self) -> Result<(), Error> {
        let active = self.worker.is_some();
        self.form.apply_mode(active)?;
        if active {
            self.form.enable(APPLY, false)?;
        } else {
            self.status = Status::default();
            self.requested_history = None;
            self.estimate()?;
        }
        for &id in EDITABLE {
            self.form.enable(id, !active)?
        }
        self.mixer_controls()?;
        self.form.text(
            START,
            if active || self.waiting_for_game() {
                "Pause and clear"
            } else {
                "Choose window"
            },
        )?;
        if !active {
            self.form.text(STATUS, "Capture off")?;
            self.form.text(SOURCE, "")?;
            self.form.enable(VIDEO, false)?;
            self.form.enable(AUDIO, false)?;
        }
        Ok(())
    }
    fn scan(&mut self) -> Result<(), Error> {
        if self.scan.is_none() {
            let dir = self.draft.folder.clone();
            self.form.timer(true)?;
            self.scan = Some(
                std::thread::Builder::new()
                    .name("folder-usage".into())
                    .spawn(move || {
                        let result = crate::storage::usage(&dir);
                        (dir, result)
                    })?,
            );
            self.form.text(USAGE, "Checking folder…")?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), Error> {
        if self
            .scan
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            let (folder, result) = self
                .scan
                .take()
                .ok_or(Error::Storage)?
                .join()
                .map_err(|_| Error::Storage)?;
            self.form.timer(self.worker.is_some())?;
            if folder == self.draft.folder {
                let text = result.map_or_else(
                    |_| "Scan failed. Check folder access.".into(),
                    |bytes| {
                        format!(
                            "Media usage    {:.3} GiB",
                            bytes as f64 / crate::storage::GIB as f64
                        )
                    },
                );
                self.form.text(USAGE, &text)?;
            } else if self.page == STORAGE {
                self.scan()?;
            }
        }
        let Some(w) = &self.worker else { return Ok(()) };
        let done = w.finished();
        let current = w.status();
        let live = current.fps != 0 && !current.frozen && !done;
        if live != (self.status.fps != 0 && !self.status.frozen) {
            for &id in LIVE_EDITS {
                self.form.enable(id, live)?;
            }
            self.record_controls(live)?;
        }
        if current.game != self.status.game || current.frozen != self.status.frozen {
            self.form
                .enable(EXCLUDE, current.game.is_some() && !current.frozen)?;
            self.form.enable(
                REMEMBER,
                self.auto_target.is_none() && !current.frozen && current.game.is_some(),
            )?;
        }
        if current.fps > 0
            && self.status.fps == 0
            && !self.status.recovering_audio
            && self.auto_target.is_some()
        {
            self.tray.notice(&format!(
                "Recording {} · {}",
                if self.draft.mode == CaptureMode::Detected {
                    "detected game"
                } else {
                    "approved game"
                },
                enabled_names(&self.draft)
            ));
        }
        if current.published > self.status.published && self.draft.chime {
            // SAFETY: play the user's asynchronous system notification. No
            // borrowed samples, input device, file path or volume changes.
            unsafe {
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_OK);
            }
        }
        if current.notice != self.status.notice && !current.notice.is_empty() {
            self.form.text(NOTICE, &current.notice)?;
            // SAFETY: valid borrowed top-level handle on the window thread.
            if !unsafe { IsWindowVisible(self.form.hwnd) }.as_bool() {
                self.tray.notice(&current.notice);
            }
        }
        if current.frozen != self.status.frozen {
            self.form.text(
                START,
                if current.frozen {
                    "Discard replay"
                } else {
                    "Pause and clear"
                },
            )?;
        }
        let apps_changed = self.draft.automatic
            && (current.automatic_apps != self.status.automatic_apps
                || current.automatic_full != self.status.automatic_full);
        if apps_changed {
            self.automatic_summary(&current)?;
        }
        if done {
            let result = self.worker.take().ok_or(Error::Device)?.join();
            let target = self.auto_target.take();
            self.form.timer(self.scan.is_some())?;
            self.sync()?;
            self.games_status()?;
            let edit = self.after_stop.take();
            if let Err(
                reason @ (Error::Source(crate::picker::Error::Minimized) | Error::GameFocusChanged),
            ) = &result
                && !self.quitting
                && !self.rules_unsaved
                && edit.is_none()
                && crate::approvals::unlocked()
                && let Some(target) = target
            {
                return self.wait_for_game(target, matches!(reason, Error::GameFocusChanged));
            }
            // A pause between worker exit and this tick already disarmed
            // detection. Do not surface a stale focus change as a failure.
            if !matches!(result, Err(Error::GameFocusChanged)) {
                result?;
            }
            if self.rules_unsaved {
                return self.form.text(NOTICE, games::UNSAVED);
            }
            if current.check_game_exit
                && self.draft.mode == CaptureMode::Detected
                && !self.quitting
                && edit.is_none()
                && crate::approvals::unlocked()
                && let Some(target) = target
            {
                return self.wait_for_exit(target);
            }
            if let Some(id) = edit
                && !self.quitting
            {
                return self.change(id);
            }
            let message = if current.notice.is_empty() {
                String::from("Capture off. Replay history cleared.")
            } else {
                format!("History cleared. {}", current.notice)
            };
            self.form.text(NOTICE, &message)?;
            return Ok(());
        }
        let video_changed = current.fps != self.status.fps
            || current.size != self.status.size
            || current.mbps != self.status.mbps;
        if current.recovering_audio && !self.status.recovering_audio {
            self.form.text(
                INPUTS,
                "Replay cleared. Recording will resume when the original audio devices are ready.",
            )?;
        } else if current.frozen && !self.status.frozen {
            self.form.text(
                INPUTS,
                "All inputs stopped. Only the frozen replay can be saved.",
            )?;
        } else if (video_changed || apps_changed) && current.fps > 0 && !current.frozen {
            self.form.text(
                INPUTS,
                &format!(
                    "{}\t{} × {}   ·   {} fps   ·   {} Mb/s",
                    live_names(&self.draft, &current),
                    current.size[0],
                    current.size[1],
                    current.fps,
                    current.mbps
                ),
            )?;
        }
        if current.line != self.status.line || current.source != self.status.source || apps_changed
        {
            self.form.text(STATUS, &current.line)?;
            self.form.text(SOURCE, &current.source)?;
            if self.tray.available()
                && self
                    .tray
                    .update(&format!(
                        "Kerwham · {}\n{} · {}",
                        current.line,
                        live_names(&self.draft, &current),
                        current.source
                    ))
                    .is_err()
            {
                // The shell may be restarting. Keep the form usable, leave
                // focus alone and wait for TaskbarCreated before re-adding.
                self.form.text(
                    NOTICE,
                    "Tray unavailable. Use the settings window or Ctrl+Q to quit.",
                )?;
            }
        }
        if current.video != self.status.video {
            self.form.enable(VIDEO, current.video)?
        }
        if current.audio != self.status.audio {
            self.form.enable(AUDIO, current.audio)?
        }
        let frozen_changed = current.frozen != self.status.frozen;
        self.status = current;
        if video_changed || frozen_changed {
            self.estimate()?;
        }
        Ok(())
    }
    fn start_or_stop(
        &mut self,
        candidate: Option<crate::approvals::Candidate>,
    ) -> Result<(), Error> {
        self.disarm();
        if let Some(worker) = &self.worker {
            worker.stop();
            self.form.text(
                NOTICE,
                "Stopping capture. An already sealed save can finish.",
            )?;
        } else {
            self.games_status()?;
            self.read_numbers()?;
            self.draft.validate()?;
            self.check_voice_ready()?;
            let mic = self.mic.as_ref().map(|(id, _)| id.clone());
            self.form.timer(true)?;
            let target = candidate.as_ref().map(crate::approvals::Candidate::target);
            let started = match candidate {
                Some(game) => Recorder::automatic(self.draft.clone(), mic, game),
                None => Recorder::start(self.draft.clone(), mic),
            };
            match started {
                Ok(worker) => {
                    self.worker = Some(worker);
                    self.auto_target = target;
                }
                Err(error) => {
                    self.form.timer(self.scan.is_some())?;
                    return Err(error);
                }
            }
            self.form.text(
                NOTICE,
                if self.auto_target.is_some() {
                    "Checking the game window and audio sources…"
                } else {
                    "Choose one SDR window. If prompted, click the picker window first."
                },
            )?;
            self.sync()?;
        }
        self.games_status()?;
        self.tick()
    }

    fn menu(&mut self) -> Result<(), Error> {
        self.tick()?;
        let active = self.worker.is_some();
        let label = if active {
            self.status.line.as_str()
        } else {
            "Capture off"
        };
        let video = format!("Save clip\tF{}", self.draft.video_key);
        let audio = format!("Save sound · Playback mix\tF{}", self.draft.audio_key);
        let inputs = if active {
            live_names(&self.draft, &self.status)
        } else {
            self.detection().to_owned()
        };
        let choice = self.tray.menu(&[
            (200, label, false),
            (201, &inputs, false),
            (0, "", false),
            (
                START,
                if self.status.frozen {
                    "Discard replay"
                } else if active || self.waiting_for_game() {
                    "Pause and clear"
                } else {
                    "Choose window…"
                },
                true,
            ),
            (VIDEO, &video, self.status.video),
            (AUDIO, &audio, self.status.audio),
            (
                RESUME,
                if self.watch.is_some() {
                    "Pause automatic detection"
                } else {
                    "Resume automatic detection"
                },
                !active && self.draft.can_watch(),
            ),
            (0, "", false),
            (GALLERY, "Open gallery", true),
            (OPEN, "Open clips folder", true),
            (SETTINGS, "Settings", true),
            (0, "", false),
            (QUIT, "Quit Kerwham", true),
        ])?;
        if let Some(id) = choice
            && self.form.command_allowed(id, None)
        {
            self.command(id)?;
        }
        Ok(())
    }
    fn editable(&self, id: u16) -> Result<bool, Error> {
        use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
        let control = self.form.control(id)?;
        // SAFETY: query the live button on the form's owning STA.
        Ok(unsafe { IsWindowVisible(control).as_bool() && IsWindowEnabled(control).as_bool() })
    }
    fn command(&mut self, id: u16) -> Result<(), Error> {
        if matches!(id, DISPLAY_GPU | VERIFICATION) && !self.editable(id)? {
            return Ok(());
        }
        if !self.draft.individual() {
            match id {
                DISCORD => return self.command(MIXER),
                APP_GAME | MIX_DISCORD if self.draft.system.is_some() && self.worker.is_none() => {
                    return self.choose_output(id);
                }
                APP_GAME | GAME | MIX_DISCORD | APP_DISCORD..=APP_TWO | MIX_PRESET..=MIX_TWO => {
                    return Ok(());
                }
                _ => {}
            }
        }
        let id = match id {
            APP_GAME => GAME,
            APP_MIC => MIC,
            APP_DISCORD => DISCORD,
            MIX_PRESET => MIX_DISCORD,
            _ => id,
        };
        match id {
            MINIMIZE_SETTINGS | CLOSE_SETTINGS => {
                self.form.caption_command(id == MINIMIZE_SETTINGS);
                Ok(())
            }
            START if self.waiting_for_game() => self.suspend(),
            START => self.start_or_stop(None),
            SIGN_IN | AUTO | REMEMBER | REVIEW | RESUME | EXCLUDE | EXCLUSIONS => {
                self.game_control(id)
            }
            HISTORY => self.estimate(),
            APPLY if self.worker.is_some() => self.apply_replay_length(),
            edit if self.worker.is_some()
                && (LIVE_EDITS.contains(&edit) || matches!(edit, APP_ONE | APP_TWO)) =>
            {
                let revoke = (edit == MIC && self.draft.remembered.mic_id.is_some())
                    || (edit == DISCORD && self.draft.remembered.discord)
                    || matches!(edit, APP_ONE | APP_TWO);
                let message = if revoke {
                    "Turn off this input and forget its saved permission? Recording will stop and replay history will clear. A sealed save can finish."
                } else {
                    "Changing this setting ends the current selection. A sealed save can finish. Choose a window again to resume."
                };
                if self.after_stop.is_none()
                    && self.confirm("Stop recording and clear history?", message)
                {
                    self.suspend()?;
                    if matches!(edit, APP_ONE | APP_TWO) {
                        return self.disable_app(usize::from(edit - APP_ONE), false);
                    }
                    if revoke {
                        // A quit, lock or worker error can discard deferred
                        // edits. Revoke now that the worker has a stop request.
                        return self.change(edit);
                    }
                    self.after_stop = Some(edit);
                }
                Ok(())
            }
            VIDEO | AUDIO => {
                if !self
                    .worker
                    .as_ref()
                    .is_some_and(|w| w.save_from(id == AUDIO, &self.status))
                {
                    self.form.text(
                        NOTICE,
                        "Save unavailable. Wait for playable history or the current save.",
                    )?;
                }
                self.tick()
            }
            OPEN => folders::open(self.form.hwnd, &self.draft.folder),
            GALLERY => folders::gallery(self.form.hwnd, &self.draft.folder),
            EXPORT => self.export_diagnostics(),
            RESCAN => self.scan(),
            page if PAGES.iter().any(|&(id, _)| page == id) => {
                self.form.page(page, !self.draft.individual())?;
                self.page = page;
                self.diagnostics()?;
                if page == STORAGE {
                    self.scan()?;
                }
                if page == GAMES {
                    self.games_status()?;
                }
                Ok(())
            }
            SETTINGS => {
                self.form.show();
                self.diagnostics()
            }
            QUIT => {
                self.quitting = true;
                self.disarm();
                if let Some(worker) = &self.worker {
                    worker.stop();
                }
                Ok(())
            }
            _ if self.worker.is_some() => Ok(()),
            GRACE | LIMIT | LEVEL_GAME..=LEVEL_TWO => self.estimate(),
            APPLY => self.save_preferences(Self::confirm),
            _ => self.change(id),
        }
    }
    fn change(&mut self, id: u16) -> Result<(), Error> {
        match id {
            AUDIO_MODE => return self.choose_audio_mode(),
            APP_ONE | APP_TWO | MIX_GAME | MIX_MIC | MIX_ONE | MIX_TWO => {
                return self.app_change(id);
            }
            PRESET | HEIGHT_CHOICE | FPS | BITRATE => {
                let (labels, choices) = video_choices(id, self.draft.quality);
                let current = current_video_choice(id, self.draft.quality, &choices);
                let Some(choice) = self.pick(id, &labels, current)? else {
                    return Ok(());
                };
                self.draft.quality = choices[choice];
            }
            ADAPTIVE => self.draft.adaptive = !self.draft.adaptive,
            VERIFICATION => {
                let modes = [ClipVerification::Fast, ClipVerification::Full];
                let labels = modes.map(|mode| mode.label().to_owned());
                let current = modes
                    .iter()
                    .position(|&mode| mode == self.draft.verification);
                let Some(index) = self.pick(id, &labels, current)? else {
                    return Ok(());
                };
                self.draft.verification = modes[index];
            }
            // A confirmed live edit can finish after the user leaves Advanced.
            DISPLAY_GPU if self.editable(id)? => {
                self.draft.display_gpu = !self.draft.display_gpu;
            }
            VKEY | AKEY => {
                let names: Vec<_> = (1..=11).map(|i| format!("F{i}")).collect();
                let current = if id == VKEY {
                    self.draft.video_key
                } else {
                    self.draft.audio_key
                };
                let Some(n) = self.pick(id, &names, usize::from(current).checked_sub(1))? else {
                    return Ok(());
                };
                let key = (n + 1) as u8;
                if id == VKEY {
                    self.draft.video_key = key
                } else {
                    self.draft.audio_key = key
                }
            }
            GAME => self.draft.enabled[0] = !self.draft.enabled[0],
            CHIME => self.draft.chime = !self.draft.chime,
            MIX_DISCORD => self.draft.audio.discord.mix = !self.draft.audio.discord.mix,
            DISCORD if self.draft.enabled[2] => return self.forget_voice(voice::Input::Discord),
            DISCORD => {
                if !self.confirm(
                    "Record desktop Discord?",
                    if self.draft.audio.discord.mix {
                        "Allow desktop Discord audio until Kerwham exits, including automatic recordings? Calls, voices and alerts can be recorded on a separate track and included in the default mix."
                    } else {
                        "Allow desktop Discord audio until Kerwham exits, including automatic recordings? Calls, voices and alerts will have a separate track."
                    },
                ) {
                    return Ok(());
                }
                self.draft.enabled[2] = true;
            }
            MIC if self.draft.enabled[1] => return self.forget_voice(voice::Input::Microphone),
            MIC => {
                let list = voice::microphones()?;
                let mut labels = vec!["Off".to_owned()];
                labels.extend(
                    list.iter()
                        .map(|(_, name)| format!("Record including automatic starts · {name}")),
                );
                let anchor = if self.page == MIXER { APP_MIC } else { MIC };
                let Some(n) = self.pick(anchor, &labels, Some(0))? else {
                    return Ok(());
                };
                let Some(index) = n.checked_sub(1) else {
                    return self.form.text(NOTICE, "Microphone is off.");
                };
                self.mic = Some(list.into_iter().nth(index).ok_or(Error::NoAudio)?);
                self.draft.enabled[1] = true;
            }
            BROWSE => {
                if let Some(path) = folders::browse(self.form.hwnd, &self.draft.folder)? {
                    self.draft.folder = path;
                    if self.page == STORAGE {
                        self.scan()?;
                    }
                }
            }
            _ => return Ok(()),
        }
        self.preferences()?;
        self.form.text(
            NOTICE,
            if self.draft.video_key == self.draft.audio_key {
                "Choose different clip and sound keys."
            } else if matches!(id, MIC | DISCORD) {
                "This input is on for this launch. Choose Save settings to remember it."
            } else if id == MIX_DISCORD && self.draft.audio.discord.mix && !self.draft.enabled[2] {
                "Turn on Discord separately to record it."
            } else {
                "These settings apply to your next recording."
            },
        )
    }

    fn run(mut self, sign_in: bool) -> Result<(), Error> {
        if !sign_in || !self.tray.available() {
            self.form.show();
        } else if self.waiting_for_audio() {
            self.tray
                .notice("Waiting for saved audio devices. Detection will resume automatically.");
        } else if self.draft.system.is_some() && self.output_name.is_none() {
            self.tray
                .notice("Saved audio output unavailable. Review Audio mixer.");
        } else if self.draft.enabled[1] && self.mic.is_none() {
            self.tray
                .notice("Saved microphone unavailable. Open settings to review.");
        }
        loop {
            let action = self.next_action()?;
            let result = match action {
                Action::Quit => return Ok(()),
                Action::Tick => self.tick(),
                Action::Measure => self.diagnostics(),
                Action::Restore => self.tray.restore().map_err(Error::from),
                Action::Hide => {
                    self.diagnostics()?;
                    if !self.tray.available() {
                        self.tray.restore().map_err(Error::from)
                    } else {
                        Ok(())
                    }
                }
                _ if self.quitting => Ok(()),
                Action::Inspect => self.discover(),
                Action::Settled => self.settled(),
                Action::Suspend => {
                    self.after_stop = None;
                    self.suspend()
                }
                Action::Command(id) => self.command(id),
                Action::Menu => self.menu(),
                Action::Show => {
                    self.form.show();
                    self.diagnostics()
                }
            };
            if let Err(e) = result {
                self.form.text(NOTICE, &e.to_string())?;
                self.form.show();
            }
            if self.quitting && self.worker.is_none() {
                return Ok(());
            }
        }
    }
}
