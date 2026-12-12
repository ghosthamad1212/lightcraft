# LightCraft film colour engine: design

December 2026. Crate: `crates/film-color` (`lightcraft-film-color`), branch `film/color-engine` on ghosthamad1212/lightcraft.

This is a clean-room design. It takes ideas from public documents only: the DNG specification (chapter 6, camera profiles), the public user guides of negative-conversion tools as summarised in `film-apps-research.md`, densitometry and photographic-science textbooks, and X-Rite's published ColorChecker values (via colour-science, BSD-3). No product's code, presets, profiles or output was used, and nothing is tuned to another app's results. Feature names in code are our own.

## 1. What we take from each side

### From the raw-developer camera-profile model (DNG spec, ch. 6)

The DNG profile model splits colour into small stages, each with one job and one colour space:

| Concept | What it does | What we keep for film |
|---|---|---|
| Linear camera RGB, white balanced | The sensor's own channels, divided by the white | The scan stays in the camera's own channels until the negative is inverted. The accuracy thread showed this halves the grey-ramp crossover |
| Forward matrix (camera to XYZ D50, white held exact) | A 3×3 that is colorimetric for one illuminant, with (1,1,1) mapping to the D50 white | A **film forward matrix**: inverted film RGB to XYZ D50, (1,1,1) held at D50, so greys stay grey by construction |
| Dual-illuminant interpolation | Two calibrations (for example 2856 K and 6504 K), blended linearly in inverse colour temperature (mired) of the shot's white | Two calibrations per stock, for the **scene light the film was shot under** (daylight and tungsten), blended in mired. Film renders tungsten scenes differently from daylight ones, and a white balance alone does not capture that |
| Hue/saturation map and look table | Small tables indexed by hue and saturation, giving hue shift, saturation scale and value scale | A **film look table** per stock in the working space. Neutrals are untouched because saturation zero stays zero |
| Profile tone curve | A tone curve after colour | A **print tone** stage, optional, applied so hue holds |
| Wide-gamut linear working space, output transform at the end | Edits happen in a big linear space, the display or file transform is last | The engine's working space is linear Rec.2020 D65 (`lightcraft_color::WORKING`). The film engine outputs there, scene-referred by default |

What we do **not** take: the scan should not go through a camera profile's look table or tone curve before inversion. Those are designed for reflective scenes and bend transmittance values in ways the density maths cannot undo. A scan uses only the camera's linear channels.

### From negative-conversion workflows (public user guides)

| Concept | Our version |
|---|---|
| Scan source: camera or scanner | `ScanSource::Camera` (linear raw, white balanced on the bare backlight) or `ScanSource::Scanner { transfer }` (a scanner file, decoded from its transfer curve to linear first) |
| Film base from the rebate | Every value is divided by the base's own linear scan value. The base is given (a rebate pick, the roll's base) or estimated from the border band |
| Border buffer | Analysis ignores a fraction of each edge (default 8 %), so holders and sprockets do not steer the levels |
| Per-channel normalisation | Per-channel offset (and, optionally, stretch) on log exposure, not per-channel levels on pixel values |
| Density-based inversion | Transmittance to density, `D = −log10(T / T_base)` |
| Pre-saturation | Saturation in log-exposure space, before the forward matrix and tone. Neutral-preserving exactly |
| Colour models per stock | A `FilmProfile` per stock: characteristic curves, dye unmixing, forward matrices, look table |
| Tone profiles | `Tone`: scene-linear (default; the engine tones later) or a print curve |
| Roll consistency | `RollAnalysis`: one base and one colour balance shared by the roll, only exposure varies per frame |

## 2. The pipeline

All stages are per pixel and use only multiply-adds, `log10`, `exp10`, min/max and small table lookups, so the same code runs on CPU, in WASM and as a GPU shader. Analysis (base, balance, exposure) runs once per frame or roll and is stored; rendering never measures.

