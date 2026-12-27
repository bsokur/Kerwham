# M0b · Prove the container before relying on it

This future task follows the accepted M0 hardware report. It has no dependency on a finished tray or recorder. Do not combine it with M0 or silently switch back to a single-audio sink.

## Inputs and bounded scope

Use a short, non-personal moving video fixture and three independent synthetic audio marker streams with a known time origin. Set distinct markers for Game, Microphone and Discord. Include a delayed source, a silent section and crossing packet boundaries. Use the hardware-verified AVC configuration or a controlled matching fixture. Record the actual version and distribution metadata of libavformat and its supporting libraries.

## Evidence checklist

- [ ] Write one video plus zero, one, two and three enabled AAC tracks. Cover all eight source masks. Verify ordered IDs, handler names, expected disposition flags, exactly one default audio stream if audio exists, and no extra mix.
- [ ] Decode the entire file in a reference decoder. Inspect at least one independent player on Windows. Record player behavior when only one track plays by default. Seek to first, middle and final markers and check for unwanted cross-track audio.
- [ ] Retain relative offsets after time-base conversion. Measure beginning, middle and end marker differences. Require absolute alignment at or below 50 ms for known synchronized markers. Keep an intentional source offset in the reference model.
- [ ] Write the final 15 seconds of one chosen source as M4A. Test shorter history, an empty source, a disabled choice and audio that begins before the first usable video frame. No video or outside track may appear.
- [ ] Fail trailer finalization, omit a permitted source and cause an existing filename collision. Verify no incorrect success, no overwritten output and release of charged handles. Check peak muxer memory.
- [ ] Report pass, fail or unverified, the exact reader names and versions, stream listing, track-marker results, unexplained gaps, unresolved driver or packaging risks and the next gate.

Stop after the muxing report. Do not start the live replay index in this milestone.
