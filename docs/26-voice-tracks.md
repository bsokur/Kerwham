# Keep each sound source separate

Game audio starts enabled. Microphone and Discord each require a separate opt-in. Show the selected sources and explain their scope before starting. F8 saves one H.264 MP4 with one independently labeled AAC track per enabled source.

## Remembering a voice input

Voice inputs start off. In the desktop app, **Save settings** asks separately whether each newly enabled voice input should return on future launches. Declining keeps the selection for the current launch only. Show current and remembered sources when approving games. Explain that future recordings include automatic starts for approved games when enabled, even after Windows sign-in.

Resolve only the exact saved endpoint ID. Missing or ambiguous matches leave recording and automatic detection paused. Resolve desktop Discord again at recording time. Never restore a process ID or infer permission from a playback preference or an F9 source. Turning off an input removes its grant immediately. If the write fails, keep it off for this launch, pause detection and warn that the user must retry saving before restart.

## Default F8 playback

Mix Game and Microphone when enabled. Include Discord only when recorded and **Include Discord in default mix** is on. This preference defaults off and grants no capture permission. With at least two contributors, write **Playback Mix** first and mark it as the sole default audio stream. Keep the original tracks in Game, Microphone, Discord order. With fewer contributors, omit the mix and mark the first recorded source as default if present.

The editor ignores the derived stream and enables every original source initially. To share only selected sources, mute the others and export a new file. Sharing an original gives access to every recorded source.

## Selection and identity

| Track | Capture boundary | Refuse or stop when |
| --- | --- | --- |
| Game | WASAPI process loopback for the chosen game and its children, including in-game voice. | The target changes identity or overlaps another selected process tree. |
| Microphone | Bind the explicitly selected capture endpoint by device ID. | Permission is denied, the endpoint disappears or the device changes identity. |
| Discord | Include the selected desktop Discord process tree. Explain that alerts and other app sounds may be captured. | Identity changes, the tree overlaps or only a shared browser process is available. |

On enabled source loss, stop intake and invalidate pending work and live history. Require an explicit retry or source change. Never substitute system audio, another endpoint or a different process. A confirmed unexpected game exit may preserve existing packets under crash grace.

## F9 saves one source

Default to Game. Disable F9 if its chosen source is off. Show the choice and allow an explicit switch to another enabled track. Save only complete AAC packets inside the preceding 15 seconds as a labeled M4A. Report actual duration, including shorter history. Never wait for video or align to an IDR.

During optional crash grace, freeze F9 at that track's last complete end and F8 at the last common playable end. Capture nothing further. The timer defaults to 30 seconds, adjustable from 0 to 60. Lock, pause or source change clears history immediately.

## M0b proof

The M0b diagnostic tests original tracks alone. Write Game, Microphone and Discord in that order, skipping disabled tracks. Mark only the first enabled audio track default. Check handler names, default flags, independent selection, seeking, sync and cross-track isolation with distinct markers. Test F8 playback separately with and without Discord in the mix.

---

References · [S07](sources.md#s07) · [S08](sources.md#s08) · [S09](sources.md#s09) · [S10](sources.md#s10) · [S15](sources.md#s15) · [S53](sources.md#s53) · [S57](sources.md#s57)
