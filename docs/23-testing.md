# Test sequences, failures and races

A two-minute replay can fail after thousands of successful packets. Test entire command sequences and compare the final file with the promised interval. Keep development tools outside the recorder's runtime dependency graph.

## Use the cheapest useful test

| Layer | Workload | Required observation |
| --- | --- | --- |
| Unit | Empty history, an exact cutoff, overflow, a new codec configuration and a late packet. | Stable typed outcomes. No zero-length frames, arithmetic surprises or stale state. |
| Property | Generate sequences of admission, eviction, save, writer delay, cancellation and reset. Compare to a deliberately simple model. | Quota holds after each step. Sealed payloads remain immutable and decodable. Each receipt belongs to one job. |
| Concurrency | Pause callbacks at admission and revocation, or a writer immediately before and after publication. Fill every queue and issue Stop. | No deadlock, duplicate release, stale append, lost cancellation or double publication. |
| Fuzz | Feed bounded synthetic settings, packet descriptors and edit intervals to pure validation routines. Vary lengths, empty input and extreme values. | Valid result or typed rejection within limits. No panic, runaway allocation, hang or invalid accepted range. |
| Integration | Decode a marked Windows recording and the exported derivatives. Test real devices and injected I/O failures separately. | Audio markers, sample order, file safety, sync and performance meet the relevant T01 to T20 cases. |

## Run and retain evidence

Begin with fixed examples. Add deterministic generated traces in M1, using a small test-only library such as Proptest if useful. Keep the failing seed, minimized synthetic input and a named regression case. Run saved failures on each relevant change.

Use explicit synchronization barriers and a fake clock for race tests. If custom synchronization becomes necessary, model only that small protocol with Loom primitives and fake native resources. A model cannot establish the behavior of a Windows driver.

Run longer fuzz trials on a separate pinned development toolchain with time, input-size and memory bounds. Keep the production compiler stable. Include minimized failures in normal regression tests. Never upload recorded gameplay, personal settings or crash dumps.

> The acceptance register separates a failed test, a skipped device check and a measurement with too much variation. Only a reproducible pass counts.

---

References · [S41](sources.md#s41) · [S43](sources.md#s43) · [S44](sources.md#s44) · [S45](sources.md#s45)
