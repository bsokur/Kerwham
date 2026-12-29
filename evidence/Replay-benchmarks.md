# Replay benchmarks

**29 December 2026 · One release run per profile.** Windows 11 Home x64 build 26300, Ryzen 9 5900HX (16 logical processors), Radeon RX 6800M (driver 32.0.21045.35002), `ef65678` with local Settings changes.

Kerwham recorded a [generated 60 Hz pattern](../src/fixture_window.rs) scaled from 320 × 180 to 2560 × 1440, using hardware H.264 and silent game audio. Resource measurements cover the recorder process before saving, excluding the generator, separate idle tray app and external decoder. [In-game FPS and frame times](../docs/14-benchmark.md) remain unmeasured.

## Recording and saving

These measurements predate the [F8 verifier change](M3.md#f8-before-and-after). The follow-up compares both builds at 1080p60 and 10 Mb/s using 15- and 120-second histories.

| Output | Replay | Capture interval | Mean CPU | Mean resident RAM | Encoder inputs/s | F8 receipt |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1080p60 · 20 Mb/s | 60 s | 65–125 s | 0.69% | 236.3 MiB | 59.94 | 12.29 s |
| 720p60 · 15 Mb/s | 30 s | 35–95 s | 0.78% | 137.0 MiB | 59.94 | 3.85 s |
| 1080p60 · 10 Mb/s | 15 s | 3–18 s | 0.86% | 140.1 MiB | 59.91 | 3.29 s |

The first two runs measured a full buffer with Game audio only. The [shorter workload](M3.md#paired-1080p60-traces) included warm-up, a playback mix and three empty automatic app slots.

All runs reported zero capacity skips. Kerwham acknowledged each synthetic request in under 1 ms. Each F8 save exceeded the [three-second goal](../docs/10-budgets.md) including writing, verification and receipt collection. F9 took 151 ms in the short run. FFmpeg independently decoded every stream in three MP4s and one M4A. The longer videos measured 60.97 s at 19.98 Mb/s and 30.98 s at 14.99 Mb/s. Starting at a keyframe can add time.

## Memory and CPU

| Replay | Private resident mean / p95 | Mean private commit | Mean GPU dedicated / shared |
| --- | ---: | ---: | ---: |
| 60 s | 182.4 / 189.3 MiB | 252.6 MiB | 100.0 / 7.1 MiB |
| 30 s | 94.3 / 94.4 MiB | 146.6 MiB | 89.4 / 5.2 MiB |
| 15 s | 90.5 / 98.0 MiB | 153.7 MiB | 100.0 / 7.1 MiB |

Resident RAM is the full working set. Private resident counts only pages exclusive to the recorder. Private commit can include pages outside physical RAM. CPU is the increase in process kernel and user time divided by elapsed time and 16 logical processors, expressed as a percentage.

In a separate 60-second tray check, the desktop app used 23.8 MiB resident, including 3.8 MiB private, with no measurable increase in CPU time.

## Reproduce the workload

After the [Windows build](../README.md#windows-diagnostic), run the 15-second replay test on an unlocked desktop.

```powershell
cargo test --release --locked --bin kerwham live::m3_tests::automatic_replay_trace -- --exact --ignored --nocapture --test-threads=1
```

The longer runs changed only a disposable [test harness](../src/live/m3_tests.rs). In `preset`, use the table's replay length, Custom resolution, 60 fps and manual bitrate. Keep `Window::silent_qhd()`, set `automatic = false` and request one video save. Call `Trace::sample` unconditionally for 61 samples one second apart across the listed interval. Post the save at the last sample. Allow 180 s for the session and 50 s for receipt.

Poll the test PID once per second for working set, private working set and private bytes. Sum dedicated and shared GPU process memory separately across adapters. Use 60 polls between the longer runs' trace markers or launch seconds 4–18 for the short run. Calculate nearest-rank p95 from those samples.
