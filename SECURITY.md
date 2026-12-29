# Security and privacy

Kerwham is a Windows beta. Please identify the exact build or Git revision when reporting a problem. The project has no maintained stable release line or published backport schedule.

## Report a security or privacy issue

Please report unexpected recording, audio from an unapproved source, a file overwritten without permission or a media tool loaded from an unexpected location. A clip that exposes a voice you thought you had removed also deserves investigation.

**Keep sensitive details private.** If your beta invitation included a private contact for the maintainer, use it. Otherwise ask the [repository owner](https://github.com/bsokur/Kerwham) for a private reporting channel. A public request should say only that you need a private way to report a problem. Wait for that channel before sharing details. The project still needs to confirm a standing private contact before public binary release.

For a private report, include the version, Windows build, affected feature, what you expected and what happened. Describe how to reproduce the problem using a generated clip or a harmless window. If useful, choose **Settings → Diagnostics → Save redacted report** and review the text before sharing it. Leave out personal clips, screenshots of conversations, settings files, memory dumps, account names and local paths.

## If capture starts unexpectedly

1. Choose **Pause and clear**. This stops capture and clears unsaved history. A save already in progress may finish. Check **Open folder** for a completed file before sharing anything.
2. Set **Games → Recording mode** to **Manual**. Check sign-in startup separately. Review the microphone, app and playback-device permissions in [Settings](docs/player-guide.md#choose-an-audio-mode).
3. Choose **Quit Kerwham** from the tray to exit. Closing Settings leaves the recorder running.

## What stays on your PC

- The recorder keeps recent media in memory. Windows paging and crash dumps can still contain data. Saved clips default to `Videos\Clips`. A separate sync service may upload files in a synced folder.
- The recorder and editor work offline. Setup can download the pinned FFmpeg tools. Kerwham has no account, telemetry or automatic updater.
- A game exclusion controls automatic **window selection**. An excluded app may still be audible through **All system audio** or **Automatic tracks**. Game audio can include voice chat. Get permission before recording anyone.
- **F8 preserves the recorded tracks**, even when a track is absent from the default mix. Review and mute unwanted sources in the [editor](docs/player-guide.md#gallery-and-clip-editor), listen to the exported copy and share only that copy. Voices already mixed into a single track cannot be removed individually.
