# Keep pixels on the GPU

Use Microsoft's Rust bindings to call Windows Graphics Capture, Direct3D 11 and Media Foundation. Prove the complete path on one adapter before abstracting across vendors.

## Capture and encode

1. **Bind the source.** Select a real game window. Associate it with its process, creation identity and capture item. Revalidate before starting. Only accept SDR and a supported source size. Never hook or inject into a game.
2. **Own each frame briefly.** Read the capture timestamp and valid ContentSize. Copy or convert the valid rectangle into an owned surface before releasing the captured frame. Do not map full frames into CPU memory in normal operation.
3. **Scale in hardware.** Use a D3D11 video processor or a measured GPU conversion path. Fit the source without stretching, clear unused pixels and convert to even-sized NV12. Verify SDR Rec.709 limited range with color bars.
4. **Find an encoder.** Enumerate a hardware H.264 transform on the same adapter using MFTEnum2 with the hardware flag and adapter identifier. Verify D3D11 input support and a working device manager. Wrap compatible surfaces as DXGI buffers.
5. **Negotiate and verify.** Request low latency, target bitrate, no B-frames and one-second keyframes. Inspect actual output. Reject reordered frames in the first implementation. Verify independent IDR frames at most two seconds apart.
6. **Respect encoder credits.** For asynchronous transforms, submit only on NeedInput and retrieve on HaveOutput. Return each owned texture only when the encoder releases it. Drain for shutdown or format transition, never on F8.

For a valid, visible static window, resubmit the last owned surface on a one-second heartbeat and request an IDR to advance time. Verify coverage. If the source is unavailable or clean starts stop, suspend readiness. Never extend a lost window with stale pixels.

## Device and source changes

| Condition | Required behavior |
| --- | --- |
| Hardware encoder absent or software chosen | Stay stopped. Name the missing capability and offer Retry. A lower preset still requires hardware encoding. |
| Resize with same source | Pause intake, discard stale surfaces, rebuild the pool and start fresh history. No stale borders or discarded pixels in output. |
| Minimized, HDR, protected or unavailable | Pause on detected unavailability and show the reason. An unchanged frame alone is insufficient evidence of protection. Never bypass capture restrictions. |

> A hardware setting is a request. Record the selected transform and inspect CPU readbacks, GPU activity and sample output before calling the hardware path validated.

---

References · [S01](sources.md#s01) · [S02](sources.md#s02) · [S03](sources.md#s03) · [S04](sources.md#s04) · [S05](sources.md#s05) · [S06](sources.md#s06)
