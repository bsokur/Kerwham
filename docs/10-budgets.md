# Define lightweight in numbers

Standard is the acceptance workload. The reference tests use one game track. All estimates and targets await Windows testing.

| Preset | Video | Audio | Payload for 120 s |
| --- | --- | --- | --- |
| Standard | 1080p60 at 10 Mb/s | AAC 128 kb/s | 151.92 MB / 144.88 MiB |
| Economy | 720p30 at 4 Mb/s | AAC 128 kb/s | 61.92 MB / 59.05 MiB |

The table uses full-size sources. Live replay fits the source within the selected ceiling, preserving its shape without enlarging it. Native keeps the window dimensions up to 3840 × 2160. Use even output dimensions for NV12. Limit source textures to 5,120 pixels per side and 8,847,360 pixels total before allocation.

Auto selects a target once per recording generation. At 720p, 1080p, 1440p and 4K, the targets in Mb/s are 4, 6, 12 and 30 at 30 fps, or 6, 10, 18 and 45 at 60 fps. Interpolate linearly by pixel count from zero through these points, rounding to the nearest whole Mb/s with a minimum of 1. A manual target of 1–60 Mb/s stays fixed across rate changes.

Estimate the 15–300 second request using the maximum output before selection and the resolved target during capture. Estimate bytes using total bit rate × seconds ÷ 8, including 128 kb/s per original source and 160 kb/s when a playback mix is present. Standard with five originals and a playback mix requires 162 MB for two minutes before overhead. Also estimate the packet limit at one packet per video frame and 46.875 packets per second per AAC stream.

The hard 176 MiB cap leaves 31.12 MiB above Standard for keyframe alignment, variation and pinned bytes. At 20 Mb/s with three tracks, estimate 72.4 seconds before overhead. Warn before applying a longer request and show actual coverage.

## What must be measured

| Scope | Proposed threshold | Measurement |
| --- | --- | --- |
| Idle after release | Below 25 MB and 0.1% CPU | p95 private working set and mean CPU over 60 s. Release capture resources. |
| Standard steady state | Below 250 MB and 2% CPU | p95 combined private working set and mean CPU share including helpers. |
| Game impact | Below 3% FPS loss and at most 5% p99 frame-time increase | Median paired changes against game alone, buffer full. |
| GPU usage | Investigate above 200 MB dedicated | Measure p95 and peak, shared memory and GPU engines. Flag integrated GPUs. |
| Save | p95 acknowledgment within 100 ms and publication within 3 s | 30 saves on a named local SSD. Track peaks separately. |
| Output health | At most 50 ms A/V skew and 250 ms tail lag | Decode marked motion. Verify cadence, all tracks and zero corruption. |

MB is decimal, MiB binary. Never exceed storage limits, grow queues indefinitely, spill replay to disk, send telemetry or use software video encoding during capture.

---

References · [S19](sources.md#s19) · [S20](sources.md#s20) · [S21](sources.md#s21)
