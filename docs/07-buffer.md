# A replay buffer with a hard limit

Keep compressed packets in time order. A video group begins with a verified H.264 IDR and matching parameter sets. Evict whole groups so every retained start remains playable.

<!-- visual:memory -->

## What the index retains

Maintain one live generation, a deque of closed groups, one open group and separate ordered audio tracks. Each packet carries a session, format, track, presentation and decode times, duration, independent-start flag and immutable byte handle. Seal configuration with each snapshot.

Limit unique packet records across queues, live history and saves to 65,536. At 60 fps with three 48 kHz AAC tracks of 1,024 samples per packet, 302 seconds require about 60,589 records. Bound the single snapshot list to 65,536 shared handles. Count metadata separately. A long writer stall can exhaust either limit.

## Eviction order

1. **Time.** Retain audio for the shared 15–300 second target, even before video starts. Measure the video boundary from the latest complete end shared by video and all required audio tracks. Keep the latest verified start at or before that boundary and its matching audio. Recheck when audio catches up. A stalled audio track cannot extend retention beyond two extra seconds relative to the video clock. During warm-up keep the earliest playable start.
2. **Capacity.** Reserve before copying. Enforce 176 MiB across live, queued and save-pinned bytes. Charge each allocation's capacity once until its final owner releases it. Frozen history, F8 and F9 share handles. Release writer references promptly. Reclaim audio before the earliest playable group first, then evict whole groups with their audio to meet either cap. Report the shorter interval.
3. **Pressure.** Cancel a stalled writer when pinned bytes prevent admission. Never wait for disk or credit unreleased permits. If admission still fails, invalidate the broken interval and resume at a verified independent start with aligned audio. Surface the gap.

## Example

At F8 time 183.4 s, a 120 s request starts at 63.4 s. Given starts at 63 and 64 s, prefer 63 s. End at the cutoff, giving about 120.4 s. If pressure removed the earlier group, start at 64 s and report 119.4 s.

> Show estimated coverage before capture and actual playable seconds during capture. A memory limit takes priority over the requested duration.

---

References · [S06](sources.md#s06) · [S09](sources.md#s09) · [S53](sources.md#s53)
