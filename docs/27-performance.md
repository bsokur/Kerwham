# Keep recording under pressure

Preserve source privacy, decodability and game responsiveness under load. Explain changes in quality or history.

## Responses to pressure

| Signal | Immediate action | Recovery |
| --- | --- | --- |
| Bytes or packet slots low | Evict complete old groups. Show playable seconds and limiting resource. | Refill naturally. Never duplicate a snapshot or spill to disk. |
| No raw texture available | Skip that input before encoding. Count the skip and preserve source timestamps. | Resume on the next usable frame. Losing an encoded dependency requires rebuilding from a verified start. |
| Sustained encoder pressure | Notify once when capacity skips exceed 5% of eligible frames in two consecutive five-second windows. Exclude deliberate pacing drops. | At 60 fps offer 30 fps. Switch automatically only with prior consent. |
| Hardware path unavailable | Stop intake and explain the failed capability. | Offer explicit hardware retry. Never enable software video encoding for capture. |

Switching from 60 to 30 fps starts a new generation. Explain the history reset before opt-in, keep sealed jobs independent and display the active rate. Preserve source, audio, resolution and bitrate. Reducing fps alone cannot guarantee longer history. Restore 60 fps only on user action.

## Diagnostics on demand

Update fixed counters on existing events. When diagnostics open, refresh at most once per second. Show process CPU and RAM, GPU encoder, effective fps and bitrate, audio skew by track, queue peaks, pinned and total buffer bytes, skipped frames, actual and estimated seconds, and save times. Label unavailable counters. Stop sampling on close. Avoid continuous profiling, per-frame logs and background process polling. Export only redacted data on request.

## Regression review

Compare against the last accepted release on the same machine. Investigate increases of 10 MB p95 private RAM, 0.3 CPU percentage points, 20 MB p95 dedicated GPU memory, 100 ms median startup or 200 ms p95 save publication. Track shared GPU bytes separately. Measure startup from launch to usable tray and publication from accepted hotkey to final file.

Repeat matched trials when noise overlaps a threshold. Mark unresolved results inconclusive. Investigate regressions inside absolute budgets and retain evidence.

Use [Test-M3Regression.ps1](../tools/Test-M3Regression.ps1) with `-SelfTest` to check each review trigger. Pass the rows from [Measure-M2.ps1](../tools/Measure-M2.ps1) with `-Trace $rows` to compare the common recorder workload. This fixture measures process private bytes, console startup and receipt times. Tray readiness, private working set and in-game performance require separate measurements.

---

References · [S19](sources.md#s19) · [S20](sources.md#s20) · [S21](sources.md#s21) · [S48](sources.md#s48)