| # | Stage | Input → output | Units and space |
|---|---|---|---|
| 0 | **Decode source** | file values → linear scan `s` | Camera: already linear. Scanner: undo sRGB or gamma. Space: scan RGB (camera-native, white balanced on the bare light) |
| 1 | **Base** | `t_c = s_c / base_c` | Transmittance relative to the film base; the base is 1 |
| 2 | **Density** | `D_c = −log10(max(t_c, 10⁻⁵))` | Integral density above base, per scan channel. Clipped at 5.0 |
| 3 | **Dye unmix** | `a = U · D` | Analytic (per-dye) density. `U` undoes the scan channels seeing more than one dye. Default identity. Fitted from a chart |
| 4 | **Characteristic curve inverse** | `x_c = H_c⁻¹(a_c)` | log10 relative exposure of each layer. `H_c(x) = γ_c · τ · log10(1 + 10^(x/τ))`: straight at slope γ_c with a soft toe of width τ (τ = 0 is the straight line). Closed-form inverse |
| 5 | **Balance and exposure** | `y_c = k_c · x_c + o_c` | log10 scene exposure, film RGB. `o` is the per-channel balance plus one common exposure. `k` is an optional per-channel stretch (1 by default; per-frame levels mode). Mid-grey lands at `log10(0.18)` |
| 6 | **Pre-saturation** | `y' = m + p·(y − m)`, `m = mean(y)` | Same units. `p` ≥ 0; 1 is none. A grey has `y = m`, so it never moves |
| 7 | **To linear** | `E = 10^y'` | Scene-linear film RGB; 0.18 is mid-grey |
| 8 | **Film forward matrix** | `XYZ = F(mired) · E` | XYZ D50. `F` blends two calibrations in mired; `F · (1,1,1) = D50` |
| 9 | **To working space** | `w = W · XYZ` | Linear Rec.2020 D65 (Bradford D50 → D65, then the Rec.2020 matrix). Stages 8 and 9 compile into one 3×3 |
| 10 | **Film look table** (optional) | `w → w'` | Hue × saturation table in HSV of linear working RGB: hue shift, saturation scale. Value (max channel) is kept, saturation 0 stays 0 |
| 11 | **Tone** (optional) | `w' → out` | Scene-linear (identity) by default. Print curve: a log-space S-curve around mid-grey, applied to max and min channels and the middle channel interpolated, so hue holds |

The **output** is linear Rec.2020 D65. With tone off, it is scene-referred, ready for the engine's own develop stages (exposure, tone curves, local edits). With tone on, it is display-referred in 0..1, still linear.

### Why this order

- Base division and density are first because only there is the maths exact: film forms density, and density adds.
- Dye unmixing is in density because dye absorptions add in density (Beer-Lambert), so a 3×3 is the right model there and nowhere else.
- The characteristic curve comes next because it is per layer, after the layers are separated.
- Balance is an offset in log exposure, which is a gain in linear exposure. That is the same thing as a white balance on the film's "sensor", and it keeps the channel ratios that the film recorded.
- Colour (forward matrix, look table) runs on linear scene exposure, as a camera profile does for a digital sensor. The film is treated as a camera whose sensor is the emulsion.
- Tone is last, because a print curve shapes the rendition, not the colour.

## 3. Analysis

Everything is measured in log exposure (after stage 4), where a grey is a line and a white balance is an offset. The lab-scanner research (lab-scanner research notes in the project) shaped several of these steps; they are implemented in our own words and numbers.

