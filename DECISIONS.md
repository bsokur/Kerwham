# Kerwham decision record · Foundation 0.5

The owner approved all seven product decisions and related recommendations. The design below replaces earlier conflicting defaults. Existing chapter numbers and R01 to R10 are retained. New workflows are R11 to R20. Numerical budgets remain hypotheses until measured.

## Owner decisions

| Request | Implementation decision | Stage and proof |
| --- | --- | --- |
| 1. Automatically capture games | Optional sign-in startup and separate automatic capture of explicitly approved games. Manual selection remains available. | M3 · T11 |
| 2. Independent microphone, game and Discord | Three optional AAC sources, each with its own clock mapping, consent boundary and label. Original MP4 keeps sources separate. | M0b and M2 · T02, T05, T12 |
| 3. Audio-only shortcut | F9 saves up to the last 15 s of the selected enabled source to M4A. No video required. F8 and F9 share the writer. | M2 · T04, T13 |
| 4. Minimal gallery | Same process as editor. Sort local media, generate visible thumbnails on demand and confirm any removal. | M4 · T16 |
| 5. Custom recording settings | Two presets and a custom choice of dimensions, fps, target bitrate and replay duration. Preview memory-limited duration. | M3 · T15 |
| 6. Precise trim | Provide fast and frame-accurate video options. Audio-only precision is sample-based. Support a middle cut, per-track gain, mute and mixed export. | M4 · T08, T09, T17 |
| 7. Open source on GitHub | Publish Kerwham's original source under the [MIT License](LICENSE). Review privacy, reproducibility and third-party notices separately before distributing binaries. | M5 · T20 |

## Design tradeoffs

