# Kerwham change review

**Goal and scope** · Record milestone, R/T IDs, expected visible result, changed files and excluded work.

## Commit review

Follow [the Git policy](../GIT.md). List each commit in order with its short ID, subject and checks. Label proposed commits as planned when no history was created.

- [ ] Each subject names one outcome. Each change can be reviewed and reverted without losing unrelated work.
- [ ] Each revision builds with its own tests, documentation and required dependency changes. Report unavailable checks.
- [ ] No unrelated edits, temporary fixes or private files are included. The merge plan preserves distinct changes.

## Identity checks for user-facing changes

- [ ] Verify [Kerwham names and visual references](../BRAND.md). Check visible feedback and screen reader text for capture, pause, error, empty and saved states. No mascot or custom font in the M0 runtime.

## Change checks

- [ ] Smallest reasonable change with a regression test or reproduction.
- [ ] API visibility, units, checked conversion, borrowing and the need for each abstraction are documented.
- [ ] No unintended deep clone, allocation or repeated dynamic dispatch on a measured hot path.
- [ ] Typed errors preserve causes. Every accepted job ends with one terminal result.
- [ ] No nested locks or calls into native code while holding a lock. Resource release order is clear.
- [ ] All affected inputs, errors, cancellations, callbacks and teardown paths reviewed.
- [ ] Every allocation, queue and job has a bound, an owner and a release point.
- [ ] No unexpected copying, blocking capture work, hidden process, broader audio or window scope.
- [ ] Unsafe calls document validity, lifetimes, thread affinity and panic boundaries.
- [ ] Failed writes cannot publish success, mutate the source or replace another file.
- [ ] Formatting, selected lint levels, locked tests and release build, Rustdoc, examples and advisory results recorded.
- [ ] Newly added exceptions are narrow, reasoned and tested. Policy changes include the applicable Q01 to Q08 controls.
- [ ] Relevant property, race and bounded fuzz results include reproducible seeds or event sequences. Device tests are listed separately.
- [ ] Any unavailable checks are marked unverified. No automatic release or broad permission was added.
- [ ] Hardware or performance changes include paired measurements under the same workload.
- [ ] Dependency, packaging, data handling and settings migration changes are justified.
- [ ] Review decision, remaining risk and rollback are recorded.

- [ ] Rechecked game identity, voice consent, revocation and frozen replay expiry. No fresh capture after a crash.
- [ ] Verified effective track labels and gains. Disabled sources cannot leak into rendered copies. F9 does not require video.
- [ ] Tabulated all five regression indicators. Editor, gallery and diagnostics leave no hidden work when closed.
- [ ] Verified storage reservations, optional success feedback and explicit deletion. No update, upload or publication added.
- [ ] Reviewed libavformat, helper and codec build details separately from Rust dependencies.

Mark an irrelevant item N/A and explain briefly. Attach redacted evidence only. Use [the Rust evidence sheet](rust-evidence.md) and [activation guide](quality-gates.md).
