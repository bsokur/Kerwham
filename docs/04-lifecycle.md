# State, threads and backpressure

One coordinator owns the session. The tray stays responsive while a separate worker writes one requested file. Active means Starting, Buffering or Ready.

## Recorder transitions

| From | Event | Next state and action |
| --- | --- | --- |
| Idle | Manual selection or unique match under the active game policy | Starting. Validate identity, audio, format, encoder and budget. Issue a new session ID. |
| Paused or Faulted | Explicit Resume or Retry | Starting. Revalidate the selected game and create a fresh session. |
| Starting | Pipeline ready | Buffering. Wait for codec configuration, an independent start and enabled audio. |
| Buffering | First playable range | Ready. Show retained duration and enable available saves. |
| Ready | Packet loss or timing gap | Buffering. Cancel unsealed requests, clear broken history and wait for a clean start. |
| Active | Confirmed unexpected game exit | Frozen if enabled with playable history. Stop every input, reject late callbacks and retain only complete media. Otherwise clear. |
| Active | Temporary desktop audio failure | Waiting for audio. Retire all inputs, discard unsealed requests and history, and keep the original selection. |
| Waiting for audio | All original audio devices available | Starting. Recheck the window and process identities and build fresh replay history. |
| Active, Waiting for audio or Frozen | Pause, lock, sleep or source change | Paused. Stop intake, invalidate the generation, cancel pending saves and release history. Require explicit resume. |
| Any | Quit | Stopping. Clear history, unregister hotkeys, retire callbacks, resolve jobs, join workers and release resources. |

Normal exit, ambiguous window loss and Frozen expiry cancel pending saves, clear history and return to Idle. Frozen defaults to 30 seconds. Video device loss, incompatible format or bad clocks clear capture and enter Faulted. Revoked approval clears history immediately.

## Handoff rules

The tray owns hotkeys. Enable F8 for playable video and F9 independently for complete playback audio, even while Buffering. Both share one writer. Reject duplicates with Busy. Sealed jobs may finish independently. Frozen saves use the last eligible cutoff.

- **GPU.** Start with three capture surfaces and four encoder textures. Drop incoming raw frames on exhaustion and preserve elapsed time.
- **Packets.** Charge queues of up to 32 video and 64 audio packets to the global byte cap. Overflow breaks continuity.
- **Control.** Bound the inbox to 16 commands. Prioritize stop and privacy events independently. Check session IDs on admission and dequeue. Release stale resources on their owning thread.

---

References · [S05](sources.md#s05) · [S13](sources.md#s13) · [S63](sources.md#s63) · [S64](sources.md#s64)
