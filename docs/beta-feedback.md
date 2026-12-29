# Test Kerwham and share feedback

[Download the beta](../README.md#get-started) · [Player guide](player-guide.md) · [Known limits](compatibility.md#known-limits)

**GitHub issues are public.** If Kerwham recorded unexpectedly, included a voice you excluded, overwrote a file or exposed private information, stop testing and follow the [security and privacy guide](../SECURITY.md#report-a-security-or-privacy-issue). For unexpected capture, use **Pause and clear**, then **Quit Kerwham** from the tray.

| What did you notice? | Where to report it |
| --- | --- |
| Setup failed, a shortcut did nothing, audio was missing or an export looked wrong | [Bug report](https://github.com/bsokur/Kerwham/issues/new?template=01-bug.yml) |
| The game stuttered, the recording dropped frames, memory grew or a save felt slow | [Performance issue](https://github.com/bsokur/Kerwham/issues/new?template=02-performance.yml) |
| It worked on your PC, a control was confusing or you have a suggestion | [Beta feedback](https://github.com/bsokur/Kerwham/issues/new?template=03-beta-feedback.yml) |

[Search existing issues](https://github.com/bsokur/Kerwham/issues) first. If you see the same problem, add your setup and any new steps there. Otherwise, open one issue per problem. A brief description is enough.

## Try your first replay

1. Open a visible SDR game in a quiet practice scene. Check **Settings → Recording** first. For a simple test, use **Individual apps** with only game audio enabled. Game audio can include voice chat. Avoid live conversations and get permission before recording anyone.
2. Click **Choose window**, pick the game and wait for **Recording**. Move around for a few seconds and press **F8**. Wait for **Saved** before pressing **F9** to save an audio replay with the same mix settings.
3. After both saves finish, click **Open gallery**. Play the M4A and check that you hear the sources you selected.
4. Choose **Edit** on the MP4, play it and seek near the end. Trim a few seconds and select **Export copy**. Play the copy and make sure the original still has its full length.
5. When finished, choose **Quit Kerwham** from the tray. Closing Settings leaves the recorder running.

If a step fails, report where you stopped. You can skip the remaining steps.

## What to include

- **Build and setup.** Use the version on the release page or ZIP name and say whether you used the installer, portable ZIP or a source build.
- **PC.** Find the OS build under **Windows Settings → System → About**. Task Manager → Performance → GPU shows the GPU model and driver version. If two GPUs appear, both names help. Copy only the relevant values.
- **What happened.** Give the shortest steps you remember, what you expected and how often it happened. A title like “F8 saves a silent MP4 while F9 plays game audio” helps others find your report.
- **Audio or editing.** Include the audio mode, sources in the mix and where you noticed the issue. For sync problems, describe whether sound comes early or late and whether it gets worse over time.

Keep clips, screenshots, logs, settings files and full diagnostic reports off public issues. Remove usernames, local paths and device identifiers from error text. An F8 clip can contain separate voice tracks even if they are silent in the playback mix.

## Compare performance

This is optional. If you already have an in-game FPS counter, try the same moving scene for about 30 seconds with capture off and again while recording. Keep the camera, graphics settings and frame cap steady. Note whether the replay was filling, full or saving. If the problem only happens on **F8**, mention how long it lasts.

For recorder details, open **Settings → Diagnostics** while recording and wait for the numbers to update. Copy just the values that help explain the problem.

| Symptom | Useful details |
| --- | --- |
| Game stutter | Game FPS with capture off and on, recording size and rate, **Use display GPU** setting |
| Choppy clip | **Video mean** (recording FPS), **Skips** and **Repeats** over the same interval |
| High resource use | **CPU** and **Private** (MB) at the start and end, elapsed time and **Playable** seconds |
| Slow save | **Last save** (ms) after a successful save, clip length and which shortcut you pressed |

**Video mean** measures encoded video. Use the game's own counter to describe how the game ran. If you don't have measurements, describe what you saw or heard.
