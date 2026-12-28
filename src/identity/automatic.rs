//! Automatic tracks discover active render sessions on the calling MTA.
//! Enumeration never opens an audio client. Only executable basenames
//! travel with media. Process handles and paths stay with the recorder.
use super::{
    Process,
    apps::{session, shared_host},
    descends, snapshot,
};
use crate::{Error, approvals::unlocked, stop};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{S_FALSE, S_OK},
        Media::Audio::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::Interface,
};

pub(crate) struct Candidate {
    pub(crate) process: Process,
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

const LIMIT: Error = Error::Settings("Too many audio devices or sessions for automatic tracks.");

fn active_process(control: &IAudioSessionControl2) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: The session and its vtable stay alive on this MTA throughout
    // these synchronous calls. GetProcessId writes only the local DWORD.
    // The generated Result wrapper discards AUDCLNT_S_NO_SINGLE_PROCESS,
    // which has a PID but does not identify an unambiguous renderer.
    unsafe {
        if control.GetState().ok()? != AudioSessionStateActive
            || control.IsSystemSoundsSession() != S_FALSE
            || (control.vtable().GetProcessId)(control.as_raw(), &mut pid) != S_OK
            || pid == 0
        {
            return None;
        }
    }
    Some(pid)
}

type Instance = (u32, u64);

fn instance(p: &Process) -> Instance {
    (p.pid(), p.created())
}

// A browser's renderer can be a child of an already bound root. Remember
// which sets have been examined, never candidate paths, handles or permission
// to open clients. Reconcile even unchanged sets for non-rendering parent
// changes and transient failures to identify an otherwise active process.
struct Scan {
    at: Instant,
    game: Instance,
    bound: [Option<Instance>; 3],
    active: Vec<Instance>,
}

impl Scan {
    fn unchanged(
        &self,
        now: Instant,
        game: Instance,
        bound: [Option<Instance>; 3],
        active: impl Iterator<Item = Instance>,
    ) -> bool {
        now.duration_since(self.at) < Duration::from_secs(2)
            && self.game == game
            && self.bound == bound
            && self.active.iter().copied().eq(active)
    }
}

/// Keep just the endpoint enumerator and one bounded scan on this MTA.
/// Always refresh endpoints and sessions. A dormant browser can resume
/// audio without creating a process, window or audio session.
#[derive(Default)]
pub(crate) struct Watch {
    devices: Option<IMMDeviceEnumerator>,
    recent: Option<Scan>,
}

impl Watch {
    pub(crate) fn invalidate(&mut self) {
        self.recent = None;
    }

    pub(crate) fn discover(
        &mut self,
        game: &Process,
        bound: [Option<&Process>; 3],
    ) -> Result<Vec<Candidate>, Error> {
        // Any error, empty set or return to directly bound roots clears
        // this entry. A reappearing renderer must get a fresh tree check.
        let previous = self.recent.take();
        if !unlocked() || game.exited()? {
            return Err(Error::Identity);
        }
        if self.devices.is_none() {
            // SAFETY: the watcher owns the calling MTA until Watch drops.
            self.devices =
                Some(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)? });
        }
        let devices = self.devices.as_ref().ok_or(Error::Identity)?;
        let mut active = match renderers(devices, game.pid()) {
            Ok(list) => list,
            Err(e) => {
                self.devices = None;
                return Err(e);
            }
        };
        // No process snapshot or image queries for a known set. An unknown
        // renderer requires checking the WHOLE set for parent/child overlap.
        if already_bound(&active, bound) {
            return Ok(Vec::new());
        }
        let now = Instant::now();
        let roots = bound.map(|p| p.map(instance));
        active.sort_unstable_by_key(Process::pid);
        let ids = || active.iter().map(instance);
        if let Some(scan) = previous
            && scan.unchanged(now, instance(game), roots, ids())
            && bound
                .iter()
                .flatten()
                .all(|p| matches!(p.exited(), Ok(false)))
        {
            // Keep the original timestamp. A hit cannot postpone reconciliation.
            self.recent = Some(scan);
            return Ok(Vec::new());
        }
        let scan = Scan {
            at: now,
            game: instance(game),
            bound: roots,
            active: ids().collect(),
        };
        let (candidates, complete) = resolve(game, active)?;
        if complete {
            self.recent = Some(scan);
        }
        Ok(candidates)
    }
}

