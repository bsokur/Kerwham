# Changelog

## 0.1.0-beta.1 · 29 December 2026

The [first public beta](https://github.com/bsokur/Kerwham/releases/tag/v0.1.0-beta.1) is available for Windows 11 x64. The installer and portable ZIP are unsigned. See the [download checks](docs/player-guide.md#check-your-download) and [open verification work](evidence/M5.md#remaining-release-checks).

### Recording and replay

- Save recent gameplay with **F8** or the same audio mix with **F9**. Both shortcuts use the same replay length, 120 seconds by default. A confirmed game crash can leave a short window to save the remaining replay.
- Select one game window manually, remember approved games or opt into automatic detection with per-game exclusions.
- Choose individual applications, automatic app tracks or one combined playback device. Keep an optional microphone separate. Adjust the playback mix without changing the original tracks.
- Record at up to 1080p60 by default. Native resolution, caps up to 4K, automatic bitrate and recording on the display GPU are available on [compatible hardware](docs/compatibility.md).

### Editing and sharing

- Browse local clips, preview trim points and remove multiple sections across all tracks. Adjust track levels while listening.
- Export a new MP4, M4A, WAV or MP3 beside the original. Check recorded voices before sharing. See the [privacy guide](SECURITY.md#what-stays-on-your-pc).

### Installation and updates

- The first save after upgrading settings from versions 1–4 keeps a private backup. A conflicting backup or unrecognized profile blocks replacement. See [how to roll back](docs/player-guide.md#updates-and-rollback).
- The [Windows release check](docs/build-and-test.md#rehearse-a-windows-release) compares two clean ZIP builds and tests installation, file integrity and removal in a disposable folder.

### Performance and known limits

- On the tested hybrid AMD laptop, changes to display GPU encoding and replay storage reduced memory use and allowed capture to continue while the GPU encoded the previous picture. The [Squad measurements](evidence/Squad.md#squad-performance-targets) cover specific builds. The latest encoder changes still need an in-game comparison.
- A long video save can take several seconds while Kerwham verifies the file. The [save-time target](evidence/M3.md#standard-results) remains unmet. Live voice isolation and additional GPU configurations still need testing.

See the [player guide](docs/player-guide.md) for setup and controls and the [compatibility notes](docs/compatibility.md#known-limits) for current test coverage.
