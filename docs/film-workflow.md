# Film workflow: what the public guides describe, and where it lives here

LightCraft's film conversion is its own implementation (`crates/film`, `crates/pipeline/src/negative.rs`).
This page records the end-to-end workflow that public guides for film-conversion tools describe
(Negative Lab Pro's published instructions as summarised by third-party tutorials, and darktable's
negadoctor manual for the density maths) and which step maps to what. No code, wording or assets of
those products are used; the stock names in the presets are their makers' trademarks and only say which
film a recipe takes after. Only publicly available descriptions were read; where a public source gave
no detail, nothing was assumed about the product.

| Step in the public workflow | What the guides say | Here |
|---|---|---|
| Open the scan | Camera or scanner capture of the negative | Import as any photo |
| Exclude the border from analysis | A "border buffer" (default about 5 %) keeps holder and sprockets out of the tonal analysis | `develop.negative {border}` (default 8 %, 0 to 45 %); the measurement looks inside the crop |
| Film base | The unexposed border is sampled; the orange mask is removed per channel | `lightcraft_film::measure` (base from the scan), picker `develop.negativePick {target: base}`, or the preset's typical mask colour when nothing is measured |
| Per-channel normalisation | Each channel is levelled between black and white points | `Analysis` black and white per channel in density space, from histogram quantiles |
| Pick the film or colour model | Choose the stock or a colour/tone model | Film presets, `tone` (Lab, Linear, Cinematic), `look` (Neutral, Lab Warm, Lab Cool, Print, Clean) |
| One click | Convert, with no settings first | `develop.negative` with no parameters: measures, removes the mask, inverts, levels, balances, as one undo step. The Mac and touch buttons call it |
| Tune | Brightness, contrast, tone profile, white and black clipping, colour balance | `negative.*` sliders: exposure, brightness, contrast, highlights, shadows, whites, blacks, temp, tint, saturation; Advanced adds fade, glow and dynamic range |
| Gray point | Click something neutral | `develop.negativePick {target: gray}` |
| Roll | Convert one frame, apply to the rest | Copy Edit Settings with Convert Negative ticked, then paste or sync; each frame converts with that frame's settings |
| Density maths | Print stage: `(in × exposure + black)^grade`; base per channel; black offset | Density model in `film.rs`: `D = D_base + γ·log10 E`, per-channel γ; levels and tone profile follow |

## Accuracy

`crates/pipeline/src/negative/accuracy.rs` turns the 24 published ColorChecker sRGB values into a
synthetic orange-mask negative, runs the automatic measurement and conversion, and compares the positive
with the chart in CIEDE2000 (the formula is itself checked against the published Sharma, Wu and Dalal
rows). Measured on the build in this branch: mean hue and chroma error ΔE2000 4.2, worst patch 9.2; the
six neutral patches have chroma 0.9 or less, and lightness falls in order from white to black.

What this does not prove: the negative is synthesised from the same straight-line model the converter
inverts, so a flaw in that model is invisible to it; it covers no real stock, scanner or light source;
lightness is checked only for order, because the tone curve is a deliberate film rendition. A scan of a
real chart on a known stock is the missing check.