| ID | Current choice and rationale | Reconsider when |
| --- | --- | --- |
| D01 | Windows 11 x64, SDR windowed or borderless first. Separate later Windows 10 qualification, with support status and per-process audio verified. | A second configuration passes its own full device matrix. |
| D02 | One Rust package, portable core, native recorder and on-demand editor. No browser, always-on gallery, media database or plugin system. | Measurements show deployment or feature isolation needs separate packages. |
| D03 | Windows capture, same-adapter D3D11 and hardware H.264. No injection or automatic CPU encoding. | A named driver failure warrants an isolated alternative proof. |
| D04 | Shared encoded storage with one quota, one writer, immutable snapshots and bounded metadata. Evict whole old groups and display the actual coverage. | An independently measured design can extend history within the same resource budget. |
| D05 | Replace the one-audio Windows MP4 sink with a pinned libavformat adapter. Keep Windows Media Foundation encoders. Preserve stream identity and separate AAC configuration. | M0b fails in supported readers. Fix timing and container details before considering another muxer. |
| D06 | F8 and F9 reject overlap with Busy. A confirmed game crash stops all inputs and retains a temporary frozen view. Privacy invalidation overrides recovery. | Missing moments justify additional bounded concurrency or tests reveal stale capture. |
| D07 | Fast copy uses valid boundaries. Precise export can re-encode in the editor. Explicitly render a selected mix for sharing. Allow WAV or MP3 alongside M4A. | Export accuracy, latency or distribution tests fail. |
| D08 | One owner per mutable resource, bounded communication and deterministic shutdown. Avoid a general async runtime. | A workload shows a measurable reason to change coordination. |
| D09 | Manual and automatic modes coexist. Confirm new game identity, microphone, Discord and startup separately. Fail closed on ambiguity. | Device testing identifies a reliable, narrower identity mechanism. |
| D10 | Enforce a safe portable module. Document and lint native wrappers. Keep stable verification separate from optional development tools. | A package split allows stricter crate-level enforcement. |
| D11 | Keep generated replay cases, barrier-controlled races and bounded synthetic validation. Use actual Windows hardware for media and resource claims. | Reproducible evidence identifies a gap in the coverage. |
| D12 | Read-only PR checks. Candidate creation, public source and binary distribution remain separate decisions. | The owner designates a trusted release procedure. |
| D13 | An optional folder quota blocks new files without automatic deletion. Two processes coordinate output reservations. Feedback is visual, with optional sound after success. | A separately approved retention policy is needed. |
| D14 | Update detailed diagnostics only while visible. Compare paired resource traces, startup and publication times. Adaptive 60 to 30 fps is opt-in and event-driven. | Repeatable data warrants a different threshold or recovery behavior. |
| D15 | Follow [the Git policy](GIT.md). Keep each logical change buildable, tested and separately reviewable throughout the history. | If a split breaks intermediate revisions, regroup the coupled edits. If a merge would flatten independent work, split the review. |
| D16 | Use [Kerwham](BRAND.md) for the product, kerwham for the package and intended repository, and kerwham.exe for the M0 diagnostic. Add kerwham-editor.exe at M4. | Revisit the public name if rights or distribution checks uncover a conflict. The design kit grants no release approval. |
| D17 | [M2](evidence/M2.md) binds one manual selection per launch. Pin the game and optional Discord process objects. Require a matching local Application Error record and signaled game handle before freezing. Only transient report lag permits a bounded retry after teardown. The cutoff remains anchored to the last live step. Missing evidence or a failed retirement prevents recovery. | Revisit when measured crash coverage warrants another independent Windows signal. |
| D18 | Keep a fixed allowance within the 176 MiB ceiling for synchronous encoder conversion and writer staging. Charge every retained replay packet to the remaining shared pool. | Change the allowance only with measured bounds on the largest simultaneously live buffers. |
| D19 | Keep the WGC frame-pool factory scoped to the capture apartment. The sole MTA borrower checks free NV12 samples before requesting one. | The [M2 native trials](evidence/M2.md) observed DLL unloading between apartments and a near-one-second empty allocator wait. Recheck lifetimes and capacity before introducing another borrower. |
| D20 | Keep the ranked, filtered list of hardware encoders on the capture adapter. Prefer a second registration only when it has the same class and device link, fewer attributes and identical values for every attribute it supplies. Verify the selected transform and negotiated formats before recording. | The [M2 activation control](evidence/M2.md#resource-and-regression-measurements) isolates repeated handle growth on the reference machine. Recheck selection and resource return on other drivers. |
| D21 | The M3 tray starts idle on first launch. A repeated launch restores the existing window. Each selection owns a recording worker. Retire it and join any sealed writer before starting another. Voice permissions last one launch unless explicitly remembered under D28. | Revisit only with evidence that session boundaries and privacy stops are preserved. |
| D22 | Keep Windows sign-in independent of automatic capture. Remember up to eight exact executable identities and window classes after explicit confirmation. Pause detection on ambiguity, revocation, lock, sleep or session end. Require explicit resume or a fresh launch with the saved permission. | The [M3 checks](evidence/M3.md) cover a generated window and a private registry hive. Qualify real game updates and Windows login separately. |
| D23 | Change history in place at independent boundaries. An opted-in rate reduction keeps the same capture identity, resolution and bitrate while starting a new generation in the existing pool. A sealed writer retains its original format. | Verify longer runs and additional GPUs before expanding the preset range. |
| D24 | Reserve a single writer per local folder with an exclusive delete-on-close marker. Check recorder packet bytes or the editor estimate on admission and final size before publication. No background scan or automatic deletion. | Both processes use this reservation. Unrelated programs can still modify the folder. |
| D25 | Launch [Kerwham Editor](src/editor/main.rs) on request. Keep one read-pinned original and use the same [resolved selection](src/edit.rs), render and verification path for preview and export. Play the temporary render with the pinned local FFplay. | Preview latency and scratch space scale with the selection. Revisit if interactive seeking during editing becomes necessary. |
| D26 | Keep FFmpeg, FFprobe and FFplay external, pinned to the reviewed SDK directory and hashes. Restrict accepted media, child protocols and stream maps. Allow CPU video encoding only in the editor. | Requalify timing, tool hashes and licensing before changing SDK builds or redistributing any binaries. |
| D27 | F8 adds a default Playback Mix when two or more sources contribute. Combine enabled Game and Microphone audio, with separately approved Discord audio only by preference. Preserve all originals. Encode the mix live at 160 kb/s because the tested Windows player sometimes chose another stream at equal bitrates. The editor and F9 use originals only. | Recheck selection on other players and measure the extra encoder under game load. |
| D28 | Save settings can remember each voice input after separate confirmation. Store only the selected microphone ID and the desktop Discord grant. Show the scope for approved games, revalidate identities at capture, and forget a source when switched off. | Recheck privacy stops, saved permission failures and real device changes before release. |
| D29 | Extend D27 and D28 with two application slots alongside the verified Discord preset. Confirm each app separately and pin its process tree. Preserve original levels. Apply per-app volume and inclusion only to playback. Keep disabled presets until removal. | Bound recording and editing to five originals and one optional mix. Check identity, performance, player selection and isolation on additional systems before raising that limit. |

## Verification still needed

- Extend the [live replay checks](evidence/M2.md) to physical endpoint revocation, a genuinely full volume and independently marked, simultaneous live sources.
- Repeat the [video](evidence/M0.md) and [multitrack](evidence/M0b.md) proofs on other Windows configurations. Check reader support for track labels, defaults and delayed starts before relying on those behaviors for live audio. Native redistribution review remains open.
- Repeat crash coverage on other drivers and Windows configurations. Identify the extra handles in the two-hour trace and rerun on the final revision. Verify repeated encoder activation on other adapters before introducing a persistent host.
- Extend the [editor checks](evidence/M4.md) to independent players, live three-source material, other display scales and full-volume behavior.
- Check trademarks, domain availability, artwork rights and the distribution channel before releasing binaries.
