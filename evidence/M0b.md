# Kerwham M0b · Multitrack audio proof

**PASSED on 27 December 2026 on one Windows 11 system.** Both readers recovered the expected signals in all eight MP4 combinations and five M4As. The largest measured timing error was 10 ms against a 50 ms limit. All 25 streams decoded in full in FFmpeg. Windows playback had two limitations with audio names and initial selection.

| Scope | Revision or result |
| --- | --- |
| Recorder | `190582102651ba186d77942158b2b0d09d1c3c94` |
| Independent verification tools | `9877bc017d654ff6f06d6b97a1ee42bf3651864b` |
| [M0b checklist](../templates/multitrack-proof.md) | Offline portions of R05/T05, R12/T12 and R13/T13, source isolation from R02/T02 and observations for R19/T19 |
| Inputs | Generated motion, synchronized flashes and three synthetic stereo signals. No window picker, microphone, game audio, Discord connection or system mix. The [M0 window test](M0.md) remains separate. |
| Repetition | Release and allocation-traced runs produced 13 byte-identical pairs, 307,076,082 bytes per set. The three-track MP4 was 39,010,096 bytes, SHA-256 `3D4DF0E0E6554CB7454B36EADC6F4B3D250269B93FF8679C01EA70699CA09193`. |

## Output matrix

Each `Kerwham-M0b-<mask>.mp4` has one default H.264 `VideoHandler` at track ID 1. Audio IDs start at 2 and follow the table from left to right. The names are the exact `handler_name` values. Bits 1, 2 and 4 select Game, Microphone and Discord. FFprobe confirmed the IDs, labels and dispositions. No file contained an extra mix or an unselected track.

| Mask | Audio handlers in ID order | Default audio in file | Windows initial index, zero-based |
| ---: | --- | --- | ---: |
| 0 | None | None | −1 |
| 1 | Game | Game | 0 |
| 2 | Microphone | Microphone | 0 |
| 3 | Game, Microphone | Game | 1 |
| 4 | Discord | Discord | 0 |
| 5 | Game, Discord | Game | 1 |
| 6 | Microphone, Discord | Microphone | 1 |
| 7 | Game, Microphone, Discord | Game | 2 |

**Windows playback.** WinRT MediaPlayer (`Windows.Media.Playback.MediaPlayer.dll` 10.0.26100.10068) let the test switch tracks and complete 90 muted seek-and-play checks. It returned blank `Label` and `Name` for every audio track and initially chose the last index. On mask 7 it listed player IDs 2, 1, 0 and selected 0. The independent Source Reader identified its initially selected stream 0 as Discord by tone. Player IDs and MP4 track IDs differ. The WinRT test measured transport and selection with the player muted. It did not measure speaker output. A listener may hear just one source.

### Audio-only saves

Each `Kerwham-M0b-<name>.m4a` contained exactly one default AAC track at ID 1, starting at zero, with no video. The full saves use whole packets inside [15 s, 30 s). The first complete packets begin 304, 896 and 512 samples after the lower bound for Game, Microphone and Discord respectively. Both boundaries exclude partial packets. The M4A writer rebases the first retained packet and needs no video keyframe.

| Name | Handler | AAC packets | Duration (s) | Decoded onsets at 48 kHz, relative to file start |
| --- | --- | ---: | ---: | --- |
| Game | Game | 702 | 14.976000 | 47,700 / 287,700 / 527,700 |
| Microphone | Microphone | 702 | 14.976000 | 47,106 / 287,106 / 527,106 |
| Discord | Discord | 702 | 14.976000 | 53,249 / 293,249 / 533,249 |
| Short | Discord | 375 | 8.000000 | 53,121 / 293,121 |
| Early | Game | 46 | 0.981333 | 12,004 |

`Short` uses eight seconds of available history. `Early` covers Game before the first video frame. SHA-256 comparisons matched every repeated video and audio packet across masks and every overlapping M4A packet. `Early` precedes the MP4 timeline. Saving a selection never re-encoded it.

## Timing and isolation

