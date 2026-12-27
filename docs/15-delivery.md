# Prove the recorder before the editor

Build one observable result at a time. All seven decisions are in scope. Each stage has a stopping point so the first hardware experiment stays small.

| Step | Deliverable | Exit evidence |
| --- | --- | --- |
| M0 · Video | Run kerwham.exe on one chosen SDR window. Save 30 seconds of H.264 video to MP4. No audio. | Real adapter evidence, full decode, no reordering, independent starts, native ownership and failure checks. Stop here on the first task. |
| M0b · Tracks | A bounded, offline muxing trial using synthetic video and three marked AAC tracks. | Label, map, seek and decode every track in two readers. Verify timing, player defaults and a short audio-only file. |
| M1 · Core | Portable replay logic, per-track indexing, shared quota, cutoff selection, pressure and frozen state. | Generated traces, deterministic clocks, core safety ban and charged references through writer completion. |
| M2 · Replay | Live game audio, optional mic and Discord, F8 and F9 plus the crash exception. | T02 to T07 without tray-specific cases. Verify T12 to T14, callback races, source loss and 100 randomized saves. |
| M3 · Controls | Tray, permissions, sign-in option, presets, custom controls, sound, storage and diagnostics. | T04 to T07, T10, T11, T15, T18, T19 and non-gallery parts of T01 and T16. Both presets, multitrack runs, 30 saves and a two-hour soak. |
| M4 · Editing | Gallery, fast and precise edits, independent track levels, mixed copies and audio formats. | Finish T01 and T16. Run T08, T09 and T17. Verify boundaries, canceled exports, thumbnail limits and recorder independence. |
| M5 · Release | Reproducible package, open-source documentation, license review and rollback. | Rerun all tests and audits. Record T20, hardware coverage and the actual distribution decision. |

## When a check fails

Keep the failing fixture. Isolate device negotiation, timestamps, storage and dependency costs before replacing an entire subsystem. Narrow support claims when the evidence demands it. Never disguise missed budgets with a lower preset.

> The next task remains M0 only. The release plan does not authorize repository creation, a push or publication.

---

References · [S02](sources.md#s02) · [S03](sources.md#s03) · [S21](sources.md#s21) · [S53](sources.md#s53)
