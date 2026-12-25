# Negative conversion: ideas from public sources

Notes from 2026-12-25. Public papers, patents, datasheets and permissively licensed material only; no GPL source was read.

## Prototyped in `crates/film` (all opt-in)

- `MeasureOptions::grey_axis`: fit offset and crossover to probably-grey pixels instead of equalising channel medians. Grey-line fitting over low-saturation samples follows [US 5959720](https://patents.google.com/patent/US5959720) (Kodak, expired per Google Patents). Weights and priors are ours.
- `measure::measure_roll`: one colour fit pooled over a roll, so a one-colour frame borrows its balance from the others (roll accumulation is also old minilab practice, [US 5017014](https://patents.google.com/patent/US5017014), expired); each frame keeps its own exposure. On a synthetic four-frame roll it more than halves the cast on a frame that is 90% sand. It assumes the same light and exposure for every scan.
- `Params::shoulder`: highlights roll off below white instead of clipping each channel.

Synthetic negatives, picked base not used, worst colour error on grey patches (0 to 255, lower is better):

| scene | median balance | grey axis |
|---|---|---|
| mixed colours with grey | 15 | 0.2 |
| 70% foliage | 34 | 0.5 |
| 70% sand or skin | 7 | 10 |
| 90% sand or skin | 9 | 11 |
| 80% blue sky or water | 15 | 19 |
| no grey at all | 43 | 41 |
| fog, all grey | 0.5 | 0 |

It helps a lot when a strong colour dominates and some grey is present, and is a little worse when the dominant colour is close to grey. Nothing here has run on a real scan.

Patents US 9307213, 9424628, 9554109 and 9826210 (grey-region white balance) showed up in search and may be in force. Their claims were not read; check them before shipping this.

## Not yet tried

1. A full print curve in log exposure, replacing the clip and the S-curves. Slope targets: [US 5447811](https://uspto.report/patent/grant/5447811).
2. A neutral-preserving 3x3 matrix in density space to undo dye and sensor crosstalk. It needs separate matrices for narrow-band LEDs and for white light with a Bayer camera ([NordicLab](https://nordiclab.org/research/ideal-film-scanning/)). The entries must be simulated from datasheet dye curves ([film-scan-calibration](https://github.com/OwlMightyCh/film-scan-calibration), MIT code).
3. Toe inversion for thin shadows. Needs constants fitted per stock.
4. Subtract scanner flare before taking density. Needs a measured black surround.
