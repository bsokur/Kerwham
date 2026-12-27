<h1 align="center">Kerwham</h1>

<p align="center">
  <strong>Keep the chaos.</strong><br>
  Local gameplay recording for Windows, built in Rust.
</p>

<p align="center">
  <a href="#status">Status</a> ·
  <a href="#build">Build</a> ·
  <a href="#record-a-test-clip">Record</a> ·
  <a href="#verification">Verify</a> ·
  <a href="evidence/M0.md">Video report</a> ·
  <a href="evidence/M0b.md">Audio report</a> ·
  <a href="evidence/M1.md">Replay report</a>
</p>

Kerwham is a Windows recording prototype. The console records 30 seconds of video from a window you choose. A portable Rust library keeps encoded video and audio in memory and selects a playable clip from recent history.

## Status

**M1 passed the replay core tests.** M0 and M0b passed on Windows 11 with a Radeon RX 6800M. The console remains a diagnostic tool. Connecting the replay library to live capture and the save shortcuts is [planned for M2](docs/15-delivery.md).

| Run | What it does |
| :--- | :--- |
| [`kerwham.exe`](#record-a-test-clip) | Opens the Windows picker and records one selected window. The console shows when recording is active. Press **Ctrl+C** to cancel. |
| [`kerwham.exe --m0b`](#test-multitrack-audio) | Generates eight MP4s covering every combination of Game, Microphone and Discord, plus five single-source M4As. |
| `kerwham.exe --m0b-audio` | Generates only the M4As. No video device is needed. |

**The audio sources are synthetic.** None of these modes records your microphone, game audio or Discord conversations.

### M1 · Replay core

The [replay library](src/lib.rs) indexes H.264 groups and separate AAC tracks. A video selection begins on a verified independent frame and includes all enabled audio sources. An audio-only selection takes up to 15 seconds from one source, even before video is ready.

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
> Ordinary players may play only one track. The MP4 marks the first enabled audio track as default. On this Windows build, the player initially selected the last one and displayed blank names. Use the [verification tools](#verification) to identify each track by its signal.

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

The [build script](build.rs) copies four runtime DLLs next to `target\release\kerwham.exe`. Keep them together. If the SDK version check fails, compare the installed libraries with the [tested versions and checksums](evidence/M0.md#build-and-dependency-review).

## Record a test clip

Use a standard Windows account, a local SDR display and a GPU that supports D3D11 video processing and hardware H.264 encoding through Media Foundation. Kerwham requires both operations on the capture adapter. There is no software encoder fallback.

From the same shell, start the included moving test pattern. It needs `ffplay.exe` in the SDK's `bin` directory.

```powershell
Start-Process pwsh -WorkingDirectory $PWD.Path -ArgumentList '-NoProfile -File .\tools\M0-Motion.ps1 -Play'
```

Once the pattern appears, return to PowerShell. Run the following from a checkout on a fixed local drive. Each run gets a fresh output directory. Press Enter in the new console to open the Windows picker. Keeping the console focused helps prevent the picker from closing immediately.

```powershell
$env:KERWHAM_PROBE = (Resolve-Path .\target\release\kerwham.exe).Path
$run = New-Item -ItemType Directory -Path (Join-Path .\M0-output ([guid]::NewGuid()))
$command = 'pwsh.exe -NoProfile -Command "Read-Host ''Press Enter to open the picker'' | Out-Null; & $env:KERWHAM_PROBE 2>&1 | Tee-Object probe.log"'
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

Run the device-independent tests with the same SDK configuration.

```powershell
cargo test --locked
```

Run the Windows AAC encoder test and the two GPU tests separately on a compatible system.

```powershell
cargo test --release --locked -- --ignored --test-threads=1
```

See [Contributing](CONTRIBUTING.md) for development checks, [media contracts](CONTRACTS.md) for timing and ownership rules, and the acceptance criteria for [M0](FIRST-TASK.md), [M0b](templates/multitrack-proof.md) and [M1](templates/acceptance.md#reusable-deterministic-test-cases).

## License

Kerwham's original source code is available under the [MIT License](LICENSE). The bundled Space Grotesk fonts use the [SIL Open Font License 1.1](brand/fonts/OFL.txt). FFmpeg and other third-party dependencies retain their own licenses.
