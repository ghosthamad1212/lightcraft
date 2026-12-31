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
| White balance on the film edge, then convert | Before converting, the unexposed film base on the border (not the holder) is picked to set the white; it is synced to the roll; then Convert | `develop.negativePick {x, y}` (target `base`) stores the film base as the conversion's white without switching the conversion on, so it can come first; `develop.negative` then converts against it (`baseFrom: picked`). `develop.negativeRoll` gives a base picked on the active frame to every frame scanned in the same space. With no pick, Convert takes the base from the film edge it finds (`baseFrom: border`), in the whole scan when the crop leaves the edge out; with no edge anywhere it estimates from the picture (`image`) and says so |
| Exclude the border from analysis | A "border buffer" keeps holder, sprockets and light leaks out of the tonal analysis | `develop.negative {border}` (default 15 %, 0 to 45 %; the film base is still searched for in the outer 10 % of that strip, so a wide buffer does not mix picture into it); the measurement looks inside the crop |
| Film base | The unexposed border is sampled; the orange mask is removed per channel | `lightcraft_film::measure` looks for unexposed film in the strip the border buffer leaves out: flat blocks (judged on cell averages, so sensor noise in a thin channel does not hide them) at least as bright as the thinnest picture just inside them, so light that falls off towards the edges does not hide the rebate; sprocket holes and a dark holder are dropped; with none there, the brightest 0.1 % of the image. `measuredBase` in the result says which. Picker `develop.negativePick {target: base}` overrides; the preset's typical mask colour is the last fallback. `baseFromBorder: false` turns the border search off |
| Per-channel normalisation | Each channel is levelled between black and white points; white and black clip amounts; a clip method that protects the colour balance | `Analysis` black and white per channel in density space. `whiteClip` / `blackClip` (% of samples, default 0.3 and 1: a black point on the deepest 0.3 % left a print's blacks lifted on real rolls). `clipMethod: channel` clips each channel on its own; `shared` ranks samples by overall density and takes the points as the colour of the samples that clip together, so a strongly coloured extreme (blue sky, red brick) does not tint the greys |
| Pick the film or colour model | Choose the stock or a colour/tone model; pre-saturation before converting | Film presets, `tone` (Lab, Linear, Cinematic), `look` (Neutral, Lab Warm, Lab Cool, Print, Clean, Crisp Scan, Open Scan; the two scan looks bring their own contrast unless a tone is chosen), `presat` 1..5 (null = the preset's) |
| Automatic colour | Neutral, warm, cool, average and blended automatic balances, or none | `autoBalance`: `neutral` (default: the scene's near-grey colours made grey, the median when fewer than 2 % of samples look grey), `grey_line` (opt-in: red's and blue's points set along a straight grey line in density fitted to the grey-looking samples, pooled over a roll, then the near-grey balance. It worsens crossover on the spectral model, so it is not the default). On a roll, frames follow their own exposure only part of the way (85 % denser, 70 % thinner, 50 % low-key), so night frames stay dark; this is on by default, after it improved the spectral model's roll neutrals from 3.26 to 2.69., `warm` / `cool` (neutral then a temperature lean), `average` (mean density grey, steadier when one colour fills the frame), `blend`, `off` |
| One click | Convert, with no settings first | `develop.negative` with no parameters: measures, removes the mask, inverts, levels, balances, as one undo step. The Mac and touch buttons call it |
| Tune | Brightness, contrast, tone profile, white and black clipping, colour balance | `negative.*` sliders: exposure, brightness, contrast, highlights, shadows, whites, blacks, temp, tint, saturation; Advanced adds fade, glow and dynamic range |
| Push and pull | Pushed film is denser and more contrasty | Control `negative.push` (−1..3 stops) adds contrast (and colour, on colour film) on top of the preset |
| Gray point | Click something neutral | `develop.negativePick {target: gray}`, which replaces the automatic balance; a second neutral of a different tone with `{target: gray2}` makes a pair, which solves each channel's slope as well as its gain, so a light and a dark grey both come out neutral (`Converter::with_neutral_pair`) |
| Colour balance and toning | Mid-tone colour balance; highlight and shadow toning with a range; soft highlights and shadows | Controls `negative.midsRed/Green/Blue`, `negative.highsRed/Green/Blue`, `negative.highsRange`, `negative.lowsRed/Green/Blue`, `negative.lowsRange`, `negative.softHighs`, `negative.softLows` (added on top of the preset's toning) |
| Roll | Analyse the whole roll as one, or convert one frame and sync | `develop.negativeRoll {ids?, process}`: the active frame's conversion goes to every frame in one undo step. `roll` (default): one film base (the median of the bases found in the frames' borders), one colour balance (the median over frames of each frame's grey, colour and level apart) and per-roll channel slopes; each frame keeps its own exposure, moved along those slopes. A frame's black and white points lean toward the light its shadows and mid-tones show (yellow against blue, against the roll's median), so a room lit by lamps keeps its warm light instead of printing purple shadows; a frame with plenty of grey is balanced on its greys. What is left of a frame's green or magenta cast against the roll's median is then mostly taken out, so a room under fluorescent light prints like its neighbours. A frame filled with one colour (a blue sky, the sea, leaves) keeps its white point near the roll's, so that colour is not taken out as if it were the light. A frame without a true black keeps its black point's colour near the roll's too, so its shadows are not tinted. A photo converted alone, or with one or two others, is held more loosely, against what colour negative films have in common. On a roll of four or more raw scans where some frames show no film edge, their film base is worked out from the other frames' (with none, from the thinnest tones of all) and the camera's shutter speed, aperture and ISO, which say how brightly each was scanned; data that set the frames far apart are not used. `roll_fixed`: one measurement for every frame, so exposure differences stay. Frames digitised at different camera exposures or under a drifting light are first brought to one scan level by their own film edges (per channel), so the scan level does not show in `roll` or `roll_fixed`; a frame without a found edge is taken as it is. `frame`: each alone. `exposure` (stops) and `saturation`, `contrast`, `temp`, `tint` (−50..50) set those sliders on every frame: one print brightness, contrast, colourfulness and colour for the roll, the way a lab prints a whole roll a little lighter or less saturated. Copy and paste or sync carry the settings; a frame already measured with the same options keeps its own measurement, so its brightness stays its own |
| Film stock | Reuse a stock's print settings on its next roll | `negative.saveStock {name}` saves the active frame's Exposure, Contrast, Saturation, Temp and Tint and its red, green and blue point curves as a user preset in the Film Stocks group (only those; the curves take out a cast that changes from shadow to highlight, which one Temp and Tint cannot; a stock saved before curves were stored leaves a frame's curves alone; a name saved again is replaced); `negative.stocks` lists them; `stock: name` on `develop.negative` and `develop.negativeRoll` applies its values to every frame, a slider given in the same call winning; an unknown name is an error and changes nothing |
| Test prints | Judge a frame by prints a step each way and take the best | `develop.negativeTestPrint {print, small?, ids?}`; the panel's **Test Prints** fold shows them side by side |
| References | Print a roll like a few finished pictures of it | `develop.negativeReferences {paths, ids?}`: each picture is found among the converted frames by its shapes, and Exposure, Contrast, Saturation, Temp and Tint are solved: for a referenced frame, to bring it closest to its own picture; for the other frames, the same values for all, what the pictures share (Saturation, half of Temp and Tint, and Exposure and Contrast as far as the pictures agree on them). Only the sliders change; one undo step |
| Match | Make other frames look like a chosen one | `develop.negativeMatch {ids?}`: each selected frame takes the active frame's conversion settings and keeps its roll measurement (a frame not converted with its roll is measured on its own), then its Exposure, Temp and Tint are solved, from how the frame itself answers each slider, so the converted picture inside the border buffer has the active frame's overall brightness and colour (geometric mean per channel). A frame that would need Temp or Tint moved by more than 15, as another scene does, takes the settings alone and is reported `applied: false`; a blank one is skipped. One undo step |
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

### Roll, border and neutral-pair checks

All synthetic, in `crates/film/src/{roll,measure,lib}.rs`:

- A frame with no true black, framed by unexposed film with bright sprocket holes and a dark holder: the
  border search finds the base within 2 %; the old image-only estimate sits more than 10 % too dense.
- Four frames, one 70 % filled by a red subject: measured alone, a scene grey on that frame comes out
  6.7 stops off neutral (worst channel pair); measured as a roll, 0.46 stops.
- A five-frame bracket (−1 to +1 stop) on film whose blue layer is twice as steep as red: every grey on
  every frame stays within 0.2 stops of neutral under one roll colour. With one equal offset per frame
  instead of per-channel slopes, the −1 stop frame's grey is 6.6 stops off.
- A grey ramp with a blue patch denser in blue than any grey: per-channel clipping turns a mid grey
  yellow (blue at 0.28 of red); the shared clip keeps it within 10 %.
- With channel slopes the levels do not know: one neutral spot leaves a dark grey cast by more than 0.3
  stops; the pair makes both the light and the dark grey neutral, and a grey between them within 0.1.

- The same frame under light that falls off 5 % and 10 % towards the corners, with a near-base shadow
  in the brightest middle and a band of near-base shadow just inside the border, and at six times the
  size with ±15 % pixel noise: the rebate is still found, its base between the edge's corner and side
  light. Comparing against single pixels instead of cell averages takes the sprocket holes for the base.
- The two lab-scan looks are written from public descriptions of how the two common lab scanner
  families render (one crisp, cool-green and contrasty with greener shadows, the other warmer, more
  neutral, with softer highlights). Tests check only those relations between them; neither has been
  compared with a real scanner's output.

One real scan was checked by hand, not as a test (it shows people, so it is not in the repository): a
Nikon D5300 camera scan of Portra 800. Before, the rebate was missed and the base came from the
brightest picture: blue 0.051 against the rebate's 0.037 (38 % too bright), and the rebate rendered
blue. Now the base comes from the rebate (0.335, 0.099, 0.037) and the rebate renders near black. Some
picture areas next to the rebate are still about 10 % brighter in blue than the rebate after the camera
colour matrix, which a conversion before that matrix would remove.

With the 15 % buffer the same scan still takes its base from the rebate (0.335, 0.099, 0.036; 0.337,
0.100, 0.035 at 8 %). A synthetic frame with a dense red light leak 12 % in from the edge keeps its
measurement within 2 % at the 15 % default; at 8 % the leak moves it.

- Grey line (`crates/film/src/greyline.rs`), on the straight-line film model with layers that differ in
  slope by a fifth: one frame with a lawn over 45 % of it, worst grey cast 3.6 stops with the near-grey
  balance, 1.3 with the line; a three-frame roll with a lawn frame and a red frame, worst grey cast 0.4
  to 4.2 stops without the line, under 0.01 with the pooled line. A frame two
  stops under ends 1.3 stops darker than the normal frame (the plain roll lifts it fully, 0.0).
- On the spectral model (4 films, 4 lights, 3 cameras) the grey line makes chart neutrals and grey-ramp
  crossover worse than the near-grey balance (ramp crossover max 11.2 to 14.8, over the guard's 13), so
  it stays opt-in until it passes that guard.

The grey line's thresholds are starting values, not tuned. Apart from that scan, none of this is a real scan: the negatives come from the same straight-line film model the converter
inverts. Nothing here was run on a Mac.
