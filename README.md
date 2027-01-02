<h1 align="center">Kerwham</h1>

<p align="center">
  <strong>Keep the chaos.</strong><br>
  Instant replay and clip editing for Windows 11 · Public beta
</p>

<p align="center">
  <a href="https://github.com/bsokur/Kerwham/releases/tag/v0.1.0-beta.2">Download beta</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="#choose-an-audio-mode">Audio</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#which-gpu-should-record">GPU guide</a> ·
  <a href="docs/player-guide.md">Player guide</a> ·
  <a href="#build">Build</a>
</p>

Save a play **after it happens**. Kerwham keeps a rolling replay of your game in memory and writes a clip only when you ask. Save the last two minutes of gameplay or just your squad’s reaction, then trim the clip and mix the voices on your PC.

<p align="center">
  <kbd>F8</kbd> &nbsp; Save a video clip &nbsp;&nbsp;·&nbsp;&nbsp; <kbd>F9</kbd> &nbsp; Save sound only
</p>

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/editor.png">
    <img src="docs/images/editing.gif" width="840" alt="Kerwham editing Sunset Sprint, trimming the start, balancing four tracks, removing a section and scrubbing past the cut">
  </picture>
</p>

<p align="center">
  Trim the start, cut a section and balance four tracks in the same editor.<br>
  <a href="docs/images/editor.png">Full-size editor</a> ·
  <a href="docs/images/export.png">Export panel</a> ·
  <a href="docs/player-guide.md#gallery-and-clip-editor">Editing shortcuts</a>
</p>

## Get started

You’ll need **Windows 11 x64**, Windows media features, a GPU with hardware H.264 encoding and a visible SDR game window. Recording and editing work offline.

