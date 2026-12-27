# Engineering sources

API, compatibility, distribution and measurement references reviewed on 27 December 2026. Targets and acceptance criteria are project decisions. No source certifies the proposed utility. S10 to S12 describe the previous native MP4 sink and its limits. The active design uses libavformat as described in S53 and S54.

### S01

Microsoft · [Rust bindings for Windows APIs](https://github.com/microsoft/windows-rs)

### S02

Microsoft · [Windows Graphics Capture, surfaces and timestamps](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture)

### S03

Microsoft · [MFTEnum2 and adapter-specific hardware transforms](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mftenum2)

### S04

Microsoft · [Media buffers for DXGI surfaces](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfcreatedxgisurfacebuffer)

### S05

Microsoft · [Asynchronous transform events](https://learn.microsoft.com/en-us/windows/win32/medfound/asynchronous-mfts)

### S06

Microsoft · [Clean points and random access](https://learn.microsoft.com/en-us/windows/win32/medfound/mfsampleextension-cleanpoint-attribute)

### S07

Microsoft · [Process loopback audio capture sample](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)

### S08

Microsoft · [WASAPI packets, flags and QPC timestamps](https://learn.microsoft.com/en-us/windows/win32/api/audioclient/nf-audioclient-iaudiocaptureclient-getbuffer)

### S09

Microsoft · [AAC encoder formats and packet size](https://learn.microsoft.com/en-us/windows/win32/medfound/aac-encoder)

### S10

Microsoft · [MP4 sink stream limits and seekable output](https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nf-mfidl-mfcreatempeg4mediasink)

### S11

Microsoft · [MP4 sample formats and decode order](https://learn.microsoft.com/en-us/windows/win32/medfound/mpeg-4-file-sink)

### S12

Microsoft · [Sink writer finalization](https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/nf-mfreadwrite-imfsinkwriter-finalize)

### S13

Microsoft · [Hotkey registration and repeat suppression](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey)

### S14

Microsoft · [Media Engine playback interface](https://learn.microsoft.com/en-us/windows/win32/api/mfmediaengine/nn-mfmediaengine-imfmediaengine)

### S15

FFmpeg · [Stream copy, seeking and explicit mapping](https://ffmpeg.org/ffmpeg.html)

### S16

Rust · [File renaming and replacement semantics](https://doc.rust-lang.org/std/fs/fn.rename.html)

### S17

Microsoft · [MoveFileExW flags and behavior](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)

### S18

Rust · [Command arguments and process configuration](https://doc.rust-lang.org/std/process/struct.Command.html)

### S19

Microsoft · [Process CPU time counters](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes)

### S20

Microsoft · [Private working set and memory counters](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2)

### S21

PresentMon · [Console capture and per-frame metric definitions](https://github.com/GameTechDev/PresentMon/blob/main/README-ConsoleApplication.md)

### S22

Rust · [Cargo manifests and lockfiles](https://doc.rust-lang.org/cargo/guide/cargo-toml-vs-cargo-lock.html)

### S23

Rust · [Explicit unsafe operations in the 2024 edition](https://doc.rust-lang.org/edition-guide/rust-2024/unsafe-op-in-unsafe-fn.html)

### S24

FFmpeg · [Distribution checklist and build considerations](https://ffmpeg.org/legal.html)

### S25

Medal · [Recording buffer options](https://support.medal.tv/support/solutions/articles/48001165759-what-is-the-recording-buffer-)

### S26

Medal · [Quality and encoder settings](https://support.medal.tv/support/solutions/articles/48001159618-video-quality-settings-guide)

### S27

Rust · [Ownership, references and borrowing](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html)

### S28

Rust · [Shared ownership and thread safety with Arc](https://doc.rust-lang.org/std/sync/struct.Arc.html)

### S29

Rust · [Single-threaded sharing with Rc](https://doc.rust-lang.org/std/rc/struct.Rc.html)

### S30

Rust · [Clone-on-write values with Cow](https://doc.rust-lang.org/std/borrow/enum.Cow.html)

### S31

Rust · [Trait objects and dynamic dispatch](https://doc.rust-lang.org/book/ch18-02-trait-objects.html)

### S32

Rust · [Recoverable errors and propagation](https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html)

### S33

Rust · [Mutex poisoning and recovery](https://doc.rust-lang.org/std/sync/struct.Mutex.html)

### S34

Rust · [Foreign functions, callbacks and unwinding](https://doc.rust-lang.org/nomicon/ffi.html)

### S35

Microsoft · [Direct3D 11 multithreading and context ownership](https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-render-multi-thread-intro)

### S36

Rust · [Cargo manifest lint configuration](https://doc.rust-lang.org/cargo/reference/manifest.html#the-lints-section)

### S37

Rust · [Compiler lint levels and overrides](https://doc.rust-lang.org/rustc/lints/levels.html)

### S38

Clippy · [Selecting lint groups](https://doc.rust-lang.org/stable/clippy/lints.html)

### S39

Clippy · [Restrictions and individual lint definitions](https://clippy.rust-lang.org/stable/index.html)

### S40

Clippy · [Test-specific configuration](https://doc.rust-lang.org/clippy/lint_configuration.html)

### S41

Rustdoc · [Documentation examples and tests](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html)

### S42

Cargo · [Target selection and locked tests](https://doc.rust-lang.org/cargo/commands/cargo-test.html)

### S43

Proptest · [Failure persistence and reproducibility](https://proptest-rs.github.io/proptest/proptest/failure-persistence.html)

### S44

Loom · [Exploring synchronization schedules](https://docs.rs/loom/latest/loom/)

### S45

Rust Fuzz · [Isolated development toolchain setup](https://rust-fuzz.github.io/book/cargo-fuzz/setup.html)

### S46

RustSec · [Cargo audit usage and lockfile checks](https://docs.rs/crate/cargo-audit/0.23.0)

### S47

GitHub · [Secure use of Actions](https://docs.github.com/en/actions/reference/security/secure-use)

### S48

Rust Perf Book · [Heap allocation profiling](https://nnethercote.github.io/perf-book/heap-allocations.html)

### S49

Rust · [API documentation checklist](https://rust-lang.github.io/api-guidelines/documentation.html)

### S50

Rust · [Traits and generics](https://doc.rust-lang.org/book/ch10-02-traits.html)

### S51

Rust · [Managed allocations with Box](https://doc.rust-lang.org/std/boxed/struct.Box.html)

### S52

Microsoft · [Revoking events and callback lifetimes](https://learn.microsoft.com/en-us/windows/apps/develop/cpp-winrt/handle-events)

### S53

FFmpeg · [Output streams, time bases and packet writing](https://ffmpeg.org/doxygen/trunk/group__lavf__encoding.html)

### S54

FFmpeg · [MP4 container behavior and output options](https://ffmpeg.org/ffmpeg-formats.html)

### S55

FFmpeg · [Mixing, trimming and volume controls](https://ffmpeg.org/ffmpeg-filters.html)

### S56

FFmpeg · [MP3 encoder and build options](https://ffmpeg.org/ffmpeg-codecs.html)

### S57

Microsoft · [Desktop microphone capture](https://learn.microsoft.com/en-us/windows/win32/coreaudio/capturing-a-stream)

### S58

Microsoft · [Managing desktop app startup](https://support.microsoft.com/en-us/windows/configure-startup-applications-in-windows-115a420a-0bff-4a6f-90e0-1934c844e473)

### S59

Microsoft · [Windows lifecycle and support dates](https://learn.microsoft.com/en-us/lifecycle/products/windows-10-home-and-pro)

### S60

GitHub · [Public projects and open-source licensing](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository)

### S61

GitHub · [Contributing guidelines for repositories](https://docs.github.com/en/communities/setting-up-your-project-for-healthy-contributions/setting-guidelines-for-repository-contributors)

### S62

GitHub · [Security policy and reporting guidance](https://docs.github.com/en/code-security/getting-started/adding-a-security-policy-to-your-repository)

### S63

Microsoft · [Process termination status and error conditions](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getexitcodeprocess)

### S64

Microsoft · [Window event notifications and callback constraints](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook)
