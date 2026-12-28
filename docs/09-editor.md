# Preview the cut you will export

Open a completed local clip read-only from the gallery. Keep one edit plan for preview and export. Offer keyboard-accessible playback, start and end handles, multiple removable sections, per-source switches and gain, progress and cancellation.

For a Kerwham MP4 with a default **Playback Mix** followed by two to five labeled sources, show only the original sources. Preview, export and packet-aligned M4A copies address those original streams directly. All source switches start on, including a separately recorded Discord track. Mute any private sources before sharing a copy.

## Side mixer

After inspection, preview the original inline without reserving an output or writing a scratch movie. Display the thumbnail strip and one waveform per original. Make the playhead, selection and middle deletion draggable and keyboard accessible. Coalesce each drag into one undo step. Pause playback on minimize and release workers when leaving the editor.

Use one clock across all kept sections. Wait for the first selected picture before starting sound. Keep the default Windows render endpoint open across joins and map played samples back to source time after subtracting queued samples. Hold the clock if decoded audio runs out. For video alone, carry elapsed time from the first picture through every join. Queue only kept pictures and prefetch the next section before playback reaches a cut.

Apply live source levels, mute, solo and peak protection as audio is queued. Monitor mute affects playback only. Solo temporarily overrides the source switches and affects export until cleared.

## Choose the cut

- **Sections.** Accept up to 32 disjoint cuts in any order inside the trim points. Merge touching and overlapping cuts. Allow individual restoration and one-step undo of a merge. Reject a removal if any kept part would lose its last complete picture or audio sample. Keep pending selections out of playback and export.
- **Fast.** Copy complete video samples. Snap each retained start forward to an independent frame and each end inward to a sample boundary. Display effective ranges before export. If a join cannot be copied cleanly, offer Precise.
- **Precise.** Decode from a safe earlier point, discard unwanted frames and re-encode only the retained picture sequence. Use frame boundaries for video. Audio-only edits use sample boundaries independently of video keyframes.
- **Mix.** Align selected tracks on the original timeline, preserve offsets with silence, trim each interval, then join retained intervals without gaps. Apply source gain, sum in floating point and limit stereo peaks to 0.95 by default. Use immediate attenuation during preview and compensated look-ahead on rendered mixes. With protection off, a boosted mix can clip. Preview the same mix and boundaries. Reject empty selections.

## Output contract

| Command | Expected streams | Verification |
| --- | --- | --- |
| Save MP4 copy | H.264 plus one stereo mix of enabled tracks. With all muted or absent, write video only. | Decode across every join. Check excluded voices and frames are absent. |
| Extract M4A | One AAC track. Copy only unchanged, packet-aligned audio from one source. | Re-encode for sample cuts, gain or mixing. Check markers and duration. |
| Export WAV or MP3 | One PCM or MP3 stream, no video. | Verify selected sources, gain and encoder padding. Disable audio export without selected sound tracks. |

## Export boundary

For Precise, disclose any CPU encoding before export. Launch one pinned local FFmpeg executable on demand with explicit stream maps, local protocols, bounded diagnostics and an argument vector. Disable shell, network, overwrite and interactive input. Strip unrelated metadata, chapters and attachments. Reject unsupported codecs with a clear reason.

On cancellation terminate and reap the child before removing its temporary output. Apply the recorder's verification and publication rules. Confirm the original hash survives every test.

---

References · [S14](sources.md#s14) · [S15](sources.md#s15) · [S18](sources.md#s18) · [S55](sources.md#s55) · [S56](sources.md#s56)
