# Browse clips only on demand

At M4, Open gallery launches Kerwham Editor for the local clips folder. Opening one clip still works directly. Recording and saving remain available when the gallery is closed or unavailable.

## Keep browsing inexpensive

Enumerate completed MP4, M4A, WAV and MP3 files on demand. Skip temporary outputs, directories and ambiguous links. Present a keyboard-accessible list with name, saved date, size and type. Sort newest first and offer ascending or descending name, date and size with a stable filename tie-breaker.

| Action | Resource rule | Acceptance check |
| --- | --- | --- |
| Open or refresh | Read metadata in bounded batches. | Stay responsive. Show “Suspiciously quiet in here.” only after a successful empty scan. |
| Scroll | Decode thumbnails only for visible video rows. Cancel obsolete work. | Delayed thumbnails never appear on a different item. |
| Open a result | Revalidate identity and load the original read-only. | Missing or replaced items prompt refresh. Audio uses a simple playback view. |
| Delete | Show the selected name and ask for confirmation. Recheck identity immediately before removal. | Cancel, a changed target or denied access leaves files intact. |
| Close | Cancel jobs, release previews and exit the editor. | No background scanner, database, cloud connection or thumbnail service remains. |

## Optional storage limit

Default to unlimited. Show a configurable folder budget in GiB alongside current usage. One GiB equals 1,073,741,824 bytes. Count completed media in the selected folder, including exports. Explain that other software can add or remove files independently.

When enabled, check usage off the capture thread before admitting a write. Coordinate recorder and editor reservations for the same folder. Warn and block new writes that would exceed the limit. Recheck actual size and available space before publication. Release reservations after completion or failure.

Offer Review clips, Change folder or Adjust limit. Never evict existing media automatically. Test exact fit, one byte over, simultaneous saves and exports, external changes and a reduced limit below current usage. Browsing and user-confirmed deletion must remain possible while writes are blocked.

---

References · [S14](sources.md#s14) · [S16](sources.md#s16) · [S17](sources.md#s17) · [S18](sources.md#s18)
