<h1 align="center">Kerwham</h1>

<p align="center">
  <strong>Keep the chaos.</strong><br>
  Instant replay and multitrack clip editing for Windows, built in Rust.
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#status">Status</a> ·
  <a href="#portable-beta">Portable beta</a> ·
  <a href="#build">Build</a> ·
  <a href="#desktop-controls">Desktop</a> ·
  <a href="#gallery-and-clip-editor">Editor</a> ·
  <a href="#live-replay">Console</a> ·
  <a href="#verification">Verification</a>
</p>

Kerwham keeps a rolling replay of one game in memory. Press **F8** to save a video with a playback mix and separate audio tracks for editing. Press **F9** to save just the mix as a stereo M4A. Both shortcuts use the same [replay length and mix](#shared-playback-mix). You choose [which apps and devices to record](#choose-an-audio-mode). Clips stay on your PC.

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/editor.png">
    <img src="docs/images/editing.gif" width="840" alt="Kerwham editing Sunset Sprint, trimming the start, balancing four tracks, removing a section and scrubbing past the cut">
  </picture>
</p>

<p align="center">
  <em>Trim a clip, balance game and voice levels, and cut a section across all tracks.</em><br>
  <a href="docs/images/editor.png">Full-size editor screenshot</a> ·
  <a href="docs/images/export.png">Export panel</a> ·
  <a href="#gallery-and-clip-editor">Editing controls</a>
</p>

## Screenshots

<p align="center">
  <a href="docs/images/settings.png"><img src="docs/images/settings.png" width="49%" alt="Settings showing a 120-second replay buffer, F8 and F9 shortcuts, and optional microphone and automatic app tracks"></a>
  <a href="docs/images/gallery.png"><img src="docs/images/gallery.png" width="49%" alt="Gallery with video thumbnails, a saved audio clip, search, filters and Edit buttons"></a>
</p>

Choose the replay length and audio sources in [Settings](#desktop-controls). Find a save in the [Gallery](#gallery-and-clip-editor) and select **Edit** to open it. The walkthrough and screenshots use generated clips and example settings.

## Benchmarks

**Squad training with two minutes of replay.** A Radeon RX 6800M ran the game. [Use display GPU](#recording-quality) put capture and hardware H.264 on the Ryzen 9 5900HX’s integrated Radeon. Each test kept 1080p60 at 10 Mb/s, game audio, the microphone and a playback mix in memory.

| Full buffer | Previous build | Scheduling experiment |
| :--- | ---: | ---: |
| Median game FPS loss vs capture off | 2.89% | 2.87% |
| Median p99 frame-time increase vs off | 11.47% | 6.16% |
| Game p99 across the full minute | 14.01 ms | 14.08 ms |
| Fresh recording frames/s | 59.94 | 59.95 |
| Longest gap between recording timestamps in that minute | 16.69 ms | 16.69 ms |
| Private working set, p95 | 239.71 MB | 239.89 MB |
| Recorder CPU | 1.02% | 1.05% |

**Squad still missed both goals** of under 2% FPS loss and under 5% p99 increase. The experiment used shorter pairs because the closing control ended early. The lower relative p99 increase didn’t translate into faster frames over the full minute. A 100 ms recording gap also appeared while filling the buffer. We dropped the scheduling change.

The current build keeps the previous capture timing and reduces calls to the display GPU encoder. Twelve generated tests produced identical H.264 bytes. This narrower change still needs its own Squad measurement. The figures above cover one run per version on one laptop, with no clip saves or editor running. See the [Squad results and limitations](evidence/Squad.md#squad-performance-targets).

**Earlier video-only test.** In three short training rounds, direct GPU conversion and a four-millisecond encoder offset reduced the median increase in p99 frame time from **13.41% to 1.85%**. Both versions used the integrated Radeon at 1080p60 and 10 Mb/s while the buffer was filling.

| Replay | Game FPS | FPS loss vs off | p99 frame time increase | Fresh recording frames/s |
| :--- | ---: | ---: | ---: | ---: |
| Off | 87.47 | — | — | — |
| Display GPU · before | 84.93 | 3.28% | 13.41% | 59.96 |
| Display GPU · now | **86.65** | **0.61%** | **1.85%** | 59.93 |

Game FPS counts submissions. Percentages are medians of changes against capture off in each round. The [Squad report](evidence/Squad.md) includes individual results, quality checks and the [earlier GPU comparison](evidence/Squad.md#full-video-replay).

**F8 saves with the current writer.** On a Ryzen 9 5900HX and Radeon RX 6800M, Kerwham recorded a generated 2560 × 1440 window at 1080p60 and 10 Mb/s with silent game audio. Save time includes writing, verifying and publishing the MP4 while recording continues.

| Replay length | Median before | Median now | CPU time per save, before → now |
| :--- | ---: | ---: | ---: |
| 15 seconds | 3.07 s | **2.89 s** | 3.47 → 3.29 CPU seconds |
| 120 seconds | 21.36 s | **18.22 s** | 24.55 → 21.02 CPU seconds |

For a two-minute replay the wait fell **14.7%**. One decoder thread still checks every frame and both seeks. The verifier skips a smoothing filter on discarded frames after writing the file. Recorded video and audio are unchanged.

With three F8 requests over 30 seconds, average recorder CPU fell from **2.79% to 2.60%**. During the saves themselves it stayed around 7% on this 16-thread PC. The [F8 comparison](evidence/M3.md#f8-before-and-after) covers six short and two long saves per build. All 16 MP4s decoded independently. The three-second publication goal remains unmet.

**Earlier recording profiles.** These Windows 11 runs predate the F8 change. CPU and memory are recorder averages over one minute with a full buffer. Each profile ran once on the same PC.

| Metric | 1080p60 | 720p60 |
| :--- | ---: | ---: |
| Video bitrate | 20 Mb/s | 15 Mb/s |
| Replay length | 60 s | 30 s |
| CPU | 0.69% | 0.78% |
| Resident RAM | 236.3 MiB | 137.0 MiB |
| Dedicated GPU memory | 100.0 MiB | 89.4 MiB |
| F8 save time | 12.29 s | 3.85 s |

Both earlier profiles submitted 59.94 frames per second with zero capacity skips. A separate [30-save benchmark](evidence/M3.md#standard-results) measured a median of 161 ms for F9 with the default 120-second buffer. F9 verification is unchanged.

The idle tray app used **23.8 MiB** of resident memory with no measurable CPU time over 60 seconds. These tests did not measure game FPS or frame times.

[Test setup and results](evidence/Replay-benchmarks.md) · [Paired CPU and memory tests](evidence/M3.md#automatic-track-efficiency) · [In-game benchmark plan](docs/14-benchmark.md)

## Status

**M4 includes a local [gallery and clip editor](#gallery-and-clip-editor).** In the Side mixer, scrub through your clip, zoom in, preview trim edges and remove multiple sections across all tracks. Adjust individual tracks while listening. The editor reads the original without rendering a temporary movie. See the [multi-cut checks](evidence/M4.md#multiple-section-removal) and [timeline measurements](evidence/M4.md#timeline-measurements).

Kerwham runs in the Windows notification area and opens native settings. A fresh profile starts idle. [Automatic game recording](#automatic-game-recording), Windows sign-in startup, microphone, [application audio](#record-application-audio), rate reduction, storage limits and save sounds are all opt-in.

[Recording quality](#recording-quality) defaults to **1080p60 with Auto bitrate**. Choose Native to keep the game's resolution up to 4K, or cap the output to save GPU work and replay memory.

**M2–M4 stabilization is in progress.** The [replay checks](evidence/M2.md#stabilization-results) verified 100 randomized live saves and recovery after a confirmed crash. Console audio now keeps running through brief video stalls. [Settings](evidence/M3.md#privacy-stops-and-tray-recovery) discards pending capture commands when Windows locks. If the [editor exits unexpectedly](evidence/M4.md#abrupt-editor-exit), Windows stops its media helpers.

Both two-hour replay checks passed on the Radeon RX 6800M. Median process handles fell from 1,421 to 1,415 in the [console](evidence/M2.md#two-hour-console-result) and from 1,467 to 1,461 in the [desktop app](evidence/M3.md#two-hour-desktop-result). These runs used a small generated window.

The 30-minute sync check used generated signals. Live microphone and remote Discord isolation, physical lock and sleep, and other [manual checks](evidence/M3.md#open-verification) remain open. M0, M0b and the portable M1 core passed their earlier checks.

| Run | What it does |
| :--- | :--- |
| [`kerwham.exe` or `kerwham.exe --m3`](#desktop-controls) | Opens settings and the system tray. A second launch shows the existing window. |
| [`kerwham-editor.exe`](#gallery-and-clip-editor) | Opens a local clip by absolute path or a folder with `--gallery`. The recorder launches it on demand. |
| [`kerwham.exe --m2`](#live-replay) | Starts a manual replay session. Game audio is on by default. Microphone and desktop Discord are separate opt-ins. |
| [`kerwham.exe --m0`](#record-a-test-clip) | Opens the Windows picker and records one selected window. The console shows when recording is active. Press **Ctrl+C** to cancel. |
| [`kerwham.exe --m0b`](#test-multitrack-audio) | Generates eight MP4s covering every combination of Game, Microphone and Discord, plus five single-source M4As. |
| `kerwham.exe --m0b-audio` | Generates only the M4As. No video device is needed. |

The desktop and `--m2` can record live sound. The M0 video test and M0b generated clips never open a microphone or a process audio stream.

### M1 · Replay core

The [replay library](src/lib.rs) indexes H.264 groups and separate AAC tracks. A video selection begins on a verified independent frame and includes all enabled audio sources. An audio-only save reuses the default playback stream, even before video is ready.

| Replay test | Result |
| :--- | :--- |
| Generated traces | All 32,768 events matched the reference model |
| 120 seconds requested at 183.4 s | Selected 63.0–183.4 s, starting on an IDR |
| 300 seconds requested at 20 Mb/s plus three AAC tracks | Retained the last 72 seconds under the 176 MiB payload limit |
| Writer stalled at the byte or packet limit | Cancellation requested, no early release, zero outstanding permits after cleanup |

The [M1 report](evidence/M1.md) covers the 65,536-packet limit, privacy stops, crash recovery and measurements. These tests use a simulated clock. They do not measure game performance or live capture latency.

### M0b · Multitrack audio

The [multitrack report](evidence/M0b.md) covers 25 streams across 13 files. FFmpeg and Windows Media Foundation both recovered the expected markers within the 50 ms limit. The largest measured timing error was 10 ms in the Windows reader. Each full audio-only sample contains 14.976 seconds of complete AAC packets from the final 15 seconds.

> [!NOTE]
> The M0b diagnostic deliberately writes only the original tracks. An earlier Windows test selected a different track than the file requested. New F8 clips have their own [playback mix](#shared-playback-mix).

### M0 · Window capture

All three 30-second recordings decoded in full and passed seeks at 15 and 29 seconds. Every source frame number between the first and last appeared exactly once.

| Measurement | Release | Allocation trace | Independent D3D11 source |
| :--- | ---: | ---: | ---: |
| Duration | 30.000 s | 30.000 s | 30.000 s |
| Frames decoded / submitted | 1,799 / 1,799 | 1,799 / 1,799 | 1,799 / 1,799 |
| Missing IDs within the recorded span | 0 | 0 | 0 |
| Longest frame interval | 16.690 ms | 16.692 ms | 16.693 ms |
| Decode errors | 0 | 0 | 0 |

The original runs missed 58 and 23 frames. Kerwham now requests updates without the extra Windows Graphics Capture interval, paces frames from their timestamps and checks hardware encoder readiness before taking the next frame. On the 59.94 Hz display, 1,799 frames fit in the recording window. Kerwham keeps their original timing.

The [M0 hardware report](evidence/M0.md) includes the before-and-after tests, the independent presentation log comparison and the [1% frame-loss criterion](templates/acceptance.md#verification-measurements). Other GPUs and drivers remain unverified.

## Portable beta

If you received the private Windows 11 x64 beta, you can try Kerwham without compiling it. You need a GPU with hardware H.264 encoding and Windows media features.

1. Check the sender's ZIP checksum. Extract the entire ZIP into a new private folder on a local fixed drive. This beta is unsigned. Leave Windows security protections enabled.
2. Open **Kerwham-Setup.exe** once. Type **Y** and press **Enter** to download about 60 MiB from [Gyan](https://www.gyan.dev/ffmpeg/builds/). Setup checks the archive and [nine media files](src/media_tools.rs) before use. For offline setup, put the exact [9.1 full shared archive](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) beside setup first.
3. When setup says **Ready**, open **kerwham.exe**. Review the audio sources, choose a visible SDR window and wait for playable history. Press **F8**, then **Open gallery** to edit the clip. Capture and editing run offline.

Keep the folder together. Run setup again to verify the media files or restore missing ones. Settings stay in the current Windows profile, and clips default to `Videos\Clips`. Disable sign-in startup and quit from the tray before moving or deleting the app. See [the tester guide](templates/beta/START-HERE.txt) for rollback and troubleshooting.

### Build a tester ZIP

Use the [Windows build prerequisites](#windows-diagnostic), PowerShell 7.3 or later and the pinned Rust toolchain's documentation component for license notices. From the Git root, set `KERWHAM_FFMPEG` as below and keep the original vendor archive for the clean-folder test.

```powershell
cargo fetch --locked
$package = .\tools\New-PortableBeta.ps1
$archive = (Resolve-Path -LiteralPath (Read-Host 'Path to the full shared .7z')).Path
.\tools\Test-PortableBeta.ps1 -Zip $package.Path -Archive $archive -Video
$package | Format-List Path,Hash
```

The builder compiles the selected source files from `HEAD` and writes a new ZIP under `target\portable`. It includes the recorder, editor, setup tool, matching sources, instructions, notices and a SHA-256 manifest. Send the original ZIP. The extracted folder after setup also contains third-party binaries. Omit `-Video` for generated audio and editor checks without the GPU encoder.

The [portable beta report](evidence/PortableBeta.md) includes the tested ZIP checksum, clean-folder results and remaining release checks.

## Build

### Replay library only

From a checkout with the [pinned Rust toolchain](rust-toolchain.toml), run the library and its tests without the Windows recorder, FFmpeg SDK or capture hardware.

```powershell
cargo build --release --no-default-features --locked
cargo test --no-default-features --locked
```

See the [executable Rust examples](src/lib.rs) for a complete request, seal and release sequence. The library has no third-party dependencies with default features disabled.

### Windows diagnostic

Use **Windows 11 x64** with Git and PowerShell 7. Install the following prerequisites before building.

| Component | Requirement |
| :--- | :--- |
| Rust | Rustup with the [pinned Rust 1.101.0 toolchain](rust-toolchain.toml) for `x86_64-pc-windows-msvc` |
| Native tools | Visual Studio's **Desktop development with C++** workload, x64 MSVC and the Windows SDK. Tested with SDK 10.0.26100.0. |
| FFmpeg | Gyan FFmpeg **9.1 full shared** for Windows x64, build `9.1-full_build-www.gyan.dev`. Use the matching headers, import libraries and DLLs from one SDK. |

Open PowerShell 7 in an x64 Visual Studio developer environment. When prompted, enter the extracted FFmpeg directory containing `include`, `lib` and `bin`. A standalone `ffmpeg.exe` lacks the development files the build needs.

```powershell
git clone https://github.com/bsokur/Kerwham.git
Set-Location Kerwham
$env:KERWHAM_FFMPEG = (Resolve-Path -LiteralPath (Read-Host 'FFmpeg SDK root')).Path
cargo build --release --locked
```

The [build script](build.rs) stages both media tools, seven DLLs and the Space Grotesk license alongside `kerwham.exe` and `kerwham-editor.exe` in `target\release`. Keep those files together on a local fixed drive. The SDK is only needed for building. If the SDK version check fails, compare the libraries with the [tested versions and checksums](evidence/M0.md#build-and-dependency-review).

The editor checks [the pinned hashes](src/media_tools.rs) of FFmpeg, FFprobe and their seven DLLs in its own folder and holds the verified files open until exit. It never searches `PATH` for a replacement. Run `kerwham-editor.exe --check-runtime` and wait for exit code 0 to verify Precise MP4 and MP3 export with generated media.

## Desktop controls

After the [Windows build](#windows-diagnostic), launch `target\release\kerwham.exe` or run the following in PowerShell.

```powershell
Start-Process .\target\release\kerwham.exe
```

The status strip shows whether capture is off, recording or frozen. The capture controls, clips folder and **Open gallery** stay visible on all six tabs. Use **Ctrl+Tab** and **Ctrl+Shift+Tab** to change tabs without losing edits. **Tab** moves between controls. Switches show **On** or **Off**, and a down arrow opens a menu. See the [Settings checks and timings](evidence/M3.md#settings-redesign).

1. In **Recording**, set **Replay length** from 15 to 300 seconds. Choose [resolution, frame rate and bitrate](#recording-quality) in **Advanced**. The estimate includes the enabled audio tracks and any playback mix. Live status shows playable history.
2. Review **Audio tracks**. Game audio includes in-game voices. Choose [what to record](#choose-an-audio-mode) and enable your microphone only with consent. Use **Audio mixer** to set the shared mix and click **Save settings**.
3. Select **Choose window** to start the Windows picker. If Windows leaves the picker window in the background, click it within 30 seconds. Select one visible SDR window. Keep it visible at the same size. Canceling leaves capture off.
4. Use **Save clip** (F8) for MP4 or **Save sound** (F9) for an audio-only M4A of the same replay length. Change the keys independently from F1 through F11. If a shortcut is taken, use the buttons or right-click the mint **K** in the notification area. **Open folder** shows completed files.
5. **Pause and clear** stops capture and discards history. A sealed save can finish. After a confirmed crash, save before the countdown ends or discard the replay. Set recovery to 0–60 seconds. Zero disables it.

Closing settings or pressing Escape hides the window. **Recording continues in the tray.** Click the tray icon to reopen settings. Use **Quit Kerwham** from its menu or press Ctrl+Q inside the window to exit.

On **Storage**, check the folder's media usage or set a 1–999 GiB limit. Zero means unlimited. Kerwham counts completed MP4, M4A, WAV and MP3 files in that folder. It blocks saves over the limit and never deletes clips for you. Other apps can change usage independently. Choose **Open folder** to review files. The optional Windows sound plays only after a verified save reaches its final filename.

**Apply history** changes the live replay length. Shortening releases complete old groups. Increasing the target keeps future footage. Changing recording quality or audio inputs during capture asks before stopping and clearing history. Choose a window again to resume.

**Diagnostics** samples once per second while visible. It shows CPU share, private memory, encoder ID, video rate, frame skips, replay usage and save time. **Buffer** counts encoded bytes held in memory. **Save payload** counts the media bytes still to write, including each copy of repeated silence in the file. Audio offsets compare encoded track ends with the most recent finalized video frame. They do not measure perceived lip sync. **Save redacted report** writes a new text file in the clips folder without window titles, paths, device names or recordings.

While idle, **Save settings** keeps preferences in `%LOCALAPPDATA%\Kerwham\settings.v1`. Clips default to the Windows Videos folder under `Clips`. Choose an existing folder on a fixed local drive. A sync client may upload files placed in a synced folder.

### Recording quality

Open **Settings → Advanced → Size** while idle. **Standard** caps recordings at 1080p and 60 fps. **Economy** caps them at 720p and 30 fps. Both use **Auto** bitrate. Changing size, frame rate or bitrate selects **Custom**. Click **Save settings** to keep your choices.

**Use display GPU** is an optional setting for laptops where one GPU runs the game and another drives the screen. While idle, turn it on under **Advanced**, click **Save settings** and start a new capture. Check **Diagnostics** for **Display GPU · Direct3D 12 H.264**. Your size, frame rate, bitrate and audio settings stay the same. The display GPU must support hardware H.264 Main at the chosen size and rate. If capture fails, turn the switch off and save again. Do this before returning to an older build as well.

The lower-memory encoder activates automatically on the integrated Radeon `1002:1638` when this option is on, the output resolves to 1920 × 1080 at 60 fps and 10 Mb/s, and the driver supports the required features. Other display configurations keep the existing hardware encoder. The default Media Foundation path is unchanged.

| Size | Maximum output | Auto at 30 fps | Auto at 60 fps |
| --- | --- | ---: | ---: |
| Native | Window size up to 3840 × 2160 | Based on actual size | Based on actual size |
| 720p | 1280 × 720 | 4 Mb/s | 6 Mb/s |
| 1080p | 1920 × 1080 | 6 Mb/s | 10 Mb/s |
| 1440p | 2560 × 1440 | 12 Mb/s | 18 Mb/s |
| 4K | 3840 × 2160 | 30 Mb/s | 45 Mb/s |

Kerwham fits both axes without enlarging the image. A 1440p game records at 1080p under Standard, while a 720p game stays at 720p. An ultrawide 3440 × 1440 window fits the 1080p cap at 1920 × 804. The GPU preserves the aspect ratio to the nearest even dimensions required by the video format.

**Video bitrate → Auto** chooses a target from the actual pixel count and frame rate when capture starts. For intermediate sizes Kerwham interpolates between the [rate targets](docs/10-budgets.md). To set a fixed bitrate, choose 1–20 Mb/s in single steps or 25–60 Mb/s in steps of five. Existing numeric custom settings stay manual. Higher bitrates shorten the history that fits in memory. The estimate uses the maximum size while idle and the resolved target during capture. The status strip shows the output dimensions, frame rate and target bitrate.

**Auto 60 → 30 fps** is a separate, optional overload control. Capacity skips above 5% in two consecutive five-second intervals restart recording at 30 fps and clear live history. Auto recalculates the bitrate. A manual target stays fixed. A sealed save keeps its original settings. Start a new selection to return to 60 fps.

Keep the SDR window at a fixed size while recording. For a source wider than 3840 or taller than 2160, choose a cap instead of Native. Inputs are limited to 5,120 pixels per side and 8,847,360 pixels total. The capture GPU must accept the exact hardware H.264 format. If it cannot, try a lower cap or 30 fps. See the [hardware checks and limitations](evidence/M3.md#dynamic-resolution-and-automatic-bitrate).

### Automatic game recording

To skip the window picker, open **Settings → Games → Recording mode**, choose **All detected games** and confirm. Bring the game to the foreground. When the tray or Settings shows **Recording** with available history, press **F8** to save a clip. Kerwham keeps recent gameplay in memory until you request a save. **Start at Windows sign-in** independently launches Kerwham in the tray. Mode, sign-in and game rule changes apply immediately.

| Recording mode | When capture starts |
| --- | --- |
| **Manual** (default) | You select one window with **Choose window**. |
| **Approved games** | One visible window matches a saved executable identity and window class. To approve a game, select it manually and click **Remember this game** while recording. Use **Review approved games** to revoke an approval. Game updates may require fresh approval. |
| **All detected games** | A recognized game is in front, even on its first launch. After a clean game exit, Kerwham clears history and watches for the next game. |

**Exclude a game** lets you choose its actual game `.exe` before launch. A launcher and the game it starts can be different executables. During capture, **Stop and exclude this game** stops recording, clears live history and pauses detection. Use **Review exclusions** while idle to remove a rule. Exclusions block both automatic modes, including after an update at the same path. Add a new rule if the executable moves or changes name. Manual selection and separately enabled audio inputs remain available.

Detection uses [window classes and installation paths](src/approvals/detection.rs) for supported game engines and libraries. Fullscreen alone is insufficient. A game can be missed, and a game-like app can match. Use **Approved games** for tighter control. Kerwham stays with one window during play. If detection pauses after **Pause and clear**, lock, an abnormal exit or an ambiguous match, choose **Resume automatic detection** or select a window manually.

An existing **Record approved games** preference stays in **Approved games**. Kerwham stores up to eight approvals and 32 exclusions within the 16 KiB settings limit. The first exclusion or selection of **All detected games** uses a newer settings format in the same file. Older builds cannot read it. If saving game rules fails, Kerwham switches to Manual for this launch. Resolve the warning and use **Save settings** before restarting.

### Choose an audio mode

While capture is off, open **Settings → Audio mixer → Audio mode**.

| Mode | What you get |
| --- | --- |
| **Individual apps** (default) | Record the game, Discord and up to two [selected apps](#record-application-audio) on separate tracks. Keep other apps out. |
| **Automatic tracks** | Keep the game and up to three other active apps on separate tracks. Each app can play through a different Windows output. All Chrome tabs in one process tree share one track. |
| **All system audio** | Capture the combined sound on one Windows playback device, including browser tabs and apps opened after recording starts. The game and individual apps share one **System audio** track. |

The **microphone** is optional and stays separate in every mode. Switching modes leaves its selection unchanged.

#### Automatic tracks

1. While idle, choose **Automatic tracks** and confirm the recording scope. This covers eligible apps across all playback devices, including calls and alerts. Kerwham can hear apps excluded from automatic game detection. Record only with permission.
2. Start recording a game. Play audio in Chrome and check **Audio mixer** for `chrome.exe`. The list shows which apps have a track. A browser track includes every tab and window in its process tree.
3. Press **F8**. The MP4 plays a mix by default and keeps Game, the enabled Microphone and each assigned app as independent originals. To remove browser audio, open the clip in the editor, mute Chrome and export a copy.
4. Press **F9** for the same mix in one M4A. Assigned apps contribute at 100% each. Game and Microphone use your mixer settings.

Kerwham checks for active playback sessions about every 350 ms. It skips repeated Windows process scans when the same apps keep playing. New or restarted apps trigger fresh checks. Kerwham can miss short sounds and the beginning of a new app. A silent but active session can take a slot.

The first three eligible apps keep their slots for the recording. Before an app joins, Kerwham shares identical silent audio packets in memory and keeps their timestamps so the track stays in sync. Closing an app leaves silence on its track and preserves replay history. Reopening it at the same path can resume that track. Extra apps are skipped when the mixer shows that all slots are full. Stop and restart recording to clear assignments.

Kerwham skips system sounds, shared Windows hosts, overlapping process trees and ambiguous sources. A process loopback includes that app's children. A second independent app with the same executable name cannot get another slot. Clips contain the executable names. Kerwham never fills missing tracks from a combined system recording.

Choose **Save settings** and confirm to use Automatic tracks on future launches, including automatic game recordings. Otherwise it lasts for this launch. Returning to **Individual apps** restores your prior choices. Switching away from a remembered automatic or system mode revokes that mode immediately. See the [live Chrome test and track measurements](evidence/M3.md#automatic-tracks).

#### All system audio

**For one combined track**, choose **All system audio**, select the headphones or speakers playing Chrome and confirm the prompt. Make sure your game uses that same output. A call, alert, or save sound played through it can also end up in a clip. An app excluded from automatic game detection can still be heard. Record only with permission.

- **Microphone monitoring** can also put your voice in the system track if it plays through those headphones or speakers.
- **F8** saves a video with the system track and a separate microphone track when enabled. Adjust **In mix** and **Volume %** for the default playback mix. You can edit the two originals independently. You cannot separate apps from the system track later.
- **F9** uses the same system and microphone mix, with the same volume settings, in one stereo M4A.

Click **Save settings** and confirm the output to use it on future launches, including automatic recordings. Otherwise the choice lasts for this launch. Kerwham binds to that exact device. Changing the Windows default leaves the binding unchanged. If the device disappears, reconnect it or choose another before recording. Switching back to **Individual apps** forgets the saved output and restores your individual choices. See the [system audio tests and limitations](evidence/M3.md#all-system-audio).

### Remember your microphone and Discord

1. In **Recording**, choose your microphone. In **Individual apps** mode, enable **Discord** if you want its own track.
2. While idle, click **Save settings**. Kerwham asks once for each new voice input. Choose **Yes** to restore it on future launches. **No** keeps that input on for this launch only. You can still save your other preferences.
3. Check the **Remembered** line under **Audio tracks**. Turning an input off forgets it immediately. If Kerwham warns that it couldn't update the file, retry **Save settings** before restarting. Selecting a different microphone requires a new confirmation to remember it.

Saved inputs apply to manual recordings and both automatic modes, including after Windows sign-in. Saving an input leaves the recording mode unchanged. Recording can include nearby voices, Discord conversations and alerts. Share clips only with permission.

Kerwham keeps the selected microphone's device ID locally. If that microphone is missing, recording stays off. Reconnect it and choose a window or resume automatic detection. **Forget mic** turns off the microphone and removes the saved permission. **Turn off mic** ends a selection made for this launch. To switch devices, turn off the current mic, then open **Microphone** again. Kerwham checks the desktop Discord process again before recording. Console sessions still require explicit input flags. See the [saved voice settings checks](evidence/M3.md#saved-voice-settings).

### Record application audio

In **Individual apps** mode, F8 clips can have **five separate audio tracks**. In addition to Game and Microphone, the desktop recorder offers a Discord preset and two slots for other Windows apps. See the [application audio checks](evidence/M4.md#configurable-application-audio) for measured levels and coverage.

1. While idle, open **Audio mixer**. Turn on **Discord preset** or click **+ Add application** and choose a visible, running app. Check the executable before confirming. Recording covers all its windows and child processes, including calls and alerts.
2. Turn on **In mix** for apps you want to hear in the [shared mix](#shared-playback-mix). Apps start with **In mix** off.
3. Click **Save settings**. Confirm each app you want restored for manual and automatic recordings, including after sign-in. Declining keeps that selection for this launch. Kerwham stores confirmed paths, file identities and preferences locally. Clips show the executable basename, such as `App 1 - Chat.exe`.
4. Press **F8** to keep the separate tracks for editing, or **F9** to save only the mix.

Click a saved app to turn recording off and keep its mix settings or choose **Remove application** to forget it. If a settings write fails, retry **Save settings** before restarting.

Choose dedicated desktop apps on a local drive. Individual app selection filters common browsers and shared hosts. Choose [Automatic tracks](#automatic-tracks) for a separate browser track or [All system audio](#all-system-audio) for combined playback. Kerwham cannot isolate one tab or call. Recording requires one matching process tree for each source. Missing, changed, ambiguous or overlapping sources block capture. Start one copy and retry. After an update, remove the app and select it again. Closing a selected app stops capture and clears replay.

### Shared playback mix

Set **Recording → Replay length** once for both shortcuts. The default is 120 seconds, adjustable from 15 to 300 seconds. Short sessions and memory limits can shorten either save. Video can start up to two seconds early at a keyframe. Audio-only saves contain whole AAC packets within the requested interval and can work before video is ready.

| Shortcut | File | Audio |
| --- | --- | --- |
| **F8 · Save clip** | H.264 MP4 | The default playback mix and separate originals for editing |
| **F9 · Save sound** | Stereo M4A | Only the playback mix, with the same levels and peak protection |

**Upgrading from the separate F9 selector?** Review **In mix** before sharing a sound clip. A microphone or app included in the video mix will now also be audible in F9. Existing recording permissions and playback levels carry over. Kerwham ignores old F9 source lists. Saving upgrades the settings file to version 5. Use the matching recorder and editor together, as older builds cannot read the new format.

While capture is off, open **Settings → Audio mixer**. In Automatic tracks, the game and microphone have their own mix controls. Discovered apps join at 100% each. Adjust individual apps in the editor after saving.

1. Choose the audio mode and the sources to record. Game audio starts on in Individual apps. Selecting a microphone, Discord, another app or a system output requires your permission.
2. Under **Shared playback mix**, turn **In mix** on for the sources you want to hear together. Game or System audio and Microphone start included. In Individual apps, Discord and the two app slots start excluded.
3. Enter a whole number from **0 to 200** in each **Volume %** field, then click **Save settings**. Try **Game 70%** and **Microphone 130%** to bring your voice forward. Changes apply to new recordings.

At **100%** a source has its normal weight. **0%** mutes it in playback. Kerwham averages the included, nonzero contributions. When a boost makes the mix too loud, a peak limiter turns both stereo channels down together and gradually restores the level. It cannot repair audio already distorted at the source. See the [measured mixer levels and clipping checks](evidence/M4.md#audio-mixer).

The recording switches on **Recording** and **Audio mixer** stay in sync. Changing a mix preference never enables capture. The editor can still work with the original levels. If your player selects another stream, choose the first audio track, **Playback Mix**, when present.

Automatic tracks always includes a playback mix and reserves replay space for three app tracks. In other modes, the recorder adds a 160 kb/s stereo mix when several sources contribute, when a contributor needs a gain adjustment or when a later track should play first. That costs about 2.4 MB per two minutes of replay. A single full-level contributor can play directly if it is the first original. If you mute or exclude every recorded source, the desktop app adds a silent default track. Each original remains a separate 128 kb/s track. F9 uses that same playback stream, including silence if you muted everything. With no audio inputs, F9 is unavailable. See the [shared replay checks](evidence/M3.md#shared-playback-mix-and-replay-length).

Windows selected the mix automatically in [all six generated playback tests](evidence/M4.md#f8-playback-mix). Other players can choose a different track.

> [!IMPORTANT]
> Anyone with the original MP4 can switch to any recorded track, including apps you muted or left out of the mix. To share fewer sources, mute them in the editor and share the exported copy.

## Gallery and clip editor

Choose **Open gallery** in Settings or the tray. Click a clip’s thumbnail, title or **Edit** to open it. **Open folder** shows the clips in File Explorer.

Drag the title to move the window. Minimize pauses preview playback. **Gallery** returns to your clips, while **×** closes the window and leaves replay running. Export a copy before leaving the editor to keep your edits.

- Choose **All clips**, **Video** or **Audio**. Press **Ctrl+F** to search the current list by filename. **Enter** focuses the first match. **Esc** clears the search.
- Open **Newest first** to sort by date, name, size or file type in either direction. A check marks the current order. Use the arrow keys and **Enter** to choose a new order or **Esc** to dismiss the list.
- Use the page arrows, mouse wheel or **Page Up** and **Page Down** to browse. **F5** refreshes the folder. Returning from the editor keeps the current filter, order and page when available.
- Use **Tab** and **Enter** to reach controls by keyboard. The trash button asks for confirmation before permanently deleting the named file.

See the [window controls and rendering checks](evidence/M4.md#shared-window-controls-and-rendering) and the [Gallery tests](evidence/M4.md#gallery-redesign) for filtering and thumbnail reuse.

Choose **Edit** to open the Side mixer. Hover over an icon or focus it with **Tab** to see a hint in the footer. Striped areas are excluded from playback and export. The coral selection stays in the clip until you confirm removal. **Kept** shows the remaining duration. Thumbnails, waveforms and up to 600 small preview pictures load in the background. While the cache fills or on longer clips, the picture you see during a drag can be approximate.

Press **Space** to preview the edit. Kerwham queues the next section while the current one plays and keeps the audio stream open across cuts. Playback from inside a removed section starts at the next kept frame or sample. See the [playback timing checks](evidence/M4.md#continuous-playback-across-cuts).

| To do this | In the editor |
| --- | --- |
| Play or scrub | Click the picture or press **Space**. Drag the white playhead along the ruler in either direction. Release to load the exact picture and resume if you were playing. |
| Trim the ends | Drag a mint handle to preview the first or last frame you’ll keep. Hold it still for an exact preview. The white playhead stays put. Release to return to that position. **I** and **O** set the edges at the playhead. |
| Zoom and pan | Scroll over the timeline to zoom around the pointer, or use **+**, **−** or the slider. Drag the bar below the tracks to pan. **Fit** or **0** shows the whole clip. |
| Remove sections | Choose **Select range** and drag across the tracks in either direction, or mark a range with **I** and **O**. Adjust the coral handles, then choose **Remove section** or press **Delete**. Repeat in any order for up to 32 separate cuts. Touching or overlapping cuts merge. Each part you keep needs a complete frame or audio sample. |
| Restore one section | Use the arrows beside **Restore** to find the cut, or pause and click inside its striped area. Choose **Restore** to bring back just that section. **Ctrl+Z** can undo a merge. |
| Start over | **Esc** cancels a drag or pending selection. **Reset** clears all cuts and restores both trim points. |
| Navigate | **←** and **→** step by one frame or 10 ms for audio. **Home** and **End** jump to the first and last retained frames. |
| Balance sound | Drag a track slider from 0 to 200%. Click its speaker to mute or **S** to solo. Changes affect playback and export. The speaker under the video mutes only your preview. |
| Undo or redo | Use **Ctrl+Z** or **Ctrl+Y**. A drag counts as one edit. Use **Tab** or **Shift+Tab** to focus controls, **Enter** to activate and the arrows to adjust a focused handle or level. |

**Check the mix before sharing.** Each clip opens with up to five original sources at 100%, including any recorded voices. The editor skips the file’s Playback Mix. Solo exports only that source. Keep **Peak protection** on to limit combined levels. Edits apply to this session and leave your recording settings unchanged.

Choose **Export** to review the duration, included sources and format. After removing sections, use the arrows beside **Part** to check each kept range on the original timeline. For MP4, **Precise** keeps whole frames and re-encodes H.264 on the CPU. **Fast** copies video and can shorten each part by moving its start forward to an independent frame. If a part has no such frame, choose **Precise**. Closing the dialog preserves your cuts and trim points. Audio-only exports use 48 kHz sample boundaries.

- **MP4** includes one stereo AAC mix. Mute all sources for video only.
- **M4A**, **WAV** and **MP3** export sound alone. M4A can copy unchanged AAC when a single source and continuous selection align to whole packets.

**Export copy** verifies a new `Kerwham-edit-…` file before saving it beside the original. Use **Cancel** or **Escape** to stop an export. The recorder and editor share one writer slot per folder during saves. Preview leaves that slot free.

To open a folder or clip directly from PowerShell, use one of these commands.

```powershell
& .\target\release\kerwham-editor.exe --gallery (Resolve-Path -LiteralPath (Read-Host 'Clips folder')).Path
& .\target\release\kerwham-editor.exe (Resolve-Path -LiteralPath (Read-Host 'Clip file')).Path
```

The editor targets local Kerwham recordings up to ten minutes long. It supports H.264 without B-frames, AAC, 16-bit PCM WAV and MP3. [Input and resource limits](evidence/M4.md#limits-and-open-checks) also apply. Use **Open folder** to reach files in Explorer if the editor is unavailable.

## Live replay

Build the Windows diagnostic, then run these commands in PowerShell 7 from the checkout. The new console uses a fresh local folder for clips. Keep that console focused until the Windows picker appears. Select one non-sensitive, visible SDR window. Console replay uses the [Standard recording limits](#recording-quality). Keep the window size and display fixed.

```powershell
$exe = (Resolve-Path .\target\release\kerwham.exe).Path
$clips = New-Item -ItemType Directory -Path (Join-Path $env:LOCALAPPDATA "Kerwham\Clips\$([guid]::NewGuid())") -Force
$clips.FullName
Start-Process conhost.exe -WorkingDirectory $clips.FullName -ArgumentList ('"{0}" --m2' -f $exe) -Wait
```

| Control | Result |
| :--- | :--- |
| **F8** | Save the available history as H.264 MP4, starting at an independent frame. Keep each enabled source and add the [playback mix](#shared-playback-mix) when applicable. |
| **F9** | Save the playback mix as M4A using the same replay length as F8. This works during warm-up and on a static picture. |
| **Ctrl+C** | Stop inputs, clear history and cancel unfinished work before publication. A new session requires a new selection. |

Keep the selected window open and unminimized. Minimizing it ends capture and clears the buffer. The console shows how much history is available and warns when a long request is likely to exceed memory. One save runs at a time. Wait for **Saved** before leaving. A Busy request creates no second job. Saves go to the working directory and never replace an existing clip.

### Choose sources and shortcuts

Append options after `--m2` inside the quoted command above. For example, `--m2 --mic --discord --mix-discord --history 60` includes all three sources in the mix and requests a minute of history for both shortcuts.

| Option | Scope |
| :--- | :--- |
| `--no-game` | Disable game process audio, including in-game voice. With no other sources this gives video only. |
| `--mic` | Choose a numbered microphone in the console. It can record nearby people. |
| `--discord` | Include one verified desktop Discord process tree. This can record calls, alerts and other sounds. Browser tabs and ambiguous or overlapping process trees are refused. |
| `--mix-discord` | Include Discord in the shared playback mix when `--discord` and at least one other input are enabled. |
| `--history 15` through `--history 300` | Request seconds of history. Default 120. A 300-second request retained about 131 seconds in the moving-window test. |
| `--video-key F6 --audio-key F7` | Change bindings independently within F1–F11. A conflict stops setup. |
| `--grace 0` through `--grace 60` | Set the recovery window in seconds. Default 30. Zero disables it. |

Lock, sleep, a changed source or an ordinary exit ends the session and clears history. On a game crash, Kerwham stops every input. A matching Windows error report and confirmation that the original process exited let you save buffered clips during a countdown. Saving never extends it. **Ctrl+C** discards the remaining history. Missing or late crash evidence means the history is discarded.

## Record a test clip

Use a standard Windows account and a local SDR display. The capture adapter must support D3D11 video processing and hardware H.264 encoding. The default recorder and M0 probe use Media Foundation. The optional [display GPU path](docs/05-windows.md#display-gpu-for-live-replay) requires Direct3D 12 video encoding on that same adapter. There is no software encoder fallback.

From the same shell, start the included moving test pattern. It needs `ffplay.exe` in the SDK's `bin` directory.

```powershell
Start-Process pwsh -WorkingDirectory $PWD.Path -ArgumentList '-NoProfile -File .\tools\M0-Motion.ps1 -Play'
```

Once the pattern appears, return to PowerShell. Run the following from a checkout on a fixed local drive. Each run gets a fresh output directory. Press Enter in the new console to open the Windows picker. Keeping the console focused helps prevent the picker from closing immediately.

```powershell
$env:KERWHAM_PROBE = (Resolve-Path .\target\release\kerwham.exe).Path
$run = New-Item -ItemType Directory -Path (Join-Path .\M0-output ([guid]::NewGuid()))
$command = 'pwsh.exe -NoProfile -Command "Read-Host ''Press Enter to open the picker'' | Out-Null; & $env:KERWHAM_PROBE --m0 2>&1 | Tee-Object probe.log"'
Start-Process conhost.exe -WorkingDirectory $run.FullName -ArgumentList $command -Wait
$clip = Join-Path $run.FullName 'Kerwham-M0.mp4'
if (Test-Path -LiteralPath $clip) { Get-Item -LiteralPath $clip }
```

1. In the picker, select **Kerwham-M0-motion**. Kerwham accepts one window up to 1920 × 1080 and rejects whole displays.
2. Keep the window visible, at a fixed size, on the same display. Wait for recording and verification to finish.
3. Focus the test pattern and press **Q** to close it.

Kerwham requests 1080p at 60 fps and 10 Mb/s. It converts captured frames to limited-range Rec. 709 NV12 on the GPU, encodes H.264 and writes the MP4 through libavformat. It closes and verifies the temporary file before saving `Kerwham-M0.mp4`. An existing file is never replaced.

## Test multitrack audio

After building, use PowerShell 7 from the repository root. Allow about 310 MB for the full set on a fixed local drive. The test window picker stays closed. Use `--m0b-audio` in place of `--m0b` to run just the audio-only cases.

```powershell
$exe = (Resolve-Path .\target\release\kerwham.exe).Path
$trial = New-Item -ItemType Directory -Path (Join-Path .\M0-output ([guid]::NewGuid()))
Push-Location $trial.FullName
try {
    & $exe --m0b
    if ($LASTEXITCODE) { throw 'M0b stopped. Check the console output.' }
} finally {
    Pop-Location
}
```

Open `Kerwham-M0b-7.mp4` in the new directory to try switching tracks. It contains a moving tile, white flashes and short test tones. Start with low playback volume. The [report](evidence/M0b.md#output-matrix) maps every filename to its sources. Each completed file survives a later failure or cancellation.

## Verification

Milestone reports · [Window capture](evidence/M0.md) · [Multitrack audio](evidence/M0b.md) · [Replay core](evidence/M1.md) · [Live replay](evidence/M2.md) · [Desktop](evidence/M3.md) · [Editor](evidence/M4.md)

### Replay suite

Run the [reference model](tests/model.rs) and the [memory pressure tests](tests/pressure.rs) in an optimized build. The second command exercises the full allocation limits.

```powershell
cargo test --release --no-default-features --locked --test model
cargo test --release --no-default-features --locked --test pressure -- --nocapture --test-threads=1
```

### Multitrack suite

Run these checks on the full set in the same shell. The first command fully decodes the files, compares packet hashes and measures sync and isolation. The second tests Windows playback with the player muted. The [independent Windows decoder check](evidence/M0b.md#reproduce-the-trial) also measures video and audio marker times.

```powershell
.\tools\Verify-M0b.ps1 -Directory $trial.FullName
.\tools\Test-M0bPlayer.ps1 -Directory $trial.FullName
```

### Window capture

Inspect the clip from the same PowerShell session. The first command checks the video stream, timestamps, keyframes, full decode and seeks at 15 and 29 seconds. The second reads the numbered strip on the test pattern. Check `MissingIds`, `Duplicates` and `UnmatchedTimeSteps` separately. For a source with its own timestamps, see the [D3D11 test procedure](evidence/M0.md#independent-presentation-check).

```powershell
.\tools\Verify-M0.ps1 -Path $clip
.\tools\M0-Motion.ps1 -Path $clip
```

### Development checks

Run `.\tools\Test-M4Editor.ps1` from the build shell with a working Windows audio output to test the editor against generated media. The [M4 reproduction guide](evidence/M4.md#reproduce-the-checks) includes the editor tests, a recorder-to-gallery hardware check and the second-launch test.

Run the device-independent tests with the same SDK configuration.

```powershell
cargo test --locked
```

The following opt-in tests use a generated window, a quiet test tone and temporary F8/F9 registrations. Leave the windows open and avoid those keys during the tests. See the [M2 test procedure](evidence/M2.md#reproduce-the-checks) for the 100-save run, long tests, independent decoders and consent-sensitive checks.

```powershell
cargo test --release --locked --bin kerwham replay_and_source_loss -- --ignored --test-threads=1 --nocapture
cargo test --release --locked --bin kerwham busy_encoder_skips_raw_frames_and_resumes -- --ignored --test-threads=1 --nocapture
```

See [Contributing](CONTRIBUTING.md) for development checks, [media contracts](CONTRACTS.md) for timing and ownership rules, and the acceptance criteria for [M0](FIRST-TASK.md), [M0b](templates/multitrack-proof.md) and [M1](templates/acceptance.md#reusable-deterministic-test-cases).

## License

Kerwham's original source code is available under the [MIT License](LICENSE). The bundled Space Grotesk fonts use the [SIL Open Font License 1.1](brand/fonts/OFL.txt). FFmpeg and other third-party dependencies retain their own licenses.
