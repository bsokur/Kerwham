# Squad game impact

**29 December 2026 · Both Squad targets missed.** The scheduling experiment cut the number of encoder polls by 18%, but game FPS still fell 2.87% and p99 frame time rose 6.16% in the available pairs. We dropped the scheduling change. The retained encoder changes passed generated hardware tests. Their effect in Squad remains unverified.

## Squad performance targets

This investigation aimed for **less than 2% median FPS loss and less than 5% median p99 increase** with the replay buffer full. The FPS goal is stricter than the [project budget](../docs/10-budgets.md). We kept the [same recording profile](#how-the-comparison-worked) as the previous run at `61064fd`. The RX 6800M ran Squad and the integrated Radeon recorded 1080p60 H.264 Main at 10 Mb/s, with one-second IDRs, no B-frames and limited-range Rec.709 NV12. The 120-second buffer held game audio, microphone and playback mix. Both new sessions kept media in RAM and saved counters only.

### Choosing when to submit each frame

The first live test used `61064fd` with a temporary switch for the delay between the Windows presentation timestamp and the target encoder submission. Capture stayed on and the same replay kept filling. After five seconds of warm-up, we used twelve 15-second blocks, omitting the first second of each from the comparison. The [raw windows](Squad-offsets.csv) give the exact order, spans and counters. These short blocks rank candidates within the run. They do not replace full-buffer verification.

| Target delay | Pooled Squad FPS | Median window p99 | Longest recording gap | Fresh inputs in three windows |
| --- | ---: | ---: | ---: | ---: |
| 0 ms | 86.52 | 14.89 ms | 33.37 ms | 2,517 |
| 2 ms | 85.88 | 14.06 ms | 16.69 ms | 2,517 |
| **4 ms, existing** | **87.27** | **13.42 ms** | **16.69 ms** | **2,518** |
| 7 ms | 85.89 | 14.75 ms | 16.69 ms | 2,517 |

The original offset ranked first in both game metrics. No other offset went into the recorder. The first control contained 33 intervals longer than 20 ms with a p99 of 86.86 ms, compared with one such interval and 13.33 ms in the closing control. Both were capture-off windows. Comparing the timing variants against the slower control would overstate the benefit. No game, driver or power settings were changed.


### Full replay experiment

The second trial combined batched D3D12 transitions and a cached encoder type with a change to the live loop. That change serviced the coordinator once per poll and skipped the immediate extra iteration after receiving the only pending packet. It reduced poll calls from 61,368 to 50,183 in 185 seconds. Total time inside poll actually rose from 368 to 376 ms. Fewer calls did not establish a reduction in recorder CPU or game load.

| Paired game impact | Previous run · TimingAfter | Experiment · Impact |
| --- | ---: | ---: |
| Seconds per window | 20 | 9 |
| Pooled FPS, off / full | 89.42 / 86.83 | 88.93 / 86.38 |
| Off p99 by window | 12.45 / 13.31 ms | 13.76 / 12.74 ms |
| Full p99 by window | 14.01 / 14.70 ms | 14.12 / 13.97 ms |
| Median FPS loss | 2.89% | 2.87% |
| Median p99 rise | 11.47% | 6.16% |

**The closing control was incomplete.** The recorder finished all 185 seconds, released its history and verified that no clips were saved. The original window then failed the foreground/identity guard after 12 of the planned 23 seconds with capture off. The harness exited with `Error::Identity`. The DXGI trace closed with 19,287 events, one swap chain and no reported loss. The final per-callback history summary was never printed.

After the usual three-second settling period, nine seconds remained. For the [paired calculation](#recalculate-the-results) we shortened **all** six windows to nine seconds. Both controls use seconds 3–12. Filling uses 5–14 and 106–115. Full uses 125–134 and 176–185. The two full pairs lost 3.42% and 2.33% FPS. Their p99 changes were +2.64% and +9.67%. One longer pair was available as a cross-check. Over seconds 3–23 off and 125–145 full, FPS fell from 88.63 to 86.10 (2.86%) and p99 rose from 13.54 to 13.99 ms (3.38%). That pair alone cannot replace the missing closing comparison.

### Recording continuity

| Entire minute at seconds 125–185 | Previous run | Experiment |
| --- | ---: | ---: |
| Squad submissions/s | 87.08 | 86.43 |
| Game p99 / maximum | 14.01 / 22.26 ms | 14.08 / 22.27 ms |
| Game intervals over 20 ms | 2 | 3 |
| Fresh video inputs / rate | 3,596 / 59.94 fps | 3,597 / 59.95 fps |
| Longest recording timestamp step | 16.69 ms | 16.69 ms |
| Skips / repeats / paced drops | 0 / 0 / 0 | 0 / 0 / 0 |
| H.264 payload | 9.989 Mb/s | 9.990 Mb/s |
| AAC packets per stream | 2,812 | 2,813 |
| Private working set p95 / peak | 239.71 / 239.72 MB | 239.89 / 239.89 MB |
| Private commit p95 | 285.81 MB | 285.84 MB |
| Recorder CPU | 1.024% | 1.055% |

The [60 one-second samples](Squad-full.csv) showed at least 120.877 s of coverage in the experiment. Every audio stream advanced in every sample. Maximum common lag was 94.08 ms. Shorter dips between readings are unknown. See [sample calculations](#sample-calculations). The full minute includes the middle of the run regardless of the shortened control. Absolute game p99 was slightly worse. A smaller percentage change across different-length pairs is weak evidence of a benefit.

**At seconds 44–45, while filling**, the [stage counters](Squad-cadence.csv) show 87 game submissions, 80 capture notifications and 55 fresh recording inputs. The longest game interval was only 13.37 ms, but the capture loop went 111.49 ms between iterations. The oldest incoming timestamp was 99.44 ms old. Fresh recording timestamps jumped 100.10 ms. The longest encoder submission in that second was 0.95 ms. No capacity skip or intentional pacing explains the gap. The experiment moved empty coordinator calls outside the `PeakCoordinatorTicks` timer, leaving part of the loop unmeasured. The data cannot distinguish a delay there from thread scheduling or another stall. We rejected the live-loop change given the recording risk and the missed game targets.

The full trace is one run per version, with different-length controls. The [offline data](Squad.csv) label the rejected combination `Impact`. The [stage data](Squad-cadence.csv) include both the intended 20-second replay windows and the shorter paired windows. The previous `TimingAfter` run and the new `Impact` run are separate from the offset trial. All game FPS figures measure application submissions. Neither visible gameplay latency nor perceptual quality can be established from these counters.

### Retained changes and verification

The retained code keeps the original coordinator order, polling schedule and 4 ms offset. The [display encoder](../src/encoder/display.rs) caches its backend at open and skips calls into native code when the single-output encoder is idle. It still polls pending work and native EOF during drain. The [D3D12 command list](../src/encoder/compact.h) records the same 17 transitions in three API calls per frame instead of 17. See [ownership rules](../docs/05-windows.md#display-gpu-for-live-replay). Media Foundation and the general FFmpeg path retain their polling behavior.

We compared the previous build (A) and retained changes (B) using the [two-GOP hardware test](../src/gpu.rs) in release mode. Temporary instrumentation timed only `encoder.submit` with `Instant` and concatenated returned access units. Every run used the same fixed-color 640 × 480 BGRA fixture converted to 1080p. The [raw submission times](Squad-encoder.csv) are nanoseconds, one column per run in execution order. Exclude frame zero of every run for startup and pool the remaining 720 observations per version.

| Generated fixture | A · 61064fd | B · retained |
| --- | ---: | ---: |
| Median submission | 132.6 µs | 130.0 µs |
| Nearest-rank p95 | 207.6 µs | 199.3 µs |
| Median whole loop, including waits | 580.04 ms | 580.40 ms |

All 12 H.264 streams were byte-identical, 9,899 bytes each, SHA-256 `3ea1324b741bc1284f147936a8d5016a472db1ce1ce2cf2d97a969b3107d6f6a`. FFmpeg fully decoded the common stream and ffprobe counted 121 Main-profile 1920 × 1080 pictures with no B-frames. The small difference in CPU-side submission time does not demonstrate faster encoding or a Squad improvement. A full paired Squad run of B is still required.

The [release checks below](#focused-checks) passed on staged source tree `901bcd756c50677c301ef59ed5e7e1d481736ea5`. They covered 154 regular recorder tests, 69 device-independent checks including doctests, six GPU tests and one generated moving-window replay test. The extended test checks the pending state before and after every output, including the final IDR and drain. The replay accepted 1,247 fresh inputs with zero capacity skips, repeats, stale updates or paced drops. F8 (15.971 s MP4) and F9 (14.976 s M4A) passed verification and full decoding. Formatting, release Clippy with warnings denied and the release build passed.

## Recording cadence and game frame times

### Findings and change

The [previous test](#game-timing-and-cadence) had 532 fresh updates at seconds 30–40. That ten-second slowdown did not recur in the new baseline on `f967fc2`. The baseline and retained candidate each accepted 599 fresh updates over those seconds. The baseline did reproduce shorter gaps at seconds 160–161 and 169–170. The latter included a 48.23 ms pass through the coordinator, a 56.42 ms capture-loop interval, four fewer Windows frame notifications than game submissions and a 50.05 ms gap in fresh recording timestamps. The game’s p99 was 14.06 ms in that second. A recording delay and a long game frame are different observations.

The old submission path waited for hardware completion on the capture thread. It took 8.52 ms on average across the entire baseline, with 164 calls lasting at least 16 ms. This was a repeatable source of blocking. The longest individual submit was 19.47 ms, so it cannot alone explain the larger coordinator stall. Neither run identifies the cause of the original ten-second slowdown.

The [new path](../src/encoder/compact.h) queues one encode and checks its fence during normal polling. It can convert the next input in an available slot while the encoder is busy. [The live loop](../src/live_video.rs) keeps one prepared frame and its original timestamp until the old output is collected. It combines the presentation and four-millisecond offset waits within the existing eight-millisecond service limit. The [converter](../src/gpu.rs) allocates the BGRA backup only on the first copy. The three-slot input pool, two reconstructed pictures, one encoded output, codec settings and replay budget are unchanged. See [ownership and shutdown](../docs/05-windows.md#display-gpu-for-live-replay).

### Results with 120 seconds in memory

| Full minute, seconds 125–185 | Baseline | Asynchronous |
| --- | ---: | ---: |
| Private working set p95 / peak | 249.14 / 249.15 MB | **239.71 / 239.72 MB** |
| Private commit p95 | 303.25 MB | 285.81 MB |
| Peak sampled packet payload | 157.32 MB | 157.34 MB |
| Recorder CPU, 16 logical processors | 0.959% | 1.024% |
| Minimum complete history | 120.0002719 s | 120.0004149 s |
| Checks below 120 s / total | 0 / 19,289 | 0 / 23,521 |
| Fresh inputs / rate | 3,593 / 59.89 fps | 3,596 / 59.94 fps |
| Longest source timestamp step | 50.05 ms | **16.69 ms** |
| Capacity skips / repeats / paced drops | 0 / 0 / 0 | 0 / 0 / 0 |
| H.264 payload rate | 9.980 Mb/s | 9.989 Mb/s |
| AAC packets, game / mic / mix | 2,812 each | 2,812 each |
| Maximum common endpoint lag | 87.39 ms | 96.78 ms |
| Game intervals / span in 100 ns ticks | 5,147 / 599,772,564 | 5,223 / 599,807,923 |
| Game submissions/s | 85.82 | 87.08 |
| Game p99 / maximum interval | 14.20 / 23.46 ms | 14.01 / 22.26 ms |
| Game intervals over 20 ms | 2 | 2 |

All three audio streams advanced every second at the configured rates with zero replay discontinuities. One encode was queued at a time. The peak number of input leases increased from one to two. The candidate spent more CPU on the recorder and the maximum tail lag increased by 9.39 ms. Both stayed below the 2% CPU and 250 ms tail references. One-second memory samples cannot rule out transient peaks.

### Impact relative to the game alone

| Run | Off FPS | Full FPS | Off p99 by window | Full p99 by window | Median FPS loss | Median p99 rise |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline | 88.07 | 85.95 | 13.22 / 13.40 ms | 13.97 / 14.12 ms | 2.40% | 5.49% |
| Asynchronous | 89.42 | 86.83 | 12.45 / 13.31 ms | 14.01 / 14.70 ms | 2.89% | **11.47%** |

The candidate met the median FPS limit and missed the p99 limit in both windows (+12.53% and +10.41%). Median p99 increases while filling were 6.13% and 8.26%, respectively. Across **all 185 seconds** of capture, game p99 went from 14.33 to 13.89 ms, p99.9 from 19.16 to 17.47 ms, and intervals longer than 20 ms from nine to six. The exploratory count over 14 ms fell from 272 of 15,874 intervals to 137 of 16,101. The second run also had a faster control. The paired target remains the acceptance measure. These two runs do not demonstrate a reliable improvement in game latency.

Across those same 185 seconds, mean time in submit fell from 8.518 to 0.344 ms. No candidate submission took 16 ms. Maximum loop time fell from 56.42 to 18.21 ms. The candidate processed 11,087 fresh inputs, up from 11,084. Timestamp checks rejected 5,013 stale updates vs 4,788. There was no retiming, static padding or adaptive quality change. Capture-specific effects and machine variation cannot be separated with one trial per version.

### Rejected early conversion experiment

A third build (`TimingEarly`) explicitly flushed D3D11 immediately after the direct blit, ahead of the encoder deadline. It also cached the backend selection for that session. It finished with 57.58 fresh frames/s over the full minute and a 100.41 ms maximum timestamp gap. We excluded those code changes and retained the measurements.

| Seconds during capture | Game submissions | Windows callbacks | Dequeues | Fresh inputs | Longest game interval |
| --- | ---: | ---: | ---: | ---: | ---: |
| 28–31 | 46 | 47 | 46 | 44 | 106.32 ms |
| 170–173 | 42 | 42 | 42 | 41 | 101.68 ms |

Neither interval had an encoder capacity skip. In the second interval the longest submit took 3.56 ms. Game submissions and Windows notifications both slowed down. Even **after capture stopped**, the game submitted only 22, 12 and 12 frames in successive one-second bins at seconds 19–22 of the closing control. Its 20-second p99 was 86.61 ms, up from 13.37 ms in the opening control. The Windows System log had no matching power or display event. These observations cannot establish whether the game, driver, hardware or another process triggered the stalls.

The third run’s apparent +4.51% median p99 change is unreliable because its closing control also stalled. Likewise, 235.27 MB p95 came with a lower 9.49 Mb/s measured video rate. We do not count either figure as an improvement. Kerwham did not synthesize frames to mask the slowdowns.

### How the comparison worked

All three runs used the same foreground Squad window, laptop, driver, Balanced power plan and [off–record–off protocol](#how-we-measured). Squad ran on the RX 6800M. **Use display GPU** selected the integrated Radeon 1002:1638. Each release test process used 1080p60, 10 Mb/s H.264 Main with one-second IDRs, no B-frames and limited Rec.709 NV12. The 120-second buffer also held Squad process audio, the default microphone and a playback mix at 128 / 128 / 160 kb/s. Only counters left RAM. Real game picture quality and audible sync were outside this test.

- [Game timings](Squad.csv) use the two paired full-buffer windows for median impact. The two filling windows are separate. The [recorder samples](Squad-full.csv) cover the entire 60 seconds from 125 to 185. Memory is private working set in decimal MB, sampled once per second in the recorder. Private commit, shared GPU memory, save peaks and the desktop are different measurements.
- [Stage timings](Squad-cadence.csv) are overlapping intervals. Avoid adding them together. All durations use 100 ns ticks. Submission timing surrounds the capture thread’s call to submit. The asynchronous candidate returns before hardware completion, then checks the fence in poll. Poll totals include empty polls. Divide SubmitTicks by Inputs and by 10,000 for the mean milliseconds in submit. A shorter call alone cannot demonstrate that the hardware encoded faster.
- Each test counted frame callbacks and timed capture, coordinator calls, output polls, sleeps, submission and source timestamp steps. Dequeues include stale updates. A frame held across a timer deadline can cross a sample boundary. Game submissions need not map one-to-one to fresh Windows frames. Coordinator timing includes the temporary harness’s own foreground checks, sampling and log writes. Timings cannot assign a stall to one call inside that block.
- Repeat the [offline calculations](#sample-calculations) with studies `TimingBefore`, `TimingAfter` and `TimingEarly`. The live harness and DXGI collector were temporary. A live rerun needs equivalent instrumentation and fresh consent. One session per version on a single machine cannot control thermals, graphics load or all background activity.

### Focused checks

The [GPU tests](../src/gpu.rs) exercise the 120-frame sequence plus a final IDR, poll-until-ready, drain, an extra preparation with unpolled output, lazy creation of the BGRA fallback on a shader-only input and cancellation with work outstanding. The [scheduler tests](../src/live_video.rs) cover early arrivals, the eight-millisecond wake bound and unchanged source timestamps. The [generated replay](../src/live/m3_tests.rs) independently probes and fully decodes the saved F8 and F9 files.

The release checks used source tree `01768757da35a2d71b9538659990fd7dec415381` (verify with `git rev-parse HEAD:src` at this commit). We ran 154 regular recorder tests, 69 device-independent checks including doctests, six hardware GPU tests and one generated replay test. All passed. The replay accepted 1,513 inputs, with no skips, paced drops, stale updates or static heartbeats. The F8 MP4 (15.981 s) and F9 M4A (14.976 s) decoded successfully. Formatting, release Clippy with warnings denied and the release build passed.

```powershell
cargo fmt --all -- --check
cargo test --release --offline --locked --no-default-features
cargo test --release --offline --locked --bin kerwham -- --test-threads=1
cargo test --release --offline --locked --bin kerwham -- --ignored gpu::tests:: --nocapture --test-threads=1
cargo test --release --offline --locked --bin kerwham -- --ignored --exact live::m3_tests::display_gpu_preserves_video_and_sound_replays --nocapture --test-threads=1
cargo clippy --release --offline --locked --all-targets -- -D warnings
cargo build --release --offline --locked --bin kerwham
```

## Display encoder memory

**29 December 2026 · [Use display GPU](../docs/05-windows.md#display-gpu-for-live-replay) · integrated AMD Radeon 1002:1638, driver 31.0.21923.11000.** We used the last full-history retest at `12c1e07` as the baseline (`FullAfter`) and ran the new encoder once (`Compact`). The [measurement protocol](#how-we-measured) and 1080p60, 10 Mb/s, 120-second workload stayed the same. Both sessions used Squad process audio, the default microphone and the playback mix. This compares the live recorder in steady state. The desktop, saves and editor were outside the test.

| Full minute, capture seconds 125–185 | Previous | Two pictures |
| --- | ---: | ---: |
| Private working set p95 / peak | 308.43 / 308.43 MB | **240.23 / 240.23 MB** |
| Private commit p95 | 353.44 MB | 295.12 MB |
| Peak sampled packet payload / records | 157.39 MB / 24,255 | 157.35 MB / 24,251 |
| Recorder CPU, 16 logical processors | 1.245% | 1.032% |
| Minimum complete replay | 120.0006641 s | 120.0000739 s |
| Checks below 120 seconds / total | 0 / 17,758 | 0 / 19,262 |
| Fresh inputs / rate | 3,594 / 59.91 fps | 3,596 / 59.93 fps |
| Capacity skips / repeats / pacing drops | 0 / 0 / 0 | 0 / 0 / 1 |
| Stale timestamp rejections | 667 | 1,566 |
| H.264 payload rate | 9.988 Mb/s | 9.993 Mb/s |
| Game / microphone / mix AAC packets | 2,812 / 2,812 / 2,812 | 2,812 / 2,812 / 2,812 |
| Maximum common endpoint lag | 86.71 ms | 96.88 ms |
| Game submissions/s | 71.03 | 86.05 |
| Intervals / span in 100 ns ticks | 4,261 / 599,884,318 | 5,162 / 599,881,900 |
| Game p99 / maximum interval | 16.08 / 20.69 ms | 13.81 / 22.64 ms |
| Game intervals over 20 ms | 2 | 3 |

The [one-second readings](Squad-full.csv) put p95 resident memory at 240,234,496 bytes, **68.20 MB lower (22.1%)**. The highest sample across the whole recording was also 240,234,496 bytes. After teardown the process used 10.09 MB. MB here means 1,000,000 bytes. Private commit still exceeded 250 MB. One-second sampling can miss transient peaks and excludes shared GPU memory. This run meets the [resident memory reference](../docs/10-budgets.md) on this configuration. It does not certify the single-track Standard test or establish a universal cap.

### Game timing and cadence

| New run | Game FPS by window | Pooled FPS | p99 ms by window | Median FPS loss | Median p99 rise |
| --- | ---: | ---: | ---: | ---: | ---: |
| Off | 88.02 / 88.03 | 88.03 | 13.13 / 13.10 | — | — |
| Filling | 85.09 / 86.21 | 85.65 | 15.01 / 13.65 | 2.71% | 9.27% |
| Full | 86.40 / 86.05 | 86.22 | 13.52 / 13.95 | **2.05%** | **4.75%** |

The [paired comparisons](Squad.csv) met the full-buffer median limits of less than 3% FPS loss and at most 5% p99 increase. The two full windows lost 1.85% and 2.26% FPS. The p99 changes were +3.03% and **+6.47%**. The previous run’s medians were 1.17% and 3.99%. Game-only FPS changed from 71.74 to 88.03, so neither a gaming improvement nor equal performance follows from these sessions.

**Filling was less consistent.** The first paired window lost 3.33% FPS and p99 rose 14.38%. Separately, during seconds 30–40, the game submitted 84.55 frames/s while the recorder accepted 532 fresh updates in ten seconds. It also rejected 209 stale updates. No capacity skips, repeats or pacing drops were counted in that interval. The counts do not distinguish upstream delivery gaps from delays in consuming frames. Over seconds 40–50 it accepted 596 updates. Over all 185 seconds it accepted 11,011 (59.52/s). We cannot rule out short recording or game slowdowns during startup.

During the full minute all three AAC streams advanced every second at 128 / 128 / 160 kb/s, the recorder emitted 3,597 video packets and there were zero discontinuities. Input and packet totals can differ by one across sampling boundaries. The collector saw one swap chain and 20,002 Present starts with no reported event loss. No game media left RAM. The test checked coverage and clock progress, leaving actual game frames and audible synchronization unverified.

### Why memory fell

At `12c1e07`, the display GPU path used FFmpeg’s hardware encoder. On devices requiring a texture array, the [D3D12 encoder](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/d3d12va_encode.c) reserves space for the maximum decoded picture buffer plus a destination. Reducing the requested reference count alone left the allocation in place. On this adapter the earlier initialization trace showed a roughly 57 MB step. That is consistent with a large NV12 array. The process counters cannot assign every byte to a resource.

At `f967fc2` the [two-picture encoder](../src/encoder/compact.h) issued the D3D12 commands on the same device. With one previous reference and no B-frames it alternated between just two reconstructed pictures. It waited for the encode to finish before returning from submit. The subsequent [timing change](#recording-cadence-and-game-frame-times) moved that check to poll. The three shared inputs and the compressed replay budget are unchanged. It does not trim the working set, page out the replay, spill to disk or lower the video rate. A driver stall could delay shutdown. The change applies only to the [tested profile and adapter](../docs/05-windows.md#display-gpu-for-live-replay). The existing Media Foundation default, other GPUs and other resolutions or rates have no measured saving here.

### Recording checks

- **Identical inputs.** A temporary native harness linked the old and new display bridges separately. It uploaded the same 180 NV12 frames to each, used timestamps `floor(i × 10,000,000 / 60)` and requested IDRs at frames 0, 60 and 120. Both produced the same 3,702,963 bytes of Annex B H.264, SHA-256 `b2729bb08b662bb8524d241a1c675446359993a8319eb52ab4c191eef7455aeb`. Strict FFmpeg decoding yielded 180 distinct frame hashes and zero mismatches. This tests the encoder on that sequence. It does not establish identical output for every scene or driver.
- **Moving window.** Two separate 30-second runs used the generated marker window and the old and new recording paths. Both submitted 1,800 frames, admitted 1,799 before the cutoff, decoded all 1,799 and passed both seeks. Both reported 30.000 s, 30 IDRs, an independent start, equal PTS and DTS, limited Rec.709 and no marker losses or duplicates. Maximum IDR gap was 1.00104 s or less. Measured bitrates were 9.981 and 9.986 Mb/s. Private working set sampled every 60 frames peaked at 112.32 and 53.10 MB in these video-only runs.
- **Matched motion.** For 60 marker IDs spread across 1,794 common frames, aggregate PSNR changed from 41.691 to 41.690 dB and SSIM from 0.991219 to 0.991166 against the generated reference. The new run scored lower on 27 PSNR and 33 SSIM samples. The two sessions began five markers apart, so matched pictures had different positions relative to IDRs. The identical-input comparison above controls that difference. No Squad media was saved for visual analysis.

### Release checks for the memory change

The [GPU test](../src/gpu.rs) encodes two GOPs and a final IDR, checks timestamps and picture types, refuses a second input while output is pending and drains the final packet. Five hardware tests passed on the staged source tree `2baa7e7473b9359f51b868cdb0cb493831583bb9` (verify at this commit with `git rev-parse HEAD:src`). The [generated live replay](../src/live/m3_tests.rs) accepted 1,536 inputs with zero skips, repeats, paced or stale updates and a peak of one NV12 lease. The 15.980 s MP4 and 14.976 s M4A both passed probing and full decoding. The regular recorder suite passed 154 tests and the device-independent suite passed 69 including doctests. Formatting, release Clippy with warnings denied and the offline release build passed.

Run the [sample calculations](#sample-calculations) and [offline game comparison](#recalculate-the-results) on the committed counters. The generated GPU checks below require compatible hardware. The first one specifically exercises the two-picture path. The separate native input comparison and foreground Squad collector used temporary instrumentation. To repeat the input comparison, bind each revision’s display bridge to the same adapter, submit the raw fixture below with the timestamps and IDRs above, poll each packet, drain and compare both Annex B streams and the decoded frame hashes. A new live run requires fresh consent.

```powershell
cargo test --offline --locked --release --bin kerwham -- --ignored --exact gpu::tests::compact_encoder_preserves_two_gops_and_drains_pending_idr --test-threads=1
cargo test --offline --locked --release --bin kerwham -- --ignored --exact live::m3_tests::display_gpu_preserves_video_and_sound_replays --nocapture --test-threads=1
ffmpeg -n -f lavfi -i testsrc2=size=1920x1080:rate=60 -frames:v 180 -vf format=nv12 -f rawvideo fixture.nv12
# For each output of the native comparison
ffmpeg -v error -err_detect explode -xerror -i display.h264 -map 0:v:0 -fps_mode passthrough -f framehash -hash sha256 -
```

## Full replay with Squad audio and microphone

**29 December 2026.** We measured two training sessions on the [same hybrid laptop](#method-and-limits) with the Balanced power plan. Each session used a 1920 × 1080 SDR game window, the integrated Radeon display GPU, hardware H.264 Main at 60 fps, 10 Mb/s, one-second IDRs, limited Rec.709 NV12 and no B-frames. We enabled Squad process audio and the default microphone at 128 kb/s each plus the 160 kb/s playback mix. This is heavier than the single game track in the [Standard reference workload](../docs/10-budgets.md). The earlier [short runs](#frame-time-investigation) had no audio and were still filling.

### What changed

At `4c2501c` video could reach an expiry boundary before the last AAC packet arrived. Dropping the oldest keyframe immediately made the complete range start at the next keyframe, even though the mix still ended slightly earlier. In the measured minute that happened 60 times. The minimum was **119.937588 s**. Every one-second reading exceeded 120 s, so the issue was only visible when checking coverage on each recorder callback. This measures playable history at the shared endpoint. It does not establish that a saved F8 clip lost frames.

The [index](../src/index.rs) now keeps the keyframe needed by the slowest required stream. It checks the audio clocks only when a video group is eligible for expiry and releases the old group as soon as the last required packet arrives. The [two-second alignment allowance and hard quotas](../docs/07-buffer.md) still apply. Video timestamps, encoding settings and the audio pipeline are unchanged.

The retest held at least **120.0006641 s** throughout the measured minute. We saw zero dips in 17,758 callbacks, compared with 863 readings below 120 seconds in 18,053 callbacks before the fix. This result applies to the tested one-second IDRs and audio timing. Longer keyframe gaps, pressure or a stalled source can still shorten history.

### Game impact

| Build and phase | Game FPS by window | Pooled FPS | p99 ms by window | Median FPS loss | Median p99 rise |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before · off | 74.37 / 72.12 | 73.25 | 15.03 / 15.47 | — | — |
| Before · filling | 73.81 / 72.11 | 72.96 | 15.92 / 16.18 | 0.38% | 5.25% |
| Before · full | 72.16 / 71.75 | 71.96 | 15.91 / 15.47 | 1.74% | 2.92% |
| After · off | 72.02 / 71.47 | 71.74 | 15.41 / 15.60 | — | — |
| After · filling | 71.55 / 70.71 | 71.13 | 16.23 / 16.33 | 0.85% | 5.00% |
| **After · full** | **71.00 / 70.81** | **70.91** | **15.89 / 16.36** | **1.17%** | **3.99%** |

Both full-buffer comparisons after the fix met the [game-impact targets](../docs/10-budgets.md). FPS loss was 1.42% and 0.91%, and the p99 increase was 3.12% and 4.86%. Before the fix the first full comparison exceeded the p99 threshold (+5.89%). The first filling window still exceeded it after the change (+5.33%). Baseline game FPS drifted by −3.02% during the first run and −0.77% in the second. With one run per build, changes in FPS, frame time and CPU between builds are inconclusive. The repeatable improvement is the duration available for replay.

### Entire minute at full history

| Metric | Before | After |
| --- | ---: | ---: |
| Game submissions/s | 72.09 | 71.03 |
| Intervals / span in 100 ns ticks | 4,324 / 599,830,011 | 4,261 / 599,884,318 |
| Game p99 / maximum interval | 15.63 / 20.23 ms | 16.08 / 20.69 ms |
| Game intervals over 20 ms | 1 | 2 |
| Fresh encoder inputs / rate (fps) | 3,596 / 59.93 | 3,594 / 59.91 |
| Capacity skips / repeats / pacing drops | 0 / 0 / 0 | 0 / 0 / 0 |
| Stale timestamp rejections | 729 | 667 |
| H.264 payload rate | 9.992 Mb/s | 9.988 Mb/s |
| AAC packets, game / microphone / mix | 2,812 / 2,813 / 2,813 | 2,812 / 2,812 / 2,812 |
| Maximum common endpoint lag | 87.89 ms | 86.71 ms |
| Recorder CPU, 16 logical processors | 1.154% | 1.245% |
| Private working set p95 / peak | 308.12 / 308.12 MB | 308.43 / 308.43 MB |
| Private commit p95 | 353.18 MB | 353.44 MB |
| Peak sampled packet payload / records | 157.22 MB / 24,246 | 157.39 MB / 24,255 |

The three AAC timelines all advanced every second, at about 128 / 128 / 160 kb/s. The lag column measures the recorder clock minus the last complete shared endpoint. It stayed below the 250 ms tail target. This cannot prove audible sync, isolation or microphone levels. Each run had zero replay discontinuities. Stale timestamps were rejected before submission. Inputs count accepted updates, and output packet counts can differ by one across a sampling boundary. There was no game file to decode or compare visually.

**Memory before the encoder change.** The process used about 308 MB against the 250 MB single-track reference. The retest held 157.23–157.39 MB of charged packet data at the one-second samples, below the 166,657,984-byte live allowance. Even before packets accumulated, private working set rose from 9.65 to 44.63 MB across D3D12 device creation, then from 44.64 to 101.47 MB when opening the hardware codec. A generated-window run reproduced both increases (34.78 and 56.83 MB). The increments include native and driver work. They do not identify individual allocations. After capture stopped, private working set fell to 10.21 MB in the retest. No working-set trimming, disk spill, bitrate cut or shorter history was used. The [later encoder experiment](#display-encoder-memory) uses this retest as its baseline.

### How we measured

- Two release builds ran the same temporary recorder harness. The baseline used `4c2501c`. The retest used the new replay index and also logged private memory at native initialization. The original game process and window had to stay in the foreground. No desktop controls, global keys, adaptive quality, clip saves or builds ran during measurement. Only Squad audio, microphone and game video were authorized. The session discarded history on stop and checked for zero retained bytes and zero files saved. Only counters were exported.
- For each run, measure 23 seconds with capture off, 185 seconds of continuous live replay and 23 seconds off again. Drop the first three seconds from each control. Within capture, compare seconds 5–25 and 95–115 while filling, then 125–145 and 165–185 at full history. Pair each early window with the opening control and each late one with the closing control. In [Squad.csv](Squad.csv), `Current` means full and `Filling` uses the same build and audio inputs. These are two comparisons in a single run per build. They are not independent trials.
- The steady-state figures use **all 60 seconds** from 125–185, including the middle 20 seconds omitted from the paired windows. The [one-second samples](Squad-full.csv) are differences between consecutive readings for CPU, elapsed time, frame and packet counts and stream bytes. Memory, packet occupancy, retained duration and lag are point samples. Ticks are 100 ns. Private resident memory uses the process private working set. Percentiles use nearest rank and MB uses decimal units. Both traces checked memory allocation sizes around the first minute outside the comparison windows.
- The separate real-time collector used DXGI Present start timestamps as in [method and limits](#method-and-limits). Each run had one swap chain with no reported event loss, malformed records or overflow. One initial collector startup ended before capture and contributed no measurements. The comparison measures submissions. Frame display times, input latency, game graphics settings, scene motion and thermal drift were uncontrolled. The live harness was temporary. Repeating the live measurements requires equivalent instrumentation and fresh consent.

### Sample calculations

Run the [offline comparison](#recalculate-the-results) for paired game impact. From the repository root, use PowerShell 7 for the 60-second recorder measurements.

```powershell
Import-Csv .\evidence\Squad-full.csv | Group-Object Study | ForEach-Object {
    $r = $_.Group
    $ticks = ($r | Measure-Object WallTicks -Sum).Sum
    $memory = @($r.PrivateResidentBytes | ForEach-Object { [long]$_ } | Sort-Object)
    [pscustomobject]@{
        Study = $_.Name
        CpuPercent = 100 * ($r | Measure-Object CpuTicks -Sum).Sum / (16 * $ticks)
        PrivateMB95 = $memory[[math]::Ceiling(.95 * $r.Count) - 1] / 1e6
        InputsPerSecond = 1e7 * ($r | Measure-Object Inputs -Sum).Sum / $ticks
        VideoMbps = 80 * ($r | Measure-Object VideoBytes -Sum).Sum / $ticks
        MaxLagMs = ($r | Measure-Object CommonLagTicks -Maximum).Maximum / 1e4
    }
}
```

The [rolling history test](../tests/pressure.rs) interleaves 185 seconds of synthetic video and delayed game, microphone and mix packets. It checks the last minute at every video arrival. The original index failed at 119.9226666 seconds and the fixed index held 120.0000000 seconds. Peak charged bytes increased from 157,518,659 to 157,626,070. Additional [unit tests](../src/index_tests.rs) cover releasing a keyframe on the last mix packet and a stalled source during history reduction.

```powershell
cargo test --offline --locked --release --no-default-features --test pressure rolling_history -- --nocapture
cargo test --offline --locked --release --no-default-features --lib index_tests::
```

**Release checks.** On the staged source tree `4154654c39d881d132166ad87eb2ec53d37465e7` (verify with `git rev-parse HEAD:src` at this change), 154 regular recorder tests passed. The [display GPU replay test](../src/live/m3_tests.rs) used a generated QHD window with silent game audio and a 15-second buffer. Both the 15.981 s F8 MP4 and 14.976 s F9 M4A passed independent probing and full decode. The recorder accepted 1,511 inputs with zero capacity skips, paced drops, stale updates or static heartbeats. It used one simultaneous NV12 lease. This verifies the file path on generated media. The live sessions saved no media and supplied no pixel-level or audible comparison.

```powershell
cargo test --offline --locked --release --no-default-features
cargo test --offline --locked --release --bin kerwham -- --test-threads=1
cargo test --offline --locked --release --bin kerwham -- --ignored --exact live::m3_tests::display_gpu_preserves_video_and_sound_replays --nocapture --test-threads=1
```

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

These earlier [training smoke tests](../docs/14-benchmark.md) measured a filling buffer. The [later full replay run](#full-replay-with-squad-audio-and-microphone) covers a minute of steady play with audio. Desktop controls during gameplay, the full single-track Standard protocol, sustained play and other machines remain unverified. The live harness and collector were temporary. The [sanitized windows](Squad.csv) preserve chronological order and aggregate counters without process identifiers or absolute timestamps.

## Recalculate the results

From the repository root in PowerShell 7, run the [offline comparison](../tools/Compare-GameImpact.ps1).

```powershell
.\tools\Compare-GameImpact.ps1 -Path .\evidence\Squad.csv | Format-Table -AutoSize
```

All tick fields use 100 ns. Span runs from first to last Present start. Wall covers the entire sampling window. P99 uses the nearest rank of the individual intervals. Pooled FPS divides total intervals by total span. Take the median of within-round percentage changes for each comparison, including the direct change vs Current. A ratio of the pooled rates gives a different statistic. Fresh inputs/s is the median of the per-window rates.

The original script checks reproduced the first 14 aggregate rows and a synthetic repeat/skip case. They rejected a duplicate window, an incomplete round, each missing control, repeats exceeding inputs and zero or empty interval counts. The updated dataset contains 94 windows and 44 aggregate rows across thirteen studies. The [offset trial](Squad-offsets.csv) compares different submission times within one continuous session and is separate from the paired studies.

## Earlier focused checks on `6595fb3`

The unmodified release test binary passed 29 capture, timing, quality, GPU and encoder checks. All three opt-in checks in those groups passed separately, covering D3D11 processing, independent cached heartbeats and synchronous window messages during shutdown.

```powershell
cargo test --locked --offline --release --bin kerwham -- capture:: live_video:: timing:: quality:: gpu:: encoder:: --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --ignored capture::retire::tests::synchronous_send_during_close_cannot_block_the_owner gpu::tests::cached_image_yields_independent_heartbeats gpu::tests::hardware_blit_uses_one_device --test-threads=1
cargo test --locked --offline --release --bin kerwham -- --exact live::m3_tests::f8::short_history --ignored --nocapture --test-threads=1
```

- **Replay.** Three 15-second F8 requests on the generated 2560 × 1440 window with silent game audio produced three independently decoded MP4s. The full-buffer sample averaged 59.97 inputs/s. During saves the rates were 58.55, 59.83 and 59.92. The session logged 2,995 inputs, zero capacity skips and zero static repeats. Publication took 7.02, 5.83 and 5.11 seconds with Squad still open. These exceed the separate save target.
- **Numbered control.** A temporary test bound only the generated [D3D11 source](../tools/motion.cpp) and ran the M0 path at the original zero interval and normal priority. The fixture left a 32-pixel strip visible. [MP4 verification](../tools/Verify-M0.ps1) and [frame ID comparison](../tools/M0-Motion.ps1) found 1,797 decoded frames in 30.000 s, zero decode errors or duplicates, equal PTS/DTS, an initial IDR, 30 IDRs, a 1.00105 s maximum IDR gap and successful seeks at 15 and 29 seconds. Two isolated missing IDs among 1,799 submissions (0.11%) matched two capacity skips. The longest step was 33.369 ms. This control checks the existing pipeline only. It cannot establish visual equivalence of the rejected candidates.
