# A fair comparison with Medal

Compare each recorder against the game alone. Include all helpers.

## Controlled protocol

1. **Freeze the setup.** Record Windows build, CPU and logical processors, RAM, GPU, driver, storage, power mode, game and recorder builds. Run an uncapped, repeatable moving scene with identical graphics, frame generation and VSync off.
2. **Match capture.** Use hardware H.264, 1080p60, 10 Mb/s, 120 seconds in RAM, one 128 kb/s game track, manual saves and closed editors. Disable overlays, automatic clipping and adaptive reductions. Verify actual files. Flag mismatches and withhold direct comparisons.
3. **Rotate conditions.** A is game alone, B is Kerwham and C is Medal. Run three rounds, ABC, BCA and CAB. Fully exit each recorder before the next. Warm caches and run the scene for at least 130 s before each 180 s measurement. Verify full history.
4. **Collect externally.** Sample recorder and helpers each second. Use PresentMon on one consistent game swap chain. Record GPU engines and disk activity. Keep detailed diagnostics off. Preserve raw traces.
5. **Challenge results.** Repeat on a 16 GB PC and integrated GPU before low-end claims. Use Squad training as a smoke test. Never trade missing clip frames for faster gameplay.

## Report the cost

| Measure | Computation |
| --- | --- |
| CPU | Sum process kernel and user seconds. Divide by elapsed seconds and logical processors, then multiply by 100. Also report core-ms per second. |
| RAM | Sum private resident bytes each second. Report p95 and peak. Separate commit, shared GPU and dedicated GPU memory. |
| Frame times | Divide frame intervals counted by their total seconds for FPS. Use p99 of MsBetweenPresents. Compute paired FPS loss as 100 × (1 − B/A) and p99 increase as 100 × (B/A − 1). Repeat for C. |
| Decision | Show median paired changes, raw runs and range. If baseline variation masks the target, mark inconclusive and repeat. |

Run Economy, three-track recording, startup, idle, F8, F9, editor exports and a two-hour soak separately. Report any shortened coverage or change of mode. Never substitute these runs for Standard.

---

References · [S19](sources.md#s19) · [S20](sources.md#s20) · [S21](sources.md#s21) · [S25](sources.md#s25) · [S26](sources.md#s26)
