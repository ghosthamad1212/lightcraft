# Negative conversion: ideas from public sources

Notes from 2026-12-25. Public papers, patents, datasheets and permissively licensed material only; no GPL source was read.

## Prototyped in `crates/film` (opt-in)

- `autoBalance=grey_axis` (`MeasureOptions::grey_axis`): move each channel's black and white points so probably-grey pixels come out grey, instead of the mid-tone balance. Grey-line fitting over low-saturation samples follows [US 5959720](https://patents.google.com/patent/US5959720) (Kodak, expired per Google Patents). Weights and priors are ours. On a roll the fit is pooled over all frames (roll accumulation is also old minilab practice, [US 5017014](https://patents.google.com/patent/US5017014), expired). The `per_frame` tone ignores it.
- The highlight shoulder of the first prototype was not carried over: the paper print already rolls highlights off, and `soft_highs` does it for the other tones.

## On real scans (2026-12-25)

A 36-frame Portra 800 roll and a 30-frame CineStill 800T roll, camera-scanned, default paper print, compared by eye with the default balance. No reference positives and no scores.

- Pooled over the roll: mostly close to the default. Some bright Portra 800 frames get whiter whites; a few CineStill frames turn greener or pinker. Not better enough to be the default.
- Each frame alone: often colder, with blue or cyan shadows. Worse.

The synthetic numbers below are from the first prototype, against a plain median balance, not against the current default (which already balances on near-grey pixels).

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

It helps a lot when a strong colour dominates and some grey is present, and is a little worse when the dominant colour is close to grey.

Patents US 9307213, 9424628, 9554109 and 9826210 (grey-region white balance) showed up in search and may be in force. Their claims were not read; check them before shipping this.

## Not yet tried

1. A full print curve in log exposure, replacing the clip and the S-curves. Slope targets: [US 5447811](https://uspto.report/patent/grant/5447811).
2. A neutral-preserving 3x3 matrix in density space to undo dye and sensor crosstalk. It needs separate matrices for narrow-band LEDs and for white light with a Bayer camera ([NordicLab](https://nordiclab.org/research/ideal-film-scanning/)). The entries must be simulated from datasheet dye curves ([film-scan-calibration](https://github.com/OwlMightyCh/film-scan-calibration), MIT code).
3. Toe inversion for thin shadows. Needs constants fitted per stock.
4. Subtract scanner flare before taking density. Needs a measured black surround.
