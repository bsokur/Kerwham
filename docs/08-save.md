# Save without interrupting play

F8 and F9 share one writer and one requested replay length of 15–300 seconds. Move from Idle to Pending, Sealed, Writing and Verifying. Issue exactly one terminal receipt. Any second press while occupied returns Busy.

## From key press to file

1. **Latch.** Acknowledge immediately. Pin immutable references within quota for the generation, requested tracks and cutoff H. Use the frozen end during crash grace. Never restart producers.
2. **Catch up.** Allow 500 ms off the capture path for required packets. Never wait for another keyframe. For live F8 on a verified static window, request a heartbeat to close the prior sample. Exclude frames starting at or after H. Reject gaps or revoked generations. For live F8 reject stale moving video tails over 250 ms. Frozen jobs cannot wait for fresh input.
3. **Seal.** Start F8 on a verified IDR up to two seconds before the requested boundary. Limit the final video duration to H. Preserve each enabled track's whole AAC packets inside the video interval. F9 copies only the default playback stream's complete AAC packets within the requested interval ending at H. It needs no video or IDR. Return Waiting for footage if any required stream is empty.
4. **Remux.** After checking storage, ask Windows to allocate the packet bytes for a new sibling temporary file. This leaves the file length at zero. If the volume declines, grow it normally. Use pinned FFmpeg libavformat on the writer thread. Supply length-prefixed H.264 samples with matching AVC configuration and raw AAC with per-track configuration. Rescale timestamps and durations to actual stream time bases. Interleave by decode time and batch writes in the existing 64 KiB buffer. Preserve offsets and labels without re-encoding.
5. **Verify.** Check the trailer, AVIO flush, operating system file sync and close. Reopen the same file exclusively and check its size, tracks, dispositions, labels and duration. Check interleaved audio and video in one sequential read. Decode every AAC track, apply the recording's video verification mode and check the seeks independently.
6. **Publish.** Serialize cancellation against publication. Move without replacement using MoveFileExW. Retry name collisions. Only then report Saved.

## Clip verification

Both F8 modes validate every video packet's boundaries, keyframe flags, timing, IDR spacing and total count. They also use fresh single-threaded decoders to seek and decode through the middle and end of the clip.

- **Fast** is the default. The sequential pass decodes every IDR. It can miss damage within a predicted frame outside the seek ranges.
- **Full** uses two frame threads for the sequential pass, drains delayed frames at end of file and checks every decoded frame. Both modes skip deblocking only during the sequential replay check. Neither changes the encoded video.

The recorder takes the setting at session start. A sealed writer keeps its mode through shutdown. F9 and the standalone capture probe retain their existing checks.

## Save timing

The recording keeps durations for its last and slowest successful saves. An explicit Diagnostics export shows milliseconds for setup, packet writing, trailer and close, disk sync, verification and publication. Overhead includes waiting for packets, starting the worker and collecting its receipt. Each value is rounded down independently. No per-packet timers or automatic log writes are needed.

## Safe failure

| Situation | Result |
| --- | --- |
| Missing packets or expired pending request | Release references and explain why no clip was created. |
| Storage, mux or verification failure | Report the failed stage. Remove only the job's temporary output. Keep recording when safe. |
| Interrupted shutdown | Recover only demonstrably owned, abandoned temporary files. Leave ambiguous files untouched. |

Keep packet ownership explicit until the muxer releases each reference. Bound interleaving and scratch memory. Never copy the entire replay. A successful rename cannot guarantee survival of sudden power loss.

---

References · [S06](sources.md#s06) · [S16](sources.md#s16) · [S17](sources.md#s17) · [S53](sources.md#s53) · [S54](sources.md#s54)
