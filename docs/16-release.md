# A release that can be reproduced

From M4, test kerwham.exe independently of kerwham-editor.exe. The recorder requires its approved muxing libraries. The gallery and export helper remain optional.

## Build and review

| When | Evidence |
| --- | --- |
| Each change | Apply chapter 24. Review ownership, unsafe operations, consent boundaries, Rustdoc and regression results. Never merge a known data-loss defect. |
| Capture changes | Repeat marker, allocation, crash, source-isolation and callback tests. Record the GPU, driver and encoder. Compare all five regression signals. |
| Dependency changes | Review Cargo.lock, features, license, advisories and binary provenance. Pin the muxing libraries separately from the export helper. Record the toolchain and exact native build configuration. |
| Candidate build | Build from a reviewed revision on a clean system. Record compiler, adapter, component versions, release hashes, tests and all package contents. Verify a standard-user installation. |

## Native components

Document the libavformat ABI and supporting libraries. Use an explicit trusted location. Fail clearly on a missing or incompatible dependency. The recorder must not launch the editor helper as a background fallback. Test an installation missing only the editor.

Review the exact FFmpeg builds, enabled codecs and external libraries, notices, patches, distribution conditions and corresponding source materials. Check precise video export and MP3 encoding on a clean machine. Keep a feature unavailable with a clear explanation if a codec is missing. Mark the release incomplete until required modes work on supported configurations.

## Upgrade and rollback

Back up valid settings before migration. Older settings never grant voice capture, background startup or game approvals. Reject unknown future schemas without rewriting them. Rollback uses the earlier binaries and compatible settings. Uninstall removes the registration it created and preserves saved clips by default.

## Release decision

Block unintended recording, overwrites, corrupt clips, unbounded growth, silent fallback and broken shutdown. Investigate missed budgets using matched results. Record tested hardware, limitations and packaging review. Follow chapter 29 for the public repository and its independent approvals.

> A Windows 11 test cannot establish Windows 10 support. Maintain a separate compatibility record for every advertised platform.

---

References · [S22](sources.md#s22) · [S24](sources.md#s24) · [S46](sources.md#s46) · [S47](sources.md#s47) · [S53](sources.md#s53) · [S60](sources.md#s60)
