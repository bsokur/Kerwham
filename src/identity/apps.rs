//! A visible window is a discovery hint. Consent covers one exact local
//! executable and its descendants, including when minimized on a later run.
use super::{Process, descends, snapshot, unique_root};
use crate::{
    Error,
    approvals::{Executable, unlocked, visible_apps},
};
use std::{collections::HashMap, fmt};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;

const INVALID: Error =
    Error::Settings("Invalid application audio selection. Select the app again.");
const UNAVAILABLE: Error = Error::Settings(
    "Audio app missing, changed or ambiguous. Start one copy, select it again or turn it off.",
);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Application(Executable);

impl fmt::Debug for Application {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Application(<private>)")
    }
}

impl Application {
    pub(crate) fn path(&self) -> &str {
        &self.0.image
    }

    pub(crate) fn name(&self) -> &str {
        self.path().rsplit('\\').next().unwrap_or_default()
    }

    fn checked(exe: Executable) -> Result<Self, Error> {
        let app = Self(exe);
        if !app.0.valid()
            || app.path().contains('/')
            || app
                .path()
                .chars()
                .any(|c| matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            || !app.path().get(3..).is_some_and(|suffix| {
                suffix
                    .split('\\')
                    .all(|part| !part.is_empty() && !part.ends_with([' ', '.']))
            })
            || !dedicated(app.name())
        {
            return Err(INVALID);
        }
        Ok(app)
    }

    pub(crate) fn encode(&self) -> String {
        let exe = &self.0;
        format!("{}|{}|{}|{}", exe.volume, exe.file, exe.changed, exe.image)
    }

    pub(crate) fn decode(value: &str) -> Result<Self, Error> {
        let mut fields = value.split('|');
        let mut next = || fields.next().ok_or(INVALID);
        let app = Self::checked(Executable {
            volume: next()?.parse().map_err(|_| INVALID)?,
            file: next()?.parse().map_err(|_| INVALID)?,
            changed: next()?.parse().map_err(|_| INVALID)?,
            image: next()?.to_owned(),
        })?;
        if fields.next().is_some() || app.encode() != value {
            return Err(INVALID);
        }
        Ok(app)
    }

    #[cfg(test)]
    pub(crate) fn fixture(name: &str) -> Result<Self, Error> {
        let app = Self::decode(&format!(r"17|21|99|X:\Apps\{name}"))?;
        if app.name() != name {
            return Err(INVALID);
        }
        Ok(app)
    }

    /// Query metadata only, on request. Never expose window titles, command
    /// lines or individual helper processes to the selection menu.
    pub(crate) fn running() -> Result<Vec<Self>, Error> {
        if !unlocked() {
            return Err(UNAVAILABLE);
        }
        let mut apps = Vec::new();
        for pid in visible_apps().map_err(|_| UNAVAILABLE)? {
            if let Ok(process) = Process::open(pid)
                && let Ok((exe, _file)) = Executable::inspect(&process)
                && let Ok(app) = Self::checked(exe)
                && app.root().is_ok_and(|root| root == pid)
                && !process.exited()?
            {
                apps.push(app);
            }
        }
        apps.sort_by_cached_key(|app| app.name().to_lowercase());
        Ok(apps)
    }

    fn root(&self) -> Result<u32, Error> {
        let (parents, candidates) = snapshot(Some(self.name()))?;
        let root = unique_root(&parents, &candidates)?;
        let me = std::process::id();
        if descends(&parents, me, root)? || session(root)? != session(me)? {
            return Err(UNAVAILABLE);
        }
        Ok(root)
    }

    /// Re-resolve every launch. No PID is serialized or used as permission.
    pub(crate) fn resolve(&self) -> Result<Process, Error> {
        let pid = self.root().map_err(|_| UNAVAILABLE)?;
        let mut process = Process::open(pid).map_err(|_| UNAVAILABLE)?;
        self.verify(&process).map_err(|_| UNAVAILABLE)?;
        process.application = Some(self.clone());
        Ok(process)
    }

    fn verify(&self, process: &Process) -> Result<(), Error> {
        let (exe, _file) = Executable::inspect(process)?;
        if self.0 != exe || !unlocked() || self.root()? != process.pid() || process.exited()? {
            return Err(UNAVAILABLE);
        }
        Ok(())
    }
}

// Shared hosts cannot isolate a specific tab or client. Discord must always
// use its dedicated publisher and installation checks, including on reload.
fn dedicated(name: &str) -> bool {
    name.len() > 4
        && name.len() <= 80
        && name.trim() == name
        && !shared_host(name)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "discord.exe"
                | "discordptb.exe"
                | "discordcanary.exe"
                | "discorddevelopment.exe"
                | "chrome.exe"
                | "chromium.exe"
                | "msedge.exe"
                | "firefox.exe"
                | "brave.exe"
                | "opera.exe"
                | "opera_gx.exe"
                | "vivaldi.exe"
                | "iexplore.exe"
                | "browser.exe"
                | "waterfox.exe"
                | "librewolf.exe"
                | "zen.exe"
        )
}

pub(super) fn shared_host(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "applicationframehost.exe"
            | "explorer.exe"
            | "runtimebroker.exe"
            | "svchost.exe"
            | "shellexperiencehost.exe"
            | "searchhost.exe"
            | "startmenuexperiencehost.exe"
            | "conhost.exe"
            | "windowsterminal.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "rundll32.exe"
            | "dllhost.exe"
            | "msedgewebview2.exe"
            | "steam.exe"
            | "steamwebhelper.exe"
            | "kerwham.exe"
            | "kerwham-editor.exe"
    )
}

