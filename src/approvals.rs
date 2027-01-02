//! Both automatic modes pin the process and executable through the handoff.
//! The worker rechecks eligibility before creating a window capture item.
mod detection;
mod policy;
pub(crate) use policy::{Exclusion, automatic, foreground};
mod startup;
mod watch;
pub(crate) use startup::{set_sign_in, sign_in};
pub(crate) use watch::{Watch, unlocked};

use crate::{Error, identity::Process, output, picker};
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
    sync::Arc,
};
use windows::{
    Graphics::Capture::GraphicsCaptureItem,
    Win32::{
        Foundation::{ERROR_NO_MORE_FILES, HANDLE, HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Storage::FileSystem::*,
        System::{Diagnostics::ToolHelp::*, WinRT::Graphics::Capture::IGraphicsCaptureItemInterop},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HRESULT, Owned, factory},
};

const UNCERTAIN: Error =
    Error::Settings("Cannot verify one game window. Choose a window manually.");
const INVALID: Error = Error::Settings("Invalid game approval. Review approved games.");

/// A path alone cannot authorize an updated or replaced executable. Game
/// windows and application audio both use the same local file checks.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Executable {
    pub(crate) image: String,
    pub(crate) volume: u64,
    pub(crate) file: u128,
    pub(crate) changed: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Game {
    exe: Executable,
    class: String,
}

impl std::fmt::Debug for Game {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Game(<private>)")
    }
}

impl Game {
    /// The user approved this exact item through the system picker. Check
    /// both sides of the independent executable and class lookup.
    pub(crate) fn selected(source: &picker::Source) -> Result<Self, Error> {
        source.check()?;
        let window = Window::read(hwnd(source.window_id()))?.ok_or(UNCERTAIN)?;
        if window.pid != source.pid() {
            return Err(UNCERTAIN);
        }
        let process = Process::open(window.pid)?;
        let (game, _file) = Self::inspect(window, &process)?;
        source.check()?;
        Ok(game)
    }

    fn inspect(window: Window, process: &Process) -> Result<(Self, File), Error> {
        let class = window.class()?;
        let (exe, file) = Executable::inspect(process)?;
        if !valid_class(&class)
            || Window::read(hwnd(window.id))? != Some(window)
            || process.pid() != window.pid
            || process.exited()?
        {
            return Err(UNCERTAIN);
        }
        Ok((Self { exe, class }, file))
    }
}

impl Executable {
    pub(crate) fn inspect(process: &Process) -> Result<(Self, File), Error> {
        let path = process.image()?;
        let image = path.to_str().ok_or(UNCERTAIN)?.to_owned();
        if !valid_image(&image) {
            return Err(UNCERTAIN);
        }
        output::local(path.parent().ok_or(UNCERTAIN)?)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let mut id = FILE_ID_INFO::default();
        let mut info = FILE_BASIC_INFO::default();
        let mut link = BY_HANDLE_FILE_INFORMATION::default();
        let handle = HANDLE(file.as_raw_handle());
        // SAFETY: this method owns the read-only file, denies writes and
        // replacement, and provides the matching exclusive slots and sizes.
        unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )?;
            GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&raw mut info).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )?;
            GetFileInformationByHandle(handle, &mut link)?;
        }
        let exe = Self {
            image,
            volume: id.VolumeSerialNumber,
            file: u128::from_le_bytes(id.FileId.Identifier),
            changed: u64::try_from(info.ChangeTime).map_err(|_| UNCERTAIN)?,
        };
        if link.nNumberOfLinks != 1
            || info.FileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0)
                != 0
            || exe.file == 0
            || exe.changed == 0
            || exe.changed > process.created()
            || process.exited()?
        {
            return Err(UNCERTAIN);
        }
        Ok((exe, file))
    }

    pub(crate) fn valid(&self) -> bool {
        self.file != 0 && self.changed != 0 && valid_image(&self.image)
    }
}

impl Game {
    pub(crate) fn label(&self) -> &str {
        &self.exe.image
    }

    pub(crate) fn description(&self) -> String {
        format!("{} · {} · {}", self.class, self.exe.changed, self.label())
    }