**[Download Kerwham 0.1.0-beta.2 for Windows](https://github.com/bsokur/Kerwham/releases/tag/v0.1.0-beta.2)** · [What changed](CHANGELOG.md) · [Tested hardware](docs/compatibility.md) · [Update or roll back](docs/player-guide.md#updates-and-rollback)

This beta is unsigned. [Check your download](docs/player-guide.md#check-your-download) before running it. Setup downloads and verifies about 60 MiB of media tools once.

- **[Windows installer](https://github.com/bsokur/Kerwham/releases/download/v0.1.0-beta.2/KerwhamSetup.exe)** — Uninstall the previous beta first. Run `KerwhamSetup.exe` and open Kerwham from Start.
- **[Portable ZIP](https://github.com/bsokur/Kerwham/releases/download/v0.1.0-beta.2/Kerwham-0.1.0-beta.2-x64-5dc79aaf86.zip)** — Extract everything into a new folder and follow the [portable setup steps](docs/player-guide.md#portable-beta).
- **Source code** — [Build the Windows app](#build) with Rust.

**Trying the beta?** The [tester guide](docs/beta-feedback.md) walks you through a first replay and an optional performance check. [Report a bug, slowdown or suggestion](https://github.com/bsokur/Kerwham/issues/new/choose). Successful tests on new hardware help too. Keep sensitive details out of public issues and follow the [security guide](SECURITY.md).

<a name="desktop-controls"></a>

## Save your first clip

1. Open **Settings**. Kerwham starts idle. Game audio is on by default and can include in-game voice chat. Select your microphone to record your own voice.
2. Click **Choose window**, pick your game and keep it visible. Wait for **Recording** and a few seconds of playable history.
3. Press **F8** for an MP4 or **F9** for a stereo M4A. When you see **Saved**, click **Open gallery**. Clips stay on your PC in `Videos\Clips` by default.

<a name="screenshots"></a>

<p align="center">
  <a href="docs/images/settings.png"><img src="docs/images/settings.png" width="49%" alt="Settings showing a 120-second replay buffer, F8 and F9 shortcuts, and optional microphone and automatic app tracks"></a>
  <a href="docs/images/gallery.png"><img src="docs/images/gallery.png" width="49%" alt="Gallery with video thumbnails, a saved audio clip, search, filters and Edit buttons"></a>
</p>

<a name="gallery-and-clip-editor"></a>

Choose **Edit** to trim the ends or cut a wait between rounds with **Select range → Remove section**. Press **Space** to preview. **Export copy** writes a new MP4, M4A, WAV or MP3 beside the original. The walkthrough and screenshots use sample clips.

<a name="automatic-game-recording"></a>

**Want automatic replay?** In **Games → Recording mode**, pick **Approved games** or **All detected games**. You can [exclude specific games](docs/player-guide.md#automatic-game-recording). Closing Settings leaves the recorder in the tray. **Pause and clear** stops capture and discards unsaved history.

**Switching back after Alt+Tab?** If your game minimizes during automatic recording, Kerwham stops video and audio and clears unsaved history. Bring the same game window back to the foreground to start a fresh replay. **Pause and clear** cancels that restart. After a manual pause, select **Games → Resume automatic detection** when you're ready.

## Choose an audio mode

In **Settings → Audio mixer**, choose what to record. Your microphone is optional and stays on its own track in every mode.

| Audio mode | What you can edit later |
| :--- | :--- |
| <a name="record-application-audio" href="docs/player-guide.md#record-application-audio">Individual apps</a> (default) | Keep just the game, or add Discord and up to two chosen apps on separate tracks. |
| <a name="automatic-tracks" href="docs/player-guide.md#automatic-tracks">Automatic tracks</a> | Get separate tracks for the game and up to three active apps. Chrome tabs from the same browser session share one track. |
| [All system audio](docs/player-guide.md#all-system-audio) | Record everything playing through one output device as a single track, including calls and alerts. |

<a name="shared-playback-mix"></a>

**F8 keeps the originals. F9 saves just the mix.** Both use the same replay length and [mixer settings](docs/player-guide.md#shared-playback-mix). With Automatic tracks, you can mute Chrome in an F8 clip while keeping the game and your voice. In an F9 file, those sounds are already mixed.

<a name="remember-your-microphone-and-discord"></a>

Use **Save settings** and [confirm the sources](docs/player-guide.md#remember-your-microphone-and-discord) you want to remember. Get permission before recording other people.

> [!IMPORTANT]
> Anyone with the original MP4 can listen to every recorded track, even if you left it out of the playback mix. To share a clip without someone’s voice, mute their track in the editor, preview it and share the **exported copy**.

## Benchmarks

**Squad ran at 89.42 FPS with capture off and 86.83 FPS with replay on.** This was a training session on a Ryzen 9 5900HX laptop with a Radeon RX 6800M running the game. The integrated Radeon recorded 1080p60 at 10 Mb/s with game audio, microphone and playback mix.

| With a full 120-second replay | Result |
| :--- | ---: |
| Game FPS loss | **2.89%** |
| Increase in p99 game frame time | **11.47%** |
| Kerwham CPU usage | 1.02% |
| Private RAM usage, 95th percentile | 239.71 MB |
| Fresh frames recorded per second | 59.94 |
| Recorder skips or repeats in one minute | 0 |

**What does p99 mean?** With recording off, 99% of game frames in one comparison came within 12.45 ms of the previous frame. With recording on, that threshold rose to 14.01 ms. That’s an extra 1.56 ms toward the slow end.

These [measurements](evidence/Squad.md#recording-cadence-and-game-frame-times) come from one complete run on build `61064fd`. We compared two periods of full replay with two periods of capture off. We missed our targets of under 2% FPS loss and under 5% p99 increase. The [latest encoder changes](evidence/Squad.md#retained-changes-and-verification) still need a separate Squad run.

### Which GPU should record?

On some laptops the dedicated GPU renders the game and the integrated GPU drives the screen. By default, Windows may need to send the captured image back to the dedicated GPU. **Use display GPU** keeps capture, conversion and encoding on the GPU connected to the screen. Your game stays on its original GPU.

<p align="center">
  <img src="docs/images/display-gpu.svg" width="840" alt="Short Squad test with video only. Capturing and encoding on the RX 6800M gave 64.66 game FPS. Using the integrated Radeon that drives the screen gave 69.87 game FPS.">
</p>

In this [separate video-only test](evidence/Squad.md#full-video-replay), the game gained **5.21 FPS** with the switch on. Both modes recorded about 60 fps. The test used a short, filling buffer and didn’t measure transfer traffic directly.

While idle, turn on **Advanced → Use display GPU**, save settings and start recording. Look for **Display GPU · Direct3D 12 H.264** in Diagnostics. If capture fails, switch back to the default Media Foundation encoder.

## How Kerwham uses your PC

<a name="recording-quality"></a>

- **While you play**, Windows Graphics Capture supplies one window. The GPU converts and encodes video without moving full frames through the CPU. The editor only runs when you open it.
- **In memory**, compressed video and audio replace the oldest footage. This avoids writing a whole session to disk. The default is **120 seconds at up to 1080p60** with automatic bitrate. You can request 15–300 seconds. Higher bitrates leave room for less history, so check the estimate when changing [recording quality](docs/player-guide.md#recording-quality).
- **When you save**, Kerwham reuses the encoded video and verifies the file while recording continues. Under [Advanced → Clip verification](docs/player-guide.md#clip-verification), **Fast** checks keyframes and seeks by default. It can miss damage between keyframes. **Full** checks every frame using two CPU threads.

In [six local tests on generated 1080p60 footage](evidence/M3.md#slow-two-minute-saves), Fast saved two-minute clips in **0.97 seconds** at the median. A busy drive can add several seconds while Windows finishes writing. **Diagnostics → Save redacted report** includes the last and slowest save times for the current recording. Saving [two minutes of audio with F9](evidence/M3.md#standard-results) took **161 ms** at the median in a separate test.

<a name="windows-diagnostic"></a>

## Build

Use **x64 Visual Studio Developer PowerShell 7** with the C++ desktop workload, Windows SDK, Rustup and the [pinned Rust toolchain](rust-toolchain.toml). Extract the [Gyan FFmpeg 9.1 full shared SDK](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) for x64. Select the folder containing `include`, `lib` and `bin` when prompted.

```powershell
git clone https://github.com/bsokur/Kerwham.git
Set-Location Kerwham
$env:KERWHAM_FFMPEG = (Resolve-Path -LiteralPath (Read-Host 'FFmpeg SDK root')).Path
cargo build --release --locked
Start-Process .\target\release\kerwham.exe
```

Keep the recorder, editor and media files together in `target\release`. See the [build and testing guide](docs/build-and-test.md) for SDK versions, portable builds and hardware checks.

<a name="live-replay"></a>

[Console replay](docs/build-and-test.md#live-replay) · [Release checks](evidence/M5.md) · [Verification reports](docs/build-and-test.md#verification) · [Security and privacy](SECURITY.md) · [Contributing](CONTRIBUTING.md)

## License

Kerwham's original source code is available under the [MIT License](LICENSE). The bundled Space Grotesk fonts use the [SIL Open Font License 1.1](brand/fonts/OFL.txt). FFmpeg and other third-party dependencies retain their own licenses.
