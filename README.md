# Kerwham

**Keep the chaos.** A local gameplay recorder for Windows, designed in Rust.

**Engineering foundation 0.5 · 27 December 2026 · Design only**

In the planned app, F8 saves recent gameplay. F9 saves up to 15 seconds from one selected audio source. The editor opens only when requested. This kit contains the design, instructions and brand references. It contains no application, active workflow, benchmark results or public release.

## Start here

1. Read the [M0 brief](FIRST-TASK.md) and [contributing guide](CONTRIBUTING.md).
2. Review the 30-second window capture results before starting M0b.

## License

Kerwham's original source code is available under the [MIT License](LICENSE).
The [Space Grotesk fonts](brand/fonts/OFL.txt) use the SIL Open Font License 1.1.
See [BRAND.md](BRAND.md) for artwork and font details. Third-party dependencies, including FFmpeg, retain their own licenses.

## Kerwham identity in 0.5

Use [BRAND.md](BRAND.md) for the name, mascot guidelines, electric mint and charcoal palette, Space Grotesk and voice. The [design tokens](brand/identity.json) are editable references. The assets stay outside the M0 binary. Keep the package and planned repository name lowercase as **kerwham**. Review rights and naming availability before publication.

## Git commit policy in 0.4

Follow [the commit policy](GIT.md) and [CONTRIBUTING.md](CONTRIBUTING.md). Plan a series of focused, buildable changes and review each staged diff. Use the M0 example as a guide. A single task can produce several commits.

## Product decisions in 0.3

- Optional startup at login and automatic capture for approved games, with manual selection and immediate privacy stops.
- Separate game, microphone and Discord tracks. The proposed multitrack muxer replaces the single-audio sink and needs an early playback test. New F9 sound-only saves and optional confirmation sound.
- Two presets and custom quality. Ask for 15 seconds to five minutes with visible estimates and a hard memory cap. Confirmed game crashes can leave a short frozen window to save.
- On-demand gallery and diagnostics. Optional storage limit, precise or fast edits, middle cut, per-track levels, mixed MP4, M4A, WAV and MP3.
- Five regression signals and explicit overload policy. Windows 11 first, later Windows 10 qualification. Open-source GitHub release planning with separate approval for any actual publication.

## How to navigate

1. Read [the decisions](DECISIONS.md), [core requirements](docs/02-requirements.md), [approved workflows](docs/30-workflows.md) and [controls](docs/31-controls.md).
2. Use [CONTRIBUTING.md](CONTRIBUTING.md) and [CONTRACTS.md](CONTRACTS.md) as implementation guidance once work is requested. The numbered Markdown chapters are the source of the PDF reading edition.
3. The future [first task](FIRST-TASK.md) ends after the M0 video proof. The separate [M0b proof](templates/multitrack-proof.md) validates three tracks before M1. See [milestones](docs/15-delivery.md).
4. Check [all 20 tests](templates/acceptance.md), [benchmarks](templates/benchmark.md) and [publication readiness](templates/open-source-review.md). Nothing in the kit pushes or publishes anything.

## Chapter index

- [01 · Save a play or just the sound](docs/01-product.md)
- [02 · Core recording requirements](docs/02-requirements.md)
- [03 · Two processes, one file boundary](docs/03-architecture.md)
- [04 · State, threads and backpressure](docs/04-lifecycle.md)
- [05 · Keep pixels on the GPU](docs/05-windows.md)
- [06 · One clock for video and every audio track](docs/06-time-and-audio.md)
- [07 · A replay buffer with a hard limit](docs/07-buffer.md)
- [08 · Save without interrupting play](docs/08-save.md)
- [09 · Preview the cut you will export](docs/09-editor.md)
- [10 · Define lightweight in numbers](docs/10-budgets.md)
- [11 · Rust rules for a small codebase](docs/11-rust.md)
- [12 · Trust and failure recovery](docs/12-privacy-and-failures.md)
- [13 · Core acceptance suite](docs/13-verification.md)
- [14 · A fair comparison with Medal](docs/14-benchmark.md)
- [15 · Prove the recorder before the editor](docs/15-delivery.md)
- [16 · A release that can be reproduced](docs/16-release.md)
- [17 · Design the smallest useful API](docs/17-idioms.md)
- [18 · Follow each allocation](docs/18-ownership.md)
- [19 · Make failures actionable](docs/19-errors.md)
- [20 · One owner per mutable resource](docs/20-concurrency.md)
- [21 · Contain unsafe Windows calls](docs/21-native-safety.md)
- [22 · Enforce the rules in review and CI](docs/22-enforcement.md)
- [23 · Test sequences, failures and races](docs/23-testing.md)
- [24 · Automate checks, protect releases](docs/24-automation.md)
- [25 · Start, pause and recover a session](docs/25-session.md)
- [26 · Keep each sound source separate](docs/26-voice-tracks.md)
- [27 · Keep recording under pressure](docs/27-performance.md)
- [28 · Browse clips only on demand](docs/28-library.md)
- [29 · Prepare for open-source release](docs/29-open-source.md)
- [30 · Approved workflow requirements](docs/30-workflows.md)
- [31 · Settings that explain the tradeoffs](docs/31-controls.md)
- [32 · Verify the new workflows](docs/32-workflow-tests.md)

- [Primary sources](docs/sources.md)
- [Initial decisions and when to revisit them](DECISIONS.md)
- [Implementation guardrails](CONTRIBUTING.md)
- [Data contracts, handoffs and shutdown](CONTRACTS.md)

## Rust review and verification

- [Package lint fragment](templates/rust-lints.example.toml) and [Clippy settings](templates/clippy.example.toml)
- [Windows CI and advisory job](templates/windows-ci.example.yml) with [activation and exception policy](templates/quality-gates.md)
- [Allocation, concurrency and dependency evidence](templates/rust-evidence.md)

## Reusable project material

- [Proposed configuration](templates/settings.example.toml) and [validation policy](templates/settings-policy.md)
- [Test cases and the first evidence register](templates/acceptance.md)
- [Hardware and benchmark report](templates/benchmark.md)
- [Change review](templates/review.md) and [decision template](templates/decision.md)

## Future code layout

| Path | Responsibility |
| --- | --- |
| src/lib.rs and src/replay_core/ | Portable media types, state, indexing and selection. No operating system imports in core. |
| src/main.rs and later src/recorder/ | kerwham.exe starts as the M0 diagnostic. Introduce session coordination when needed. |
| src/win_media/ and src/writer/ | Native media adapters and the bounded save job. |
| src/bin/kerwham-editor.rs and src/editor/ | M4 only. kerwham-editor.exe owns the on-demand gallery, playback, mixing and export. |
| src/output/ and src/settings/ | Safe publication and typed settings shared where necessary. |
| tests/ and testdata/ | Reference model, fixture manifests and opt-in device tests. Never commit private clips. |
| evidence/ | Future redacted run records and compatibility decisions. |

These are suggested paths. Create them only as the implementation needs them. The recorder depends on its reviewed native mux libraries. It must run without the editor or its export executable.
