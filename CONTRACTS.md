# Kerwham implementation contracts

A design aid for future Rust work. Names describe ownership and behavior. They do not require one trait, crate or thread per row. Keep the first implementation small and private.

## The seam between Windows and the core

| Value | Minimum information | Invariant |
| --- | --- | --- |
| Session | Unique generation, chosen source identity, approved identity, effective preset, enabled source set, timestamp origin | Monotonically advance the generation on restart. Revalidate both the window and owning process. |
| Codec configuration | Generation and format ID, dimensions, pixel aspect and color metadata, H.264 SPS/PPS, AAC configuration and label per enabled source | Immutable. A format change cannot affect a sealed snapshot. |
| Application audio | In Individual apps, two stable application slots follow Game, Microphone and Discord. Store only the slot and executable basename in each clip. | Five independent stereo originals at most. The optional playback mix comes first. The editor exposes all F8 originals. Media labels never authorize recording. |
| System audio | An explicitly authorized playback endpoint replaces the entire process audio plan. Keep its ID local. | One System audio original and an optional independent Microphone. No simultaneous game or app loopback. Loss of the endpoint ends recording. |
| Automatic tracks | Explicit scope covers eligible app trees across Windows playback devices. Keep the game and optional microphone independent. | Reserve three auxiliary clocks. Bind each to one app at first intake. No simultaneous endpoint capture. Freeze assignment at the save request. Keep unassigned tracks out of clips and mix weights. Close clients and retire all workers on every generation change. |
| Playback mix | F8 and F9 share inclusion, 0–200% levels and stereo peak protection. | Encode and index the mix once. Reuse the first original if it alone contributes at 100%. Keep an all-muted mix silent. Preserve originals for editing. Drop alignment and limiter state on generation changes. Mix choices cannot grant capture. |
| Packet | Session, format ID, track, PTS, DTS, duration, independent-start metadata and a charged shared byte handle | One access unit. Times use signed 100 ns ticks. Accept no invalid duration into the finalized index. |
| Group | First video packet ID, start and end times, packet range, independent-start proof | A closed group describes a decodable interval. Only the open tail can gain packets. |
| Replay index | Time-ordered video groups, ordered audio, one generation and accounting | Only its coordinator mutates it. Releasing an index entry does not imply that its bytes are free. |
| Save request | Unique request ID, source generation, F8 or F9, chosen tracks, live or frozen H, duration and resolved destination | Immutable once accepted. Time interval excludes H. No second reservation while busy. |
| Sealed job | Request ID, common clip origin, cutoff, configuration, ordered packet references and expected tracks | Self-contained. No GPU surface or capture handle. A session reset cannot add anything to it. |
| Receipt | Request ID, published path, actual clip duration, audio status and any shortening reason | Exactly one terminal result per accepted job. Acknowledgment is separate from completion. |
| Export plan | Read-only source identity, 1–33 kept ranges, effective boundaries, source map, effective gains, peak protection, mode, format and fresh destination | Preview and output share the same resolved plan. Reject a changed source between preview and execution. |

PTS is presentation time. DTS is decode time. An IDR is an independently decodable H.264 refresh frame. SPS and PPS carry the parameters the decoder needs. An encoder hint alone is insufficient proof of a usable start. Verify the actual bitstream and configuration.

## Who can do what

| Boundary | Behavior | Failure or saturation |
| --- | --- | --- |
| UI to coordinator | Select, resume, pause, save, update settings, stop. Return immediately after dispatch. | Give a visible refusal if a command cannot enter. Stop and privacy invalidation must use a priority path independent of a full inbox. |
| Frame callback to video path | Signal the session event. The media owner reads the timestamp, copies the valid rectangle to an owned surface and releases the Windows frame. | Coalesce notifications and drain the pool. Drop pre-encode work if no slot. Never hold frames for disk I/O. |
| Audio input to encoder | Dedicated process readers wait on a packet event with a bounded timeout. Copy a bounded PCM span with source timestamps into reusable storage. | Release the original packet on its owning thread. Stop and reset if continuity cannot be restored. |
| Encoders to index | Serialize immutable packets via bounded handoffs. Preserve per-track order. Confirm the format ID before admitting a sample. | Reject a late generation. A dropped encoded packet invalidates dependent history, unlike a pre-encode skip. |
| Coordinator to writer | Transfer one sealed ordered snapshot. Pass metadata and shared handles, then release each as written. | A terminal writer error releases outstanding handles, leaving the current generation free to continue. |
| Writer to UI | Return a typed terminal result using the request ID. | An old completion can report its original path. It must never reactivate a previous session or mislabel a pending request. |
| Recorder to editor | Open a separate process in gallery mode or pass one absolute finalized file path. | If unavailable, open the folder. No live recording handles. Both processes honor the same folder budget. |

## Proposed limits to measure

The primary limits are in [the lifecycle](docs/04-lifecycle.md) and [the budget](docs/10-budgets.md). Start with a PCM staging pool capped at 250 ms per enabled input, control backlog 16, one media job per process, one-second status refresh at most while visible, and a 64 KiB tail of diagnostic text per export. Use an explicit hard maximum for negotiated channel count, sample rate, input dimensions and per-packet size before allocating. Derive the limits from supported profiles and test them during M0 to M2.

