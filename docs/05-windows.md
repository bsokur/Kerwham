# Keep pixels on the GPU

Use Microsoft's Rust bindings to call Windows Graphics Capture, Direct3D 11 and Media Foundation. Prove the complete path on one adapter before abstracting across vendors.

## Capture and encode

1. **Bind the source.** Select a real game window. Associate it with its process, creation identity and capture item. Revalidate before starting. Only accept SDR and a supported source size. Never hook or inject into a game.
2. **Own each frame briefly.** Read the capture timestamp and valid ContentSize. Copy or convert the valid rectangle into an owned surface before releasing the captured frame. Do not map full frames into CPU memory in normal operation.
3. **Scale in hardware.** Use a D3D11 video processor or a measured GPU conversion path. Fit the source without stretching, clear unused pixels and convert to even-sized NV12. Verify SDR Rec.709 limited range with color bars.
4. **Find an encoder.** By default, enumerate a Media Foundation hardware H.264 transform on the same adapter using MFTEnum2 with the hardware flag and adapter identifier. Verify D3D11 input support and a working device manager. Wrap compatible surfaces as DXGI buffers.
5. **Negotiate and verify.** Request low latency, target bitrate, no B-frames and one-second keyframes. Inspect actual output. Reject reordered frames in the first implementation. Verify independent IDR frames at most two seconds apart.
6. **Respect encoder credits.** For asynchronous transforms, submit only on NeedInput and retrieve on HaveOutput. Return each owned texture only when the encoder releases it. Drain for shutdown or format transition, never on F8.

For a valid, visible static window, resubmit the last owned surface on a one-second heartbeat and request an IDR to advance time. Verify coverage. If the source is unavailable or clean starts stop, suspend readiness. Never extend a lost window with stale pixels.

## Display GPU for live replay

**Advanced → Use display GPU** opts into a driver-specific alternative under [D03](../DECISIONS.md). On the tested integrated AMD GPU, the Media Foundation transform accepted three inputs and timed out. The display path uses hardware H.264 Main through D3D12, with the pinned FFmpeg 9.1 `h264_d3d12va` encoder for general profiles. High failed full decoding on both tested AMD GPUs. Verify decoded motion on each new driver.

WGC and D3D11 conversion use the adapter driving the selected window’s SDR output. The D3D12 device must match its adapter LUID. A failure stops capture. Turn the option off to retry with Media Foundation.

For an eligible update, convert directly from an exact-size [compatible WGC texture](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11videodevice-createvideoprocessorinputview) into a free NV12 slot. Release the temporary input view and close the WGC frame before waiting. At 60 fps, schedule submission four milliseconds after the source timestamp. Preserve the timestamp itself and skip the wait when late. A new static heartbeat can only reacquire the slot holding that image after both ownership checks pass. Paced frames, unavailable slots and incompatible input views use the existing owned BGRA cache. Stale timestamps never replace either image.

The capture thread owns three shared NV12 inputs and leases one at a time. Each slot has a shared fence. Temporary NT handles close after import. D3D11 signals after conversion and flushes. [FFmpeg waits on that fence and signals it after encoding](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavcodec/d3d12va_encode.c#L608-L622). Reuse requires both fence completion and a writable frame. [Encoder reference surfaces](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavcodec/d3d12va_encode.c#L1571-L1583) consume additional GPU memory.

The lease keeps the native owner alive. Close the codec before releasing the input frames. [FFmpeg releases each frame’s texture, fence and event](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavutil/hwcontext_d3d12va.c#L207-L218). Kerwham installs the [device release callback](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavutil/hwcontext_d3d12va.c#L603-L664) because it supplies the device. A stalled driver can delay capture or shutdown indefinitely during [FFmpeg’s GPU wait](https://github.com/FFmpeg/FFmpeg/blob/n9.1/libavcodec/d3d12va_encode.c#L122-L149).

For the integrated Radeon `1002:1638` at exactly 1920 × 1080, 60 fps and 10 Mb/s, Kerwham first checks [hardware support](../src/encoder/avc_config.h) for Main level 4.2, CABAC, one reference, CBR with a one-second VBV and a full-frame slice. The [parameter sets](../src/encoder/avc_headers.h) describe this fixed profile, crop eight rows from the coded height and mark limited Rec.709. An unsupported interface or configuration at open keeps the FFmpeg path on the same GPU. Other profiles use that path directly. Errors after submission stop the session. No software encoder is selected.

The [two-picture path](../src/encoder/compact.h) shares the FFmpeg device, frames and D3D11 fence protocol. Its D3D12 queue waits for conversion, reads the previous picture and writes the other slice of one NV12 array. Both planes transition back to the common state. A successful submit retains a reference to the input fence and its completion value. Poll returns no packet while the GPU is busy. Only an exact match permits mapping metadata and compressed bytes. Device removal stops capture.

The capture thread reads the backend type once when opening the encoder. In the two-picture path, every successful submission adds one pending timestamp and every validated packet consumes one. With no pending input during encoding, Rust can return an empty poll locally. Draining still polls native code for EOF. The native submit guard independently rejects reuse while a fence is outstanding. The command list batches eight transitions before encoding, changes the metadata buffer from write to read before resolving it, then restores all eight resources or subresources to common. Barrier descriptors live on the command-recording stack. The resource owners and GPU completion rules stay the same.

One encoded result can be pending. The capture thread can prepare the next picture using an available slot while that result is pending. It must poll and copy the old result before submitting again or resetting the allocator. An early frame uses a single submission deadline with waits capped at eight milliseconds. A deferred picture keeps its original PTS. Static heartbeats wait for their original slot. Allocate the BGRA texture and reusable view together on the first fallback copy. A later failure to allocate them stops capture.

Drain returns the last packet before end of stream. Cancellation may leave a GPU submission outstanding. The native owner waits for completion or device removal before releasing the command resources, then releases the input pool. A wedged driver can delay shutdown. See [cadence and frame times](../evidence/Squad.md#recording-cadence-and-game-frame-times) and the [original memory test](../evidence/Squad.md#display-encoder-memory).

## Device and source changes

| Condition | Required behavior |
| --- | --- |
| Hardware encoder absent or software chosen | Stay stopped. Name the missing capability and offer Retry. A lower preset still requires hardware encoding. |
| Resize with same source | Pause intake, discard stale surfaces, rebuild the pool and start fresh history. No stale borders or discarded pixels in output. |
| Minimized, HDR, protected or unavailable | Pause on detected unavailability and show the reason. An unchanged frame alone is insufficient evidence of protection. Never bypass capture restrictions. |

> A hardware setting is a request. Record the selected transform and inspect CPU readbacks, GPU activity and sample output before calling the hardware path validated.

---

References · [S01](sources.md#s01) · [S02](sources.md#s02) · [S03](sources.md#s03) · [S04](sources.md#s04) · [S05](sources.md#s05) · [S06](sources.md#s06)