    pub(crate) fn encode(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.exe.volume, self.exe.file, self.exe.changed, self.class, self.exe.image
        )
    }

    pub(crate) fn decode(value: &str) -> Result<Self, Error> {
        let mut fields = value.split('|');
        let mut next = || fields.next().ok_or(INVALID);
        let volume = next()?.parse().map_err(|_| INVALID)?;
        let file = next()?.parse().map_err(|_| INVALID)?;
        let changed = next()?.parse().map_err(|_| INVALID)?;
        let class = next()?.to_owned();
        let exe = Executable {
            volume,
            file,
            changed,
            image: next()?.into(),
        };
        if !exe.valid() || !valid_class(&class) || fields.next().is_some() {
            return Err(INVALID);
        }
        Ok(Self { exe, class })
    }
}

fn valid_image(image: &str) -> bool {
    let path = Path::new(image);
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    matches!(prefix.kind(), Prefix::Disk(_))
        && path.is_absolute()
        && image.len() <= 3072
        && !image.contains(['|', '*', '?', '<', '>', '"'])
        && !image.chars().any(char::is_control)
        && image.get(2..).is_some_and(|suffix| !suffix.contains(':'))
        && !path.components().any(|c| c == Component::ParentDir)
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

fn valid_class(class: &str) -> bool {
    !class.is_empty()
        && class.encode_utf16().count() < 256
        && !class.contains('|')
        && !class.chars().any(char::is_control)
        && !matches!(
            class,
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "ApplicationFrameWindow"
        )
}

fn hwnd(id: usize) -> HWND {
    HWND(std::ptr::without_provenance_mut(id))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Window {
    id: usize,
    pid: u32,
    thread: u32,
}

impl Window {
    fn read(handle: HWND) -> Result<Option<Self>, Error> {
        let mut pid = 0;
        let mut cloaked = 0u32;
        // SAFETY: query only scalar properties of a system-validated HWND.
        // No foreign window text or user input is read. The writable slots
        // are local to the calls and the handle is never dereferenced here.
        unsafe {
            let thread = GetWindowThreadProcessId(handle, Some(&mut pid));
            if thread == 0
                || pid == 0
                || pid == std::process::id()
                || handle == GetShellWindow()
                || handle == GetDesktopWindow()
                || GetAncestor(handle, GA_ROOTOWNER) != handle
                || !IsWindowVisible(handle).as_bool()
                || IsIconic(handle).as_bool()
                || (GetWindowLongW(handle, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) != 0
            {
                return Ok(None);
            }
            DwmGetWindowAttribute(handle, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4)?;
            Ok((cloaked == 0).then_some(Self {
                id: handle.0.addr(),
                pid,
                thread,
            }))
        }
    }

    fn class(self) -> Result<String, Error> {
        let mut name = [0u16; 257];
        // SAFETY: fixed writable UTF-16 array. Only the returned prefix is
        // decoded. The window remains borrowed and is validated again later.
        let n = unsafe { GetClassNameW(hwnd(self.id), &mut name) };
        String::from_utf16(name.get(..n as usize).ok_or(UNCERTAIN)?).map_err(|_| UNCERTAIN)
    }
}

/// Single-use handoff. No raw process or window pointer is shared.
pub(crate) struct Candidate {
    target: Arc<ReturnTarget>,
    returning: bool,
    _file: File,
}

/// One automatically selected game, retained only for this session. Share the
/// query handle to distinguish process exit from PID reuse. Never keep the
/// executable lock, WGC item or media alive while the game is minimized.
pub(crate) struct ReturnTarget {
    game: Game,
    process: Process,
    window: Window,
}

impl ReturnTarget {
    #[cfg(test)]
    pub(crate) fn for_exit_test((pid, id): (u32, usize)) -> Result<Arc<Self>, Error> {
        let process = Process::open(pid)?;
        let window = Window::read(hwnd(id))?.ok_or(UNCERTAIN)?;
        let (game, _) = Game::inspect(window, &process)?;
        Ok(Arc::new(Self {
            game,
            process,
            window,
        }))
    }

    fn matches(&self, other: &Self) -> Result<bool, Error> {
        Ok(self.window == other.window
            && self.game == other.game
            && self
                .process
                .matches_instance(other.process.pid(), other.process.created())?)
    }

    pub(crate) fn exit_code(&self) -> Result<Option<u32>, Error> {
        self.process.exit_code()
    }

    pub(crate) fn wait_handle(&self) -> std::os::windows::io::BorrowedHandle<'_> {
        self.process.wait_handle()
    }

    pub(crate) fn restored(
        &self,
        policy: &crate::settings::Settings,
    ) -> Result<Option<Candidate>, Error> {
        if foreground() != self.window.id {
            return Ok(None);
        }
        // Repeat ordinary policy checks, including exclusions and ambiguity.
        // An approval can normally start in the background, a return cannot.
        let Some(mut current) = automatic(policy)? else {
            return Ok(None);
        };
        // A foreground change during enumeration can produce a valid
        // match for a different game. Keep waiting for our original one.
        if foreground() != self.window.id {
            return Ok(None);
        }
        if !self.matches(&current.target)? {
            return Err(UNCERTAIN);
        }
        current.returning = true;
        Ok((foreground() == self.window.id).then_some(current))
    }
}

impl Candidate {
    fn new(game: Game, process: Process, window: Window, file: File) -> Self {
        Self {
            target: Arc::new(ReturnTarget {
                game,
                process,
                window,
            }),
            returning: false,
            _file: file,
        }
    }

    pub(crate) fn target(&self) -> Arc<ReturnTarget> {
        Arc::clone(&self.target)
    }

    #[cfg(test)]
    pub(crate) fn fixture(&self) -> (u32, usize) {
        (self.target.window.pid, self.target.window.id)
    }

    // A focus change can happen after the desktop has retired its watch.
    // Never use the new foreground window as a substitute for this target.
    fn check_focus(&self, required: bool) -> Result<(), Error> {
        if required && foreground() != self.target.window.id {
            return Err(if unlocked() {
                Error::GameFocusChanged
            } else {
                UNCERTAIN
            });
        }
        Ok(())
    }

    /// Re-enumerate on the receiving MTA and require the exact same match.
    pub(crate) fn bind(self, policy: &crate::settings::Settings) -> Result<picker::Source, Error> {
        let target = &self.target;
        let foreground_only =
            self.returning || policy.mode == crate::settings::CaptureMode::Detected;
        self.check_focus(foreground_only)?;
        let current = automatic(policy)?;
        self.check_focus(foreground_only)?;
        let current = current.ok_or(UNCERTAIN)?;
        if !target.matches(&current.target)? {
            return Err(UNCERTAIN);
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: the pinned process still owns this eligible window.
        // Revalidate the newly owned WGC item before starting any capture.
        let item = unsafe { interop.CreateForWindow(hwnd(target.window.id))? };
        let source = picker::Source::bind(item)?;
        if source.window_id() != target.window.id
            || source.pid() != target.window.pid
            || Game::selected(&source)? != target.game
            || target.process.exited()?
            || !unlocked()
        {
            return Err(UNCERTAIN);
        }
        self.check_focus(foreground_only)?;
        Ok(source)
    }
}

// Narrow by executable name before opening process handles. Never infer
// permission from the snapshot. A same-named inaccessible app fails closed.
fn candidates(approved: &[Game]) -> Result<Vec<u32>, Error> {
    let mut item = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: successful snapshot ownership transfers once to CloseHandle.
    // The initialized PROCESSENTRY32W is writable until enumeration ends.
    let snapshot = unsafe { Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?) };
    // SAFETY: snapshot and exclusive sized output outlive this call.
    unsafe {
        Process32FirstW(*snapshot, &mut item)?;
    }
    let mut pids = Vec::new();
    for _ in 0..32768 {
        let end = item
            .szExeFile
            .iter()
            .position(|&v| v == 0)
            .ok_or(UNCERTAIN)?;
        let name = String::from_utf16_lossy(&item.szExeFile[..end]);
        if approved.iter().any(|game| {
            Path::new(game.label())
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(&name))
        }) {
            if pids.len() >= 128 {
                return Err(UNCERTAIN);
            }
            pids.push(item.th32ProcessID);
        }
        // SAFETY: same snapshot and exclusive output as first read.
        if let Err(e) = unsafe { Process32NextW(*snapshot, &mut item) } {
            if e.code() == HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                return Ok(pids);
            }
            return Err(e.into());
        }
    }
    Err(UNCERTAIN)
}

