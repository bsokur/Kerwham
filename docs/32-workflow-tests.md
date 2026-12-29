# Verify the new workflows

Run these cases alongside T01 to T10. Keep configuration, source identities, controlled event order and the observed result in the local evidence record. Share only anonymized results.

| Case | Exercise | Passing observation |
| --- | --- | --- |
| T11 | Exercise each mode with sign-in on and off. Test an old profile, approvals, ambiguous windows, renamed copies, PID reuse, first launch, exit, relaunch, minimize, restore, pause, revocation, exclusion, replacement and blocked writes. | Verify the selected mode and a unique match at handoff. Exclusions win in both modes. After minimize, only the original foreground game may restart with fresh history. Pause cancels restart. A clean detected-game exit allows a different game. No duplicate tray process. |
| T12 | Exercise all eight original combinations and both Discord mix choices. Add two app markers with different levels, a sparse second slot and a muted mix. Reopen saved 0%, 100% and 200% levels. Boost asymmetric stereo and simultaneous full-scale inputs. Restore, revoke and replace an app. Change an endpoint and overlap two process trees. Test output and microphone markers separately and together, switch modes and revoke the output. Let Chrome join and leave during recording. Check app capacity, a late assignment during a save and independent app exports. | Count, label, default, timing and isolation match. Only requested signals occur in the mix. Limit both channels together without wraparound. Originals retain their levels. Refuse overlap and fallback. Video-only files contain no audio. |
| T13 | Exercise both shortcuts across all three audio modes. Test one and several sources, exclusions, boosts, silence, reserved app slots, warm-up before video, busy saves and history beyond 15 s. | F9 contains one stereo AAC stream and no video. Compare its AAC payload with F8 playback over identical whole packets. Check levels, peak protection and actual duration against the shared target. Disabled or busy requests never create a file. |
| T14 | Simulate crash, normal exit, unconfirmed loss, timeout, restart, lock, pause and late events. Try 0, 30 and 60 s. | No new bytes enter Frozen. Expiry never extends. Previously sealed saves keep only their original bytes. |
| T15 | Exercise presets, duration extremes and unsupported custom combinations. | Estimate matches the formula. The real window and any shortening are shown. No silent setting changes. |
| T16 | Scroll, sort, delete, race a save with export at quota, then close. | Bounded work, stable item identity, explicit deletion, no overflow or remaining helper. Success text and optional sound only after publication. Distinguish failed and empty scans. |
| T17 | Edit around markers, join ranges and export each format. | Selected streams only. No hidden pre-roll. Preview matches the decoded file within documented sample or frame precision. |
| T18 | Exhaust capacity with and without rate permission. Remove hardware. | Count skips and gaps, honor consent and verify recovery. No CPU capture fallback. |
| T19 | Open and close diagnostics. Replay baseline results with one signal above its threshold. | Detailed sampling stops. Redacted output only. Investigate repeatable changes and label noisy data inconclusive. |
| T20 | Conduct an offline release rehearsal on a clean machine. | Reproducible inputs, approved material, no private data, no published artifacts and a working rollback. |

---

References · [S07](sources.md#s07) · [S09](sources.md#s09) · [S15](sources.md#s15) · [S21](sources.md#s21) · [S53](sources.md#s53) · [S55](sources.md#s55)
