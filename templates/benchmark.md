# Kerwham benchmark and compatibility record

Copy this template for one build, machine and profile. Follow chapter 14. All fields are blank by design. No Windows results have been collected.

## Identification

- Date, reviewer, commit and optimized build digest
- Windows build, CPU, logical processors, RAM, GPU, driver, storage and power mode
- Capture source and mode, synthetic fixture revision, game, scene and graphics settings
- Requested and observed resolution, codec, bitrate, frame rate, replay length, audio, encoder transform, graphics adapter and process list
- Recorder versions, PresentMon version and options, game swap chain, counter API, units and sample cadence
- Known mismatches, overlays, background workload, available disk, baseline stability and diagnostics state. Keep detailed diagnostics and adaptive reductions off during official comparisons.

## Raw passes

A means game only, B means Kerwham and C means Medal. Warm up for at least 130 seconds, then measure 180 seconds per pass. For longer replays, extend warm-up until retention stabilizes. Keep separate raw traces. Use decimal MB for the working set and record GPU counters separately.

| Round | App | FPS | p99 ms | CPU % | Core-ms/s | p95 private MB | Peak MB | Commit MB | Trace |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | A | | | | | | | | |
| 1 | B | | | | | | | | |
| 1 | C | | | | | | | | |
| 2 | B | | | | | | | | |
| 2 | C | | | | | | | | |
| 2 | A | | | | | | | | |
| 3 | C | | | | | | | | |
| 3 | A | | | | | | | | |
| 3 | B | | | | | | | | |

Use the Rust evidence template for changes in packet storage, dynamic dispatch, thread handoffs or GPU transfer paths. Record the instrumentation overhead separately.

## Additional trials and result

| Trial | Record |
| --- | --- |
| M0 hardware probe | Independent starts and maximum gap, B-frames, duration, adapter identity match, input and output counts, maximum texture occupancy, startup failure result and decoder report. |
| Startup | Launch to usable tray. Record cold and warm medians separately over at least five launches each. Also report selection to first usable clip. |
| Idle | 60-second CPU mean, p95 and peak private resident MB, processes, loaded helpers and reserved replay bytes. |
| Standard or economy | Median and range of paired FPS losses and paired p99 increases. Report each pass against the CPU and RAM goals. Record GPU engine activity, dedicated and shared GPU memory, disk writes, peak queued bytes and history coverage. |
| Save under load | 30 accepted F8 saves, plus separate F9 trials during recording and Frozen. Record p95 response and publication time, p99 game time during saves, memory peaks, actual duration and tail lag. Report any rejected press separately. |
| Three audio tracks | Repeat Standard with game, microphone and selected Discord. Verify three independently labeled marker tracks, offset, timing and CPU. Stress F8 during eviction. Record pinned bytes, unique payload peak, handle count and coverage before and after. |
| Custom limits | Test both resolutions, both rates, 1 and 20 Mb/s, 15 and 300 seconds, audio off and all tracks. Include 300 seconds at 1 Mb/s and 60 fps to stress slots. Include 300 seconds at 20 Mb/s to force shortened history. |
| Shared save | Delay the writer, then stall it across a generation change. Record enqueue, live and pinned ownership, rejection, cancellation and actual final release. No double charge or full replay copy. Verify 176 MiB and 65,536 packet ceilings. |
| Pressure | Record eligible and capacity-skipped inputs per five-second interval. Test below and above the threshold, opt-in off and on, 60 to 30 transition, history reset and explicit recovery. No software fallback. |
| Diagnostics | Compare sampling closed, open and closed again. Verify refresh stops, no background detailed polling, bounded counters, redacted export and no hidden transfer. |
| Quality | Decoded duration, cadence, first frame, missing IDs, A/V deltas, mute and stream counts, hardware retries and causes. |
| Editor | Open, seek and export while capture continues. Close and verify every helper exits. Report peak CPU and memory separately. |
| Two-hour soak | Initial and final five-minute medians after warm-up, memory trend, queue high water, handle count and ten stop/restart cycles. |

**Disposition** · Pass, fail or inconclusive for each goal. Use medians only for paired game effects. Report each run for app CPU and memory. For p95 and p99 use nearest-rank percentiles after sorting, rank rounded upward. CPU core-ms/s equals 1,000 times total processor seconds divided by elapsed seconds.

**Next action** · List the largest verified cost, one change to test and the result that would justify keeping it. Avoid comparing unmatched settings or mixing vendor claims into measured results.

## Retention and regression review

Estimate payload bytes as seconds × (video bits per second + 128,000 × enabled tracks) ÷ 8. Record requested seconds, rate-based estimate, smallest and typical playable seconds after warm-up, exported duration, actual bitrate and shortening reason. Record shared handles separately from unique packet capacity. Recheck a full duration promise against actual decoded coverage.

Compare a matched baseline release and candidate with the same workload, CPU model, graphics adapter and driver. Use the same three-round rotation with C assigned to the baseline release in a **separate** comparison. Record absolute totals and paired differences. Keep every failed launch or save visible.

| Investigation trigger | Baseline | Candidate | Delta and spread | Reproduction and disposition |
| --- | --- | --- | --- | --- |
| p95 private working set +10 MB | | | | |
| Mean CPU +0.3 percentage points | | | | |
| p95 dedicated GPU memory +20 MB, shared reported separately | | | | |
| Median launch to usable tray +100 ms | | | | |
| p95 hotkey to published clip +200 ms | | | | |

Repeat noisy results and mark unresolved comparisons inconclusive. Record the reason, mitigation, retest and reviewer for reproducible changes. Passing absolute budgets does not close a regression investigation.
