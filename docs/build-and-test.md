# Building and testing Kerwham

[Overview](../README.md) · [Player guide](player-guide.md) · [Windows build](#windows-diagnostic) · [Console replay](#live-replay) · [Verification](#verification) · [Contributing](../CONTRIBUTING.md)

Run commands from the repository root unless a step creates a new working folder. The desktop and console replay modes can capture real audio. The window test records video only and the multitrack test uses generated audio.

## Build

### Replay library only

From a checkout with the [pinned Rust toolchain](../rust-toolchain.toml), run the library and its tests without the Windows recorder, FFmpeg SDK or capture hardware.

```powershell
cargo build --release --no-default-features --locked
cargo test --no-default-features --locked
```

See the [executable Rust examples](../src/lib.rs) for a complete request, seal and release sequence. The library has no third-party dependencies with default features disabled.

### Windows diagnostic

Use **Windows 11 x64** with Git and PowerShell 7. Install the following prerequisites before building.

| Component | Requirement |
| :--- | :--- |
| Rust | Rustup with the [pinned Rust 1.101.0 toolchain](../rust-toolchain.toml) for `x86_64-pc-windows-msvc` |
| Native tools | Visual Studio's **Desktop development with C++** workload, x64 MSVC and the Windows SDK. Tested with SDK 10.0.26100.0. |
| FFmpeg | Gyan FFmpeg **9.1 full shared** for Windows x64, build `9.1-full_build-www.gyan.dev`. Use the matching headers, import libraries and DLLs from one SDK. |

Open PowerShell 7 in an x64 Visual Studio developer environment. When prompted, enter the extracted FFmpeg directory containing `include`, `lib` and `bin`. A standalone `ffmpeg.exe` lacks the development files the build needs.

```powershell
$env:KERWHAM_FFMPEG = (Resolve-Path -LiteralPath (Read-Host 'FFmpeg SDK root')).Path
cargo build --release --locked
```

The [build script](../build.rs) stages both media tools, seven DLLs and the Space Grotesk license alongside `kerwham.exe` and `kerwham-editor.exe` in `target\release`. Keep those files together on a local fixed drive. The SDK is only needed for building. If the SDK version check fails, compare the libraries with the [tested versions and checksums](../evidence/M0.md#build-and-dependency-review).

The editor checks [the pinned hashes](../src/media_tools.rs) of FFmpeg, FFprobe and their seven DLLs in its own folder and holds the verified files open until exit. It never searches `PATH` for a replacement. Run `kerwham-editor.exe --check-runtime` and wait for exit code 0 to verify Precise MP4 and MP3 export with generated media.

### Build a tester ZIP

Use the [Windows build prerequisites](#windows-diagnostic), PowerShell 7.3 or later and the pinned Rust toolchain's documentation component for license notices. From the Git root, set `KERWHAM_FFMPEG` as below and keep the original vendor archive for the clean-folder test.

```powershell
cargo fetch --locked
$package = .\tools\New-PortableBeta.ps1
$archive = (Resolve-Path -LiteralPath (Read-Host 'Path to the full shared .7z')).Path
.\tools\Test-PortableBeta.ps1 -Zip $package.Path -Archive $archive -Video
$package | Format-List Path,Hash
```

The builder compiles the selected source files from `HEAD` and writes a new ZIP under `target\portable`. It includes the recorder, editor, setup tool, matching sources, instructions, notices and a SHA-256 manifest. Keep the original ZIP separate from the extracted folder, which also contains third-party binaries after setup. Omit `-Video` for generated audio and editor checks without the GPU encoder.

The [portable beta report](../evidence/PortableBeta.md) includes the tested ZIP checksum, clean-folder results and remaining release checks.

### Rehearse a Windows release

Start with a trusted, reviewed beta revision. Use the Windows prerequisites above, Git with `archive --mtime`, the Rust documentation component, the original pinned FFmpeg archive, and the x64 Inno Setup 7.1.1 compiler. Fetch locked crates before going offline. Use an ordinary account and a separate test folder with enough space for clean builds.

```powershell
$archive = (Resolve-Path -LiteralPath (Read-Host 'Path to the full shared .7z')).Path
$iscc = (Resolve-Path -LiteralPath (Read-Host 'Path to ISCC.exe')).Path
.\tools\New-ReleaseCandidate.ps1 -Revision HEAD -Compiler $iscc -Archive $archive
```

The rehearsal builds twice in separate folders and requires identical portable ZIP hashes. It checks the relocated recorder and editor with generated media. A separate test installer runs offline beside a disposable profile, with no Start menu entry or startup registry changes. It checks for failed installations, verifies the installed files and exercises uninstall and reinstall. The regular installer is compiled but never launched.

Successful runs leave the ZIP, KerwhamSetup.exe, SHA256SUMS.txt and a build record under `target\candidates`. A repeat refuses to overwrite an existing candidate. The ZIP comparison covers two builds on the same machine. No byte-for-byte claim is made for installer wrappers. Verify checksums against a trusted record kept separately. See the [release report](../evidence/M5.md) for remaining checks and [rollback](player-guide.md#updates-and-rollback) before installing a candidate.

## Run modes

| Run | What it does |
| :--- | :--- |
| [`kerwham.exe` or `kerwham.exe --m3`](player-guide.md#desktop-controls) | Opens settings and the system tray. A second launch shows the existing window. |
| [`kerwham-editor.exe`](player-guide.md#gallery-and-clip-editor) | Opens a local clip by absolute path or a folder with `--gallery`. The recorder launches it on demand. |
| [`kerwham.exe --m2`](#live-replay) | Starts a manual replay session. Game audio is on by default. Microphone and desktop Discord are separate opt-ins. |
| [`kerwham.exe --m0`](#record-a-test-clip) | Opens the Windows picker and records one selected window. The console shows when recording is active. Press **Ctrl+C** to cancel. |
| [`kerwham.exe --m0b`](#test-multitrack-audio) | Generates eight MP4s covering every combination of Game, Microphone and Discord, plus five single-source M4As. |
| `kerwham.exe --m0b-audio` | Generates only the M4As. No video device is needed. |

## Live replay

Build the Windows diagnostic, then run these commands in PowerShell 7 from the checkout. The new console uses a fresh local folder for clips. Keep that console focused until the Windows picker appears. Select one non-sensitive, visible SDR window. Console replay uses the [Standard recording limits](player-guide.md#recording-quality). Keep the window size and display fixed.

```powershell
$exe = (Resolve-Path .\target\release\kerwham.exe).Path
$clips = New-Item -ItemType Directory -Path (Join-Path $env:LOCALAPPDATA "Kerwham\Clips\$([guid]::NewGuid())") -Force
$clips.FullName
Start-Process conhost.exe -WorkingDirectory $clips.FullName -ArgumentList ('"{0}" --m2' -f $exe) -Wait
```

| Control | Result |
| :--- | :--- |
| **F8** | Save the available history as H.264 MP4, starting at an independent frame. Keep each enabled source and add the [playback mix](player-guide.md#shared-playback-mix) when applicable. |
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

Use a standard Windows account and a local SDR display. The capture adapter must support D3D11 video processing and hardware H.264 encoding. The default recorder and M0 probe use Media Foundation. The optional [display GPU path](05-windows.md#display-gpu-for-live-replay) requires Direct3D 12 video encoding on that same adapter. There is no software encoder fallback.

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

Open `Kerwham-M0b-7.mp4` in the new directory to try switching tracks. It contains a moving tile, white flashes and short test tones. Start with low playback volume. The [report](../evidence/M0b.md#output-matrix) maps every filename to its sources. Each completed file survives a later failure or cancellation.

## Verification

Milestone reports · [Window capture](../evidence/M0.md) · [Multitrack audio](../evidence/M0b.md) · [Replay core](../evidence/M1.md) · [Live replay](../evidence/M2.md) · [Desktop](../evidence/M3.md) · [Editor](../evidence/M4.md) · [Release rehearsal](../evidence/M5.md)

### Replay suite

Run the [reference model](../tests/model.rs) and the [memory pressure tests](../tests/pressure.rs) in an optimized build. The second command exercises the full allocation limits.

```powershell
cargo test --release --no-default-features --locked --test model
cargo test --release --no-default-features --locked --test pressure -- --nocapture --test-threads=1
```

### Multitrack suite

Run these checks on the full set in the same shell. The first command fully decodes the files, compares packet hashes and measures sync and isolation. The second tests Windows playback with the player muted. The [independent Windows decoder check](../evidence/M0b.md#reproduce-the-trial) also measures video and audio marker times.

```powershell
.\tools\Verify-M0b.ps1 -Directory $trial.FullName
.\tools\Test-M0bPlayer.ps1 -Directory $trial.FullName
```

### Window capture

Inspect the clip from the same PowerShell session. The first command checks the video stream, timestamps, keyframes, full decode and seeks at 15 and 29 seconds. The second reads the numbered strip on the test pattern. Check `MissingIds`, `Duplicates` and `UnmatchedTimeSteps` separately. For a source with its own timestamps, see the [D3D11 test procedure](../evidence/M0.md#independent-presentation-check).

```powershell
.\tools\Verify-M0.ps1 -Path $clip
.\tools\M0-Motion.ps1 -Path $clip
```

### Development checks

Run `.\tools\Test-M4Editor.ps1` from the build shell with a working Windows audio output to test the editor against generated media. The [M4 reproduction guide](../evidence/M4.md#reproduce-the-checks) includes the editor tests, a recorder-to-gallery hardware check and the second-launch test.

Run the device-independent tests with the same SDK configuration.

```powershell
cargo test --locked
```

The following opt-in tests use a generated window, a quiet test tone and temporary F8/F9 registrations. Leave the windows open and avoid those keys during the tests. See the [M2 test procedure](../evidence/M2.md#reproduce-the-checks) for the 100-save run, long tests, independent decoders and consent-sensitive checks.

```powershell
cargo test --release --locked --bin kerwham replay_and_source_loss -- --ignored --test-threads=1 --nocapture
cargo test --release --locked --bin kerwham busy_encoder_skips_raw_frames_and_resumes -- --ignored --test-threads=1 --nocapture
```

See [Contributing](../CONTRIBUTING.md) for development checks, [media contracts](../CONTRACTS.md) for timing and ownership rules, and the acceptance criteria for [M0](../FIRST-TASK.md), [M0b](../templates/multitrack-proof.md) and [M1](../templates/acceptance.md#reusable-deterministic-test-cases).