A 128 × 128 white patch appeared for six frames at 1, 6, 11, 16, 21 and 26 seconds. Each source played a distinct 100 ms sine pulse with amplitude 10,000 on both PCM16 channels, with silence between pulses. Discord intentionally lagged each flash by 5,760 samples (120 ms). The measurements retain that offset in the expected times. All sample counts below are per channel.

| MP4 handler | Tone (Hz) | First PTS at 48 kHz | Packets | Coded seconds | FFmpeg onset samples for flashes at 1 / 16 / 26 s | Error vs model | Windows error |
| --- | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| Game | 600 | 432 | 1,405 | 29.973333 | 48,004 / 768,004 / 1,248,004 | +0.083 ms | −10 ms |
| Microphone | 1,200 | 0 | 1,406 | 29.994667 | 48,002 / 768,002 / 1,248,002 | +0.042 ms | 0 ms |
| Discord | 2,400 | 640 | 1,405 | 29.973333 | 53,761 / 773,761 / 1,253,761 | +0.021 ms | −10 ms |

Game begins at sample −47,696. The AAC packet spanning [−592, 432) crosses the video origin and was excluded. The first retained packet keeps its 9 ms offset. Movie and audio timescales were 48,000 and the video timescale was 10,000,000. Presentation and decode timestamps matched. There were no unexplained gaps, duplicates or decode errors.

- **FFmpeg and FFprobe 9.1.** Full decode covered 14,400 video frames, 48 flashes and 84 stereo pulses. Fresh input seeks 150 ms before the selected markers passed for 24 video and 48 audio positions. The first absolute PCM amplitude of at least 2,600 marked onset. Full reads and seeks agreed within four samples of the model. The largest other-tone to intended-tone amplitude ratio over the central 80 ms was 0.000135 (limit 0.01). Both channels were silent outside the 75 ms guards around pulses.
- **Windows Media Foundation Source Reader** (`mfreadwrite.dll` 10.0.26100.10068). The independent C++ check selected each stream separately. All 24 NV12 seeks found the dark-to-light transition at pixel (64, 64) at the expected timestamps. In 84 PCM seeks, 96 channel measurements landed one 10 ms bin early and 72 landed on time. All M4As landed on time. The largest competing-tone ratio was 0.047 in the 10 ms bins (limit 0.10). Neither decoder found cross-track mixing.

### Reader differences that affected the design

The first trial placed the entire Discord delay in a 120 ms empty MP4 edit. FFmpeg preserved the marker times. Windows ignored the edit and played the markers 120 ms early in all four Discord masks. This exceeded the limit. The failed sample was retained locally for comparison.

The final fixture encodes five known silent AAC units (5,120 samples) before the delayed signal and starts that stream at sample 640. The marker delay remains exactly 5,760 samples. This reduces dependence on long empty edits. It only works here because the synthetic silence is known. Live source coverage and clock gaps remain open.

FFmpeg's MOV reader also reported final `discard_padding` equal to the positive edit. An early validation run rejected the shortened decode. The verifier now checks the exact final discard and rejects a leading skip. It decodes the full units with `AV_CODEC_FLAG2_SKIP_MANUAL`. The separate script compares ordinary PCM with `-flags2:a +skip_manual`. Game yielded 1,438,288 ordinary samples and Discord 1,438,080, versus 1,438,720 each with manual handling. Microphone yielded 1,439,744 in both the model and ordinary decode. The ordinary PCM matched the full prefix byte for byte. The omitted 432 or 640 tail samples were silent. Non-silent boundaries need separate tests before live use.

## Build and Windows hardware

