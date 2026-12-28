# Core recording requirements

These ten behaviors protect the player and the source files. Chapter 30 adds the approved workflows. Use each R number with its matching T case when reviewing implementation.

| ID | Acceptance condition | Test |
| --- | --- | --- |
| R01 | First launch is idle. A second launch opens the existing controls. With no matching approval or manual selection, there is no capture, reserved replay payload or editor. | T01 |
| R02 | Use one window authorized by manual selection or the active game policy and only enabled, independently authorized audio sources. Display active sources. Automatic tracks requires explicit consent across outputs and keeps game, microphone and up to three app trees separate. Capture a playback device only after explicit selection. Never fall back to desktop capture or a different audio source. | T02 |
| R03 | F8 and F9 target the configured 15 to 300 seconds. When history permits, F8 begins at most two seconds early at a verified independent frame. F9 uses complete AAC packets within the requested interval. Report actual duration when limited. | T03 |
| R04 | Acknowledge either shortcut within 100 ms at p95. A held key triggers once. When the writer is occupied, report Busy. A binding conflict offers rebinding and tray controls. | T04 |
| R05 | F8 saves H.264 MP4 with one labeled AAC stream per enabled source and a default [playback mix](26-voice-tracks.md) when applicable. Video-only is explicit. Verify before reporting success. Existing files survive every failure. | T05 |
| R06 | Pause, lock, sleep, source change or revoked permission stops intake and clears live history. Only a confirmed unexpected game exit may enter the frozen state in R14. | T06 |
| R07 | Bound memory even during a stalled save. Show actual retained seconds and the reason a requested interval is unavailable. Never block the frame callback waiting for space. | T07 |
| R08 | Preview and export use the same resolved selection. Muting all sources produces a video-only copy. Keep the source byte-for-byte unchanged. | T08 |
| R09 | Extract only the chosen sound and interval. Disable extraction when no source track is available. Cancellation leaves no new final file if it wins before publication. | T09 |
| R10 | Persist valid settings locally. Reject invalid configuration without broadening capture. Support offline operation, standard privileges, clean shutdown and recovery. | T10 |

## When goals conflict

Protect privacy and existing files first. Then preserve responsiveness, enforce resource bounds and keep a decodable clip. Never conceal a shortened replay or label an Economy result as Standard.

---

References · [S13](sources.md#s13) · [S53](sources.md#s53)
