# Settings that explain the tradeoffs

Keep a short first-run path. The Kerwham tray shows status, available history, Save clip, Save sound, Pause and clear, Open gallery, Settings and Quit. Put custom controls behind Advanced.

## Proposed defaults

| Setting | Default | Options and feedback |
| --- | --- | --- |
| Games | Manual, sign-in off | Choose Manual, Approved games or All detected games independently of sign-in. Review approvals and exclusions. Show detection status and provide pause and resume. |
| Quality | Standard | Standard caps output at 1080p60. Economy caps it at 720p30. Both use [Auto bitrate](10-budgets.md) and hardware H.264. |
| Custom | Inactive | Choose Native, 720p, 1080p, 1440p or 4K and 30 or 60 fps. Choose Auto or a fixed target from 1 to 20 Mb/s in whole steps, then 25 to 60 in steps of five. Validate the resolved dimensions and bitrate against the encoder and show them during recording. |
| History | 120 seconds | Accept 15 to 300 whole seconds for both shortcuts. Show estimated seconds before applying, plus the measured playable window while recording. |
| Audio | Individual apps, game only | Choose Individual apps, Automatic tracks or All system audio on Audio mixer. Confirm the scope for automatic app discovery or one selected output, including browser tabs and calls. Keep the microphone independent in all three modes. **Save settings** can [remember each input](26-voice-tracks.md#remembering-a-voice-input) after confirmation. Choose up to two dedicated apps on **Audio mixer**. |
| F8 and F9 playback | Game or System audio and Microphone at 100% when recorded | While idle, use **Audio mixer** to set **In mix** and **Volume %** (0–200) per source. Individual app inclusion starts off. Discovered apps join at 100%. Show peak protection. F8 also keeps all recorded originals. |
| Controls | F8 and F9 | Rebind separately. Show conflicts. Optional short success sound is off. Text confirms the file and duration. |
| Recovery | 30 seconds | Choose 0 to 60 seconds after confirmed game crash. Zero discards immediately. Show countdown and Discard. |
| Resource limits | Conservative | Automatic 60 to 30 fps change is off. Storage cap is off. When set, show folder consumption in GiB and provide manual review. |

Load valid `Kerwham/1` through `Kerwham/4` profiles without changing capture permissions. Validate and ignore obsolete F9 selections. Save `Kerwham/5` with one playback mix and no F9 source fields.

## Changes during recording

Confirm settings that invalidate history before applying. Reset once for a change in source, enabled tracks, dimensions, rate or bitrate. An in-progress sealed save retains its own settings. Lower history by evicting complete old groups and grow it by recording forward.

A larger requested duration does not allocate more memory automatically. At 4 Mb/s, five minutes plus one AAC track needs about 154.8 MB before overhead. At 10 Mb/s the same request needs about 379.8 MB. Explain the difference and offer Economy. Never silently change the preset.

---

References · [S09](sources.md#s09) · [S13](sources.md#s13) · [S58](sources.md#s58)
