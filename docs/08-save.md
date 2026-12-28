# Save without interrupting play

F8 and F9 share one writer and one requested replay length of 15–300 seconds. Move from Idle to Pending, Sealed, Writing and Verifying. Issue exactly one terminal receipt. Any second press while occupied returns Busy.

## From key press to file

1. **Latch.** Acknowledge immediately. Pin immutable references within quota for the generation, requested tracks and cutoff H. Use the frozen end during crash grace. Never restart producers.
2. **Catch up.** Allow 500 ms off the capture path for required packets. Never wait for another keyframe. For live F8 on a verified static window, request a heartbeat to close the prior sample. Exclude frames starting at or after H. Reject gaps or revoked generations. For live F8 reject stale moving video tails over 250 ms. Frozen jobs cannot wait for fresh input.
3. **Seal.** Start F8 on a verified IDR up to two seconds before the requested boundary. Limit the final video duration to H. Preserve each enabled track's whole AAC packets inside the video interval. F9 copies only the default playback stream's complete AAC packets within the requested interval ending at H. It needs no video or IDR. Return Waiting for footage if any required stream is empty.
4. **Remux.** Use pinned FFmpeg libavformat on the writer thread. Supply length-prefixed H.264 samples with matching AVC configuration and raw AAC with per-track configuration. After writing the header, rescale timestamps and durations to actual stream time bases. Interleave by decode time. Preserve offsets and labels without re-encoding.
5. **Publish.** Write a unique sibling temporary file. Check trailer, flush and close. Reopen and verify tracks, dispositions, labels and duration. Serialize cancellation against publication. Move without replacement using MoveFileExW. Retry name collisions. Only then report Saved.

## Safe failure

| Situation | Result |
| --- | --- |
| Missing packets or expired pending request | Release references and explain why no clip was created. |
| Storage, mux or verification failure | Report the failed stage. Remove only the job's temporary output. Keep recording when safe. |
| Interrupted shutdown | Recover only demonstrably owned, abandoned temporary files. Leave ambiguous files untouched. |

Keep packet ownership explicit until the muxer releases each reference. Bound interleaving and scratch memory. Never copy the entire replay. A successful rename cannot guarantee survival of sudden power loss.

---

References · [S06](sources.md#s06) · [S16](sources.md#s16) · [S17](sources.md#s17) · [S53](sources.md#s53) · [S54](sources.md#s54)
