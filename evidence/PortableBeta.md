# Portable beta · Windows 11 x64

**Clean-folder checks passed on 28 December 2026.** This private test build covers the recorder and editor on one Windows PC. [R20 / T20](../templates/acceptance.md) and [public release verification](../docs/16-release.md) remain open.

## Tested artifact

Built from Git tree `dd09128364e76ca289928eac76135100c2a7f259`, committed as `14b3ee8dd3de2e29be111867949937a20e3887d6`. The [builder](../tools/New-PortableBeta.ps1) compiled the clean source archive included in the ZIP. All 138 source entries matched the selected revision after Git text normalization. The ZIP had 18 entries and measured 2,391,011 bytes.

| File | SHA-256 |
| --- | --- |
| `Kerwham-Beta-x64-dd09128364.zip` | `91026B0DDB0E208945DCE860D06EEC4917763709A382ED53951B42110B46EADE` |
| `kerwham.exe` | `D11FF5505ADE2C734361177A3686368A42BF64369639B8AC88E7365B148E1DDF` |
| `kerwham-editor.exe` | `17F3086DE40A7CE81D871788BDA76B6EFBD048EECE312BCB478AE7EED3F9A87A` |
| `Kerwham-Setup.exe` | `17D676DC37FC4D44643098DE29D88735D16D04D3DFF778C8E3B7DDD8F9EFA130` |
| `Kerwham-source.zip` | `AC9CE9ABB0E9B131F7A345899B373393F786FEF1987B2E18D1B19EFD7043DFB7` |

The other files are [START-HERE.txt](../templates/beta/START-HERE.txt), a 17-file SHA-256 manifest and 12 [notices](../tools/Write-BetaNotices.ps1) covering Kerwham, Space Grotesk, 18 locked third-party packages, Rust and the media supplier. The ZIP excludes Git history, live settings, media, SDK binaries, PDBs and developer build directories. Path checks covered the profile, project, SDK and temporary directory in source and package files. The three binaries have basename-only PDB references. A second build to the occupied ZIP path stopped without changing its hash.

## Test environment

- Non-elevated Windows 11 Home x64, build 26300.10251. Windows listed Radeon RX 6800M driver 32.0.21045.35002 and integrated AMD Radeon Graphics driver 31.0.21923.11000. The test did not log which adapter Windows chose.
- Rust 1.101.0 MSVC, Cargo 1.101.0, x64 MSVC 14.52.37025 toolset, Windows SDK 10.0.26100.0, Git 2.52.0.windows.1, PowerShell 7.7.0, Windows curl 8.23.0 and bsdtar 3.8.9.
- The release build used the locked dependencies offline, static MSVC runtime, stripped debug information, remapped paths and the `beta-setup` feature. DUMPBIN showed no dynamic Visual C++ runtime imports in the three executables. Only the recorder imports FFmpeg DLLs directly, namely avformat 63, avcodec 63, avutil 61 and swresample 7.
- [Gyan 9.1 full shared](https://github.com/GyanD/codexffmpeg/releases/tag/9.1), compiler GCC 16.2.0. The 62,725,208-byte vendor archive matched [the supplier checksum](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z.sha256) `6BC6F09CD4379ED914489728044C1E0115861A9D47F7A1C07D71B8BEC02708D7`. FFmpeg, FFprobe and their seven DLLs matched [the individual pins](../src/media_tools.rs).

## Results

| Check | Observed result |
| --- | --- |
| Staged source | Formatting, Clippy and Rustdoc with warnings denied passed. 234 standard tests passed, 91 were ignored in that run. Nine additional generated-media tests passed. The library-only run passed 60 tests. |
| Relocation | Extracted to new folders with spaces and Greek or CJK characters. A separate working directory, system-only PATH and no SDK variables sufficed. An early tar failure with non-ASCII arguments was fixed by using a Unicode working directory and relative ASCII archive names. |
| Online setup | Declining the prompt left no setup directory. Accepting it downloaded the pinned archive over HTTPS, verified and staged nine files and removed the temporary download. The packaged editor then completed its runtime check. |
| Offline setup | A corrupt archive failed before installing DLLs. The original archive worked, a removed FFprobe was restored with the same hash, and repeat setup succeeded without an archive. The editor failed before setup. Both setup and editor rejected a modified FFprobe. |
| Editor | [The packaged check](../src/editor/runtime_check.rs) generated two seconds of H.264/AAC, selected 0.2–1.2 s, exported Precise MP4 and MP3 and verified and decoded both outputs. |
| Recorder without editor | After removing the editor, `--m0b` used the hardware encoder with generated 1080p60 video and synthetic AAC. FFprobe confirmed eight H.264 MP4s covering all zero-to-three track combinations and five AAC-only M4As. All 13 fully decoded with FFmpeg error escalation. A separate `--m0b-audio` run produced five more M4As that also passed. |

[Setup](../src/beta/main.rs) runs only when explicitly launched. It keeps a read lease on the verified archive while Windows tar extracts a fixed list to a new folder. It holds each verified output by its exclusive handle during [no-replace publication](../src/output/rename.rs). The [editor](../src/editor/sdk.rs) pins the local directory chain and validated files until exit. The recorder's four DLLs load before Rust starts. Use a private folder and verify the original ZIP with the sender before running any executable.

## Reproduce

Use a clean checkout of the tested revision in a PowerShell 7.3+ x64 developer shell with the [Windows prerequisites](../README.md#windows-diagnostic), the pinned Rust documentation component, and the original [full shared archive](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) plus its extracted SDK. ZIP timestamps can vary on a rebuild. The hashes above identify the actual tested files.

```powershell
$env:KERWHAM_FFMPEG = (Resolve-Path -LiteralPath (Read-Host 'Extracted SDK root')).Path
$archive = (Resolve-Path -LiteralPath (Read-Host 'Vendor .7z file')).Path
cargo fetch --locked
cargo fmt --all -- --check
cargo clippy --release --offline --locked --workspace --all-targets --features beta-setup -- -D warnings
cargo test --release --offline --locked --workspace --features beta-setup
cargo test --release --offline --locked --bin kerwham-editor --features beta-setup -- --ignored --test-threads=1 runtime_check:: render::tests:: boundaries::
cargo test --release --offline --locked --no-default-features
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc --release --no-deps --locked --offline --features beta-setup
$package = .\tools\New-PortableBeta.ps1 -Revision 14b3ee8dd3de2e29be111867949937a20e3887d6
.\tools\Test-PortableBeta.ps1 -Zip $package.Path -Archive $archive
.\tools\Test-PortableBeta.ps1 -Zip $package.Path -Archive $archive -Video
$package | Format-List Hash,Path
```

For the network path, extract a second copy. Run setup once with **N**, then again with **Y**. After **Ready**, run `Start-Process .\kerwham-editor.exe -ArgumentList '--check-runtime' -Wait -PassThru` in the extracted app folder and check for exit code 0.

## Limits

This is an unsigned beta. The clean folders were on the development PC. A fresh Windows installation, a second user's GPU, live game capture, keyboard shortcuts, device inputs, sign-in behavior and upgrade or rollback were outside this run. No existing recorder session was restarted. A fresh RustSec audit was unavailable. The vendor's complete third-party source and redistribution review remains open, so the shareable ZIP leaves out its binaries. Share the original ZIP only. Settings and clips remain in the user's normal Windows locations.