struct Windows {
    ids: Vec<HWND>,
    pids: Vec<u32>,
}

unsafe extern "system" fn collect(handle: HWND, context: LPARAM) -> BOOL {
    let valid = std::panic::catch_unwind(|| {
        let mut pid = 0;
        // SAFETY: USER32 validates the borrowed HWND. EnumWindows lends one
        // live Windows for synchronous callbacks on this thread. No call
        // back to Windows while holding its exclusive reference.
        unsafe {
            if !IsWindowVisible(handle).as_bool() {
                return true;
            }
            GetWindowThreadProcessId(handle, Some(&mut pid));
            let windows = &mut *(context.0 as *mut Windows);
            if windows.pids.is_empty() || windows.pids.contains(&pid) {
                if windows.ids.len() >= 512 {
                    return false;
                }
                windows.ids.push(handle);
            }
        }
        true
    });
    BOOL::from(valid.unwrap_or(false))
}

fn enumerate(pids: Vec<u32>) -> Result<Vec<HWND>, Error> {
    let mut windows = Windows {
        ids: Vec::new(),
        pids,
    };
    // SAFETY: the context is an exclusive stack local until synchronous
    // enumeration returns. Callback rejection also rejects the entire scan.
    unsafe {
        EnumWindows(Some(collect), LPARAM((&raw mut windows) as isize)).map_err(|_| UNCERTAIN)?;
    }
    Ok(windows.ids)
}

