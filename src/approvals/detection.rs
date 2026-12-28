//! Local game hints for the opt-in detector. No window titles, file reads,
//! process injection or catalogue. These hints never replace the caller's
//! window, process, executable identity and exclusion checks.

/// Both arguments come from the same validated window and local executable.
/// Check the class first so ordinary foreground changes need no allocation.
pub(super) fn known_class(class: &str) -> bool {
    matches!(
        class,
        "UnrealWindow" | "UnityWndClass" | "Valve001" | "SDL_app" | "RiotWindowClass"
    )
}

pub(super) fn is_game(image: &str, class: &str) -> bool {
    if !known_class(class) {
        return false;
    }
    let path = image.to_ascii_lowercase();
    let Some((dir, file)) = path.rsplit_once('\\') else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".exe") else {
        return false;
    };
    if path.get(1..3) != Some(":\\")
        || path.contains('/')
        || dir.split('\\').skip(1).any(blocked_directory)
        || blocked_program(stem)
    {
        return false;
    }

    // A packaged Unreal shipping build supplies a second signal even
    // outside known libraries. Exclude the engine's own helper binaries.
    if class == "UnrealWindow"
        && dir.ends_with(r"\binaries\win64")
        && stem
            .strip_suffix("-win64-shipping")
            .is_some_and(|project| !project.is_empty())
    {
        return true;
    }
    if !game_library(dir) {
        return false;
    }
    match class {
        // Many media players and tools also use SDL. Require the common
        // Source 2 retail layout rather than accepting any SDL window.
        "SDL_app" => dir.ends_with(r"\game\bin\win64"),
        "RiotWindowClass" => stem == "league of legends" && dir.ends_with(r"\game"),
        _ => true,
    }
}

fn game_library(dir: &str) -> bool {
    // Match full path components and require a title below the library.
    // A folder named "Games" or an executable named "Game" is insufficient.
    [
        r"\steamapps\common\",
        r"\epic games\",
        r"\gog games\",
        r"\gog galaxy\games\",
        r"\ea games\",
        r"\ubisoft game launcher\games\",
        r"\riot games\",
    ]
    .iter()
    .any(|marker| dir.contains(marker))
        || dir
            .split_once(r"\xboxgames\")
            .and_then(|(_, rest)| rest.split('\\').nth(1))
            == Some("content")
}

fn blocked_directory(part: &str) -> bool {
    part.is_empty()
        || part.ends_with([' ', '.'])
        || matches!(
            part,
            "windows" | "engine" | "editor" | "tools" | "sdk" | "launcher" | "_commonredist"
        )
}

fn blocked_program(stem: &str) -> bool {
    stem.is_empty()
        || matches!(
            stem,
            "steam"
                | "galaxyclient"
                | "eadesktop"
                | "ubisoftconnect"
                | "riotclientservices"
                | "start_protected_game"
                | "explorer"
                | "applicationframehost"
                | "rundll32"
                | "dllhost"
                | "svchost"
                | "cmd"
                | "powershell"
                | "pwsh"
                | "java"
                | "javaw"
                | "python"
                | "pythonw"
                | "chrome"
                | "chromium"
                | "msedge"
                | "msedgewebview2"
                | "firefox"
                | "brave"
                | "opera"
                | "discord"
                | "discordptb"
                | "discordcanary"
                | "electron"
                | "node"
                | "ffplay"
                | "vlc"
                | "obs64"
                | "kerwham"
                | "unity"
                | "unrealengine"
                | "vtube studio"
                | "ovr toolkit"
                | "virtual desktop"
        )
        || [
            "launcher",
            "bootstrap",
            "helper",
            "overlay",
            "crash",
            "editor",
            "server",
            "anticheat",
            "anti_cheat",
            "anti-cheat",
            "battleye",
            "updater",
            "installer",
            "benchmark",
            "wallpaper",
            "webview",
            "browser",
        ]
        .iter()
        .any(|token| stem.contains(token))
}

#[cfg(test)]
mod tests {
    use super::is_game;

    #[test]
    fn combines_engine_class_with_retail_installation_evidence() {
        for (path, class) in [
            (
                r"D:\SteamLibrary\SteamApps\Common\Squad\SquadGame\Binaries\Win64\SquadGame.exe",
                "UnrealWindow",
            ),
            (
                r"E:\Custom\Title\Binaries\Win64\Title-Win64-Shipping.EXE",
                "UnrealWindow",
            ),
            (r"C:\Epic Games\Title\Title.exe", "UnityWndClass"),
            (r"D:\GOG Games\Title\Title.exe", "UnityWndClass"),
            (r"D:\GOG Galaxy\Games\Title\Title.exe", "UnityWndClass"),
            (r"D:\EA Games\Title\Title.exe", "UnityWndClass"),
            (
                r"D:\Ubisoft Game Launcher\games\Title\Title.exe",
                "UnityWndClass",
            ),
            (r"D:\XboxGames\Title\Content\Title.exe", "UnityWndClass"),
            (
                r"C:\Riot Games\League of Legends\Game\League of Legends.exe",
                "RiotWindowClass",
            ),
            (r"D:\steamapps\common\Title\hl2.exe", "Valve001"),
            (
                r"D:\steamapps\common\Title\game\bin\win64\cs2.exe",
                "SDL_app",
            ),
        ] {
            assert!(is_game(path, class), "{path}");
            for unrelated in [
                "Chrome_WidgetWin_1",
                "MozillaWindowClass",
                "SDL_app2",
                "STATIC",
                "",
            ] {
                assert!(!is_game(path, unrelated));
            }
        }
    }

    #[test]
    fn class_library_and_suggestive_names_alone_do_not_qualify() {
        for path in [
            r"C:\Games\SquadGame.exe",
            r"C:\NotSteamApps\common\Title\Title.exe",
            r"C:\SteamApps\common tools\Title\Title.exe",
            r"C:\SteamApps\common\Title.exe",
            r"C:\XboxGames\Title\Title.exe",
            r"C:\Custom\Title-Win64-Shipping.exe",
            r"C:\Custom\Title\Binaries\Win64\Title-Win64-Debug.exe",
            r"C:\Custom\Engine\Binaries\Win64\Tool-Win64-Shipping.exe",
            r"C:\SteamApps\common\Title\Tools\Tool.exe",
            r"C:\SteamApps\common\..\Title.exe",
        ] {
            assert!(!is_game(path, "UnrealWindow"), "{path}");
        }
        assert!(!is_game(r"C:\Games\Title\Title.exe", "UnityWndClass"));
        assert!(!is_game(r"C:\SteamApps\common\Title\Title.exe", "SDL_app"));
        assert!(!is_game(
            r"C:\Riot Games\League of Legends\Game\Other.exe",
            "RiotWindowClass"
        ));
    }

    #[test]
    fn tools_and_launchers_stay_out_even_inside_a_game_library() {
        for name in [
            "Chrome",
            "firefox",
            "msedge",
            "Discord",
            "DiscordCanary",
            "Explorer",
            "Steam",
            "Kerwham",
            "SteamWebHelper",
            "EpicGamesLauncher",
            "GameOverlayUI",
            "CrashReportClient",
            "UnrealEditor",
            "EasyAntiCheat_EOS",
            "start_protected_game",
            "GameServer",
            "Battleye",
            "RiotClientServices",
            "VTube Studio",
            "wallpaper64",
            "FFplay",
            "javaw",
            "rundll32",
        ] {
            let image = format!(r"C:\SteamApps\common\Title\{name}.exe");
            assert!(!is_game(&image, "UnityWndClass"), "{name}");
        }
    }
}
