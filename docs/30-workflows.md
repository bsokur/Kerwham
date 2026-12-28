# Approved workflow requirements

R11 to R20 extend the core contract. The referenced tests are in chapter 32. New options keep conservative defaults until the player enables them.

| ID | Acceptance condition | Test |
| --- | --- | --- |
| R11 | Sign-in startup and automatic recording are independent. Require a unique revalidated approval or, with separate consent, a recognized foreground game. Apply exclusions to both modes. Provide manual selection and revocation. | T11 |
| R12 | Select Individual apps for game, desktop Discord and up to two application trees, Automatic tracks for game and up to three discovered app trees, or All system audio for one playback endpoint. Allow a separate microphone in every mode. Save confirmed choices, mix switches and 0–200% levels for configured sources. Include discovered apps at 100% each. Protect boosted mixes against clipping. Preserve one labeled AAC track per enabled source and exactly one default when any exist. Never record an unapproved source. | T12 |
| R13 | F9 saves only F8's default playback mix as a single-track stereo M4A. Both shortcuts use the same 15–300 second replay target, encoded playback audio and writer. F9 has an independent binding and needs no video. | T13 |
| R14 | Confirmed unexpected game termination stops every input immediately. Keep eligible history frozen for the configured interval. Pause, lock, sleep, dismissal, source change or expiry clears it. | T14 |
| R15 | Standard, Economy and Custom expose resolution, frame rate, bitrate and duration. Estimate playable time for the current track count. Display real retained seconds and any limit. | T15 |
| R16 | A sortable on-demand gallery generates only visible thumbnails. Optional storage limits block excess writes and offer cleanup. No automatic removal. Any success sound occurs only after publication. | T16 |
| R17 | Fast and Precise modes show actual boundaries. Preserve timing across a middle cut. Support individual mute and gain, mixed MP4 and M4A, WAV or MP3 audio. | T17 |
| R18 | Degrade under load by skipping raw frames or shortening history. A rate change requires prior permission. Never fall back to CPU video encoding during capture. | T18 |
| R19 | A diagnostic view shows live resource and media counters only on demand. Every performance comparison includes regression thresholds and uncertainty. | T19 |
| R20 | Plan a free open-source GitHub release with documented build, rights, privacy, contribution process, compatibility and tested rollback. No automatic publication. | T20 |

> These checks apply progressively. At the hardware proof, future editor, gallery and publication checks stay pending.

---

References · [S07](sources.md#s07) · [S13](sources.md#s13) · [S53](sources.md#s53) · [S57](sources.md#s57) · [S60](sources.md#s60)