/// Visible top-level owners on this desktop, solely to populate the audio
/// picker. An inaccessible window grants nothing. No text is queried.
pub(crate) fn visible_apps() -> Result<Vec<u32>, Error> {
    let mut owners = Vec::new();
    for handle in enumerate(Vec::new())? {
        if let Ok(Some(window)) = Window::read(handle)
            && !owners.contains(&window.pid)
        {
            if owners.len() == 128 {
                return Err(Error::Identity);
            }
            owners.push(window.pid);
        }
    }
    Ok(owners)
}

fn find(approved: &[Game], exclusions: &[Exclusion]) -> Result<Option<Candidate>, Error> {
    if approved.is_empty() {
        return Ok(None);
    }
    if approved.len() > 8 || !unlocked() {
        return Err(UNCERTAIN);
    }
    let pids = candidates(approved)?;
    if pids.is_empty() {
        return Ok(None);
    }
    let mut found = None;
    for handle in enumerate(pids)? {
        let Some(window) = Window::read(handle)? else {
            continue;
        };
        let process = Process::open(window.pid)?;
        let (game, file) = Game::inspect(window, &process)?;
        if Exclusion::blocks(exclusions, &game, &file)? {
            continue;
        }
        if !approved.contains(&game) || found.is_some() {
            return Err(UNCERTAIN);
        }
        found = Some(Candidate::new(game, process, window, file));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returning_requires_the_original_window_owner_and_game() -> Result<(), Error> {
        let target = || -> Result<ReturnTarget, Error> {
            let pid = std::process::id();
            Ok(ReturnTarget {
                game: Game::decode(r"1|2|3|SDL_app|X:\Games\cs2.exe")?,
                process: Process::open(pid)?,
                window: Window {
                    id: 1,
                    pid,
                    thread: 2,
                },
            })
        };
        let original = target()?;
        let mut other = target()?;
        assert!(original.matches(&other)?);
        other.window.id += 1;
        assert!(!original.matches(&other)?);
        other.window = original.window;
        other.window.thread += 1;
        assert!(!original.matches(&other)?);
        other.window = original.window;
        other.window.pid ^= 1;
        assert!(!original.matches(&other)?);
        other.window = original.window;
        other.game.exe.file ^= 1;
        assert!(!original.matches(&other)?);
        other.game = original.game.clone();
        other.game.class.push('2');
        assert!(!original.matches(&other)?);
        Ok(())
    }

    #[test]
    fn matching_pid_with_a_different_creation_time_is_a_different_instance() -> Result<(), Error> {
        let process = Process::open(std::process::id())?;
        assert!(process.matches_instance(process.pid(), process.created())?);
        assert!(!process.matches_instance(process.pid(), process.created() ^ 1)?);
        assert!(!process.matches_instance(process.pid() ^ 1, process.created())?);
        Ok(())
    }

    #[test]
    fn approval_is_bounded_and_has_no_implicit_wildcards() -> Result<(), Error> {
        let encoded = r"21|67|13|GameClass|X:\Games\オフライン.exe";
        let game = Game::decode(encoded)?;
        assert_eq!(game.encode(), encoded);
        assert_eq!(game.label(), r"X:\Games\オフライン.exe");
        assert!(!format!("{game:?}").contains("Games"));
        for invalid in [
            "game.exe",
            r"21|67|13|GameClass|\\network\share\game.exe",
            r"21|67|13|GameClass|X:\Games\..\game.exe",
            r"21|67|13|GameClass|X:\game.exe:other.exe",
            r"21|67|13|GameClass|X:\*.exe",
            r"21|67|13|GameClass|X:\game.exe|",
            r"21|0|13|GameClass|X:\game.exe",
            r"21|67|0|GameClass|X:\game.exe",
            r"21|67|13|Progman|X:\game.exe",
            r"21|67|13||X:\game.exe",
            "21|67|13|GameClass|X:\\broken\nname.exe",
        ] {
            assert!(Game::decode(invalid).is_err());
        }
        for altered in [
            encoded.replace("21|", "22|"),
            encoded.replace("|67|", "|68|"),
            encoded.replace("|13|", "|14|"),
            encoded.replace("GameClass", "OtherClass"),
            encoded.replace("オフライン", "renamed"),
        ] {
            assert_ne!(Game::decode(&altered)?, game);
        }
        assert!(find(&[], &[])?.is_none());
        assert!(find(&vec![game; 9], &[]).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "requires an unlocked desktop and two generated FFplay windows. No recording"]
    fn only_one_revalidated_game_can_bind() -> Result<(), Error> {
        use crate::fixture_window::Window;
        let _mta = crate::initialize()?;
        assert!(unlocked());
        let mut first = Window::silent_motion()?;
        let source = first.source()?;
        let approved = [Game::selected(&source)?];
        let candidate = || find(&approved, &[])?.ok_or(UNCERTAIN);
        let mut policy = crate::settings::Settings::defaults(std::env::temp_dir());
        policy.mode = crate::settings::CaptureMode::Approved;
        policy.games = approved.to_vec();
        let verified = candidate()?.bind(&policy)?;
        assert_eq!(verified.pid(), source.pid());
        assert_eq!(verified.window_id(), source.window_id());
        drop(verified);
        let revoked = candidate()?;
        policy.games.clear();
        assert!(revoked.bind(&policy).is_err());
        policy.games = approved.to_vec();
        let denied = candidate()?;
        policy
            .exclusions
            .push(Exclusion::decode(approved[0].label())?);
        assert!(automatic(&policy)?.is_none());
        assert!(find(&approved, &policy.exclusions)?.is_none());
        assert!(denied.bind(&policy).is_err());
        policy.exclusions.clear();
        let mut replaced = approved.clone();
        replaced[0].exe.file ^= 1;
        assert!(find(&replaced, &[]).is_err());
        let mut reused = candidate()?;
        Arc::get_mut(&mut reused.target)
            .ok_or(UNCERTAIN)?
            .window
            .thread ^= 1;
        assert!(reused.bind(&policy).is_err());
        let stale = candidate()?;
        let second = Window::silent_motion()?;
        assert!(find(&approved, &[]).is_err());
        first.stop()?;
        assert!(stale.bind(&policy).is_err());
        assert_eq!(candidate()?.bind(&policy)?.pid(), second.source()?.pid());
        Ok(())
    }
}
