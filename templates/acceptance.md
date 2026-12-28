# Kerwham acceptance register

Duplicate for each candidate. Record the commit, package digest, test machine aliases and date. Replace Pending with Pass, Fail, Blocked or Inconclusive. Every pass requires a reproducible observation. See [requirements](../docs/02-requirements.md) and [test definitions](../docs/13-verification.md). Also check [workflow requirements](../docs/30-workflows.md) and [their test cases](../docs/32-workflow-tests.md).

| Requirement | Case | Must be complete by | Status | Evidence or defect |
| --- | --- | --- | --- | --- |
| R01 | T01 | M4 | Pending | |
| R02 | T02 | M2 | Pending | |
| R03 | T03 | M2 | Pending | |
| R04 | T04 | M2 | Pending | |
| R05 | T05 | M3 | Pending | |
| R06 | T06 | M3 | Pending | |
| R07 | T07 | M3 | Pending | |
| R08 | T08 | M4 | Pending | |
| R09 | T09 | M4 | Pending | |
| R10 | T10 | M3 | Pending | |
| R11 | T11 | M3 | Pending | |
| R12 | T12 | M2 | Pending | |
| R13 | T13 | M2 | Pending | |
| R14 | T14 | M2 | Pending | |
| R15 | T15 | M3 | Pending | |
| R16 | T16 | M4 | Pending | |
| R17 | T17 | M4 | Pending | |
| R18 | T18 | M3 | Pending | |
| R19 | T19 | M3 | Pending | |
| R20 | T20 | M5 | Pending | |

## Reusable deterministic test cases

All times are relative to a synthetic session origin. Give every packet a track ID, generation and known frame index. Use half-open intervals [start, end). The origin is shared. Fixtures contain no personal data.

| Case | Given | Expected |
| --- | --- | --- |
| First keyframe | No verified IDR or no matching SPS/PPS | Return Waiting for footage. No output. |
| Short history | IDR at 2 s and H at 20 s, continuous valid packets | Around 18 s, clearly labeled as shorter than requested. |
| Boundary | IDRs each second, H at 130 s | Start at 10 s. Exclude the frame at 130 s. |
| Between starts | IDRs each second, H at 183.4 s | Start at 63 s. Last frame begins before 183.4 s. No future samples. |
| Tiny quota | Three 8-unit groups, each starting at an IDR, quota 17 units | Evict the first complete group. Keep the last two. Never exceed 17 charged units. |
| Pinned quota | Two 8-unit groups pinned, quota 17, writer stalled, arrival of another 8 | Never allocate beyond the quota. Request cancellation. If no space returns, report lost continuity and rebuild from the next valid start. |
| Old callback | Session 9 ended, session 10 active, late packets from 9 | Reject stale input, release it and leave session 10's contents unchanged. |
| Silence and static | Selected visible non-minimized window remains static with valid digital silence for 3 minutes | Verify heartbeat, playable tail and legal start, or report explicit unavailability if the platform fails the capability test. |
| Audio edge | Audio frame crosses in-point, next frame starts 9 ms later | Drop the crossing frame, preserve the 9 ms offset. No complete packet for a required source prevents successful publication. |
| Export canaries | Flash and click markers before and after effective selection, a distinct marker inside | No outside markers in decoded output. The inside marker stays. Muting all yields zero audio streams. |

## Additional deterministic examples

| Scenario | Controlled condition | Expected observation |
| --- | --- | --- |
| F9 during warm-up | At 8 seconds of audio with no usable video start, select Discord | File contains only complete Discord audio for the available span. F8 remains unavailable. |
| Crash while saving | F8 sealed before a crash. F9 retried after writer completion but before the 30 s deadline | First job finishes. F9 uses its original frozen track cutoff. Expiry remains unchanged. |
| Privacy race | Trigger Pause or lock with 12 seconds remaining, then send a late callback and hotkey | Frozen data is cleared immediately. No new successful save or automatic restart. |
| Muxing matrix | Game, microphone and Discord in all combinations, with and without Discord in the F8 mix | Zero to three independent tracks. Mark only Playback Mix as default when present, otherwise the first recorded source. Verify every marker separately. |
| Folder pressure | Two processes request 80 MB each with only 100 MB unreserved | Admit at most one reservation. Never remove existing files to make space. |
| Adaptive boundary | Exactly 5 percent capacity skips, then over 5 percent for two full windows | First case does not change rate. Sustained overload gives one notification. Only consent permits a new 30 fps generation. |
| Edit boundary | Distinct images and tones around both sides of a middle cut | Verify fast boundaries against the adjusted selection. Precise mode contains only requested frames and sound. |
| Long replay | 300 s, 20 Mb/s and three audio streams | Estimate about 72.4 s before overhead. Confirm the measured shorter span and cap. |

## Feedback checks for T11 and T16

Apply [the Kerwham voice guide](../BRAND.md) once the tray and gallery exist. Confirm the status is understandable with icons and sound disabled. Test buffering, restricted permissions, a blocked save, both successful shortcuts and a failed gallery scan. Capture must never appear idle during buffering. Confirm that only a successful empty scan shows the empty-gallery headline.

## Verification measurements

For a controlled high-motion source, stamp each rendered frame with a monotonic ID and log submission times. Measure actual eligible frames against decoded unique IDs, excluding intentional cadence reduction. Target at most 1% unexplained loss and no unexplained gap over 100 ms under the standard load. Report mismatched source cadence as inconclusive. Under intentional overload, require bounded recovery and a user-visible degraded state.

For T07 take one-second samples throughout a two-hour run. Compare medians of private commit, resident bytes, outstanding textures and handle counts in the first and final five-minute windows after warm-up. Investigate growth over 10 MB, rising handle counts or repeated upward steps after ten source resets. A flat resident set does not excuse growing private commit. Require all application-owned permits back after stop.

## Rust quality evidence

Record Pass, Fail, Pending or N/A with a reason and a link to evidence. See [policy checks](quality-gates.md) and [runtime evidence](rust-evidence.md).

| When | Additional verification | Status |
| --- | --- | --- |
| M0 | Applicable Q02 to Q08, clean build inputs, error recovery, native ownership and shutdown | Pending |
| M0b | [Three-track mux proof](multitrack-proof.md), player selection and offsets | Pending |
| M1 | Q01 core ban, generated traces, retention under pressure and library doctests when present | Pending |
| M2 | Native races at registration and teardown, full queues, mixed generations and a stalled writer | Pending |
| M3 | Bounded synthetic settings trials, both optimized profile runs and unchanged clip quality | Pending |
| M4 | Interval validation and cancellation on both sides of publication | Pending |
| M5 | Locked rebuild, audit evidence, helper provenance, hardware report and release disposition | Pending |

## Candidate disposition

List any unsupported configurations, waivers for performance goals, reproduction steps, fix owner and the ship or hold decision. User privacy, file safety and decodability are blocking.