fn already_bound(active: &[Process], bound: [Option<&Process>; 3]) -> bool {
    active.iter().all(|p| {
        bound
            .iter()
            .flatten()
            .any(|b| b.matches_instance(p.pid(), p.created()).unwrap_or(false))
    })
}

fn renderers(devices: &IMMDeviceEnumerator, game: u32) -> Result<Vec<Process>, Error> {
    let mut pinned = HashMap::new();
    let mut remaining = 512;
    // SAFETY: Every COM interface stays on the calling MTA. Child interfaces
    // go out of scope before their enumerator. Only process handles escape.
    unsafe {
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let count = outputs.GetCount()?;
        if count > 64 {
            return Err(LIMIT);
        }
        for index in 0..count {
            if stop::cancelled() {
                return Err(Error::Cancelled);
            }
            // A device can disappear mid-scan. Other outputs remain eligible.
            let Ok(manager) = outputs.Item(index).and_then(|device| {
                device.Activate::<IAudioSessionManager2>(CLSCTX_INPROC_SERVER, None)
            }) else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            let count = sessions.GetCount()?;
            if !(0..=remaining).contains(&count) {
                return Err(LIMIT);
            }
            remaining -= count;
            for i in 0..count {
                if stop::cancelled() {
                    return Err(Error::Cancelled);
                }
                if let Ok(control) = sessions.GetSession(i).and_then(|s| s.cast())
                    && let Some(pid) = active_process(&control)
                    && pid != game
                    && pid != std::process::id()
                    && let std::collections::hash_map::Entry::Vacant(slot) = pinned.entry(pid)
                    && let Ok(process) = Process::open(pid)
                    && active_process(&control) == Some(pid)
                {
                    slot.insert(process);
                }
            }
        }
    }
    Ok(pinned.into_values().collect())
}

fn eligible_name(name: &str) -> bool {
    kerwham::Source::valid_app_name(name) && !shared_host(name)
}

// Sessions often belong to chrome.exe or Electron utility children. Climb
// only live parents of the same image, never a different app or a launcher.
// A recycled parent ID cannot promote a newer process to the capture root.
fn candidate(
    mut process: Process,
    parents: &HashMap<u32, u32>,
    local: u32,
) -> Result<Option<Candidate>, Error> {
    if session(process.pid())? != local {
        return Ok(None);
    }
    let image = process.image()?;
    let Some(name) = image
        .file_name()
        .and_then(|part| part.to_str())
        .filter(|name| eligible_name(name))
    else {
        return Ok(None);
    };
    for _ in 0..128 {
        let pid = *parents.get(&process.pid()).ok_or(Error::Identity)?;
        if let Ok(parent) = Process::open(pid)
            && parent.created() <= process.created()
            && parent.image().is_ok_and(|path| path == image)
            && session(pid)? == local
            && !process.exited()?
        {
            process = parent;
            continue;
        }
        if process.exited()? {
            return Err(Error::Identity);
        }
        return Ok(Some(Candidate {
            process,
            name: name.to_owned(),
            path: image,
        }));
    }
    Err(Error::Identity)
}

// Discard the game and the recorder's ancestors *before* looking for
// overlaps. A rejected launcher cannot supply a sibling app's sound.
fn eligible_tree(
    parents: &HashMap<u32, u32>,
    pid: u32,
    game: u32,
    recorder: u32,
) -> Result<bool, Error> {
    Ok(!descends(parents, pid, game)?
        && !descends(parents, game, pid)?
        && !descends(parents, recorder, pid)?)
}

fn independent(
    parents: &HashMap<u32, u32>,
    pid: u32,
    is_candidate: impl Fn(u32) -> bool,
) -> Result<bool, Error> {
    // If a parent app and its differently named helper both render, the
    // parent loopback already includes the helper. Only expose one candidate.
    let mut child = pid;
    for _ in 0..128 {
        let Some(&parent) = parents.get(&child) else {
            return Ok(true);
        };
        if parent == 0 {
            return Ok(true);
        }
        if is_candidate(parent) {
            return Ok(false);
        }
        child = parent;
    }
    Err(Error::Identity)
}

