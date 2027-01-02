//! An exclusion can only narrow the current grant. Match the full image
//! path independently of file ID, timestamp, process and window class so
//! replacing a game at its existing path does not undo the exclusion.
use super::*;
use crate::settings::{CaptureMode, Settings};
use windows::Win32::Foundation::RECT;

#[derive(Clone)]
pub(crate) struct Exclusion {
    path: String,
    key: String,
}

impl Exclusion {
    /// Resolve the same long drive path for a Shell selection and a running
    /// game. A short (8.3) name must not bypass an exclusion after an update.
    pub(crate) fn selected(path: &Path) -> Result<Self, Error> {
        output::local(path.parent().ok_or(UNCERTAIN)?)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)?;
        use std::os::windows::fs::MetadataExt;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(UNCERTAIN);
        }
        Self::resolved(&file)
    }

    fn resolved(file: &File) -> Result<Self, Error> {
        let mut buf = [0u16; 3072 + 5];
        // SAFETY: file owns this live handle. Windows borrows the exclusive
        // array only for this call. Reject errors and insufficient capacity.
        let len = unsafe {
            GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, FILE_NAME_NORMALIZED)
        } as usize;
        if len == 0 || len >= buf.len() {
            return Err(UNCERTAIN);
        }
        let path = String::from_utf16(&buf[..len]).map_err(|_| UNCERTAIN)?;
        Self::decode(path.strip_prefix(r"\\?\").ok_or(UNCERTAIN)?)
    }

    pub(super) fn blocks(rules: &[Self], game: &Game, file: &File) -> Result<bool, Error> {
        Ok(!rules.is_empty()
            && (rules.contains(&Self::decode(game.label())?)
                || rules.contains(&Self::resolved(file)?)))
    }

    pub(crate) fn decode(path: &str) -> Result<Self, Error> {
        if !valid_image(path)
            || path.contains('/')
            || path
                .split('\\')
                .skip(1)
                .any(|p| p.is_empty() || p.ends_with(['.', ' ']))
        {
            return Err(Error::Settings(
                "Choose a local game executable (.exe) to exclude.",
            ));
        }
        Ok(Self {
            path: path.to_owned(),
            key: path.to_uppercase(),
        })
    }
    pub(crate) fn encode(&self) -> &str {
        &self.path
    }
}
impl std::fmt::Debug for Exclusion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Exclusion(<private>)")
    }
}
impl PartialEq for Exclusion {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for Exclusion {}

pub(crate) fn foreground() -> usize {
    // SAFETY: only an opaque identifier. Null means no active window.
    unsafe { GetForegroundWindow().0.addr() }
}

fn large_enough(handle: HWND) -> bool {
    let mut size = RECT::default();
    // SAFETY: USER32 checks the borrowed handle. No content is accessed.
    unsafe { GetClientRect(handle, &mut size).is_ok() && size.right >= 640 && size.bottom >= 360 }
}

fn interactive(handle: HWND) -> bool {
    // SAFETY: read only the style bits of the borrowed window.
    unsafe {
        GetWindowLongW(handle, GWL_EXSTYLE) as u32 & (WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0) == 0
    }
}

fn playable(handle: HWND) -> bool {
    large_enough(handle) && interactive(handle)
}

pub(super) fn small_game(id: usize) -> Option<Window> {
    let handle = hwnd(id);
    if large_enough(handle) || !interactive(handle) {
        return None;
    }
    let window = Window::read(handle).ok()??;
    detection::known_class(&window.class().ok()?).then_some(window)
}

fn detected(exclusions: &[Exclusion]) -> Result<Option<Candidate>, Error> {
    let handle = hwnd(foreground());
    // Unknown and inaccessible foreground apps are routine. Don't open a
    // process until a visible, substantial game-class window is in front.
    let Ok(Some(window)) = Window::read(handle) else {
        return Ok(None);
    };
    if !playable(handle) || !detection::known_class(&window.class()?) {
        return Ok(None);
    }
    let Ok(process) = Process::open(window.pid) else {
        return Ok(None);
    };
    let Ok((game, file)) = Game::inspect(window, &process) else {
        return Ok(None);
    };
    if !detection::is_game(game.label(), &game.class)
        || Exclusion::blocks(exclusions, &game, &file)?
    {
        return Ok(None);
    }
    // Other processes never compete for foreground. Reject an ambiguous
    // owner with several substantial top-level windows instead of guessing.
    for other in enumerate(vec![window.pid])? {
        if other != handle && playable(other) && Window::read(other)?.is_some() {
            return Err(UNCERTAIN);
        }
    }
    if foreground() != window.id || !playable(handle) || !unlocked() {
        return Ok(None);
    }
    Ok(Some(Candidate::new(game, process, window, file)))
}

pub(crate) fn automatic(settings: &Settings) -> Result<Option<Candidate>, Error> {
    match settings.mode {
        CaptureMode::Manual => Ok(None),
        CaptureMode::Approved => {
            if settings.exclusions.is_empty() {
                return find(&settings.games, &[]);
            }
            let mut allowed = Vec::new();
            for game in &settings.games {
                if !settings
                    .exclusions
                    .contains(&Exclusion::decode(game.label())?)
                {
                    allowed.push(game.clone());
                }
            }
            find(&allowed, &settings.exclusions)
        }
        CaptureMode::Detected => detected(&settings.exclusions),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_and_running_image_use_the_same_long_path() -> Result<(), Error> {
        let image = std::env::current_exe()?;
        let rule = Exclusion::selected(&image)?;
        let file = File::open(&image)?;
        let mut game = Game::decode(&format!("1|2|3|Test|{}", rule.encode()))?;
        // Simulate a process reporting an alias. The opened file is decisive.
        game.exe.image = r"X:\OTHER~1\SHORT~1.EXE".into();
        assert!(Exclusion::blocks(
            std::slice::from_ref(&rule),
            &game,
            &file
        )?);
        let input = output::wide(&image)?;
        let mut buf = [0u16; 3073];
        // SAFETY: terminated input and distinct output live through the call.
        let n = unsafe { GetShortPathNameW(windows::core::PCWSTR(input.as_ptr()), Some(&mut buf)) }
            as usize;
        if n > 0 && n < buf.len() {
            let short = String::from_utf16(&buf[..n]).map_err(|_| UNCERTAIN)?;
            assert_eq!(Exclusion::selected(Path::new(&short))?, rule);
            eprintln!("Distinct 8.3 alias available: {}", short != rule.encode());
        }
        Ok(())
    }

    #[test]
    fn exclusions_are_private_path_rules_and_never_grant_access() -> Result<(), Error> {
        let a = Exclusion::decode(r"D:\Übung\Sample.exe")?;
        assert_eq!(a, Exclusion::decode(r"d:\übung\SAMPLE.EXE")?);
        assert_ne!(a, Exclusion::decode(r"C:\Übung\Sample.exe")?);
        assert!(!format!("{a:?}").contains("Sample"));
        for invalid in [
            r"game.exe",
            r"\\pc\share\game.exe",
            r"C:\..\game.exe",
            r"C:\a\.\game.exe",
            r"C:\*\game.exe",
            r"C:\foo.bat",
            r"C:\foo.exe:bar.exe",
            "C:\\a\\b\n.exe",
        ] {
            assert!(Exclusion::decode(invalid).is_err());
        }
        let mut settings = Settings::defaults(std::env::temp_dir());
        settings
            .games
            .push(Game::decode(r"1|2|3|GameClass|D:\Übung\Sample.exe")?);
        assert!(automatic(&settings)?.is_none());
        settings.mode = CaptureMode::Approved;
        settings.exclusions.push(a);
        assert!(automatic(&settings)?.is_none());
        Ok(())
    }
}
