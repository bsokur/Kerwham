# Prepare for open-source release

Kerwham is the selected name for the free local recorder. The planned repository is kerwham. This foundation is a private design package. It does not create a repository, grant a license, upload files or authorize distribution.

## Before making a repository public

| Item | Required decision or artifact | Verification |
| --- | --- | --- |
| Project identity | Confirm the owner, maintainers and release channel. | Review trademarks, domains, repository availability, artwork and font notices. Remove personal paths and private traces. |
| Source license | Propose MIT for original project code. Obtain the copyright holder's decision before adding the actual license. | Inventory contributed work and third-party components separately. Check redistribution terms for the selected native builds. |
| Public documentation | Prepare a concise README, capture and privacy guide, supported devices, build instructions, contribution rules, security policy and changelog. | A fresh checkout reproduces the stated build and tests. No samples include real private clips. |
| Contributions | Require focused changes, tests and traces for performance-sensitive work. Keep review and signing permissions separate. | Read-only checks run on untrusted changes. No access to personal devices, credentials or publication tokens. |
| Releases | Identify the trusted revision, locked inputs, approvals, notices, hashes and rollback package. | Review source publication separately from distributing compiled Windows binaries. |

## Compatibility roadmap

Validate Windows 11 x64 first on a named machine. Repeat the actual capture and editing tests on representative integrated and discrete graphics. Publish observed capabilities and known failures. Never present a target as a verified minimum specification.

Evaluate Windows 10 later with exact edition, build, driver and feature availability recorded. Check operating-system support status and process-scoped audio capability before considering a supported configuration. Missing audio isolation never justifies capturing the whole system. A narrower feature set needs an explicit compatibility decision.

## Operational boundary

Issue reports use redacted diagnostics only. Offer a private channel for sensitive reports before public release. Keep the app free of automatic updates, account checks, background network traffic and telemetry. Document manual verification and rollback for users who choose to update.

---

References · [S24](sources.md#s24) · [S47](sources.md#s47) · [S59](sources.md#s59) · [S60](sources.md#s60) · [S61](sources.md#s61) · [S62](sources.md#s62)
