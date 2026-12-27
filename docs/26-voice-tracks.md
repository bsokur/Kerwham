# Keep each sound source separate

Game audio starts enabled. Microphone and Discord each require a separate opt-in. Show the selected sources and explain their scope before starting. F8 saves one H.264 MP4 with one independently labeled AAC track per enabled source. Never add a mixed track to the original.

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

Write Game, Microphone and Discord in that order, skipping disabled tracks. Mark only the first enabled audio track default. Check handler names, default flags, independent selection, seeking, sync and cross-track isolation with distinct markers. Confirm ordinary players may play just one track. Export a mix for sharing.

---

References · [S07](sources.md#s07) · [S08](sources.md#s08) · [S09](sources.md#s09) · [S10](sources.md#s10) · [S15](sources.md#s15) · [S53](sources.md#s53) · [S57](sources.md#s57)
