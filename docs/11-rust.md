# Rust rules for a small codebase

Use stable Rust 2024, a pinned Windows x64 MSVC toolchain and a committed lockfile. Keep core tests portable. Chapters 17 to 24 turn these rules into review and test procedures.

## Coding standards

| Area | Review rule |
| --- | --- |
| Boundaries | Keep the public API narrow. Default to private or crate-visible types. Use explicit adapters for Windows, file publication and the editor process. No service locator or shared mutable singleton. |
| Ownership | Prefer moved values, bounded deques and immutable shared payload handles. Avoid an additional full-frame allocation or a long-lived lock per frame. Document who owns each buffer and who returns it. |
| Types | Distinguish time points, durations, bytes, source IDs and session IDs. Check arithmetic and narrowing at API boundaries. Use enums for valid states and transitions. |
| Errors | Return typed errors from libraries. Map an OS code to an operation, stable error category and safe recovery at the boundary. No unwrap, expect or panic for device, file or user input failures. |
| Unsafe Rust | Forbid unsafe code in the core. In Windows adapters, require explicit unsafe blocks with a SAFETY comment on ownership, validity, lifetime and thread affinity. Justify every unsafe Send or Sync. Never unwind across an ABI. |
| Concurrency | Use a message loop and bounded worker handoffs. Define stop, timeout, overflow and join behavior for each. Avoid a general async runtime until a measured need exists. |
| Tests and docs | Name tests by scenario and observable outcome. Document invariants and surprising tradeoffs. Each fixed defect gains a regression test or a recorded hardware reproduction. |

## Check before merging

Run formatting, the selected Clippy lints with warnings denied, locked tests, Rustdoc, a locked Windows release build and a dependency audit. Verify policy failures on a disposable copy. For media changes attach paired traces on real hardware.

Declare the reason, enabled features, license and alternatives for any new runtime dependency. Inspect the recorder's actual dependency tree to ensure editor-only libraries cannot load in the background. Split the package only if feature isolation or build evidence warrants it.

> Use the narrowest enforceable rule. A module-level unsafe ban protects the portable core while leaving reviewed native operations possible at the platform boundary.

---

References · [S01](sources.md#s01) · [S22](sources.md#s22) · [S23](sources.md#s23) · [S36](sources.md#s36) · [S38](sources.md#s38) · [S49](sources.md#s49)
