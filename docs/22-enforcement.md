# Enforce the rules in review and CI

The compiler, Clippy and human review cover different risks. Merge the supplied lint table into the package manifest when the first Cargo package is created. Nothing in this design package starts a build.

## Enforcement map

| Scope | Rule | How to verify |
| --- | --- | --- |
| Portable replay core | Apply forbid(unsafe_code) at its module root. Keep it out of Windows adapter modules. | Introduce a temporary unsafe operation there. Compilation must fail for unsafe_code even if the block has a safety comment. |
| Package | Deny unsafe_op_in_unsafe_fn. Require explicit blocks. | An unchecked operation directly in an unsafe function must fail the compiler check. |
| Native adapters | Deny undocumented_unsafe_blocks and missing_safety_doc through Clippy. | A missing block explanation or missing public unsafe API contract must fail the respective check. Review private contracts manually. |
| Runtime and tests | Deny unwrap_used, expect_used and panic. Permit a reviewed, narrowly scoped expectation in a deterministic test only. | A production unwrap must fail Clippy. A test using Result should pass without an exemption. |
| Documentation | Deny broken Rustdoc links. Build docs with warnings denied. Keep representative public examples executable. | Break a link in a disposable copy. Run the documentation build and check the diagnostic. |

## Document the caller's contract

Write a one-sentence summary for each public item. Specify units, ownership, side effects, timing, thread affinity and whether a call blocks. Include Errors, Panics and Safety sections where relevant. Show a successful example and document cancellation or cleanup. Explain internal invariants close to the code that maintains them.

Library examples run under the normal workspace test command. A binary-only milestone has no library doctests. Use compile-fail examples for compiler-enforced misuse and verify the expected diagnostic. Use the actual Clippy command to test lint policy.

## Exceptions stay local

Keep global test exemptions off. Prefer propagating a fixture error. When a specific fixture warrants expect, apply a single test-level lint expectation with a reason. Review it when Clippy reports it unfulfilled. Never weaken an entire module or globally disable a warning to get a clean build.

---

References · [S23](sources.md#s23) · [S36](sources.md#s36) · [S37](sources.md#s37) · [S38](sources.md#s38) · [S39](sources.md#s39) · [S40](sources.md#s40) · [S41](sources.md#s41) · [S42](sources.md#s42) · [S49](sources.md#s49)
