# Start, pause and recover a session

At M3, the Kerwham tray provides settings, game selection and both save commands. Start idle on first launch. Windows sign-in startup defaults to off. The recording mode defaults to Manual.

## Pick a game once

Offer eligible windows with recognizable application names. A manual choice authorizes this session only. A separate Remember this game action records an approval the user can inspect or revoke. Revalidate executable identity, owning process and current window before attaching. A title or recycled process ID alone cannot prove identity.

| Event | Expected behavior | Acceptance check |
| --- | --- | --- |
| Login startup enabled | Launch one tray instance. Apply capture permissions separately. | A second launch activates existing controls. |
| One approved match | Start when idle in Approved games mode. | The executable identity and window class still match. |
| Recognized foreground game | In All detected games mode, recheck a single eligible window and its owner after focus settles. Recheck an undersized game window when it grows. | A deliberate stop keeps detection paused. |
| Detected game closes | Clear history and stop inputs as soon as the window disappears. Wait for the original process to exit, even if its window closed first or was minimized. | Only a clean exit starts a fresh foreground check. A pause, lock or sleep cancels the wait. |
| Automatically selected game minimizes | Stop all inputs and clear history. Wait for the same window and process to return to the foreground. | Recheck identity and permissions before starting a fresh replay. Either pause control cancels the wait. A manual selection needs the picker again. |
| Excluded executable | Block automatic starts in both modes. | Replacing the executable at the same path keeps it excluded. Manual selection remains available. |
| Uncertain or multiple candidates | Stay idle and offer manual selection. | Another game never replaces an active source. |
| F8 or F9 | F8 saves MP4. F9 saves only its playback mix as a stereo M4A. Both use the configured replay length. | Holding a key triggers once. A second request returns Busy. F9 requires available audio and can save before video is ready. |
| Save completed | Show the file, actual duration and Open folder. | Optional success sound defaults off. Play it only after publication. |

Keep status, commands and errors keyboard accessible with visible focus and screen reader names. Provide text independent of sound and icon color. Allow rebinding. Pair “Ready for chaos.” with actual capture status, including Buffering when applicable.

## When the game crashes

Require a terminated process handle and a corroborating abnormal termination signal. A missing window or nonzero exit code alone is insufficient. Stop all inputs, cancel pending requests and freeze existing playable history. Show a countdown using a monotonic clock. Choose 0-60 seconds. Default to 30. Zero disables recovery.

Never extend the deadline when saving. Expiry, dismissal, lock, sleep, pause or source change clears history. An ordinary exit or ambiguous window loss clears immediately. Test delayed callbacks, process ID reuse, saves just before expiry and a restart during recovery. Require a new session before accepting more media.

---

References · [S13](sources.md#s13) · [S58](sources.md#s58) · [S63](sources.md#s63) · [S64](sources.md#s64)