- Non-elevated Windows 11 Home x64 26300.10251, 16 logical processors. PowerShell 7.7.0 and Windows PowerShell 5.1 for the WinRT projection. Rust 1.101.0 (`4fe83d837`) on x86_64-pc-windows-msvc, Visual Studio 18.13.0, MSVC 14.52.37025, Windows SDK 10.0.26100.0.
- Gyan `9.1-full_build-www.gyan.dev` x64 full shared, source `74e4393595`, SDK marked GPLv3. Matching headers, import libraries and runtime DLLs for avformat 63.16.100, avcodec 63.24.100, avutil 61.19.100 and swresample 7.6.100. All four hashes matched the [M0 SDK review](M0.md#build-and-dependency-review). No added Cargo packages. The executable calls libavformat directly. Only the test tools invoke FFmpeg and FFprobe.
- AMD Radeon RX 6800M, driver 32.0.21045.35002, session LUID `00000000:00012246`. D3D11 converted generated BGRA to limited Rec.709 NV12. Hardware-only MFTEnum2 filtered by this LUID. H.264 transform `ADC9BC80-0F41-46C6-AB75-D693D793597D` accepted the same D3D11 manager. Process GPU counters showed Video Codec 0 at 37.45–38.51% in release and 37.52–38.59% with tracing, three samples each.
- One video encode per matrix. Negotiated 1920 × 1080 progressive, 60/1, High profile 100, 10 Mb/s, low latency, no B-frames, GOP 60. Measured 10,002,840 bit/s over 1,800 frames in 30.000 s. The separate hardware test drained 30 IDRs starting at frame zero, spaced 60 frames apart. Peak one of three NV12 textures, largest Annex B access unit 20,885 bytes.
- Three independent synchronous Media Foundation AAC transforms (`mfaacenc.dll` 10.0.26100.9818). Stereo 48 kHz PCM16 to 128 kb/s raw AAC-LC per source, profile level `0x29`, AudioSpecificConfig `11 90`. Each unit corresponds to 1,024 stereo frames. A one-block drain could report zero duration. The probe checks output PTS and derives durations by differencing cumulative positions. A separate 50-block test decoded 51,200 frames with impulse peaks at the input positions 10,490, 26,874 and 49,402.

## Resource ownership and measurements

The [M0 native inventory](M0.md#native-ownership-and-limits) still applies to the GPU and file boundaries. The following limits apply to the offline trial.

- [AAC](../src/aac.rs) runs on one MTA thread without callbacks. COM and Media Foundation startup are balanced after dropping the transform and samples. Each input is 4,096 bytes. Lock lengths are checked, buffers unlocked and returned sample and event references recovered on success or error.
- [Selection and interleaving](../src/m0b.rs) borrow the original packets. At most 1,500 units of 8,192 bytes per source and 1,800 AVC units totaling at most 64 MiB are retained. This bounds stored units at 6,300 and keeps encoded payloads and packet staging within the 65,536 record and 176 MiB limits. Four cursors select the next decode timestamp.
- [Native muxing](../src/mux.c) uses one bounded packet copy per `av_write_frame`, then releases the packet reference. Codec parameters own padded configuration data. The writer frees dictionaries, the active 64 KiB AVIO buffer and its context before releasing the borrowed file. Trailer, flush, sync, close, reopen and decode precede publication without replacement. Cancellation or failure stops the remaining cases and preserves previously verified files.

Both runs retained 37,510,650 AVC and 1,456,129 AAC bytes. Largest mux packet was 20,840 bytes. Across all eight MP4 writes and checks the Rust allocation trace rose from 15,223 to 15,413 requests (+20,696 requested bytes). Live bytes stayed at 39,113,922 across those endpoints. Peak was 47,429,456 and 1,024 remained at the shutdown reading.

| Process measurement | Release | Allocation trace |
| --- | ---: | ---: |
| Elapsed with encoding, writes and verification | 41.28 s | 58.80 s |
| Process samples at about 46 ms intervals | 894 | 1,274 |
| Samples during MP4 muxing | 62 | 435 |
| Peak private bytes during MP4 muxing | 332,644,352 | 333,479,936 |
| Peak total working set during MP4 muxing (bytes) | 299,282,432 | 299,122,688 |
| Process handles during MP4 muxing | 395–396 | 394–396 |
| Whole-run p95 private commit / total working set (MB) | 377.45 / 356.14 | 375.37 / 353.92 |
| Mean share of machine CPU including waits | 3.81% | 2.71% |
| Dedicated / shared GPU memory (MB, three samples) | 44.44 / 226.56 | 44.44 / 226.56 |

These sampled process peaks include native libraries and driver costs. Isolated libavformat heap use and private resident memory were unavailable. The longer traced run spent more time in the write phase. These offline timings cannot establish live throughput. For chapter 27 there is no accepted M0b baseline for the +10 MB private, +0.3 percentage point CPU or +20 MB GPU triggers. GPU sampling was sparse. Tray opening (+100 ms) and replay publication (+200 ms) do not apply here.

## Checks and failure cases

| Check | Observed result |
| --- | --- |
| Build and portable behavior | Formatting, strict Clippy with default and all features, docs with warnings denied and locked release builds passed. 29 device-independent tests passed. |
| Windows opt-in tests | 3 passed. AAC drained 1, 50 and 1,500 blocks. The GPU blit preserved 640 × 480 content within 1440 × 1080 active pixels. H.264 cancellation at 0, 3 and 16 frames left no output. The complete run passed decode, NAL and seek checks. |
| Boundary and stream rejection | Empty, disabled and missing selections failed before opening output. Boundary tests excluded partial packets. Incorrect names and counts failed verification. Injected AVIO trailer failure propagated and permitted cleanup without a lingering handle. |
| Command and output safety | The audio-only command completed all five saves independently. Repeating it against existing names failed with `0x800700B7` and exit 1. All five hashes survived and no temporary file remained. Unknown option exited 1 without recording. |
| [Quality controls](../templates/quality-gates.md) | Q02–Q08 gave the expected outcomes in a disposable copy, including Q05 valid then stale and Q08 empty database rejection. The library part of Q06 does not apply to this binary. Q01 belongs to M1. Restored the clean tree and reran the suite. |
| Dependency audit | Temporary Cargo Audit 0.23.0, refreshed RustSec `a2b2d2237`, 1,695 advisories, 19 packages, exit 0. The installer reported yanked versions in its own lock as in M0. Those versions are absent from the recorder dependency graph. |

## Reproduce the trial

Follow the [build instructions](../README.md#build) in x64 Visual Studio Developer PowerShell 7. Run from the repository root on a fixed local drive. Check each native exit code before continuing. Keep the release and traced sets in separate fresh directories.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --locked
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc --workspace --no-deps --locked
cargo audit --file Cargo.lock
cargo build --workspace --release --locked
cargo test --release --locked -- --ignored --test-threads=1 --nocapture
```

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
.\tools\Verify-M0b.ps1 -Directory $trial.FullName
.\tools\Test-M0bPlayer.ps1 -Directory $trial.FullName
```

Build the independent Source Reader check outside the project. It uses only Windows SDK libraries.

```powershell
$src = (Resolve-Path .\tools\m0b-reader.cpp).Path
$work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid()))
Push-Location $work.FullName
try {
    cl.exe /nologo /std:c++17 /O2 /W4 /WX /EHsc $src
    if ($LASTEXITCODE) { throw 'Reader build failed.' }
    .\m0b-reader.exe $trial.FullName
    if ($LASTEXITCODE) { throw 'Windows decode failed.' }
} finally {
    Pop-Location
}
```

For the paired run, set `$release = $trial`, run `cargo build --release --locked --features allocation-trace` and repeat the generation block to obtain a new `$trial`. Compare the sets in the same shell.

```powershell
$files = Get-ChildItem -LiteralPath $release.FullName -File -Filter 'Kerwham-M0b-*'
if ($files.Count -ne 13) { throw 'Incomplete release set.' }
foreach ($file in $files) {
    $other = Join-Path $trial.FullName $file.Name
    if ((Get-FileHash $file.FullName).Hash -ne (Get-FileHash $other).Hash) {
        throw "Different output for $($file.Name)"
    }
}
```

Use `--m0b-audio` alone for the five M4As. Neither the samples nor the raw process logs are in Git.

## Remaining limits and next gate

This result covers the controlled fixtures on one driver. Other GPUs and players, non-silent edit boundaries, native security and redistribution reviews, live clock drift, consent and real process isolation remain unverified. The [next milestone](../docs/15-delivery.md) is M1, the portable replay core. Live game, microphone and Discord capture and F8/F9 belong to M2.
