# Contributing to Kerwham

Testing the Windows beta? Use the [feedback guide](docs/beta-feedback.md) to report bugs, compare performance or share what worked. Send sensitive concerns through the [security process](SECURITY.md#report-a-security-or-privacy-issue).

Kerwham is a local Windows recorder written in Rust. For development and review, follow the [Git policy](GIT.md) and [quality gates](templates/quality-gates.md). Coordinate changes to the milestone scope with the maintainer.

## Scope a change

- Read README.md, BRAND.md, DECISIONS.md, docs/11-rust.md and the relevant chapters. Consult CONTRACTS.md for media changes. Identify the milestone, R and T numbers, expected outcome and validation plan. Preserve unrelated changes.
- Start with the [M0 brief](FIRST-TASK.md). M0 uses one kerwham package and one kerwham.exe diagnostic. Record 30 seconds of video only. Write evidence/M0.md. M0b separately proves three labeled tracks, seeking, isolation and audio-only saving. Follow chapter 15. Avoid speculative scaffolding.
- Use pinned stable Rust 2024 on Windows x64 MSVC. At package creation commit Cargo.lock, use templates/quality-gates.md and keep core tests independent of devices. Review every native dependency separately.

## Git commits

Follow [GIT.md](GIT.md). Plan one purpose per commit. Commit each buildable step with its tests and required docs. Split unrelated work. Inspect staged changes, preserve user edits and run focused checks. Use type(scope): imperative summary. Report the series and keep distinct changes separate at merge.

## Code and resource ownership

- Use narrow APIs, private fields, typed units, exhaustive states and composition. Prefer concrete functions, iterators for transformations and loops for cancellation. Justify traits, generics or dispatch with real variation or measurement.
- Borrow to inspect and move to transfer. Use Box for owned indirection, Rc within one thread, Arc for safe sharing and Cow for occasional normalization. Justify hot-path clones. Profile actual allocations and transfers.
- Keep one mutable owner per resource. Never nest application locks. Release guards before native calls, waits, joins, I/O and reentrant destruction. Bound every queue and job. Give privacy stops priority. Recheck session identity at dequeue.
- Charge every live, frozen, queued or pinned payload once until final release. Cap payloads at 176 MiB and unique packet records at 65,536. No full replay copy, full-frame CPU readback in normal capture or background media writes.
- Propagate typed errors with causes. Use Result for failures and Option for absence. No production unwrap, expect or explicit panic. Check bounds and conversions. One terminal outcome per accepted job. Cleanup must not panic.

## Native boundaries

Apply forbid(unsafe_code) to the portable core only. Document unsafe wrappers and local SAFETY proofs for ownership, lifetime, validity, aliasing, thread and release. Justify manual Send or Sync. Retire admitted callbacks before destruction. No panic may cross a native callback.

Keep recording hardware-only. Verify H.264 and use pinned libavformat for F8 MP4 and F9 M4A without re-encoding. The separate editor may encode on explicit export. Never replace originals. Validate, close and publish without replacement.

## Verification and delivery

Apply chapters 17 to 32 alongside the product and engineering rules for the active milestone. Treat performance figures as unverified targets until measured on named hardware.

## Kerwham identity

Follow BRAND.md. Use Kerwham and “Keep the chaos.” Reserve the raccoon, Space Grotesk, electric mint #58F5B5 and deep charcoal #15171C for design and later UI work. M0 uses plain console status and a native picker. No art or font dependency. Add kerwham-editor.exe only at M4. Keep consent, errors and privacy states explicit.

## Approved product rules

- Keep sign-in startup and automatic capture independently opt-in. Attach only to a uniquely verified approved game or explicit manual selection. No injection, desktop fallback, system mix, input logging, uploads or elevation.
- Default to game audio. Microphone and desktop Discord each require consent. F8 saves video, the playback mix and all labeled originals. F9 saves only that playback audio as a stereo M4A. Share the 15–300 second history target, encoded packets and single writer. Optional sound follows success only.
- Pause, lock, sleep, revoked access or source change clears history. Only confirmed unexpected game termination permits frozen history, default 30 seconds, range 0 to 60. Stop all inputs immediately. Never extend the deadline.
- Retain Standard, Economy and Custom. Report actual history for 15 to 300 seconds requested. Skip overloaded raw input. Only a prior opt-in permits automatic rate reduction. Keep detailed diagnostics on demand.
- Open the sorted gallery and thumbnails only on request. Optional storage limits block excess writes. Never auto-delete. Support fast and precise cuts, track mixing, MP4 copies and M4A, WAV and MP3 exports.

## Checks in a trusted checkout

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked
    $env:RUSTDOCFLAGS = "-D warnings"
    cargo doc --workspace --no-deps --locked
    cargo build --workspace --release --locked
    cargo audit --file Cargo.lock

Use PowerShell and check each result. Run applicable Q01 to Q08 in isolation after policy changes. Keep test restrictions enabled, with only a justified per-test expect_used expectation. Document public contracts with Rustdoc and test examples. Keep property, concurrency and bounded fuzz checks separate from shipping dependencies.

## Report evidence

Use read-only CI. Audit dependency changes, weekly and before release. Include features, licenses, build scripts, FFmpeg and native provenance. Never attach private data. Require approval for signing or distribution.

Report files, tests, exceptions, remaining risk and next gate. Use paired traces and the five chapter 27 regression triggers. Keep workloads identical. Mark skipped device checks unverified. Use templates/review.md and update decisions for material changes.
