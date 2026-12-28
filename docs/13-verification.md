# Core acceptance suite

Use portable tests to check invariants, Windows tests to check devices and full decoding to verify the player's file. The additional workflows have their own evidence in chapter 32.

| Case | Exercise | Evidence required |
| --- | --- | --- |
| T01 | Start twice on a fresh profile. Leave idle, then close the gallery and editor. | One recorder, no live media allocations, capture, editor process or export helper. Check idle metrics. |
| T02 | Put distinct markers in the game, microphone, Discord and an unapproved app. Change focus and lose a device. | The right image and isolated audio appear. Individual apps excludes outside apps. In Automatic tracks, verify Chrome joins separately, starts with silence, stops without clearing replay and never appears on the game track. With consent, verify All system audio includes another process on the chosen output and retains the microphone separately. Never substitute another endpoint or process. |
| T03 | Try both shortcuts at warm-up, exact and partial boundaries, 15 s and 300 s requests, wraparound and a static, silent window. | A reference model agrees with selected packets. Verify the F8 independent start, F9 whole AAC boundaries, ordered timestamps, reported duration and tail. |
| T04 | Hold each shortcut, use conflicting bindings, press F9 during F8 and run 100 randomized sequential requests. | One job per accepted press, visible refusal when busy, no producer restart or false success. Time acknowledgments. |
| T05 | Decode all outputs. Force disk full, access denial, name collisions, a muxer error and shutdown before the move. | Verify stream IDs, sync, file boundaries and unchanged earlier hashes. Only successfully published jobs receive a new final name. |
| T06 | Pause, lock, sleep, switch sources, close normally, reset the device and deliver late callbacks. | No history crosses sessions. The crash exception follows T14. Explicit privacy stops outrank frozen history. |
| T07 | Stall the writer and encoder, burst large packets, exhaust slots and soak for two hours. | Enforce all quotas, bound working sets and report degradation. Trace release after stalls and stop. |
| T08 | Trim at markers, remove a middle section, mute all, cancel and reopen. | Decoded copy matches the preview. No markers outside the selection, no sound streams when muted and no changed original. |
| T09 | Extract at a boundary, without an audio stream and during interruption. | Correct chosen audio only. Check first and last markers, original hash and cleanup. |
| T10 | Migrate settings, corrupt a field, use Unicode paths, run offline and quit during a save. | Safe defaults, explicit errors, no orphan operations or network activity. |

Keep a redacted manifest and reproduction seed for each failure.

---

References · [S06](sources.md#s06) · [S08](sources.md#s08) · [S09](sources.md#s09) · [S11](sources.md#s11)
