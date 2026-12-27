# One owner per mutable resource

One coordinator mutates the replay index. One writer consumes each accepted save. One owner serializes access to the D3D11 immediate context. Document the thread or apartment that owns every native object.

## Locking and cancellation

1. **Avoid nested application locks.** Move the minimum data out of a critical section and release the guard before sending, waiting, joining, performing I/O, invoking native code or dropping objects that may call back. A future exception requires a documented total order and an inversion test.
2. **Keep stop independent.** A full command or packet queue must never prevent pause, invalidation or shutdown. Give each blocking operation a wake-up path. Join workers from an owner that they do not need to make progress.
3. **Treat poisoned state as suspect.** Recover only after validating or replacing the protected value. Do not use a poison flag as the sole safety check. Prefer message passing to sharing the entire mutable pipeline.
4. **Close admission first.** Invalidate the generation, detach subscriptions, reject new work and retire admitted operations. Check IDs when dequeuing. Release late packets, even if their state changes are ignored.

## Save races have a defined result

| Race | Outcome |
| --- | --- |
| Pause before sealing | Cancel the pending request. No new source data may enter the snapshot. |
| Pause after sealing | The original save may finish with immutable data from its own generation. Pause clears live history. |
| Cancel before publication starts | If the cancellation wins the serialized decision, clean up the job's own temporary file. No final name is created. |
| Cancel during the final move | Resolve the move first. Report its real result. A successful move is final and can never be undone by deleting the clip. |
| Shutdown while I/O is stuck | Signal cancellation and report a deadline breach. Keep resources alive until the OS releases them. Never terminate a thread by force. |

## Review evidence

Use barriers to pause each side of a race. Require bounded progress after release, at most one publication, exactly one terminal receipt per accepted job and all permits returned after quiescence. Replace timing sleeps with a controlled clock and explicit events.

---

References · [S33](sources.md#s33) · [S35](sources.md#s35) · [S44](sources.md#s44) · [S52](sources.md#s52)
