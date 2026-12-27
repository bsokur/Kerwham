# Kerwham settings policy for schema 2

The [example](settings.example.toml) is an inactive proposal. All new permissions default off. The first manual session requires a visible source choice. Keep actual device and game identities local to the user's profile.

## Field contract

| Field | Accepted values and behavior |
| --- | --- |
| schema_version | Integer 2. Reject unknown future schemas without rewriting. Keep the working settings if validation fails. |
| startup.at_sign_in | Boolean, default false. Register the tray app for the current user only on explicit choice. Turn off by removing only the entry the app created. No elevation. |
| startup.auto_capture | Boolean, default false. When enabled, monitor eligible game window events while idle. Never approve a game automatically. Recheck existing windows on start. |
| startup.approved_games | Empty by default. Only the Remember action creates a reviewed executable identity with canonical local path, file identity and optional verified publisher. Reconfirm after replacement or identity uncertainty. Store no reusable process IDs, window handles or window titles. |
| preset | standard, economy or custom. Standard is 1080p60 at 10 Mb/s. Economy is 720p30 at 4 Mb/s. Advanced controls are inactive outside Custom. |
| custom.height, custom.fps, custom.video_mbps | 720 or 1080, 30 or 60, and 1 to 20 whole decimal megabits per second. Show negotiated capability and reject unavailable combinations. |
| history_seconds | 15 to 300 whole seconds. Default 120. Use the [budget model](../docs/10-budgets.md) for an estimate before starting. Display the measured result after start. Do not raise the memory cap. |
| automatic_fps_reduction | Boolean, default false. Explain the history reset before consent. Follow [the pressure policy](../docs/27-performance.md). Never persist an automatic slowdown as the user's chosen preset. |
| crash_grace_seconds | Whole seconds from 0 through 60, default 30. Only confirmed unexpected exit qualifies. Disable by setting zero. A setting change cannot extend an existing countdown. |
| audio.game, audio.microphone, audio.discord | Independent booleans, default true, false and false. All off means video-only. Explicit user consent and identity checks precede microphone or Discord capture. Explain whether remembered sources accompany automatic sessions. |
| audio.microphone_device_id, audio.discord_identity | Empty when unset. Resolve exact local identities before admission. Never choose another device or system mix if missing. Shared browser tabs are unsupported. Revoking a source removes its saved identifier and clears live replay. |
| audio.shortcut_source | game, microphone or discord. Default game. If the selected track is off or unavailable, show F9 unavailable until the player explicitly selects an active source. The sound shortcut lasts up to 15 s. |
| hotkeys.save_clip, hotkeys.save_audio | F8 and F9. Validate two distinct keys or supported chords using OS registration. If registration fails, retain any previous working binding and expose a tray command. |
| success_sound | Boolean, default false. Play a short local confirmation only for a published save. Offer visual and accessible confirmation regardless. No continuous sound engine or audio assets in this package. |
| storage_limit_gib | Zero disables. Positive whole GiB with checked byte conversion. Budget the top-level media folder and reserve writes across recorder and editor. Never delete automatically. |
| destination | known_videos_folder means the current user's Videos folder plus Clips. Otherwise accept a validated absolute regular local folder. Reject network shares, device namespaces and unsafe links. Warn about synchronization by other applications. |

## Apply and migrate

Back up a valid v1 profile. Preserve its preset, duration, destination and hotkey. Map audio game to game enabled, off to all disabled. Use F9 for audio unless it collides with the saved video key. Disable and request a binding in that case. Keep auto-start, automatic recording, voice, storage limits and sound off with an empty allowlist. Set crash_grace_seconds to zero on migration until the player enables retention. Explain the new option. New profiles use 30 seconds.

Validate changes together. Confirm a clearing operation before changing source, format, active audio or rate. A revoked permission or privacy stop takes effect immediately. Shrinking history discards complete groups. Increasing it fills forward. New jobs use the new destination, existing jobs keep their original one. A sealed job may finish after pause.

Store per-user settings locally through a sibling temporary file and intentional replacement of the settings file only. Reject duplicate or invalid values with a safe field-level explanation. Never log identifiers, paths or raw settings. Preserve the invalid file and go idle when permissions are uncertain.
