# Trust and failure recovery

Use standard user privileges. The tray shows which game and audio sources are active, what history remains and how to stop capture immediately.

## Data boundaries

- **Consent.** Login startup and automatic game capture require separate opt-ins. Confirm each automatic mode and explain the chance of false matches before enabling All detected games. Honor exclusions in both modes. Stay idle if identity is uncertain. Record game audio by default and explain that it can include voices. The microphone always requires its own consent. In Individual apps, confirm Discord and other apps separately. [Automatic tracks](26-voice-tracks.md#automatic-tracks) requires consent for eligible app trees across outputs, including browsers and calls. Confirm again before saving that mode. All system audio requires confirmation for the selected playback device, including calls, notifications and sounds from excluded games. Remembering a device requires a separate confirmation.
- **Controls.** Register only configured shortcuts. Never monitor global input, hook games or request elevation. Pause clears live and frozen history. Already sealed user requests may finish.
- **Storage.** Keep unsaved media in memory. Windows paging and crash dumps remain possible. Keep settings local. Explain that a separately synced destination could upload files. Neither process contacts a cloud service.
- **Diagnostics.** Bound counters and recent errors. Include stage, class, elapsed time, queued bytes, drops, retained duration and encoder. Exclude titles, names, paths, recordings and input. Export only on request.

## Recovery the player can act on

| Condition | User feedback | Internal response |
| --- | --- | --- |
| Unsupported GPU | Hardware unavailable. Retry. | Retire partial resources. Never silently encode on CPU. |
| Temporary audio loss | Reconnect the original devices to resume automatically. | Retire capture and clear live history. Retry only the authorized sources. Pause, lock or sleep cancels recovery. |
| Key conflict | Rebind or use tray controls. | Keep other bindings usable. Never intercept keystrokes. |
| Writer occupied | Busy. Wait for the current save. | Reject duplicates. Keep servicing privacy events. |
| Storage limit or access failure | Save blocked. Review storage or change folder. | Preserve history where possible. Never delete clips automatically. |
| Invalid settings | Review settings before capture. | Preserve the invalid file and start idle. |
| Editor failure | Export failed. Original preserved. | Reap the child, remove only its temporary file and continue recording. |

Accept local regular files only. Reject shares, devices and ambiguous links. Launch trusted helpers by absolute path with separate arguments. Test offline operation, screen reader feedback and exit without saving.

---

References · [S07](sources.md#s07) · [S13](sources.md#s13) · [S18](sources.md#s18) · [S57](sources.md#s57)
