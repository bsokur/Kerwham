# One clock for video and every audio track

Represent session time as checked, signed 100-nanosecond ticks. Keep durations, instants and byte counts distinct. Use the Windows performance counter (QPC) as the common clock. Wall time is for filenames and diagnostics.

## Time contract

| Source | Rule |
| --- | --- |
| Video | Read SystemRelativeTime. Limit capture by timestamp and retain elapsed time across dropped raw frames. Timestamp a validated static heartbeat at resubmission. |
| Audio | Read the WASAPI QPC position of each packet's first frame. It is already in 100-nanosecond units. Release each nonempty packet on its owning thread. |
| Hotkey | Latch H on command receipt. Convert raw counter ticks with the counter frequency and a wide integer intermediate. During crash grace use the frozen cutoff for that action. |
| Output | F8 subtracts one video origin across all streams. F9 starts at the first selected AAC packet. Preserve presentation time, decode time, duration and relative offsets. |

## Per-source audio

Give each enabled source its own bounded conversion state and Media Foundation AAC encoder. Convert to 48 kHz stereo PCM16, then AAC-LC at 128 kb/s per source. Retain raw access units and AudioSpecificConfig. One 1,024-frame unit spans about 21.33 ms.

System loopback uses a pinned shared render endpoint. Keep it active through quiet periods with a silent render stream on the same device. Preserve the first-frame QPC timestamp, allowing render packets to lead by up to 40 ms. Process and microphone inputs retain the 10 ms lead bound. Reject packets older than 250 ms in every mode.

For the [F8 playback mix](26-voice-tracks.md), take complete clock-corrected PCM blocks before compression. Align to the latest contributing input origin, rounding each offset once to the nearest sample frame. Average each channel in 32-bit arithmetic with fixed weights and encode the result once at 160 kb/s. Bound each contributor to ten queued blocks and stop on overflow. Discard queues, partial blocks and the extra encoder with that generation. F8 copies the resulting AAC packets.

Apply the same alignment and block limits to a multi-source F9 mix. Give all selected enabled sources equal weight at original gain. Share the encoder when the F8 contributions and gains are identical. Index F9 separately under the same byte and packet quotas and expire its mix after 15 seconds.

Calculate durations by differencing cumulative sample positions. Compare each device clock to QPC and correct gradual drift with bounded resampling. Handle valid silence as zeros without reading a silent pointer. Bound gap filling by confirmed live time. Never manufacture coverage for a missing source. Invalidate the generation on an unrecoverable discontinuity, clock jump or loss of a required source.

In [Automatic tracks](26-voice-tracks.md#automatic-tracks), each of three optional lanes follows the live session clock. Position its process PCM by QPC in a 250 ms ring, allowing 50 ms for packet arrival. Silence outside an app's lifetime preserves offsets and allows the game to continue. Report failures on an optional app and revalidate before reopening. These clocks cannot extend game coverage or create empty originals for unassigned apps.

## Sync proof

Inject distinct synchronized flashes and clicks every five seconds. Save during warm-up and after 30 minutes. Decode each track separately and compare first, middle and final markers against video and each other. Require absolute skew at most 50 ms. Measure input latency and encoder delay before correcting offsets. Repeat after a seek and across a quiet interval. Verify selected and excluded F9 sources even when video is static.

---

References · [S02](sources.md#s02) · [S07](sources.md#s07) · [S08](sources.md#s08) · [S09](sources.md#s09) · [S57](sources.md#s57)
