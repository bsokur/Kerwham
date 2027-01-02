//! One logical grid for the Settings pages. Only the selected page is visible.
use super::*;

impl Form {
    pub(super) fn controls(&self) -> Result<(), Error> {
        let label =
            |id, text, x, y, w, h, font| self.child(id, text, [x, y, w, h], font, Kind::Text);
        let button = |id, text, x, y, w, h| self.child(id, text, [x, y, w, h], 0, Kind::Button);
        let number = |id| {
            let [x, y, w, h] = number_box(id);
            self.child(
                id,
                "",
                [x + 5, y + (h - 21) / 2, w - 10, 21],
                0,
                Kind::Number,
            )
        };
        button(VIDEO, "Save clip", 248, 18, 160, 39)?;
        button(AUDIO, "Save sound", 418, 18, 174, 39)?;
        button(START, "Choose window", 602, 18, 188, 39)?;
        button(MINIMIZE_SETTINGS, "Minimize to tray", 818, 18, 36, 39)?;
        button(CLOSE_SETTINGS, "Close settings", 858, 18, 36, 39)?;
        self.child(STATUS, "Capture off", [46, 82, 392, 25], 2, Kind::Graphic)?;
        label(SOURCE, "", 454, 85, 420, 23, 0)?;
        self.child(INPUTS, "", [46, 109, 828, 23], 1, Kind::Graphic)?;
        for ((id, name), (x, w)) in TABS.into_iter().zip([
            (26, 146),
            (180, 152),
            (340, 124),
            (472, 141),
            (621, 112),
            (741, 153),
        ]) {
            button(id, name, x, 155, w, 38)?;
        }

        let left = 46;
        let right = 488;
        let width = 386;
        let heading = |id, text, x| label(id, text, x, 225, width, 26, 2);
        let hint = |id, text, x, y| label(id, text, x, y, width, 21, 1);
        let row = |id, text, x, y| button(id, text, x, y, width, 38);

        heading(20, "Replay buffer", left)?;
        hint(DETAIL, "", left, 254)?;
        label(21, "Replay length (15–300 s)", left, 317, 282, 24, 0)?;
        number(HISTORY)?;
        label(22, "Crash recovery (0–60 s)", left, 363, 282, 24, 0)?;
        number(GRACE)?;
        hint(ESTIMATE, "", left, 412)?;
        button(VKEY, "Clip key", left, 448, 187, 38)?;
        button(AKEY, "Sound key", 245, 448, 187, 38)?;
        heading(23, "Audio tracks", right)?;
        label(NOTE, "", right, 254, width, 46, 1)?;
        button(GAME, "Game audio", right, 310, 201, 38)?;
        button(DISCORD, "Discord", 701, 310, 173, 38)?;
        row(MIC, "Microphone", right, 356)?;
        row(MIX_DISCORD, "Include Discord in shared mix", right, 402)?;
        hint(SHARED_MIX, "", right, 457)?;

        button(AUDIO_MODE, "Audio mode", left, 219, width, 36)?;
        heading(211, "Shared playback mix", right)?;
        hint(212, "", left, 258)?;
        hint(213, "Volume 0–200%   ·   Peak protection on", right, 254)?;
        label(SYSTEM_SCOPE, "", left, 378, width, 110, 0)?;
        label(SYSTEM_MIX, "", right, 378, width, 110, 0)?;
        for source in Source::ALL {
            let i = source as u16;
            let [_, y, _, h] = number_box(LEVEL_GAME + i);
            button(APP_GAME + i, "", left, y, width, h)?;
            button(MIX_GAME + i, "", right, y, 182, h)?;
            label(214 + i, "Volume %", 699, y + 7, 85, 23, 0)?;
            number(LEVEL_GAME + i)?;
        }

        heading(134, "Clip storage", left)?;
        label(135, "Limit in GiB (0 for unlimited)", left, 277, 284, 23, 0)?;
        number(LIMIT)?;
        hint(136, "Counts MP4, M4A, WAV and MP3 files.", left, 322)?;
        hint(
            137,
            "At the limit, saves stop. Existing files stay safe.",
            left,
            345,
        )?;
        label(USAGE, "", left, 397, width, 24, 0)?;
        row(RESCAN, "Refresh usage", left, 448)?;
        heading(138, "Save confirmation", right)?;
        row(CHIME, "Success sound", right, 267)?;
        hint(
            139,
            "Play a Windows sound after a verified save.",
            right,
            322,
        )?;
        hint(
            140,
            "Open the Gallery below to review saved clips.",
            right,
            345,
        )?;

        heading(147, "Hardware H.264", left)?;
        row(PRESET, "Preset", left, 259)?;
        hint(
            227,
            "Changing size, rate or bitrate selects Custom.",
            left,
            302,
        )?;
        button(HEIGHT_CHOICE, "Size", left, 333, 187, 38)?;
        button(FPS, "Frame rate", 245, 333, 187, 38)?;
        hint(148, "Native supports up to 4K. No upscaling.", left, 376)?;
        row(BITRATE, "Video bitrate", left, 407)?;
        hint(PREVIEW, "", left, 450)?;
        heading(149, "Recording and saving", right)?;
        row(ADAPTIVE, "Auto 60 → 30 fps", right, 259)?;
        hint(
            151,
            "Switching after 10 s of skips clears replay.",
            right,
            302,
        )?;
        row(DISPLAY_GPU, "Use display GPU", right, 333)?;
        hint(152, "For hybrid GPUs. Requires D3D12 H.264.", right, 376)?;
        row(VERIFICATION, "Clip verification    Fast", right, 407)?;
        hint(
            150,
            "Fast checks keyframes and can miss damage.",
            right,
            450,
        )?;
        hint(
            226,
            "Full checks every frame on two CPU threads.",
            right,
            472,
        )?;

        heading(159, "Startup and capture", left)?;
        row(SIGN_IN, "Start at sign-in", left, 267)?;
        row(AUTO, "Recording mode", left, 315)?;
        hint(
            164,
            "Mode and sign-in changes apply immediately.",
            left,
            370,
        )?;
        hint(WATCH_STATUS, "", left, 412)?;
        row(RESUME, "Resume automatic detection", left, 448)?;
        heading(160, "Game rules", right)?;
        row(REMEMBER, "Remember this game", right, 267)?;
        row(REVIEW, "Review approved games", right, 313)?;
        row(EXCLUDE, "Exclude a game…", right, 368)?;
        row(EXCLUSIONS, "Review exclusions", right, 414)?;
        hint(161, "Exclusions block both automatic modes.", right, 465)?;

        heading(166, "Process and GPU", left)?;
        heading(167, "Media", right)?;
        for (i, &id) in ROWS.iter().enumerate() {
            let x = if (7..14).contains(&i) { right } else { left };
            let index = if i >= 14 { i - 7 } else { i % 7 };
            hint(id, "", x, 263 + index as i32 * 25)?;
        }
        row(EXPORT, "Save redacted report", right, 448)?;

        self.child(PATH_TEXT, "", [46, 532, 380, 48], 1, Kind::Graphic)?;
        button(BROWSE, "Change…", 443, 538, 108, 38)?;
        button(OPEN, "Open folder", 561, 538, 144, 38)?;
        button(GALLERY, "Open gallery", 715, 538, 159, 38)?;
        label(NOTICE, "", 26, 616, 660, 52, 1)?;
        button(APPLY, "Save settings", 696, 608, 198, 40)?;
        Ok(())
    }
}

pub(in crate::desktop) fn fields(page: u16) -> &'static [u16] {
    match page {
        RECORDING => &[HISTORY, GRACE],
        MIXER => &[LEVEL_GAME, LEVEL_MIC, LEVEL_PRESET, LEVEL_ONE, LEVEL_TWO],
        STORAGE => &[LIMIT],
        _ => &[],
    }
}

// The border belongs to the parent. The editable text and caret stay native.
pub(in crate::desktop) fn number_box(id: u16) -> [i32; 4] {
    match id {
        HISTORY => [348, 310, 84, 38],
        GRACE => [348, 356, 84, 38],
        LIMIT => [348, 267, 84, 38],
        _ => [
            790,
            282 + i32::from(id.saturating_sub(LEVEL_GAME)) * 42,
            84,
            36,
        ],
    }
}
