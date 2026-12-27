# Kerwham

**Keep the chaos.** Pronounce it *ker-WHAM*. Kerwham lets players save a play or a conversation after it happens. The recorder stays quiet until the player asks for a clip.

## Names and files

| Where | Use |
| --- | --- |
| Display name | **Kerwham** on the window, settings, receipts and documentation. Keep the capital K. Reserve the exclamation mark for a successful clip. |
| Source and binary | **kerwham** is the Cargo package and intended repository name. The single M0 executable is **kerwham.exe**. It runs a console probe with a Windows picker. |
| Editor | At M4, **Kerwham Editor** runs as **kerwham-editor.exe** only while the gallery or editor is open. Keep both binaries in one Rust package. |
| Output | Respect the configured folder, existing Videos/Clips default and all user filenames. A new name never triggers a folder migration or replaces a clip. |

## Visual identity

- **Electric mint #58F5B5** marks the primary action, timeline selection and keyboard focus on **deep charcoal #15171C**. Use charcoal text on mint. Keep body text light on charcoal. The print edition uses dark ink on white with deeper green for small labels.
- **Space Grotesk** sets the wordmark and titles in Bold and labels in Regular. Keep the reading order and visible keyboard focus at Windows text scaling. Fall back to a local system font. Never fetch fonts over the network.
- Leave space around the ears when placing the raccoon mascot. The mascot belongs in the identity, an empty gallery or About. Keep it out of gameplay, recording indicators, consent dialogs and error messages.
- For the future tray icon, test a simplified silhouette at 16, 20, 24 and 32 pixels against both light and dark backgrounds. Keep a text label for every state. Check legibility at every size.

## Voice and timing

Give the player's action and outcome first. Short playful lines can accompany clear status text. The examples below use the default hotkeys. Substitute actual bindings, durations and source names where appropriate.

| Event | Personality | Essential information |
| --- | --- | --- |
| Recording starts | Ready for chaos. | Recording. Show active inputs and available seconds. Show Buffering until a playable range exists. |
| F8 clip saved | Kerwham! | Clip saved. Show actual duration, filename and Open folder. |
| F9 audio saved | Heard that. | Audio saved. Show the chosen source, actual duration, filename and Open folder. |
| Pause and clear | Keeping it quiet. | Recording paused. Replay history cleared. A previously sealed save may finish. |
| Empty gallery | Suspiciously quiet in here. | No clips yet. Show the current Save clip shortcut after the folder loads successfully. |

A save succeeds only after verification and publication without replacement. Keep sound off by default. Provide the status to screen readers even when sound is on. Never use a playful success message for a pending, busy, failed or canceled job.

For errors, state the problem and the next action. For example, “Save blocked. Choose another folder or free up space.” On a confirmed crash, show that capture stopped and display the remaining time to save. A failed folder scan is an error, never an empty gallery.

## Assets and review

The [design tokens](brand/identity.json) are a reference for future design work. The unmodified [Regular](brand/fonts/SpaceGrotesk_400Regular.ttf) and [Bold](brand/fonts/SpaceGrotesk_700Bold.ttf) files include the [Space Grotesk license](brand/fonts/OFL.txt). Do not install, embed or load these assets in M0.

Review the artwork, font notices, repository name, domain and relevant trademarks before public release. The selected brand confers no clearance or publication authority. See the [release checklist](templates/open-source-review.md).
