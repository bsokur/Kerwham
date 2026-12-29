# Squad game impact

**Short test passed · 29 December 2026.** On this hybrid laptop, the updated display GPU recorder stayed below the [game-impact limits](../docs/10-budgets.md) in all three paired Squad training rounds. The slowest 1% of submissions still vary. These short, video-only tests leave the full Standard workload open.

## Frame-time investigation

The baseline for this comparison is `250159d` with **Use display GPU** already enabled. Both versions captured the same 1920 × 1080 SDR window on the integrated Radeon. Both used D3D12 H.264 Main at 60 fps, 10 Mb/s, a one-second GOP, limited Rec.709 NV12 and no B-frames. Squad ran on the RX 6800M. See [method and limits](#method-and-limits) for the machine and timing method.

| Path | Game FPS | FPS loss | p99 by round (ms) | Median p99 increase | Fresh inputs/s |
| --- | ---: | ---: | --- | ---: | ---: |
| Capture off | 87.47 | — | 13.24 / 12.86 / 13.13 | — | — |
| Previous display GPU | 84.93 | 3.28% | 15.01 / 15.39 / 13.89 | 13.41% | 59.96 |
| Delayed submission alone | 83.86 | 2.20% | 15.04 / 13.32 / 17.99 | 13.63% | 59.94 |
| Direct conversion alone | 86.00 | 0.83% | 13.39 / 13.06 / 15.61 | 1.60% | 59.94 |
| **Direct conversion with offset** | **86.65** | **0.61%** | **13.48 / 12.72 / 13.72** | **1.85%** | **59.93** |

**Why this change.** The original path copied a full BGRA image and then converted it at presentation time. The direct path asks the video processor to read the WGC texture while the frame is still valid. This avoids one 8,294,400-byte copy per eligible 1080p frame and lets conversion start earlier. The byte count describes the image size. DRAM traffic was unmeasured. The display encoder gets the same NV12 format and original timestamps. On 60 fps direct input the scheduler targets four milliseconds after presentation for the encoder submission. Late frames continue immediately. The [GPU lifetime rules](../docs/05-windows.md#display-gpu-for-live-replay) cover slot reuse and fallback.

Direct conversion alone produced the lowest median p99 increase, but missed the 5% target in the third round (+18.86%). Direct conversion with the offset stayed within it in all three (+1.85%, −1.09%, +4.50%). Its p99 improved by 10.19%, 17.40% and 1.22% against the previous recorder. Two baseline intervals exceeded 20 ms and none did with the selected change. The observed maximum went from 22.09 to 17.00 ms. This supports reducing copy and scheduling contention. The traces cannot identify which GPU queue caused each slow frame.

**Tradeoffs.** Both paths accepted 1,620 fresh inputs in the three samples, with no capacity skips, repeats or replay drops. Mean process CPU share was 0.90% before and 0.84% after. CPU rose from 0.80% to 0.96% in round three. End-of-window private working set samples ranged from 113–169 MiB before and 114–158 MiB after. Process reuse and driver allocations limit memory comparisons. For 1,617 completed packets per mode, median source timestamp to packet availability rose from 13.06 to 15.57 ms and p99 rose from 24.71 to 26.63 ms. This measures recorder latency. It does not measure input lag.

**Other experiments.** In an initial forward/reverse screen (three seconds warmup and 13 measured per mode), delaying submission by three milliseconds for frames arriving less than 5.5 ms late reduced the p99 increase from 11.16% to 6.16%. Its results varied on retest. Setting WGC's minimum update interval to three milliseconds cut fresh inputs from 59.94 to 51.68/s despite zero capacity skips. The shipping path keeps the zero minimum. In the second test, the median baseline encoder call took 11.95 ms and the 27 submissions crossing whole-second timestamps took a median 22.77 ms. The presentation interval containing the start of each refresh reached at most 13.94 ms. Those periodic calls alone did not explain the long frames.

**Collection.** Two disposable release builds recorded timing counters on the capture thread. The second rotated five modes in three rounds, with two seconds of warmup and nine measured per mode. See the chronological [windows](Squad.csv) under `Pacing` and `Blit`. Current denotes the previous display path in these two studies. Direct4 is the selected change. The comparison build applied the four-millisecond deadline to updates on that path. The final code limits it to directly prepared 60 fps pictures. A separate process collected only real-time DXGI Present start timestamps for the foreground game. The two traces each had one chain and no reported loss. An independent calculation reproduced the interval counts, spans and nearest-rank p99 values in all 23 windows. No game clips or audio were saved. There were no concurrent builds. Each replay had a 15-second history limit and was still filling. The [offline calculation](#recalculate-the-results) is reproducible. Repeating the live run requires the same scene and equivalent instrumentation.

### Quality and focused checks

A temporary harness fed the live display GPU path from the [numbered D3D11 scene](../tools/motion.cpp). One run forced the old BGRA path. The second used direct conversion on every submitted picture. The fixture omitted the first packet at or beyond the 30-second cutoff. [MP4 verification](../tools/Verify-M0.ps1) and [marker checks](../tools/M0-Motion.ps1) gave the following results.

| Check | BGRA copy | Direct with offset |
| --- | ---: | ---: |
| Duration | 30.000 s | 30.000 s |
| Decoded frames | 1,799 | 1,799 |
| Missing / duplicate IDs / unmatched steps | 0 / 0 / 0 | 0 / 0 / 0 |
| Measured bitrate | 9.983 Mb/s | 9.980 Mb/s |
| IDRs / maximum gap | 30 / 1.00105 s | 30 / 1.00104 s |
| Longest frame step | 16.687 ms | 16.687 ms |

Both streams started with IDR, had equal PTS and DTS, decoded without errors and passed seeks at 15 and 29 seconds. The fixture had a visible 32-pixel strip and produced no per-ID DXGI frame statistics. The marker check compares successfully submitted IDs.

On 60 evenly spaced matches among 1,788 common frame IDs, aggregate PSNR was 42.85 → 42.94 dB and mean SSIM was 0.99049 → 0.99062. The reference was the same shader rendered offscreen and converted to limited Rec.709 4:2:0. Fourteen individual frames scored lower on PSNR and 32 on SSIM. The runs started on different IDs, placing the same scenes at different points in their GOPs. The small differences suggest similar quality on this pattern. They cannot establish identical pixels or equivalent quality for every game.

The release test source tree was `0001bfe8b7a0bb93241b09106a4dd9f73927ce5f` (verify with `git rev-parse HEAD:src` at this change). The temporary numbered-video build preceded the final fallback cleanup and regression tests. On the integrated source, 154 regular recorder tests, five native GPU/shutdown checks and the display GPU replay check passed. The native checks included reacquiring the last slot for 182 independent heartbeats on both Radeon adapters, releasing an unsubmitted lease, and switching between renderable, paced and shader-only inputs. The replay check decoded a generated 15.983 s F8 MP4 and 14.976 s F9 M4A with silent process audio. Its 1,488 video inputs had zero capacity skips. Run from the repository root on an SDR desktop with the [pinned SDK](../README.md).

```powershell
cargo test --locked --offline --release --bin kerwham -- --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --ignored --test-threads=1 gpu::tests:: capture::retire::tests::synchronous_send_during_close_cannot_block_the_owner
cargo test --locked --offline --release --bin kerwham -- --ignored --exact live::m3_tests::display_gpu_preserves_video_and_sound_replays --nocapture --test-threads=1
```

## Earlier adapter investigation

The original display GPU experiment recovered 5.21 submitted FPS but missed the p99 target. The following results are from that earlier comparison and use different control runs.

## Isolating the adapter cost

The only active screen was a 1920 × 1080 SDR output on the integrated Radeon. Squad used the RX 6800M heavily. The original recorder created its WGC pool on the RX 6800M as well. Capturing there requires Windows to make the composed image available on a different adapter from the display. The test kept the screen, game and drivers unchanged.

| Stage | Game FPS, forward / reverse | Median FPS loss vs off | Median p99 rise |
| --- | ---: | ---: | ---: |
| Off | 89.72 / 89.53 | — | — |
| Original replay on RX 6800M | 75.09 / 75.33 | 16.08% | 22.22% |
| Acquire and close on RX 6800M | 79.21 / 78.77 | 11.87% | 15.16% |
| Acquire and close on display GPU | 89.19 / 89.05 | 0.56% | 2.54% |
| Add BGRA copy on display GPU | 88.35 / 87.91 | 1.67% | 5.97% |
| Add BGRA copy on RX 6800M | 78.61 / 78.74 | 12.22% | 19.17% |

Read down the table, then back up. Each stage had three seconds of warmup and ten seconds measured. The acquire-only variants checked timestamps and closed frames without accessing the textures. The copy variants also copied fresh frames into owned BGRA storage. All four received about 60 fresh frames/s.

Switching only the WGC device recovered **10.14 FPS before encoding**. Windows GPU Engine counters showed Squad's mean RX 6800M 3D utilization rising from 83.4% to 94.8% between acquire-only modes. Desktop Window Manager used 10.9% of the RX 6800M 3D engine during RX capture. Its corresponding counter was absent during integrated capture. Absence cannot establish zero work. The results implicate the cross-adapter capture route. The test did not measure bus traffic or distinguish transfers from compositor and scheduling costs.

## Full video replay

Release test builds used `138f68b` with temporary timing probes and the candidate encoder. The recorded game window stayed in RAM. Each mode ran with three seconds of warmup followed by 14 seconds of measurement. The same 15-second replay history, 1080p60, 10 Mb/s target, zero WGC interval, normal priority and disabled audio applied to both recorders. No saves, game hooks or changes to display settings. The screen and CPU/GPU details are in [method and limits](#method-and-limits).

| Mode | Game FPS by round | Pooled FPS | p99 ms by round | FPS loss | p99 rise | Recorder CPU | Fresh inputs/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Off | 76.57 / 66.79 | 71.68 | 15.18 / 17.01 | — | — | — | — |
| Current · RX 6800M, Media Foundation | 67.60 / 61.72 | 64.66 | 17.98 / 18.02 | 9.65% | 12.16% | 1.15% | 59.94 |
| Display · integrated Radeon, D3D12 | 72.55 / 67.19 | 69.87 | 18.30 / 17.37 | 2.33% | 11.31% | 1.03% | 59.91 |

- **Pairing.** The first round ran Off → Current → Display. The second ran Display → Off → Current. Direct gains over Current were 7.33% and 8.86%. The p99 change ranged from 1.80% worse to 3.62% better. Both modes recorded zero capacity skips, zero static repeats and zero replay drops. The gain varied with baseline game speed.
- **Exclusions.** The first trial stopped during its next round when the foreground check cancelled capture. One unpaired Current sample (66.61 FPS) and an incomplete Display interval were excluded. On resumption a compiler was still active for part of the first round. That round is separate as `BuildOverlap` in the [data](Squad.csv). Off, Current and Display measured 66.72, 63.56 and 66.25 FPS. Display delivered 59.23 inputs/s. Across all three complete rounds the median direct game FPS gain was 7.33%.
- **Resource cost.** The recorder's private working set at the end of each interval was 49.8 / 77.0 MiB on Current and 121.1 / 120.5 MiB on Display. These are samples in reused processes, sensitive to initialization order and retained driver allocations. They exclude GPU memory. The prototype also lacked the final device release callback, so use these values only as a warning about higher memory use. The video engine moved from the RX 6800M (18.1% mean) to the integrated GPU (48.7%). Different engines have different capacities. Only valid one-second intervals fully inside the sample counted.
- **Limits.** Each DXGI trace had one swap chain with zero reported loss or malformed events. An independent calculation matched the 12 stage samples and all 10 completed replay timing windows including the unpaired sample. These are application submissions. Displayed FPS, input latency, sustained heat, full 120-second retention, gameplay with audio and other displays or drivers remain unverified.

## Recording quality and compatibility

The integrated AMD Media Foundation encoder stalled after three inputs even with generated NV12 and no WGC. Direct3D 12 hardware encoding worked on both adapters. The first D3D12 High-profile streams failed independent decoding. The new path therefore uses H.264 Main with CABAC, no B-frames, limited Rec.709 NV12 and a one-second GOP. The default remains Media Foundation High. See the [native ownership and driver constraints](../docs/05-windows.md#display-gpu-for-live-replay). There is no automatic fallback or reduction in requested size, rate or bitrate.

A temporary fixture used the [numbered D3D11 scene](../tools/motion.cpp) with a 32-pixel visible strip and recorded 30 seconds per path. Both MP4s decoded fully with zero errors, equal PTS/DTS, an initial IDR, 30 IDRs, maximum gap under 1.002 s and successful seeks at 15 and 29 seconds. Both lasted 30.000 s.

| Generated 1080p60 | Decoded | Missing source IDs | Duplicates | Longest step | Measured Mb/s | PSNR | Mean SSIM |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Current | 1,796 | 0 of 1,796 | 0 | 50.050 ms | 10.840 | 39.81 dB | 0.9864 |
| Display | 1,791 | 3 of 1,794 | 0 | 66.734 ms | 9.940 | 42.89 dB | 0.9906 |

[Verification](../tools/Verify-M0.ps1) and [marker counts](../tools/M0-Motion.ps1) showed no capacity skips. The three missing IDs were consecutive (0.17%, below 1%). The two runs had two and four unmatched timing steps respectively. No cause was established for those irregularities. The image comparison used 60 evenly spaced IDs among 1,722 unique matches, with the same offscreen shader rendered to BGRA and converted to limited Rec.709 4:2:0 as a reference. FFmpeg measured higher aggregate PSNR and mean SSIM on Display. Two matched frames scored lower on SSIM. This small synthetic sample cannot establish equal quality on every scene or driver. No Squad video was saved for pixel comparisons.

**Final encoder recheck.** A disposable copy enabled the integrated Display path in the numbered fixture after the lifetime and format checks. All 1,798 admitted frames decoded in 30.000 s at 9.972 Mb/s. There were zero missing IDs, duplicates, capacity skips or decode errors, one unmatched timing step and a 33.368 ms longest step. Both seeks passed. PTS equaled DTS, the first slice was IDR and the 30 IDRs had a maximum gap of 1.00105 s. Resampling 60 of 1,753 IDs shared with Current gave 39.91 → 42.92 dB PSNR and 0.9864 → 0.9906 mean SSIM. One frame had lower SSIM.

## Earlier integrated checks

The game trial preceded the final Settings wiring, native lifetime and format checks. The source tree for the integrated tests is `4212a453e1093be0f5a249f55e6191935159b6ed` (`git rev-parse HEAD:src` at this change). The live harness and image comparison helpers were temporary. The following checks are in the repository.

```powershell
cargo test --locked --offline --release --bin kerwham -- --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --ignored --test-threads=1 gpu::tests:: capture::retire::tests::synchronous_send_during_close_cannot_block_the_owner desktop::tests::layout::all_pages_keep_their_controls_and_unsaved_values desktop::tests::layout::video_settings_show_the_ceiling_then_the_live_target desktop::tests::tray_roundtrip_and_local_settings
cargo test --locked --offline --release --bin kerwham -- --ignored --exact live::m3_tests::display_gpu_preserves_video_and_sound_replays --nocapture --test-threads=1
```

On the archived source, 153 regular recorder tests and all seven selected native checks passed. The native checks covered the Advanced switch, isolated settings persistence, tray and layout, callback shutdown, blit, 182 independent heartbeats on each encoder and drain. Formatting and release Clippy with warnings denied also passed.

The eighth hardware check used a generated QHD window and its silent process audio on a visible SDR desktop. With the integrated encoder at 1080p60 and 10 Mb/s, it filled a 15-second buffer and independently probed and decoded the resulting F8 MP4 (15.979 s including keyframe alignment) and F9 M4A (14.976 s). The session submitted 1,599 frames with no stale timestamps, capacity skips or static repeats. The peak was one active input lease from three allocated NV12 slots. Reference surfaces and driver allocations are additional. The test removed both files.

## Earlier experiments

**29 December 2026 · `6595fb3`.** The default recorder missed both game-impact targets in two earlier trials. None of those five experiments produced a repeatable improvement at equal recording quality.

### Where the loss appeared

An earlier stage comparison on this revision used the same training view within one run. Each row has two 11-second samples, in forward and reverse order.

| Work active | Game FPS, forward / reverse | Mean FPS |
| --- | ---: | ---: |
| Game alone | 90.03 / 90.11 | 90.07 |
| Windows Graphics Capture (WGC), acquire and close | 78.85 / 78.85 | 78.85 |
| WGC plus the owned BGRA copy | 78.39 / 78.31 | 78.35 |
| Full video replay | 75.52 / 75.83 | 75.68 |

About 11.2 of the 14.4 lost FPS appeared before Kerwham copied, converted or encoded a frame. The two stripped-down passes differed in CPU load, so the small incremental cost of the copy is approximate. The measurements isolate the start of window capture. They cannot separate compositor work, a change of presentation mode, cross-adapter traffic or driver scheduling. The display and capture devices had different adapter IDs. The game's rendering adapter was not established.

### Timing and priority

Each experiment used its own interleaved **Off** and **Current** controls. Current used the RX 6800M, a zero WGC minimum update interval and unchanged GPU scheduling. Each candidate changed one parameter in a disposable release build. The game and replay used the same 1920 × 1080 window throughout each run.

| Study | Mode | Pooled game FPS | FPS loss vs off | p99 rise vs off | FPS change vs current | Fresh inputs/s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Interval | Off | 71.68 | — | — | — | — |
| | Current | 64.85 | 9.47% | 13.08% | — | 59.96 |
| | 8 ms | 65.28 | 8.84% | 13.21% | +0.68% | 56.48 |
| | 12 ms | 64.81 | 9.43% | 13.99% | +0.01% | 57.99 |
| Scheduling | Off | 65.42 | — | — | — | — |
| | Current | 60.29 | 7.88% | 8.24% | — | 59.40 |
| | GPU priority −2 | 60.03 | 7.29% | 8.23% | +0.44% | 59.41 |
| | GPU priority −7 | 60.00 | 6.80% | 9.59% | +1.09% | 59.78 |

- **WGC timing.** Both longer intervals delivered fewer fresh frames in both rounds. Zero skips alone can hide losses before the encoder. All measured windows had zero capacity skips and static repeats. One capacity skip occurred outside the measured interval during a 12 ms session.
- **GPU priority.** Applied only to the recorder's DXGI device and read back before capture. Against Current, game FPS changed by −2.43%, +0.44%, +0.83% at −2 and −3.50%, +1.09%, +1.18% at −7. Both lost throughput when pooling the intervals. Off fell from 68.14 to 63.45 FPS. The positive medians are smaller than the run-to-run drift. The game itself sometimes submitted fewer than 60 FPS.
- **Display adapter.** On a generated 2560 × 1440 window the integrated Radeon negotiated 1080p60 hardware H.264 but stalled after three inputs, with 49 capacity skips and a 2.005 s progress timeout. This reproduces the [earlier stall](M0.md). The integrated path was excluded from live tests. No software fallback was used.

A second display directly driven by the RX 6800M remains untested. No display, power, game or driver settings were changed.

## Method and limits

Windows 11 x64 build 26300, Ryzen 9 5900HX with 16 logical CPUs, 16 GB RAM, integrated Radeon driver 31.0.21923.11000, RX 6800M driver 32.0.21045.35002. The user kept Squad training in the foreground. Game version, scene reproducibility, graphics options and thermals were uncontrolled. Different runs had different baseline performance. Compare modes within each study only.

1. Use a release test build of `6595fb3` with a foreground and PID check on the authorized game window. Stop if identity or foreground changes. Drive the normal live session with 15 seconds of RAM history, no audio, no shortcuts and no saves. Keep hardware AVC High, NV12 limited Rec.709, 60/1, 10 Mb/s, GOP 60 and no B-frames. Retire the session between windows.
2. For the interval trial request 0, 80,000 or 120,000 ticks through `SetMinUpdateInterval`. Warm up four seconds and measure eleven. Run Off, Current, 8 ms, 12 ms and reverse. For scheduling retain zero ticks and try `IDXGIDevice::SetGPUThreadPriority` after device creation. Warm up three seconds and measure seven. Run Off/Current/−2/−7, −2/Off/−7/Current, −7/−2/Current/Off.
3. In a separate process collect real-time DXGI Present start events (42, v0) for the game PID. Exclude test presents. Match the same swap chain to the recorder's QPC boundaries. Each trace had one chain and zero lost events, lost buffers, malformed events or overflows. Count only consecutive calls inside each window. These events measure submissions. Displayed frames and input latency were outside the measurement. No game hooks or ETL files.
4. Capture the deltas of the recorder counters and process CPU time. CPU share divides by elapsed time and 16 logical processors. Stale counts rejected timestamps. Fresh inputs subtract static repeats, with no claim that every pixel changed. Game footage stayed in RAM. Clip-level quality checks used generated video only.

These are [training smoke tests](../docs/14-benchmark.md). The replay was still filling. The full 120-second buffer, audio, desktop controls, sustained play and other machines remain unverified. The live harness and collector were temporary. The [sanitized windows](Squad.csv) preserve chronological order and aggregate counters without process identifiers or absolute timestamps.

## Recalculate the results

From the repository root in PowerShell 7, run the [offline comparison](../tools/Compare-GameImpact.ps1).

```powershell
.\tools\Compare-GameImpact.ps1 -Path .\evidence\Squad.csv | Format-Table -AutoSize
```

All tick fields use 100 ns. Span runs from first to last Present start. Wall covers the entire sampling window. P99 uses the nearest rank of the individual intervals. Pooled FPS divides total intervals by total span. Take the median of within-round percentage changes for each comparison, including the direct change vs Current. A ratio of the pooled rates gives a different statistic. Fresh inputs/s is the median of the per-window rates.

The original script checks reproduced the first 14 aggregate rows and a synthetic repeat/skip case. They rejected a duplicate window, an incomplete round, each missing control, repeats exceeding inputs and zero or empty interval counts. The updated dataset contains 52 windows and 23 aggregate rows across six studies.

## Earlier focused checks on `6595fb3`

The unmodified release test binary passed 29 capture, timing, quality, GPU and encoder checks. All three opt-in checks in those groups passed separately, covering D3D11 processing, independent cached heartbeats and synchronous window messages during shutdown.

```powershell
cargo test --locked --offline --release --bin kerwham -- capture:: live_video:: timing:: quality:: gpu:: encoder:: --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --ignored capture::retire::tests::synchronous_send_during_close_cannot_block_the_owner gpu::tests::cached_image_yields_independent_heartbeats gpu::tests::hardware_blit_uses_one_device --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --exact live::m3_tests::f8::short_history --ignored --nocapture --test-threads=1
```

- **Replay.** Three 15-second F8 requests on the generated 2560 × 1440 window with silent game audio produced three independently decoded MP4s. The full-buffer sample averaged 59.97 inputs/s. During saves the rates were 58.55, 59.83 and 59.92. The session logged 2,995 inputs, zero capacity skips and zero static repeats. Publication took 7.02, 5.83 and 5.11 seconds with Squad still open. These exceed the separate save target.
- **Numbered control.** A temporary test bound only the generated [D3D11 source](../tools/motion.cpp) and ran the M0 path at the original zero interval and normal priority. The fixture left a 32-pixel strip visible. [MP4 verification](../tools/Verify-M0.ps1) and [frame ID comparison](../tools/M0-Motion.ps1) found 1,797 decoded frames in 30.000 s, zero decode errors or duplicates, equal PTS/DTS, an initial IDR, 30 IDRs, a 1.00105 s maximum IDR gap and successful seeks at 15 and 29 seconds. Two isolated missing IDs among 1,799 submissions (0.11%) matched two capacity skips. The longest step was 33.369 ms. This control checks the existing pipeline only. It cannot establish visual equivalence of the rejected candidates.