pub(super) fn session(pid: u32) -> Result<u32, Error> {
    let mut value = 0;
    // SAFETY: this synchronous metadata query writes one local u32. The PID
    // is only a hint until the owning process handle passes its final check.
    unsafe { ProcessIdToSessionId(pid, &mut value)? };
    Ok(value)
}

fn disjoint(parents: &HashMap<u32, u32>, pids: &[u32]) -> Result<(), Error> {
    for (i, &pid) in pids.iter().enumerate() {
        if !parents.contains_key(&pid) {
            return Err(Error::Identity);
        }
        for &other in &pids[..i] {
            if descends(parents, pid, other)? || descends(parents, other, pid)? {
                return Err(Error::Identity);
            }
        }
    }
    Ok(())
}

impl Process {
    /// Check immediately before and after activation, even when game sound
    /// is disabled. A game nested in another tree cannot be isolated.
    pub(crate) fn separate(roots: &[&Self]) -> Result<(), Error> {
        if roots.is_empty() || roots.len() > 4 {
            return Err(Error::Identity);
        }
        let local = session(std::process::id())?;
        for process in roots {
            if let Some(app) = &process.application {
                app.verify(process).map_err(|_| UNAVAILABLE)?;
            }
            if session(process.pid())? != local {
                return Err(Error::Identity);
            }
        }
        let (parents, _) = snapshot(None)?;
        let pids: Vec<_> = roots.iter().map(|root| root.pid()).collect();
        disjoint(&parents, &pids)?;
        for process in roots {
            let current = Self::open(process.pid())?;
            if !process.matches_instance(current.pid(), current.created())? {
                return Err(Error::Identity);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_reject_shared_hosts_and_require_exact_private_identity() -> Result<(), Error> {
        let app = Application::fixture("Selected.exe")?;
        assert_eq!(app.name(), "Selected.exe");
        assert_eq!(Application::decode(&app.encode())?, app);
        assert!(!format!("{app:?}").contains(app.name()));
        for value in [
            r"17|22|99|X:\Apps\Selected.exe",
            r"17|21|98|X:\Apps\Selected.exe",
            r"18|21|99|X:\Apps\Selected.exe",
            r"17|21|99|X:\Other\Selected.exe",
        ] {
            assert_ne!(Application::decode(value)?, app);
        }
        for name in [
            "dIsCoRd.Exe",
            "Chrome.exe",
            "msedgewebview2.exe",
            "svchost.exe",
            "Kerwham.exe",
            "test.exe:bad.exe",
            "app.exe|bad.exe",
            "app\n.exe",
            r"..\app.exe",
            "app.dll",
            "app.exe.zip",
            ".exe",
            "x\u{202e}app.exe",
            &format!("{}.exe", "a".repeat(77)),
        ] {
            assert!(Application::fixture(name).is_err());
        }
        for reserved in r#"\/:*?"<>|"#.chars() {
            assert!(Application::fixture(&format!("x{reserved}y.exe")).is_err());
        }
        assert!(Application::fixture(&format!("{}.EXE", "a".repeat(76))).is_ok());
        for value in [
            r"17|21|99|\\host\share\app.exe",
            r"17|0|99|X:\Apps\app.exe",
            r"17|21|0|X:\Apps\app.exe",
            r"17|21|99|X:\Apps\app.exe|",
        ] {
            assert!(Application::decode(value).is_err());
        }
        Ok(())
    }

    #[test]
    fn helpers_share_their_tree_but_other_sources_must_be_independent() -> Result<(), Error> {
        for (name, candidate) in [("Radio.exe", "RADIO.EXE"), ("MÉDIA.EXE", "média.exe")] {
            let raw: Vec<_> = candidate.encode_utf16().collect();
            assert!(super::super::same_image(&raw, name));
            assert!(!super::super::same_image(&raw, "other.exe"));
        }
        let parents = HashMap::from([(1, 0), (2, 1), (3, 2), (4, 0), (5, 4), (6, 0), (7, 0)]);
        assert_eq!(unique_root(&parents, &[3, 1, 2])?, 1);
        assert!(unique_root(&parents, &[2, 4]).is_err());
        assert!(unique_root(&parents, &[]).is_err());
        disjoint(&parents, &[1, 4, 6, 7])?;
        for pair in [[1, 1], [3, 1], [1, 3], [4, 5], [7, 8]] {
            assert!(disjoint(&parents, &pair).is_err());
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires an unlocked desktop and two generated silent FFplay windows. Metadata only"]
    fn revalidate_generated_application() -> Result<(), Error> {
        use crate::fixture_window::Window;
        let _mta = crate::initialize()?;
        let mut first = Window::silent_motion()?;
        let app = Application::running()?
            .into_iter()
            .find(|app| app.name().eq_ignore_ascii_case("ffplay.exe"))
            .ok_or(UNAVAILABLE)?;
        let app = Application::decode(&app.encode())?;
        let mut stale = app.clone();
        stale.0.file ^= 1;
        assert!(stale.resolve().is_err());
        let process = app.resolve()?;
        assert_eq!(process.pid(), first.source()?.pid());
        Process::separate(&[&process])?;
        assert!(Process::separate(&[&process, &process]).is_err());
        let second = Window::silent_motion()?;
        assert!(app.resolve().is_err());
        assert!(Process::separate(&[&process]).is_err());
        first.stop()?;
        assert!(process.exited()?);
        assert!(Process::separate(&[&process]).is_err());
        assert_eq!(app.resolve()?.pid(), second.source()?.pid());
        Ok(())
    }
}