- **Base.** Given (a rebate pick, the roll's base), or estimated from the band outside the picture, which holds the rebate and the gaps between frames. The estimate takes the brightest 2 % of that band and keeps the higher of two robust values per channel, the median and a one-sigma trimmed mean, so dust, edge print and light falloff cannot pull it down. A roll's base is the median of its frames' bases.
- **Grey candidates.** Inside the border buffer: a first balance from the channel medians, then three rounds of keeping samples close to the grey axis and re-balancing on them. Saturated areas drop out. When nothing qualifies, the limit widens (up to eight times).
- **Balance, one frame.** Offsets only, from the frame's grey candidates. A single frame's tonal range is too short to trust a slope.
- **Balance, roll (the grey line).** The frames' samples are pooled, grey candidates are found over the whole roll, and a least-squares line is fitted per channel, red and blue against green, giving each an offset **and a slope** (held to 0.8 to 1.25). The slope is what removes a tone-dependent cast (crossover), which no white balance can.
- **Illuminant gate.** If nearly all of a frame's grey candidates (75 %) lean the same way along the warm–cool axis against the stock's own neutral, the lean is the scene's light (tungsten, shade), not the film, and only part of it is removed (35 % is kept). A lawn or a sky does not trigger it, because those pixels are not grey candidates.
- **Exposure, partial.** A frame's level moves toward mid-grey, but on a roll only part of the way away from the roll's level: 75 % for a darker frame, 60 % for a brighter one. A night frame stays dark; a snow frame stays bright.
- **Outliers.** A frame whose own balance is more than 0.15 log10 (about half a stop) from the roll's is flagged, so the UI can offer to let it keep its own.
- **From a chart.** `calibrate::balance_on_grey` (one patch: offsets) and `calibrate::balance_on_greys` (the grey row: offsets and slopes).

All defaults are reasoned starting points, not fitted to real rolls.

## 4. Profiles and calibration

`FilmProfile` holds: `gamma` [3], `toe`, `unmix` (3×3), up to two `Calibration { kelvin, forward }`, and an optional `LookTable`. The crate ships one generic colour-negative profile with textbook values (gamma 0.6, a 0.2 toe, identity unmix, a forward matrix that reads film RGB as Rec.2020 primaries). It is a starting point, not a measured stock.

Making a stock's profile:

1. Shoot a ColorChecker on the stock in daylight (and again under tungsten for the second calibration), scan it, measure the base.
2. Balance on the grey row (`balance_on_greys`), run stages 0 to 7 (`Compiled::film_rgb`).
3. Fit the forward matrix to the chart's published values (`fit_forward`: least squares with the white held at D50).

The dye unmix (`fit_unmix`) needs each layer's own density, which a chart alone does not give. It should come from a stock's published printing-density data, separation exposures or a model, so that stage 3 turns the scanner's channels into densities the way print material sees them (printing density, SMPTE RP 180, rather than Status M). That keeps the forward matrix from absorbing the look.

### Paper print path (not built yet)

A print rendition belongs after stage 5, in density: printer filtration as per-channel log offsets, a paper characteristic curve per channel with its own Dmax, then a small dye cross-absorption matrix in print density. `Tone::Print` is a simple hue-preserving stand-in until then; the Paper Print work in PR 9 is the place to build the full version on these stages.

## 5. GPU

`Compiled` is a flat struct of `f32`s, and `Compiled::uniforms()` packs it into a fixed layout. `shader::WGSL` is a compute-shader twin of `Compiled::apply`, checked by naga in tests. The CPU path stays the reference.

## 6. What is verified, and what is not

Verified by tests (`cargo test -p lightcraft-film-color`, 16 tests, Linux x86-64, CPU):

- Round trips: a film built from the engine's own model (orange base, unequal gammas, a toe, dye mixing) converts back to the scene exposures within 0.2 %, for linear, sRGB and gamma-2.2 sources, with and without a toe. The characteristic curve inverts exactly down to three toe widths under.
- Grey ramps: an automatic one-frame conversion of a ramp from 4 stops under to 4 over keeps every patch under 0.5 chroma, lightness in order, mid-grey near 0.18. Pre-saturation, a strong look table and the print tone keep greys under 0.5 chroma while raising a colour's chroma by over 20 %.
- Published ColorChecker values (X-Rite, after Nov 2014): through a synthetic film that records ProPhoto-like primaries, a chart-fitted forward matrix brings mean ΔE2000 from 2.94 (generic) to 0.14, and 0.14 on patches it did not see, and holds at ±1 stop.
- CIEDE2000 matches six published Sharma–Wu–Dalal pairs to 0.001.
- Roll: five frames each dominated by one colour, on a film whose layers differ in speed. Per-frame balance leaves greys at chroma 17 to 79; the roll's grey line brings them to 0.0. A frame 3 stops under is brightened, but less than a per-frame correction would.
- Spectral model (the accuracy thread's chromogenic film, cameras and lights), calibrated on one camera and light, judged on others and at an unseen exposure, hue-and-chroma ΔE2000 on the chart:

  | Held-out setup | Generic | + forward | + unmix | + grey row | Grey-ramp chroma, grey row |
  |---|---|---|---|---|---|
  | Camera 0, high-CRI LED, +1.5 stops | 13.55 | 8.93 | 7.18 | 6.32 | 0.85 |
  | Camera 1, high-CRI LED | 10.28 | 6.46 | 5.30 | 4.13 | 0.66 |
  | Camera 2, halogen | 8.67 | 7.34 | 4.96 | 4.26 | 0.91 |
  | Camera 0, RGB LED, −0.5 stops | 7.39 | 10.42 | 7.17 | 6.35 | 0.48 |

  A forward matrix alone can make things worse on another light (RGB LED); with the unmix and grey-row slopes it is better everywhere. Grey-ramp chroma falls from 4 to 11 (one grey patch) to under 1 (grey row).
- Base estimate: from a border with 6 % light falloff and dust specks, within 3 % of the true base and never above it.
- The WGSL twin parses and validates with naga, and its uniform block is the same size as the CPU's.

Not verified:

- No real chart scan exists; every ΔE above is from synthetic data or the spectral model, whose dyes, layers, cameras and lights are textbook shapes.
- Nothing ran on a Mac, iOS, Android or a GPU. The shader has not been run against the CPU.
- The WASM build was not checked (the target is not installed here).
- One-frame auto balance on a frame dominated by one colour still fails (chroma 17 to 79 above); the roll path is what fixes it.
- The illuminant gate, partial exposure and base-from-gaps defaults are reasoned, not fitted to real rolls.
- The engine is not wired into `crates/pipeline` or the app yet. That is the next step, for the engine thread.
