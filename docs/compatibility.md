# Windows compatibility

Kerwham targets **Windows 11 x64** with Windows media features, a visible SDR game window and hardware H.264 encoding. Use a standard Windows account and save to a fixed local drive. Audio preview needs a working playback device.

## Tested configurations

The results below come from earlier builds on **one laptop** running Windows 11 Home x64 build 26300, with a Ryzen 9 5900HX and 16 GB of RAM. Both GPUs belong to that laptop. The evidence links identify the builds and workloads tested.

| Configuration | What worked | Limits |
| --- | --- | --- |
| Radeon RX 6800M, driver 32.0.21045.35002, default Media Foundation encoder | [Window capture](../evidence/M3.md#dynamic-resolution-and-automatic-bitrate) at 1080p60 and native 1440p60. Short generated inputs also encoded and decoded at up to 4K60. | The 4K test used two seconds of generated frames. Sustained 4K gameplay remains unverified. |
| Integrated Radeon Graphics, driver 31.0.21923.11000, **Use display GPU** | [Squad training](../evidence/Squad.md#recording-cadence-and-game-frame-times) with 120 seconds of replay, 1080p60 at 10 Mb/s, game audio, microphone and mix. The RX 6800M rendered the game. | This screen was connected to the integrated GPU. Its [Media Foundation encoder stalled](../evidence/Squad.md#recording-quality-and-compatibility). The working display path used Direct3D 12 H.264 Main. |
| Recorder and editor in a [portable beta](../evidence/PortableBeta.md#results) | Generated Precise MP4 and MP3 exports decoded. The recorder also produced verified test clips with the editor removed. | Testing used new folders on the development PC. A fresh Windows installation and another user's PC still need verification. |

## Choose a recording profile

Start with **Standard** and **Auto** bitrate. Keep the selected game visible, at the same size, on the same screen. Check **Diagnostics** for the actual encoder and frame rate. The live status shows how much replay is available. A higher bitrate can shorten your replay.

On a laptop where different GPUs render the game and drive the display, try [Use display GPU](player-guide.md#recording-quality). This needs a compatible Direct3D 12 hardware encoder on the display adapter. If capture fails, turn it off and retry. If the GPU rejects a size or frame rate, try a lower resolution cap or 30 fps. Recording has no software video encoder fallback.

## Known limits

- **Hardware and Windows.** Windows 10, Windows on Arm, NVIDIA and Intel capture, other AMD drivers and a monitor connected directly to the discrete GPU are unverified. Whole-monitor and HDR capture are outside the current scope.
- **Sound and recovery.** Generated audio checks cannot establish isolation between a real microphone and a remote Discord participant. Physical lock, sleep and audio device loss still need [hardware checks](../evidence/M2.md#remaining-hardware-checks).
- **Saving and editing.** Clip verification can delay a second save. An export and a replay save in the same folder share one writer. The [editor](../evidence/M4.md#limits-and-open-checks) targets local Kerwham clips up to ten minutes long.

## Try a different PC

Start with a harmless moving window and leave the microphone and additional apps off. Save a short F8 clip, play it, seek near the end and export a trimmed copy. With game audio enabled, try F9 as well. Check that the original still plays. For a result that differs from the table, record your Windows build, GPU, driver, chosen profile and what happened. Follow the [reporting guidance](../SECURITY.md#report-a-security-or-privacy-issue) before sharing diagnostics.
