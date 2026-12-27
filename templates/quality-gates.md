# Kerwham activation and verification guide

**Status** · Inactive templates only. There is no application, Cargo package, build job or active workflow in the design kit. The first future application task remains M0. Nothing here authorizes a push, install, signing or publication.

## When a project exists

1. Pin an exact, tested stable Rust version in the project's rust-toolchain.toml, with rustfmt and clippy. Use edition 2024 and the x86_64-pc-windows-msvc host. Commit Cargo.lock. Check the selected toolchain in the logs. A toolchain upgrade deserves its own review.
2. Merge [the lint table](rust-lints.example.toml) into the **kerwham package** Cargo.toml. Keep existing stricter rules. If the package becomes a workspace, ensure every member explicitly inherits or declares the policy. The table is a fragment, so do not use it as an entire manifest.
3. Merge [Clippy configuration](clippy.example.toml) into clippy.toml at the package root. Do not also add a competing .clippy.toml. These settings configure behavior. The Cargo lint table sets the levels.
4. When the portable module exists, apply `#![forbid(unsafe_code)]` at that module root, or its equivalent on the module declaration. Applying it above native modules would prevent necessary Windows calls. No exception may relax this core rule.
5. Run the commands from [CONTRIBUTING.md](../CONTRIBUTING.md) on a trusted checkout. Use a clean shell for the documentation warning setting. Run the negative controls below in a disposable working copy, discard the violations, then rerun the clean suite.
6. If using GitHub Actions, review and copy [the inactive workflow example](windows-ci.example.yml) to .github/workflows/windows-ci.yml when authorized. Confirm the repository's default branch, hosted runner labels, Rust installation and reviewed tool versions. Check that the pinned checkout commit corresponds to the reviewed release. No publication permission or benchmark hardware is needed.

## Policy details

The default lint set and warnings-as-errors do not select every restriction. Choose named lints. Keep any broad group at a lower priority than a specific rule, and check the effective levels after a toolchain upgrade. No workspace-wide Clippy restriction group, blanket allowance, warning cap or CI bypass.

Normally return Result from fallible tests. For a deterministic, locally owned test fixture, a reviewer may accept a scoped `#[expect(clippy::expect_used, reason = "deterministic local fixture")]` on that test only. Include a descriptive failure message. Global test allowances stay false. Do not place the exception on a module or a production helper. Under Clippy, an unfulfilled expectation must be investigated and removed if obsolete.

Rustdoc examples are a separate check. Use a useful success example, document units and failure behavior, and prefer examples that actually run. Reserve compile_fail for compiler errors, verifying the intended error. Clippy must be exercised directly. The default workspace test includes eligible library doctests. The initial diagnostic binary alone supplies none.

## Prove each rule is active

Run one temporary violation at a time. Record the **expected named diagnostic**, not just a failing exit status. Verify a clean baseline first and again afterward. Do not commit these violations to the application.

| Control | Change in disposable copy | Expected observation |
| --- | --- | --- |
| Q01 | Add a valid, documented unsafe operation to the portable module once M1 exists. | Compiler rejects unsafe_code. Native adapters can still contain justified unsafe operations. |
| Q02 | Use an unsafe operation without an explicit block inside an unsafe native function. | Compiler rejects unsafe_op_in_unsafe_fn. |
| Q03 | Remove the local safety proof or the Safety section from a public unsafe operation. | Clippy reports undocumented_unsafe_blocks or missing_safety_doc as applicable. Review private API obligations manually. |
| Q04 | Exercise unwrap, expect and explicit panic separately in runtime code using nonconstant inputs. | Clippy reports unwrap_used, expect_used and panic respectively. Returning a typed error passes. |
| Q05 | Add one approved test-only expectation with a matching violation, then remove the violation. | First check passes. Clippy then reports unfulfilled_lint_expectations until the stale expectation is removed. |
| Q06 | Break a documentation link. Separately break an executable library example. | Documentation build reports broken_intra_doc_links. The library doctest fails for the separate example. |
| Q07 | Remove the committed lockfile or introduce a dependency change that requires an update. | Tracked-file or locked-build check fails. CI never rewrites the dependency graph to pass. |
| Q08 | Obstruct advisory retrieval in an isolated trial with an empty database cache. | Audit remains failed or unverified. An unavailable check must not be reported as clean. |

## Continuous delivery policy

The workflow is a future CI example. It runs read-only checks for pull requests, main-branch pushes and manual dispatch, with a weekly advisory-only run. It neither signs nor publishes a package. The Windows job follows the project's tested compiler. The isolated audit job uses the runner's stable compiler to install the pinned advisory tool. Review its compatibility independently.

For a candidate, rerun the full suite against the exact trusted revision, inspect dependency features, licenses, sources and build scripts, then review the export helper separately. Keep the prior artifact and settings backup. Require approval before any future signing or upload. No pull request job receives secrets or access to a physical benchmark PC.

**Tool references** · [Checkout version](https://github.com/actions/checkout/commit/3d3c42e5aac5ba805825da76410c181273ba90b1) · [Cargo audit](https://docs.rs/crate/cargo-audit/0.23.0) · [Clippy configuration](https://doc.rust-lang.org/clippy/lint_configuration.html) · [Lint levels](https://doc.rust-lang.org/rustc/lints/levels.html) · [Actions security](https://docs.github.com/en/actions/reference/security/secure-use)
