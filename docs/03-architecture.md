# Two processes, one file boundary

M0 builds only kerwham.exe. Add the portable replay library at M1. At M4 the same Rust package also builds kerwham-editor.exe. The recorder owns live state. The editor and gallery open completed local files. Either process can run alone.

<!-- visual:architecture -->
```mermaid
flowchart TD
    A["Authorized game window"] --> B["D3D11 and H.264"]
    C["Enabled sources"] --> D["AAC per source"]
    B --> E["Bounded replay"]
    D --> E
    F["F8 or F9"] --> G["Save worker"]
    E --> G
    G --> H["MP4 or M4A"]
    H --> I["Gallery and editor"]
    I --> J["Exported copy"]
```

## Ownership and dependencies

| Module | Owns | May depend on |
| --- | --- | --- |
| replay_core | Clock, track IDs, packet accounting, selection and state transitions. | Rust standard library. No native handles, I/O or implicit clock reads. |
| win_media | Capture, per-source audio, GPU conversion, hardware video encoding and AAC encoders. | Core types and narrowly enabled Windows APIs. |
| recorder | Game approval, startup, tray, hotkeys, frozen history and on-demand diagnostics. | Core, platform adapters, settings and writer. |
| writer | One immutable save, MP4 or M4A muxing, validation and outcome. | Charged packet owners, a pinned libavformat adapter and local file policy. |
| editor | Gallery, playback, tracks, intervals and cancellable export. | Shared output rules, playback and a reviewed FFmpeg helper. No live recorder handle. |

## Keep expensive work off the capture path

- **Single owner.** One coordinator changes session state. The writer receives immutable media references. Reserve storage off the capture path. Release the accounting lock before file I/O.
- **On demand.** Run the FFmpeg executable only for editor work. The recorder uses the muxing library on its writer thread. No hidden browser, media database, resident gallery or video re-encode on F8.
- **Small interfaces.** Inject time and hardware substitutes only where useful. Gate editor dependencies separately. Test recording with the editor removed.

> The first media proof must verify the chosen muxer. A single-track test alone cannot validate the separate voice tracks.

---

References · [S01](sources.md#s01) · [S02](sources.md#s02) · [S07](sources.md#s07) · [S14](sources.md#s14) · [S53](sources.md#s53)
