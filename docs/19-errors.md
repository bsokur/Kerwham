# Make failures actionable

The user needs to know whether a clip exists, whether recording continues and what to do next. Preserve enough internal detail to diagnose the failure without collecting private media.

## Propagation rules

Use Option for an ordinary absence, such as no last clip. Use a typed Result when a caller needs a cause or recovery decision. A hotkey refusal is a normal command outcome. A failed file finalization is an error.

Propagate with the question-mark operator when the current layer cannot recover. Translate platform errors once at the adapter boundary. Preserve the cause through the standard Error source chain. Add safe operation context rather than flattening everything into one string. Format the user-facing message at the UI boundary.

| Category | Owner and recovery | Evidence |
| --- | --- | --- |
| Not ready or busy | Coordinator rejects the request. Continue capturing. Never queue a second save. | No new file or quota reservation. UI shows the actual reason. |
| Invalid settings | Settings adapter keeps the broken input intact and starts idle. | Field name and safe explanation. Never log raw input values. |
| Lost device or invalid clock | Session owner retires the generation. Offer Retry or explicit video-only mode for audio failure. | Safe stage, platform code and session sequence. No automatic source change. |
| Output unavailable | Writer reports which stage failed and releases the job. Preserve prior clips. | One failure receipt. No successful path, even if a temporary file exists. |
| Broken internal invariant | Stop the affected operation. Rebuild only from a known valid state. | Bounded diagnostic and regression case. Never continue on a damaged index. |

## Cleanup and panic policy

Call fallible close, flush and finalize explicitly. Preserve the primary error when cleanup also fails and record the secondary failure separately. Destructors release resources without panicking. They must never report success.

Disallow unwrap, expect and explicit panic in production paths. Check indexing, integer arithmetic, lengths and conversion boundaries independently. Use assertions for tested internal assumptions without depending on debug-only checks for safety.

> A worker failure produces one terminal outcome. A late completion cannot overwrite it or turn a failed write into a successful notification.

---

References · [S32](sources.md#s32) · [S33](sources.md#s33) · [S34](sources.md#s34)
