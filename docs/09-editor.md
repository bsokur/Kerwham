# Preview the cut you will export

Open a completed local clip read-only from the gallery. Keep one edit plan for preview and export. Offer keyboard-accessible playback, start and end handles, one optional middle removal, per-source switches and gain, progress and cancellation.

For a Kerwham MP4 with a default **Playback Mix** followed by two or three labeled sources, show only the original sources. Preview, export and packet-aligned M4A copies address those original streams directly. All source switches start on, including a separately recorded Discord track. Mute any private sources before sharing a copy.

## Choose the cut

- **Fast.** Copy complete video samples. Snap each retained start forward to an independent frame and each end inward to a sample boundary. Display effective ranges before export. If a join cannot be copied cleanly, offer Precise.
- **Precise.** Decode from a safe earlier point, discard unwanted frames and re-encode only the retained picture sequence. Use frame boundaries for video. Audio-only edits use sample boundaries independently of video keyframes.
- **Mix.** Align selected tracks on the original timeline, preserve offsets with silence, trim each interval, then join retained intervals without gaps. Apply source gain, sum in floating point and limit peaks with delay compensation. Preview the same mix and boundaries. Reject empty selections.

## Output contract

| Command | Expected streams | Verification |
| --- | --- | --- |
| Save MP4 copy | H.264 plus one stereo mix of enabled tracks. With all muted or absent, write video only. | Decode both sides of a middle cut. Check excluded voices and frames are absent. |
| Extract M4A | One AAC track. Copy only unchanged, packet-aligned audio from one source. | Re-encode for sample cuts, gain or mixing. Check markers and duration. |
| Export WAV or MP3 | One PCM or MP3 stream, no video. | Verify selected sources, gain and encoder padding. Disable audio export without selected sound tracks. |

## Export boundary

For Precise, disclose any CPU encoding before export. Launch one pinned local FFmpeg executable on demand with explicit stream maps, local protocols, bounded diagnostics and an argument vector. Disable shell, network, overwrite and interactive input. Strip unrelated metadata, chapters and attachments. Reject unsupported codecs with a clear reason.

On cancellation terminate and reap the child before removing its temporary output. Apply the recorder's verification and publication rules. Confirm the original hash survives every test.

---

References · [S14](sources.md#s14) · [S15](sources.md#s15) · [S18](sources.md#s18) · [S55](sources.md#s55) · [S56](sources.md#s56)
