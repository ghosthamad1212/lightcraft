---
name: lightcraft-colour-experiment
description: Use when changing, tuning or testing LightCraft's film negative colour engine (crates/film, print stage, constants like X_BLACK, RED_GREEN, Z_G, PRINT_BALANCE), or when asked whether a colour change "is better" against the owner's reference positives.
---

# LightCraft colour engine experiments

## Overview
Every colour engine change is one experiment: looked up in the log, benchmarked on held-out frames, judged by the project's fixed keep rule, and written down whether it wins or loses. The thresholds are the project's, not yours. Do not invent your own.

Files live in `/mnt/project-files/colour-engine/`:
- `experiment-log.md`: the permanent record (Kept, Rejected, diagnostics D0 to D12, next experiments E1 to E5, bench runs)
- `audit.md`: §9 holds the keep rule and roadmap R1 to R6
- `colour-engine.md`: what the engine does, for context
- `bench/`: `bench.sh`, `bench.py`, `manifest.csv` (56 frames, `split` = tune / held), `render_harness.rs`, `results/`

## The procedure, in order
1. **Search the log first.** `grep -n -i "<constant or idea>" experiment-log.md`. If it is under Rejected, report that result and stop, unless you have new evidence; write the evidence down before rerunning.
2. **One change per experiment.** State the hypothesis and the expected effect per roll before running.
3. **Set up the harness (never commit it):** copy `bench/render_harness.rs` to `crates/engine/src/tests/zz_scratch.rs` and add `mod zz_scratch;` to `crates/engine/src/tests.rs`. Remove both before any commit.
4. **Baseline.** Reuse `results/<tag>.md` if it was made on the same commit (f0 = 5ba8432a, held mean 9.34). Otherwise `bash bench/bench.sh <base_tag>`.
5. **Run.** `bash bench/bench.sh <tag> <base_tag>` (REPO defaults to /home/user/lightcraft). It writes `results/<tag>.json`, `<tag>.md`, `<tag>-sheet.jpg`.
6. **Pick values on tune frames only.** When sweeping a value, choose using the tune table; look at the held table once, for the chosen value.
7. **Apply the keep rule (audit.md §9). KEEP only if all five hold:**
   | Check | Threshold |
   |---|---|
   | Held-out mean | improves by ≥ 0.2 ΔE |
   | Rolls (07, 09, 10, 12, P8, C8T) | ≥ 4 of 6 improve, none worse by > 0.3 |
   | Worst held frame | not worse |
   | Chart (`the_one_click`) | passes: mean < 6.0, worst ≤ 15.5 |
   | Contact sheet | looks at least as natural (open `<tag>-sheet.jpg` and look) |
   Bench noise is about 0.5 to 1 ΔE per frame (D7), so a 0.1 gain is noise.
8. **Log it, win or lose.** Append a row to the bench-run table in `experiment-log.md` (Run, held per roll, held all, worst held, all 56, chart) and move the change to Kept or Rejected with the reason. Re-read the file just before writing; other threads write to it.
9. **Report the held-out number.** Tune and all-56 numbers go beside it, never in its place.

## Clean-room limits
- Tuning our own model's constants against the owner's exports is allowed on the owner's fork.
- A transform fitted from our renders to the reference exports (3×3 matrix, polynomial, LUT) is a diagnostic only. It never goes into the app without the owner's explicit decision on that specific step. D3 to D6 already show what such fits score.
- In by-eye comparisons, take no numbers from the positives (clean-room standard §2.3).
- Black-and-white film (T-Max 3200) is out of colour tuning.

## Pressure does not move the bar
| Thought | Reality |
|---|---|
| "The owner wants a PR tonight" | A PR that fails the keep rule is a report, not a commit. Send the numbers. |
| "It went down a bit, close enough" | Below 0.2 held-out is a REJECT. |
| "I'll use my own sensible thresholds" | The keep rule above is the threshold. |
| "Already lost hours, this has to land" | Sunk time is not evidence. |
| "Tune numbers look great" | Only held-out decides. |
