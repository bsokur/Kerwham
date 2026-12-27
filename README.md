<h1 align="center">Kerwham</h1>

<p align="center">
  <strong>Keep the chaos.</strong><br>
  Local gameplay recording for Windows, built in Rust.
</p>

<p align="center">
  <a href="#m0-status">Status</a> ·
  <a href="#build">Build</a> ·
  <a href="#record-a-test-clip">Record</a> ·
  <a href="#verification">Verify</a> ·
  <a href="evidence/M0.md">Hardware report</a>
</p>

Kerwham's first milestone tests a single recording path. Pick a moving window, record 30 seconds of video, and get a local H.264 MP4. The console shows when capture is active. You can cancel with **Ctrl+C**.

This build is a diagnostic tool. Audio, instant replay, hotkeys and editing are [planned for later milestones](docs/15-delivery.md).

## M0 status

> [!WARNING]
> **M0 failed the frame-loss check.** Both recordings decoded successfully. Each exceeded the [1% limit for unexplained frame loss](templates/acceptance.md#verification-measurements).

| Windows 11 · Radeon RX 6800M | Release | Allocation tracing enabled |
| :--- | ---: | ---: |
| Duration | 30.000 s | 30.000 s |
| Average frame rate | 58.00 fps | 59.17 fps |
| Missing source frames | 58 of 1,798 (3.23%) | 23 of 1,798 (1.28%) |
| Frames decoded / submitted | 1,740 of 1,740 | 1,775 of 1,775 |
| Decode errors | 0 | 0 |

Every missing frame number coincided with a gap in capture timestamps. The next step is to compare frame presentation times with Windows Graphics Capture delivery times to locate the loss. See the [M0 evidence](evidence/M0.md) for the hardware configuration, test procedure and limitations.

## Build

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

Once the pattern appears, return to PowerShell. Run the following from a checkout on a fixed local drive. Each run gets a fresh output directory. The visible console hosts the Windows picker.

```powershell
$exe = (Resolve-Path .\target\release\kerwham.exe).Path
$run = New-Item -ItemType Directory -Path (Join-Path .\M0-output ([guid]::NewGuid()))
Start-Process conhost.exe -WorkingDirectory $run.FullName -ArgumentList ('"' + $exe + '"') -Wait
$clip = Join-Path $run.FullName 'Kerwham-M0.mp4'
if (Test-Path -LiteralPath $clip) { Get-Item -LiteralPath $clip }
```

1. In the picker, select **Kerwham-M0-motion**. Kerwham accepts one window up to 1920 × 1080 and rejects whole displays.
2. Keep the window visible, at a fixed size, on the same display. Wait for recording and verification to finish.
3. Focus the test pattern and press **Q** to close it.

Kerwham requests 1080p at 60 fps and 10 Mb/s. It converts captured frames to limited-range Rec. 709 NV12 on the GPU, encodes H.264 and writes the MP4 through libavformat. It closes and verifies the temporary file before saving `Kerwham-M0.mp4`. An existing file is never replaced.

## Verification

Inspect the clip from the same PowerShell session. The first command checks the video stream, timestamps, keyframes, full decode and seeks at 15 and 29 seconds. The second reads frame numbers from the test pattern and only applies to that source.

```powershell
.\tools\Verify-M0.ps1 -Path $clip
.\tools\M0-Motion.ps1 -Path $clip
```

Run the device-independent tests with the same SDK configuration.

```powershell
cargo test --locked
```

Run the two hardware tests separately on a compatible GPU.

```powershell
cargo test --release --locked -- --ignored --test-threads=1
```

See [Contributing](CONTRIBUTING.md) for development checks, [media contracts](CONTRACTS.md) for timing and ownership rules, and the [M0 brief](FIRST-TASK.md) for acceptance criteria.

## License

Kerwham's original source code is available under the [MIT License](LICENSE). The bundled Space Grotesk fonts use the [SIL Open Font License 1.1](brand/fonts/OFL.txt). FFmpeg and other third-party dependencies retain their own licenses.
