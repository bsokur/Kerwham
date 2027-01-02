# Using Kerwham

[Overview](../README.md) · [First clip](../README.md#save-your-first-clip) · [Recording quality](#recording-quality) · [Game detection](#automatic-game-recording) · [Audio](#choose-an-audio-mode) · [Editor](#gallery-and-clip-editor) · [Beta feedback](beta-feedback.md)

## Check your download

Get the installer or portable ZIP from the [public beta release](https://github.com/bsokur/Kerwham/releases/tag/v0.1.0-beta.2). The files are unsigned. Keep Windows protections enabled. Before opening a download, run the matching command in PowerShell in your download folder.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\KerwhamSetup.exe
Get-FileHash -Algorithm SHA256 -LiteralPath .\Kerwham-0.1.0-beta.2-x64-5dc79aaf86.zip
```

Compare all 64 characters with the matching entry in the [M5 report](../evidence/M5.md#candidate-identity) or `SHA256SUMS.txt` on the release page. Stop if they differ. If you already use Kerwham, follow [Updates and rollback](#updates-and-rollback) first.

## Windows installer

Close the editor and quit Kerwham from the tray before running **KerwhamSetup.exe**. Setup installs the recorder and editor for your Windows account. It downloads and verifies about 60 MiB of FFmpeg media tools once. Start **Kerwham** from the Start menu. Review your audio sources before selecting a game.

## Portable beta

Choose **Kerwham-0.1.0-beta.2-x64-5dc79aaf86.zip**. GitHub's source archives require compilation.

1. Extract the verified ZIP into a new private folder on a local fixed drive.
2. Open **Kerwham-Setup.exe** once. Type **Y** and press **Enter** to download about 60 MiB from [Gyan](https://www.gyan.dev/ffmpeg/builds/). Setup checks the archive and [nine media files](../src/media_tools.rs) before use. For offline setup, put the exact [9.1 full shared archive](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) beside setup first.
3. When setup says **Ready**, open **kerwham.exe**. Review the audio sources, choose a visible SDR window and wait for playable history. Press **F8**, then **Open gallery** to edit the clip. Capture and editing run offline.

Keep the folder together. Run setup again to verify the media files or restore missing ones. Settings stay in the current Windows profile, and clips default to `Videos\Clips`. Disable sign-in startup and quit from the tray before moving or deleting the app. See [the tester guide](../templates/beta/START-HERE.txt) for rollback and troubleshooting.

## Updates and rollback

1. Let saves finish. Turn off sign-in startup, choose **Manual**, quit from the tray and close the editor. Keep the earlier installer or ZIP and its checksum. Keep clips outside the app folder.
2. Copy `%LOCALAPPDATA%\Kerwham\settings.v1` to a private backup if it exists. It can include device identifiers, application paths and recording permissions. Never attach it to a report.
3. For an installed beta, uninstall the previous version in Windows Settings before installing another one. A nonempty app folder blocks installation. Review leftover files before moving them. For a portable beta, extract into a new folder and keep the old folder.
4. Open Kerwham and check the audio sources, game rules and clips folder. Test a short clip before re-enabling automatic recording or sign-in startup.

The first save over a valid settings file from versions 1–4 preserves the old bytes as `settings.pre-v5.bak` beside `settings.v1`. A different backup, corrupt settings or a newer format blocks replacement. Quit the app and move the conflicting file to private storage before retrying. Opening Kerwham never restores permissions from the backup.

To roll back, quit both apps, keep the new settings separately and return to the earlier package. Start with no `settings.v1` for a fresh profile. If you restore a compatible backup instead, check it first. **A backup can re-enable permissions that you later revoked.** The automatic backup protects the first format upgrade only. Keep your own copy for updates within the same format.

## Desktop controls

If you [built from source](build-and-test.md#windows-diagnostic), launch `target\release\kerwham.exe` or run the following in PowerShell.

```powershell
Start-Process .\target\release\kerwham.exe
```

The status strip shows whether capture is off, recording or frozen. The capture controls, clips folder and **Open gallery** stay visible on all six tabs. Use **Ctrl+Tab** and **Ctrl+Shift+Tab** to change tabs without losing edits. **Tab** moves between controls. Switches show **On** or **Off**, and a down arrow opens a menu. See the [Settings checks and timings](../evidence/M3.md#settings-redesign).

1. In **Recording**, set **Replay length** from 15 to 300 seconds. Choose [resolution, frame rate and bitrate](#recording-quality) in **Advanced**. The estimate includes the enabled audio tracks and any playback mix. Live status shows playable history.
2. Review **Audio tracks**. Game audio includes in-game voices. Choose [what to record](#choose-an-audio-mode) and enable your microphone only with consent. Use **Audio mixer** to set the shared mix and click **Save settings**.
3. Select **Choose window** to start the Windows picker. If Windows leaves the picker window in the background, click it within 30 seconds. Select one visible SDR window. Keep it visible at the same size. Canceling leaves capture off.
4. Use **Save clip** (F8) for MP4 or **Save sound** (F9) for an audio-only M4A of the same replay length. Change the keys independently from F1 through F11. If a shortcut is taken, use the buttons or right-click the mint **K** in the notification area. **Open folder** shows completed files.
5. **Pause and clear** stops capture and discards history. A sealed save can finish. After a confirmed crash, save before the countdown ends or discard the replay. Set recovery to 0–60 seconds. Zero disables it.

Closing settings or pressing Escape hides the window. **Recording continues in the tray.** Click the tray icon to reopen settings. Use **Quit Kerwham** from its menu or press Ctrl+Q inside the window to exit.

On **Storage**, check the folder's media usage or set a 1–999 GiB limit. Zero means unlimited. Kerwham counts completed MP4, M4A, WAV and MP3 files in that folder. It blocks saves over the limit and never deletes clips for you. Other apps can change usage independently. Choose **Open folder** to review files. The optional Windows sound plays only after a verified save reaches its final filename.

While recording, enter a different length from 15 to 300 seconds and click **Save replay length**. This changes the live replay and saves the length for future recordings. Other unsaved settings stay separate. The button turns grey again when you save the change or return to the current length. If saving fails, click it again to retry. A shorter replay drops older footage. A longer replay fills as you record.

Changing recording quality or audio inputs during capture asks before stopping and clearing history. Choose a window again to resume.

**Diagnostics** samples once per second while visible. It shows CPU share, private memory, encoder ID, video rate, frame skips, replay usage and save time. **Buffer** counts encoded bytes held in memory. **Save payload** counts the media bytes still to write, including each copy of repeated silence in the file. Audio offsets compare encoded track ends with the most recent finalized video frame. They do not measure perceived lip sync. **Save redacted report** writes a new text file in the clips folder without window titles, paths, device names or recordings.

If a save takes unusually long, open **Diagnostics** during the same recording. Once **Last save** shows a time, click **Save redacted report**. The report breaks down the last and slowest successful saves in milliseconds. A high **sync** time means Kerwham waited for Windows to finish writing the file. A high **verify** time means most of the delay came from checking the saved media.

While idle, **Save settings** is greyed out until you make a change. Both **Save settings** and **Save replay length** briefly show **Saved** after a successful save. If a write fails, the button stays available so you can retry. Kerwham stores preferences in `%LOCALAPPDATA%\Kerwham\settings.v1`.

Clips default to the Windows Videos folder under `Clips`. Choose an existing folder on a fixed local drive. A sync client may upload files placed in a synced folder.

### Clip verification

While capture is off, open **Settings → Advanced → Clip verification** and choose a mode. Click **Save settings** to keep your choice. Existing profiles start on **Fast**.

- **Fast** checks every video packet's structure and timing. It decodes the keyframes and tests playback near the middle and end. It saves sooner but can miss damage between those checks.
- **Full** decodes every video frame using two CPU threads, then runs the same playback checks. It takes longer and can use more CPU while saving.

Both modes keep the original video quality and check every audio track. **Save sound** is unchanged. If you plan to return to an older build, save **Fast** first so that build can read your settings.

### Recording quality

Open **Settings → Advanced → Size** while idle. **Standard** caps recordings at 1080p and 60 fps. **Economy** caps them at 720p and 30 fps. Both use **Auto** bitrate. Changing size, frame rate or bitrate selects **Custom**. Click **Save settings** to keep your choices.

**Use display GPU** is an optional setting for laptops where one GPU runs the game and another drives the screen. While idle, turn it on under **Advanced**, click **Save settings** and start a new capture. Check **Diagnostics** for **Display GPU · Direct3D 12 H.264**. Your size, frame rate, bitrate and audio settings stay the same. The display GPU must support hardware H.264 Main at the chosen size and rate. If capture fails, turn the switch off and save again. Do this before returning to an older build as well.

The lower-memory encoder activates automatically on the integrated Radeon `1002:1638` when this option is on, the output resolves to 1920 × 1080 at 60 fps and 10 Mb/s, and the driver supports the required features. Other display configurations keep the existing hardware encoder. The default Media Foundation path is unchanged.

| Size | Maximum output | Auto at 30 fps | Auto at 60 fps |
| --- | --- | ---: | ---: |
| Native | Window size up to 3840 × 2160 | Based on actual size | Based on actual size |
| 720p | 1280 × 720 | 4 Mb/s | 6 Mb/s |
| 1080p | 1920 × 1080 | 6 Mb/s | 10 Mb/s |
| 1440p | 2560 × 1440 | 12 Mb/s | 18 Mb/s |
| 4K | 3840 × 2160 | 30 Mb/s | 45 Mb/s |

Kerwham fits both axes without enlarging the image. A 1440p game records at 1080p under Standard, while a 720p game stays at 720p. An ultrawide 3440 × 1440 window fits the 1080p cap at 1920 × 804. The GPU preserves the aspect ratio to the nearest even dimensions required by the video format.

**Video bitrate → Auto** chooses a target from the actual pixel count and frame rate when capture starts. For intermediate sizes Kerwham interpolates between the [rate targets](10-budgets.md). To set a fixed bitrate, choose 1–20 Mb/s in single steps or 25–60 Mb/s in steps of five. Existing numeric custom settings stay manual. Higher bitrates shorten the history that fits in memory. The estimate uses the maximum size while idle and the resolved target during capture. The status strip shows the output dimensions, frame rate and target bitrate.

**Auto 60 → 30 fps** is a separate, optional overload control. Capacity skips above 5% in two consecutive five-second intervals restart recording at 30 fps and clear live history. Auto recalculates the bitrate. A manual target stays fixed. A sealed save keeps its original settings. Start a new selection to return to 60 fps.

Keep the SDR window at a fixed size while recording. For a source wider than 3840 or taller than 2160, choose a cap instead of Native. Inputs are limited to 5,120 pixels per side and 8,847,360 pixels total. The capture GPU must accept the exact hardware H.264 format. If it cannot, try a lower cap or 30 fps. See the [hardware checks and limitations](../evidence/M3.md#dynamic-resolution-and-automatic-bitrate).

### Automatic game recording

To skip the window picker, open **Settings → Games → Recording mode**, choose **All detected games** and confirm. Bring the game to the foreground. When the tray or Settings shows **Recording** with available history, press **F8** to save a clip. Kerwham keeps recent gameplay in memory until you request a save. **Start at Windows sign-in** independently launches Kerwham in the tray. Mode, sign-in and game rule changes apply immediately.

| Recording mode | When capture starts |
| --- | --- |
| **Manual** (default) | You select one window with **Choose window**. |
| **Approved games** | One visible window matches a saved executable identity and window class. To approve a game, select it manually and click **Remember this game** while recording. Use **Review approved games** to revoke an approval. Game updates may require fresh approval. |
| **All detected games** | A recognized game is in front, even on its first launch. After a clean game exit, Kerwham clears history and watches for the next game. |

**Returning after Alt+Tab** works in both automatic modes. If the game minimizes, Kerwham stops all inputs, clears unsaved history and shows **Waiting for the same game**. Bring the original game window to the foreground and leave it there briefly. Kerwham checks the window and your game rules again, then starts a fresh replay. Another game can't take its place while it is minimized. If the game stays visible, switching focus alone doesn't clear the replay.

**Waiting for the game to close** means the game window disappeared but the process is still running. In **All detected games**, Kerwham clears history and stops recording while it waits. Once the game exits cleanly, Kerwham checks the foreground again, even if the game was minimized or the next game is already open. You don’t need to switch windows or press **Resume**.

**Waiting for audio** means Windows interrupted an audio stream or a selected device disconnected. Kerwham stops all inputs and clears the interrupted replay. Leave the game open and reconnect the original headphones, speakers or microphone. Once all selected devices are ready, recording restarts on the same window with fresh history. A brief glitch can recover on its own. Saved clips stay intact. Use **Pause and clear** to cancel the restart.

**Waiting for saved audio devices** can appear if you launch Kerwham before a remembered device is available. In either automatic mode, detection resumes when the original devices return. Kerwham checks Windows device IDs, even when two devices have the same name. If Windows assigned a new ID, pause and select the device again.

**Pause and clear** and **Games → Pause automatic detection** both cancel a pending restart. To watch for games again, choose **Games → Resume automatic detection**. If you originally used the window picker, use **Choose window** again after a minimize.

**Exclude a game** lets you choose its actual game `.exe` before launch. A launcher and the game it starts can be different executables. During capture, **Stop and exclude this game** stops recording, clears live history and pauses detection. Use **Review exclusions** while idle to remove a rule. Exclusions block both automatic modes, including after an update at the same path. Add a new rule if the executable moves or changes name. Manual selection and separately enabled audio inputs remain available.

Detection uses [window classes and installation paths](../src/approvals/detection.rs) for supported game engines and libraries. Fullscreen alone is insufficient. A game can be missed, and a game-like app can match. Use **Approved games** for tighter control. Kerwham stays with one window during play. If detection pauses after **Pause and clear**, lock, an abnormal exit or an ambiguous match, choose **Resume automatic detection** or select a window manually.

An existing **Record approved games** preference stays in **Approved games**. Kerwham stores up to eight approvals and 32 exclusions within the 16 KiB settings limit. The first exclusion or selection of **All detected games** uses a newer settings format in the same file. Older builds cannot read it. If saving game rules fails, Kerwham switches to Manual for this launch. Resolve the warning and use **Save settings** before restarting.

### Choose an audio mode

While capture is off, open **Settings → Audio mixer → Audio mode**.

| Mode | What you get |
| --- | --- |
| **Individual apps** (default) | Record the game, Discord and up to two [selected apps](#record-application-audio) on separate tracks. Keep other apps out. |
| **Automatic tracks** | Keep the game and up to three other active apps on separate tracks. Each app can play through a different Windows output. All Chrome tabs in one process tree share one track. |
| **All system audio** | Capture the combined sound on one Windows playback device, including browser tabs and apps opened after recording starts. The game and individual apps share one **System audio** track. |

The **microphone** is optional and stays separate in every mode. Switching modes leaves its selection unchanged.

#### Automatic tracks

1. While idle, choose **Automatic tracks** and confirm the recording scope. This covers eligible apps across all playback devices, including calls and alerts. Kerwham can hear apps excluded from automatic game detection. Record only with permission.
2. Start recording a game. Play audio in Chrome and check **Audio mixer** for `chrome.exe`. The list shows which apps have a track. A browser track includes every tab and window in its process tree.
3. Press **F8**. The MP4 plays a mix by default and keeps Game, the enabled Microphone and each assigned app as independent originals. To remove browser audio, open the clip in the editor, mute Chrome and export a copy.
4. Press **F9** for the same mix in one M4A. Assigned apps contribute at 100% each. Game and Microphone use your mixer settings.

Kerwham checks for active playback sessions about every 350 ms. It skips repeated Windows process scans when the same apps keep playing. New or restarted apps trigger fresh checks. Kerwham can miss short sounds and the beginning of a new app. A silent but active session can take a slot.

The first three eligible apps keep their slots for the recording. Before an app joins, Kerwham shares identical silent audio packets in memory and keeps their timestamps so the track stays in sync. Closing an app leaves silence on its track and preserves replay history. Reopening it at the same path can resume that track. Extra apps are skipped when the mixer shows that all slots are full. Stop and restart recording to clear assignments.

Kerwham skips system sounds, shared Windows hosts, overlapping process trees and ambiguous sources. A process loopback includes that app's children. A second independent app with the same executable name cannot get another slot. Clips contain the executable names. Kerwham never fills missing tracks from a combined system recording.

Choose **Save settings** and confirm to use Automatic tracks on future launches, including automatic game recordings. Otherwise it lasts for this launch. Returning to **Individual apps** restores your prior choices. Switching away from a remembered automatic or system mode revokes that mode immediately. See the [live Chrome test and track measurements](../evidence/M3.md#automatic-tracks).

#### All system audio

**For one combined track**, choose **All system audio**, select the headphones or speakers playing Chrome and confirm the prompt. Make sure your game uses that same output. A call, alert, or save sound played through it can also end up in a clip. An app excluded from automatic game detection can still be heard. Record only with permission.

- **Microphone monitoring** can also put your voice in the system track if it plays through those headphones or speakers.
- **F8** saves a video with the system track and a separate microphone track when enabled. Adjust **In mix** and **Volume %** for the default playback mix. You can edit the two originals independently. You cannot separate apps from the system track later.
- **F9** uses the same system and microphone mix, with the same volume settings, in one stereo M4A.

Click **Save settings** and confirm the output to use it on future launches, including automatic recordings. Otherwise the choice lasts for this launch. Kerwham binds to that exact device. Changing the Windows default leaves the binding unchanged. If the device disconnects during recording, reconnect it to resume automatically. Switching back to **Individual apps** forgets the saved output and restores your individual choices. See the [system audio tests and limitations](../evidence/M3.md#all-system-audio).

### Remember your microphone and Discord

1. In **Recording**, choose your microphone. In **Individual apps** mode, enable **Discord** if you want its own track.
2. While idle, click **Save settings**. Kerwham asks once for each new voice input. Choose **Yes** to restore it on future launches. **No** keeps that input on for this launch only. You can still save your other preferences.
3. Check the **Remembered** line under **Audio tracks**. Turning an input off forgets it immediately. If Kerwham warns that it couldn't update the file, retry **Save settings** before restarting. Selecting a different microphone requires a new confirmation to remember it.

Saved inputs apply to manual recordings and both automatic modes, including after Windows sign-in. Saving an input leaves the recording mode unchanged. Recording can include nearby voices, Discord conversations and alerts. Share clips only with permission.

Kerwham keeps the selected microphone's device ID locally. If it disconnects during recording, reconnect the same microphone to resume automatically. **Forget mic** turns off the microphone and removes the saved permission. **Turn off mic** ends a selection made for this launch. To switch devices, turn off the current mic, then open **Microphone** again. Kerwham checks the desktop Discord process again before recording. Console sessions still require explicit input flags. See the [saved voice settings checks](../evidence/M3.md#saved-voice-settings).

### Record application audio

In **Individual apps** mode, F8 clips can have **five separate audio tracks**. In addition to Game and Microphone, the desktop recorder offers a Discord preset and two slots for other Windows apps. See the [application audio checks](../evidence/M4.md#configurable-application-audio) for measured levels and coverage.

1. While idle, open **Audio mixer**. Turn on **Discord preset** or click **+ Add application** and choose a visible, running app. Check the executable before confirming. Recording covers all its windows and child processes, including calls and alerts.
2. Turn on **In mix** for apps you want to hear in the [shared mix](#shared-playback-mix). Apps start with **In mix** off.
3. Click **Save settings**. Confirm each app you want restored for manual and automatic recordings, including after sign-in. Declining keeps that selection for this launch. Kerwham stores confirmed paths, file identities and preferences locally. Clips show the executable basename, such as `App 1 - Chat.exe`.
4. Press **F8** to keep the separate tracks for editing, or **F9** to save only the mix.

Click a saved app to turn recording off and keep its mix settings or choose **Remove application** to forget it. If a settings write fails, retry **Save settings** before restarting.

Choose dedicated desktop apps on a local drive. Individual app selection filters common browsers and shared hosts. Choose [Automatic tracks](#automatic-tracks) for a separate browser track or [All system audio](#all-system-audio) for combined playback. Kerwham cannot isolate one tab or call. Recording requires one matching process tree for each source. Missing, changed, ambiguous or overlapping sources block capture. Start one copy and retry. After an update, remove the app and select it again. Closing a selected app stops capture and clears replay.

### Shared playback mix

Set **Recording → Replay length** once for both shortcuts. The default is 120 seconds, adjustable from 15 to 300 seconds. Short sessions and memory limits can shorten either save. Video can start up to two seconds early at a keyframe. Audio-only saves contain whole AAC packets within the requested interval and can work before video is ready.

| Shortcut | File | Audio |
| --- | --- | --- |
| **F8 · Save clip** | H.264 MP4 | The default playback mix and separate originals for editing |
| **F9 · Save sound** | Stereo M4A | Only the playback mix, with the same levels and peak protection |

**Upgrading from the separate F9 selector?** Review **In mix** before sharing a sound clip. A microphone or app included in the video mix will now also be audible in F9. Existing recording permissions and playback levels carry over. Kerwham ignores old F9 source lists. Saving upgrades the settings file to version 5. Use the matching recorder and editor together, as older builds cannot read the new format.

While capture is off, open **Settings → Audio mixer**. In Automatic tracks, the game and microphone have their own mix controls. Discovered apps join at 100% each. Adjust individual apps in the editor after saving.

1. Choose the audio mode and the sources to record. Game audio starts on in Individual apps. Selecting a microphone, Discord, another app or a system output requires your permission.
2. Under **Shared playback mix**, turn **In mix** on for the sources you want to hear together. Game or System audio and Microphone start included. In Individual apps, Discord and the two app slots start excluded.
3. Enter a whole number from **0 to 200** in each **Volume %** field, then click **Save settings**. Try **Game 70%** and **Microphone 130%** to bring your voice forward. Changes apply to new recordings.

At **100%** a source has its normal weight. **0%** mutes it in playback. Kerwham averages the included, nonzero contributions. When a boost makes the mix too loud, a peak limiter turns both stereo channels down together and gradually restores the level. It cannot repair audio already distorted at the source. See the [measured mixer levels and clipping checks](../evidence/M4.md#audio-mixer).

The recording switches on **Recording** and **Audio mixer** stay in sync. Changing a mix preference never enables capture. The editor can still work with the original levels. If your player selects another stream, choose the first audio track, **Playback Mix**, when present.

Automatic tracks always includes a playback mix and reserves replay space for three app tracks. In other modes, the recorder adds a 160 kb/s stereo mix when several sources contribute, when a contributor needs a gain adjustment or when a later track should play first. That costs about 2.4 MB per two minutes of replay. A single full-level contributor can play directly if it is the first original. If you mute or exclude every recorded source, the desktop app adds a silent default track. Each original remains a separate 128 kb/s track. F9 uses that same playback stream, including silence if you muted everything. With no audio inputs, F9 is unavailable. See the [shared replay checks](../evidence/M3.md#shared-playback-mix-and-replay-length).

Windows selected the mix automatically in [all six generated playback tests](../evidence/M4.md#f8-playback-mix). Other players can choose a different track.

> [!IMPORTANT]
> Anyone with the original MP4 can switch to any recorded track, including apps you muted or left out of the mix. To share fewer sources, mute them in the editor and share the exported copy.

## Gallery and clip editor

[Gallery](images/gallery.png) · [Editor](images/editor.png) · [Export panel](images/export.png)

Choose **Open gallery** in Settings or the tray. Click a clip’s thumbnail, title or **Edit** to open it. **Open folder** shows the clips in File Explorer.

Drag the title to move the window. Minimize pauses preview playback. **Gallery** returns to your clips, while **×** closes the window and leaves replay running. Export a copy before leaving the editor to keep your edits.

- Choose **All clips**, **Video** or **Audio**. Press **Ctrl+F** to search the current list by filename. **Enter** focuses the first match. **Esc** clears the search.
- Open **Newest first** to sort by date, name, size or file type in either direction. A check marks the current order. Use the arrow keys and **Enter** to choose a new order or **Esc** to dismiss the list.
- Use the page arrows, mouse wheel or **Page Up** and **Page Down** to browse. **F5** refreshes the folder. Returning from the editor keeps the current filter, order and page when available.
- Use **Tab** and **Enter** to reach controls by keyboard. The trash button asks for confirmation before permanently deleting the named file.

See the [window controls and rendering checks](../evidence/M4.md#shared-window-controls-and-rendering) and the [Gallery tests](../evidence/M4.md#gallery-redesign) for filtering and thumbnail reuse.

Choose **Edit** to open the Side mixer. Hover over an icon or focus it with **Tab** to see a hint in the footer. Striped areas are excluded from playback and export. The coral selection stays in the clip until you confirm removal. **Kept** shows the remaining duration. Thumbnails, waveforms and up to 600 small preview pictures load in the background. While the cache fills or on longer clips, the picture you see during a drag can be approximate.

Press **Space** to preview the edit. Kerwham queues the next section while the current one plays and keeps the audio stream open across cuts. Playback from inside a removed section starts at the next kept frame or sample. See the [playback timing checks](../evidence/M4.md#continuous-playback-across-cuts).

| To do this | In the editor |
| --- | --- |
| Play or scrub | Click the picture or press **Space**. Drag the white playhead along the ruler in either direction. Release to load the exact picture and resume if you were playing. |
| Trim the ends | Drag a mint handle to preview the first or last frame you’ll keep. Hold it still for an exact preview. The white playhead stays put. Release to return to that position. **I** and **O** set the edges at the playhead. |
| Zoom and pan | Scroll over the timeline to zoom around the pointer, or use **+**, **−** or the slider. Drag the bar below the tracks to pan. **Fit** or **0** shows the whole clip. |
| Remove sections | Choose **Select range** and drag across the tracks in either direction, or mark a range with **I** and **O**. Adjust the coral handles, then choose **Remove section** or press **Delete**. Repeat in any order for up to 32 separate cuts. Touching or overlapping cuts merge. Each part you keep needs a complete frame or audio sample. |
| Restore one section | Use the arrows beside **Restore** to find the cut, or pause and click inside its striped area. Choose **Restore** to bring back just that section. **Ctrl+Z** can undo a merge. |
| Start over | **Esc** cancels a drag or pending selection. **Reset** clears all cuts and restores both trim points. |
| Navigate | **←** and **→** step by one frame or 10 ms for audio. **Home** and **End** jump to the first and last retained frames. |
| Balance sound | Drag a track slider from 0 to 200%. Click its speaker to mute or **S** to solo. Changes affect playback and export. The speaker under the video mutes only your preview. |
| Undo or redo | Use **Ctrl+Z** or **Ctrl+Y**. A drag counts as one edit. Use **Tab** or **Shift+Tab** to focus controls, **Enter** to activate and the arrows to adjust a focused handle or level. |

**Check the mix before sharing.** Each clip opens with up to five original sources at 100%, including any recorded voices. The editor skips the file’s Playback Mix. Solo exports only that source. Keep **Peak protection** on to limit combined levels. Edits apply to this session and leave your recording settings unchanged.

Choose **Export** to review the duration, included sources and format. After removing sections, use the arrows beside **Part** to check each kept range on the original timeline. For MP4, **Precise** keeps whole frames and re-encodes H.264 on the CPU. **Fast** copies video and can shorten each part by moving its start forward to an independent frame. If a part has no such frame, choose **Precise**. Closing the dialog preserves your cuts and trim points. Audio-only exports use 48 kHz sample boundaries.

- **MP4** includes one stereo AAC mix. Mute all sources for video only.
- **M4A**, **WAV** and **MP3** export sound alone. M4A can copy unchanged AAC when a single source and continuous selection align to whole packets.

**Export copy** verifies a new `Kerwham-edit-…` file before saving it beside the original. Use **Cancel** or **Escape** to stop an export. The recorder and editor share one writer slot per folder during saves. Preview leaves that slot free.

To open a folder or clip directly from PowerShell, use one of these commands.

```powershell
& .\target\release\kerwham-editor.exe --gallery (Resolve-Path -LiteralPath (Read-Host 'Clips folder')).Path
& .\target\release\kerwham-editor.exe (Resolve-Path -LiteralPath (Read-Host 'Clip file')).Path
```

The editor targets local Kerwham recordings up to ten minutes long. It supports H.264 without B-frames, AAC, 16-bit PCM WAV and MP3. [Input and resource limits](../evidence/M4.md#limits-and-open-checks) also apply. Use **Open folder** to reach files in Explorer if the editor is unavailable.
