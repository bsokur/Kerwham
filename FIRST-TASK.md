# Kerwham M0 · Prove the hardware path

**Foundation 0.5 · M0 acceptance criteria**

## Scope

Read [CONTRIBUTING.md](CONTRIBUTING.md), [the Git commit policy](GIT.md), [the Kerwham identity](BRAND.md), README.md, DECISIONS.md, CONTRACTS.md, docs/05-windows.md, docs/06-time-and-audio.md, docs/08-save.md, docs/11-rust.md, chapters 17 to 27 as relevant, and templates/quality-gates.md. Build just the Windows x64 Rust hardware probe below. Stop at the M0 report.

**Question to resolve.** Can an ordinary Windows account capture a chosen moving SDR window, stay on the same GPU and write an independently decodable H.264 MP4 without a silent CPU path?

## Check the Windows environment

Use a disposable directory to verify that an x64 MSVC Rust program compiles and links. If link.exe is unavailable, check the x64 C++ build tools, Windows SDK and developer shell. Confirm the FFmpeg command-line tools and matching libavformat development files and runtime libraries. Report missing tools before requesting separate permission for installations or system changes.

## Plan the commits

Propose the subjects before editing. Consider separate steps for the build, window capture, hardware encoding and verified MP4 output. Keep each step buildable with its own checks. When authorized, follow GIT.md and commit each checked step immediately with its related tests and documentation. Commit the sanitized report separately. Return the ordered subjects, short hashes, checks and final Git status.

## Constraints

1. Use stable Rust, edition 2024, one Cargo package named kerwham and one diagnostic binary named kerwham.exe. Pin the tested version and check in Cargo.lock. Apply the reviewed lint table and Clippy settings. Use the Microsoft windows crate with only the needed features. Record the Windows build, GPU, driver, selected transform and adapter match.
2. Let the user explicitly choose a test window through Windows capture UI. Allow cancellation. Print a clear indication while active and allow an immediate stop. Use non-sensitive local moving content. Do not capture a whole display, audio, a microphone or a hidden fallback.
3. Acquire frames and timestamps. Keep the D3D11 surface path bounded. Preserve aspect ratio and convert to NV12, SDR Rec.709 limited range on the same adapter. No full-frame CPU readback or software encoding fallback. Request hardware H.264 at 1080p60, 10 Mb/s, no B-frames and one-second IDRs. Count submitted frames, skipped frames and outstanding textures.
4. For this probe only, mux 30 seconds of hardware video directly to a new local MP4 using the reviewed, pinned libavformat adapter. Record the selected native build and codec configuration. Check actual output metadata, IDRs, timestamps and decoder errors. Demonstrate a seek near the middle and end. Finalize, close and verify a temporary file. Publish the final name without replacing any existing file.
5. Exercise cancellation, source close, a simulated unsupported hardware result and a pre-existing output. Prove that the app exits cleanly and no new successful file is claimed on failure.

## Evidence to return

Write evidence/M0.md. Identify the tested code revision and use the final response to list the subsequent report commit. Keep media files, secrets, machine-specific paths and raw traces out of Git.

- The smallest reproducible build and run instructions. List OS, tested source type and encoder capabilities. Record developer tools and versions used for inspection.
- An anonymized report with requested and negotiated formats, GPU identity match, first frame type, maximum verified IDR gap, frame count, duration, decode errors, PTS/DTS order and peak pool occupancy. Inspect H.264 NAL types to confirm IDRs. A keyframe flag alone is insufficient.
- For the active 60 fps fixture, require a decodable first frame, no unexpected reordering, no IDR gap over 2 s, zero full-decode errors and duration within 250 ms of the 30 s request. Account for every missing input and output. Reproduce a failure if the target cannot be met.
- Run the checks in CONTRIBUTING.md. Separate compile results, CPU-only tests and real Windows GPU evidence. Identify any unverified claim. Mark M0 PASSED only with verified hardware evidence and successful applicable checks. Mark an observed unmet criterion FAILED. If required evidence is missing and no criterion has failed, mark M0 UNVERIFIED.

## Quality checks specific to this milestone

Apply the native ownership and callback rules in chapter 21. Include a short safety inventory for every wrapper, its owner, release pairing and thread affinity. Check typed failures, focused API documentation and a deterministic stop during an admitted callback. Establish an initial optimized allocation trace when hardware is available.

Run applicable Q02 through Q08 checks from the activation guide in a disposable copy. Document which controls depend on later modules or test targets. Q01 waits for M1. Library doctests wait for a library. A CI example can be reviewed without installing it or pushing a workflow. Include no release action in M0.

## Stop here

Use Kerwham in diagnostic text. Keep BRAND.md and the mascot as design references. Do not add custom UI, visual assets, live replay, audio, hotkeys, game discovery, startup, tray, gallery, editor, networking, installer or publishing. The next distinct task is [M0b](templates/multitrack-proof.md), only after M0 passes. If no Windows GPU is available, keep the proof unverified, provide the exact local validation steps and continue only independent checks within this task.
