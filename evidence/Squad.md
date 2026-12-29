# Squad game impact

**Unresolved · 29 December 2026 · `6595fb3`.** The current recorder missed the [game-impact targets](../docs/10-budgets.md) in both short trials. The targets are below 3% median FPS loss and at most 5% higher p99 frame time. None of the five experiments produced a repeatable improvement at equal recording quality. No runtime change was adopted.

## Where the loss appeared

An earlier stage comparison on this revision used the same training view within one run. Each row has two 11-second samples, in forward and reverse order.

| Work active | Game FPS, forward / reverse | Mean FPS |
| --- | ---: | ---: |
| Game alone | 90.03 / 90.11 | 90.07 |
| Windows Graphics Capture (WGC), acquire and close | 78.85 / 78.85 | 78.85 |
| WGC plus the owned BGRA copy | 78.39 / 78.31 | 78.35 |
| Full video replay | 75.52 / 75.83 | 75.68 |

About 11.2 of the 14.4 lost FPS appeared before Kerwham copied, converted or encoded a frame. The two stripped-down passes differed in CPU load, so the small incremental cost of the copy is approximate. The measurements isolate the start of window capture. They cannot separate compositor work, a change of presentation mode, cross-adapter traffic or driver scheduling. The display and capture devices had different adapter IDs. The game's rendering adapter was not established.

## Before and after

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

The next discriminating test is to repeat the same workload on a display directly driven by the capture GPU and measure presentation mode and both adapters' copy engines. This would test the hybrid-display hypothesis. No display, power, game or driver settings were changed.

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

An independent PowerShell calculation from the raw timestamps matched all 20 interval counts, spans and p99 values. The script reproduced all eight aggregate rows and a synthetic repeat/skip case. It rejected a duplicate window, an incomplete round, each missing control, repeats exceeding inputs and zero or empty interval counts.

## Focused checks

The unmodified release test binary passed 29 capture, timing, quality, GPU and encoder checks. All three opt-in checks in those groups passed separately, covering D3D11 processing, independent cached heartbeats and synchronous window messages during shutdown.

```powershell
cargo test --locked --offline --release --bin kerwham -- capture:: live_video:: timing:: quality:: gpu:: encoder:: --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --ignored capture::retire::tests::synchronous_send_during_close_cannot_block_the_owner gpu::tests::cached_image_yields_independent_heartbeats gpu::tests::hardware_blit_uses_one_device --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --exact live::m3_tests::f8::short_history --ignored --nocapture --test-threads=1
```

- **Replay.** Three 15-second F8 requests on the generated 2560 × 1440 window with silent game audio produced three independently decoded MP4s. The full-buffer sample averaged 59.97 inputs/s. During saves the rates were 58.55, 59.83 and 59.92. The session logged 2,995 inputs, zero capacity skips and zero static repeats. Publication took 7.02, 5.83 and 5.11 seconds with Squad still open. These exceed the separate save target.
- **Numbered control.** A temporary test bound only the generated [D3D11 source](../tools/motion.cpp) and ran the M0 path at the original zero interval and normal priority. The fixture left a 32-pixel strip visible. [MP4 verification](../tools/Verify-M0.ps1) and [frame ID comparison](../tools/M0-Motion.ps1) found 1,797 decoded frames in 30.000 s, zero decode errors or duplicates, equal PTS/DTS, an initial IDR, 30 IDRs, a 1.00105 s maximum IDR gap and successful seeks at 15 and 29 seconds. Two isolated missing IDs among 1,799 submissions (0.11%) matched two capacity skips. The longest step was 33.369 ms. This control checks the existing pipeline only. It cannot establish visual equivalence of the rejected candidates.