Use a small maximum of three OS capture surfaces and four owned textures as an initial hypothesis. At native 1080p, three BGRA surfaces and four NV12 textures contain roughly 35.6 MiB before padding, encoder surfaces and driver costs. A 4K source changes that cost even when saving at 1080p. Measure source resolution as well as output. Restrict the first reference fixture to a native 1920 by 1080 source.

## Cancellation and recovery

1. Serialize pause or source invalidation with any pending seal. Stop accepting source data first and invalidate live handles. Give each pending request exactly one canceled result. Block automatic resume after a privacy stop until user action.
2. Unregister callbacks before releasing media devices. Stop new GPU work. Wait for resources that the asynchronous encoder still owns. Do not recycle a texture on submission alone.
3. Use cooperative cancellation for the file job. Do not hold the index lock across a filesystem call. If the writer stays blocked, keep the global quota in force and surface degraded retention. Do not kill a Rust thread or free a handle still in use.
4. On shutdown reject new jobs and cancel the editor child on editor exit. Close handles, join owners and shut down Media Foundation after all callbacks are retired. Test a stuck I/O path explicitly. A deadline signals a shutdown problem and does not authorize unsafe resource release.
5. Keep the observable publication commit point at the successful no-replacement move. Serialize the start of publication with cancellation. Cancellation that wins before the move removes only that job’s temporary file. During the move, await its result. Once committed, report the completed file. Never delete it as rollback.

## Rust adapter review

Keep the admission gate alive until all possible callbacks retire. A registration must not borrow an owner's stack frame. Reject stale work at admission and at dequeue. Even a rejected delivery must complete its required native API pairs without rearming the previous generation. Return owned GPU slots only after all encoder and static-frame references are gone.

Keep application locks unnested. Release guards before calling Windows, dropping COM objects, sending to a channel or waiting for a worker. Treat a worker panic as a failed operation. Admit new work only after the affected state is known valid. Use [the concurrency chapter](docs/20-concurrency.md) and [native safety checks](docs/21-native-safety.md) to review any such change.

## Product text and media state

Use [BRAND.md](BRAND.md) for the wording. An immutable receipt records the result, output type and actual saved duration. Display a local filename and Open folder only after success. Keep filenames and paths out of diagnostics. A failure, cancellation or Busy response must never trigger an F8 or F9 success message or sound. On pause, show that live and frozen history were cleared. A sealed job remains independent.

## Contracts added in revision 0.3

- **Approvals.** Revalidate game identity and every enabled source when starting, with a per-game disclosure of any remembered voice sources. A revoked approval invalidates the generation. No monitor capture, recycled PID or system-mix substitute. User pause survives a new match in the same running instance.
- **Frozen state.** On confirmed abnormal termination, reject new capture callbacks and retire native inputs. Retain complete compressed bytes under the existing quota with independent immutable F8 and F9 cutoffs. Use elapsed monotonic time. Sealing before expiry permits a job to finish. Pending jobs lose the race at expiry. A re-launch does not silently replace a frozen session.
- **Timing.** Both saves target the same 15–300 seconds. F8 starts at a verified IDR with matching format, up to two seconds early. F9 saves only whole AAC packets from the default playback stream inside the requested interval, even before video is ready. Keep each track's AAC configuration and time base. Require one publication receipt and release all charged media on every exit path.
- **Muxer.** Keep the Rust boundary around the pinned libavformat ABI small. State allocation and release pairs, output I/O ownership, post-header time bases, cleanup on trailer failure and packet-reference transfer. Account for staging copies. Every wrapped packet remains valid until its final reader is done. The native one-audio Media Foundation sink is superseded.
- **Storage.** Recorder and editor use short-lived reservation updates coordinated per output directory. Never hold the capture or replay lock for file work. Estimate the clip plus container overhead or reserve a bounded maximum for an export. Recheck and adjust at publication. If space cannot be reserved, stop that write. Exclude controlled temporary data from completed-file counts while charging reservations. Recover reservations only after confirming their owner has exited. External file writers are outside this limit.
- **Editor.** Fast mode resolves kept video starts forward to random-access samples. Precise mode decodes the surrounding GOP and outputs only requested frames. Merge touching or overlapping removals before resolving up to 32 disjoint cuts. Require every kept range to remain playable in original time order. Compose level changes and exclusion rules once, then use the same plan for preview and export. Keep monitor mute local to playback. Limit stereo peaks by default. Apply the same ceiling to live monitoring and rendered mixes, allowing different attack times. Leave direct AAC packet copies unchanged. Provide a single rendered mix for ordinary players. An audio-only file can be previewed or edited without video.
- **Feedback.** Optional sound plays after a committed save only. Game process loopback excludes the recorder. System audio can include feedback sounds played on the selected device. A live microphone may pick up speaker output. Keep the sound off by default and explain the risk.

## Tiny reference trace

A user selects a game, then presses Save 18 seconds after the first independent frame. The UI shows Saving. A second press returns Busy. A generation change before sealing cancels the pending request. A change after sealing leaves the writer with exactly the original bytes. Under no circumstance can the new source appear in that file.

Test those two interleavings deterministically by pausing the writer at seal and publication boundaries. Do not rely on sleeps or wall-clock races.
