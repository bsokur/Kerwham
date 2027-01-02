# Keep each sound source separate

Game audio starts enabled. Microphone and the dedicated Discord preset each require a separate opt-in. Automatic tracks uses a separate, broader grant for app audio. Show the selected sources and explain their scope before starting. F8 saves one H.264 MP4 with one independently labeled AAC track per enabled source.

## Remembering a voice input

Voice inputs start off. In the desktop app, **Save settings** asks separately whether each newly enabled voice input should return on future launches. Declining keeps the selection for the current launch only. Show current and remembered sources when approving games or enabling automatic recording. Explain that future recordings include both automatic modes, even after Windows sign-in.

Resolve only the exact saved endpoint ID. Missing or ambiguous matches leave recording and automatic detection paused. Resolve desktop Discord again at recording time. Never restore a process ID or infer permission from a playback preference or a legacy F9 choice. Turning off an input removes its grant immediately. If the write fails, keep it off for this launch, pause detection and warn that the user must retry saving before restart.

## Shared playback mix

F8 and F9 use the same inclusion switches and whole-percent levels from 0% through 200%. Default to 100% throughout. Include Game and Microphone when recorded and exclude Discord and both individual app slots by default. Only recorded, included sources above 0% contribute. Scale and average those contributors, preserving original levels for editing.

Accumulate in 32 bits. A mix with a boost above 100% uses a stereo-linked peak limiter before narrowing to PCM16 and encoding AAC. Inspect the existing 1,024-frame block, leave about 1 dB of sample headroom and recover gradually. Reset limiter state with the recording generation. An unboosted average already fits PCM16.

Keep originals in Game, Microphone, Discord, App 1, App 2 order, skipping disabled sources. If only the first original contributes at 100%, use it as the default. Otherwise write **Playback Mix** first as the sole default. When all recorded sources are excluded, the desktop uses the first recorded clock for silent playback. Video-only clips have no audio. The console diagnostics retain their original source choices.

The editor ignores the derived stream and enables every original source initially. To share only selected sources, mute the others and export a new file. Sharing an original gives access to every recorded source.

## Automatic tracks

Confirm discovery across all playback devices for this launch and again before saving it. This grant includes calls, alerts, excluded games and all tabs of a browser. It never enables the microphone. Suspend individual app and Discord presets while this mode is active. Show assigned app names and warn when additional apps are skipped.

Reserve three app slots after Game and the optional Microphone. Inspect active sessions on a separate worker. Pin and verify disjoint trees before and after process loopback activation. Keep labels stable through app exit and freeze the track list at each save request. Store only executable basenames in clips. A returning app can use its own slot at the same path. Never use an endpoint mix as fallback.

Keep the three app clocks running through silence. Exclude unassigned slots from saved files and mix weights. Include assigned apps at 100% each in the shared playback mix and preserve their originals for editing. If only apps contribute, F9 must wait for the first assignment.

## All system audio

Individual apps is the default. Selecting a playback device in All system audio replaces every process input with one stereo output mix. Keep the microphone grant independent. Confirm the scope for this launch and ask separately before remembering a device. Changing or turning off an output revokes the previous grant. Fail closed if the saved output is unavailable.

The System audio original uses the first audio slot in place of Game. Its volume and playback inclusion are independent of the app profile. Preserve microphone levels across modes. Do not include device names or IDs in the clip or diagnostics. Disclose that excluded games, calls and notifications can be audible through the selected device.

## Selection and identity

| Track | Capture boundary | Refuse or stop when |
| --- | --- | --- |
| System audio | WASAPI loopback on the selected render endpoint only. | Missing, inactive or wrong-direction endpoint, invalidation or clock loss. |
| Game | WASAPI process loopback for the chosen game and its children, including in-game voice. | The target changes identity or overlaps another selected process tree. |
| Microphone | Bind the explicitly selected capture endpoint by device ID. | Permission is denied, the endpoint disappears or the device changes identity. |
| Discord | Include the selected desktop Discord process tree. Explain that alerts and other app sounds may be captured. | Identity changes, the tree overlaps or only a shared browser process is available. |
| App 1, App 2 | Pick a visible dedicated app and disclose its path and child-process scope. Remember only after confirmation. Match path, volume, file ID and change time, then pin the process object. | An update, ambiguous root, another session, missing source, shared host or overlap prevents capture. |

Turning off a saved app revokes permission and keeps the disabled preset. Removal also forgets its identity and mix settings. Saving the game list or mix settings cannot authorize a new app. The Discord preset retains its publisher check.

On loss of a required input, stop intake and invalidate pending work and live history. The desktop recorder retries temporary WASAPI failures, discontinuities and packet stalls on the existing selection. Check all pinned endpoint IDs and directions before reopening, and revalidate the original window, game and required processes. Never substitute system audio, another endpoint or a different process. An access denial or identity failure requires user action. A confirmed unexpected game exit may preserve existing packets under crash grace.

## F9 saves one stereo track

F9 copies just the default playback audio into a stereo M4A. It shares F8's configured replay length of 15–300 seconds, gains, exclusions and peak protection. Use the same indexed AAC packets, including the direct first-original case. Keep a silent mix silent. Disable sound saves without recorded audio.

Save only whole AAC packets inside the requested interval and report the actual duration. F9 can save before video is ready. F8 can start up to two seconds earlier to reach a verified IDR. Both can be shorter during warm-up or under memory pressure.

During optional crash grace, freeze F9 at that track's last complete end and F8 at the last common playable end. Capture nothing further. The timer defaults to 30 seconds, adjustable from 0 to 60. Lock, pause or source change clears history immediately.

## M0b proof

The M0b diagnostic tests original tracks alone. Write Game, Microphone and Discord in that order, skipping disabled tracks. Mark only the first enabled audio track default. Check handler names, default flags, independent selection, seeking, sync and cross-track isolation with distinct markers. Test F8 playback separately with and without Discord in the mix.

---

References · [S07](sources.md#s07) · [S08](sources.md#s08) · [S09](sources.md#s09) · [S10](sources.md#s10) · [S15](sources.md#s15) · [S53](sources.md#s53) · [S57](sources.md#s57)
