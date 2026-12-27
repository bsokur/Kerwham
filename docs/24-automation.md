# Automate checks, protect releases

Use one small Windows validation job and a separate dependency audit. Start these checks only when the package, lockfile and tested toolchain exist. A hosted runner can verify a build without demonstrating real-time recording performance.

## From change to candidate

| Trigger | Required work | If it fails |
| --- | --- | --- |
| Pull request | Format, run Clippy on all targets with warnings denied, test the locked workspace, build Rustdoc and compile the optimized Windows binaries. | Publish the failing command and diagnostic. Fix the cause or document a narrow, reviewed exception. |
| Pull request and weekly schedule | Check the lockfile against RustSec advisories. Review changes to dependency features, sources, licenses, build scripts and binary provenance. | Triage each finding. A missing advisory database or unavailable check remains unverified. |
| Relevant code change | Re-run the regression corpus, race tests and affected hardware cases. Capture before-and-after allocation and timing data. | Hold performance claims until equivalent runs pass. Retain the smallest failing input. |
| Trusted candidate | Rebuild from a reviewed revision. Verify tool versions, package contents, notices and hashes. Check smoke tests, rollback and the compatibility matrix. | Retain the earlier known-good build. Hold distribution until the failure is resolved. |

## Keep privileges and components separate

Run pull requests on disposable hosted machines with read-only repository permissions, no signing credentials and no secrets. Pin actions to reviewed full commit IDs. Never execute unreviewed contributions on a physical benchmark PC. Use a trusted revision for device runs.

Audit the committed dependency graph without editing it. Evaluate runtime reachability and update deliberately. Record the advisory, affected path, decision, owner, expiry and retest. Check FFmpeg separately because a Rust lockfile does not describe that binary.

## Release is a separate decision

The included example verifies code and checks dependencies. It has no distribution step. Restrict any future signing and publishing to approved, protected revisions. Record approval, immutable package identifiers, verification results and the prior release to restore. A successful pull request never authorizes distribution.

> Keep the tooling small. A new CI job should catch a named failure or replace a documented manual check that has proved unreliable.

---

References · [S22](sources.md#s22) · [S36](sources.md#s36) · [S42](sources.md#s42) · [S46](sources.md#s46) · [S47](sources.md#s47)