/// Return pinned, disjoint process trees. Never match a new process to an
/// old slot by basename. Recheck active roots before starting their clients.
fn resolve(game: &Process, active: Vec<Process>) -> Result<(Vec<Candidate>, bool), Error> {
    let me = std::process::id();
    let local = session(me)?;
    let (parents, _) = snapshot(None)?;
    if !parents.contains_key(&game.pid()) || !parents.contains_key(&me) {
        return Err(Error::Identity);
    }
    let mut roots = HashMap::new();
    let mut complete = true;
    for process in active {
        if stop::cancelled() {
            return Err(Error::Cancelled);
        }
        // A rejected host can stay rejected until reconciliation. A query
        // failure must be retried next tick without blocking other sources.
        let app = match candidate(process, &parents, local) {
            Ok(Some(app)) => app,
            Ok(None) => continue,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        if eligible_tree(&parents, app.process.pid(), game.pid(), me)? {
            roots.insert(app.process.pid(), app);
        }
    }
    let mut selected = Vec::new();
    for (&pid, app) in &roots {
        if app.process.exited()? {
            complete = false;
        } else if independent(&parents, pid, |id| roots.contains_key(&id))? {
            selected.push(pid);
        }
    }
    let mut result: Vec<_> = selected
        .into_iter()
        .filter_map(|pid| roots.remove(&pid))
        .collect();
    result.sort_by_cached_key(|app| {
        (
            app.name.to_lowercase(),
            app.process.created(),
            app.process.pid(),
        )
    });
    if game.exited()? || !unlocked() {
        return Err(Error::Identity);
    }
    Ok((result, complete))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unchanged_rendering_set_can_skip_the_next_snapshot() {
        let at = Instant::now();
        let game = (1, 10);
        let bound = [Some((2, 20)), None, None];
        // An app's rendering child and a shared host can both be stable.
        let active = [(3, 30), (4, 40)];
        let scan = Scan {
            at,
            game,
            bound,
            active: active.to_vec(),
        };
        let tick = at + Duration::from_millis(350);
        assert!(scan.unchanged(tick, game, bound, active.into_iter()));
        assert!(!scan.unchanged(tick, game, bound, [].into_iter()));
        assert!(!scan.unchanged(tick, game, bound, [(3, 30)].into_iter()));
        assert!(!scan.unchanged(tick, game, bound, [(3, 30), (4, 41)].into_iter()));
        assert!(!scan.unchanged(tick, game, [None; 3], active.into_iter()));
        assert!(!scan.unchanged(tick, (1, 11), bound, active.into_iter()));
        assert!(!scan.unchanged(at + Duration::from_secs(2), game, bound, active.into_iter()));
        let mut watch = Watch {
            recent: Some(scan),
            ..Watch::default()
        };
        watch.invalidate();
        assert!(watch.recent.is_none());
    }

    #[test]
    fn accepts_browsers_only_as_whole_apps_and_rejects_shared_hosts() {
        for app in ["Chrome.EXE", "msedge.exe", "Discord.exe", "Música.exe"] {
            assert!(eligible_name(app));
        }
        for invalid in [
            "Kerwham.exe",
            "KERWHAM-EDITOR.EXE",
            "svchost.exe",
            "explorer.exe",
            "msedgewebview2.exe",
            ".exe",
            "x.exe ",
            "x\n.exe",
            "x\u{202e}.exe",
            "folder/name.exe",
            r"folder\name.exe",
            &format!("{}.exe", "a".repeat(77)),
        ] {
            assert!(!eligible_name(invalid));
        }
    }

    #[test]
    fn trees_cannot_overlap_game_recorder_or_other_app_audio() -> Result<(), Error> {
        let parents = HashMap::from([
            (1, 0),
            (2, 1),
            (3, 2), // game, its launcher and child
            (4, 0),
            (5, 4),
            (6, 5),
            (7, 0), // browser and a second root
            (8, 0),
            (9, 8), // recorder and its parent
        ]);
        for pid in [1, 2, 3, 8, 9] {
            assert!(!eligible_tree(&parents, pid, 2, 9)?);
        }
        for pid in [5, 6] {
            assert!(!independent(&parents, pid, |id| id == 4)?);
        }
        for pid in [4, 7] {
            assert!(eligible_tree(&parents, pid, 2, 9)?);
            assert!(independent(&parents, pid, |id| id == 4)?);
        }
        assert!(independent(&HashMap::from([(4, 5), (5, 4)]), 4, |_| false).is_err());
        Ok(())
    }

    #[test]
    fn a_rendering_parent_excluded_from_capture_does_not_hide_chrome() -> Result<(), Error> {
        let parents = HashMap::from([(1, 0), (2, 1), (3, 1), (4, 3), (5, 3)]);
        let (game, recorder, chrome) = (2, 3, 4);
        let mut eligible = Vec::new();
        for pid in [1, 2, 3, 4, 5] {
            if eligible_tree(&parents, pid, game, recorder)? {
                eligible.push(pid);
            }
        }
        assert_eq!(eligible, [4, 5]);
        assert!(independent(&parents, chrome, |id| eligible.contains(&id))?);
        Ok(())
    }

    #[test]
    #[ignore = "starts a same-image helper with a private pipe, no audio or desktop required"]
    fn same_image_renderer_uses_parent_tree() -> Result<(), Error> {
        use std::{
            io::Read,
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        use windows::Win32::System::Threading::CREATE_NO_WINDOW;
        const CHILD: &str = "KERWHAM_TEST_RENDERER_CHILD";
        if std::env::var_os(CHILD).is_some() {
            // Child::wait or parent teardown closes the private input pipe.
            let _ = std::io::stdin().read(&mut [0])?;
            return Ok(());
        }
        let mut child = Command::new(std::env::current_exe()?)
            .creation_flags(CREATE_NO_WINDOW.0)
            .args([
                "--ignored",
                "--exact",
                "identity::automatic::tests::same_image_renderer_uses_parent_tree",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let me = std::process::id();
        let resolved = (|| {
            let helper = Process::open(child.id())?;
            let (parents, _) = snapshot(None)?;
            candidate(helper, &parents, session(me)?)
        })();
        assert!(child.wait()?.success());
        assert_eq!(resolved?.ok_or(Error::Identity)?.process.pid(), me);
        Ok(())
    }

    #[test]
    #[ignore = "requires an unlocked desktop and active playback device. Silent generated media, metadata only"]
    fn active_renderers_appear_and_retire() -> Result<(), Error> {
        use crate::fixture_window::Window;
        let _mta = crate::initialize()?;
        let game_window = Window::silent_motion()?;
        let game = Process::open(game_window.source()?.pid())?;
        let mut app_window = Window::silent_motion()?;
        let pid = app_window.source()?.pid();
        let start = Instant::now();
        let mut watch = Watch::default();
        let app = loop {
            let candidates = watch.discover(&game, [None; 3])?;
            assert!(!candidates.iter().any(|c| c.process.pid() == game.pid()));
            if let Some(app) = candidates.into_iter().find(|c| c.process.pid() == pid) {
                break app;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(Error::Identity);
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(app.name.eq_ignore_ascii_case("ffplay.exe"));
        assert!(app.path == app.process.image()?);
        Process::separate(&[&game, &app.process])?;
        assert!(watch.devices.is_some());
        let captured = [Some(&app.process), None, None];
        let roots = [Process::open(pid)?];
        assert!(already_bound(&roots, captured));
        assert!(!already_bound(&roots, [None; 3]));
        assert!(!already_bound(
            &[Process::open(pid)?, Process::open(game.pid())?],
            captured
        ));
        app_window.stop()?;
        assert!(app.process.exited()?);
        assert!(!already_bound(&roots, captured));
        assert!(
            !watch
                .discover(&game, [None; 3])?
                .iter()
                .any(|c| c.process.pid() == pid)
        );
        Ok(())
    }
}
