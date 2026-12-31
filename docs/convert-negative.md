# Convert Negative

**Photo ▸ Convert Negative** renders a scan of a film negative (a camera or scanner capture of colour
or black-and-white film) as a positive. The conversion is part of the photo's edit, like every other
setting: it is non-destructive, it can be switched off, copied to the other frames of a roll, synced,
saved in a preset and undone, and previews and exports convert with the same numbers.

## Using it

In film-only mode (View ▸ Film Only) the import review has **Convert negatives**, ticked at first and
remembered: the new scans are converted together as one roll (with the film chosen beside it) and left
selected, so the next step is Export. Untick it for slides and finished pictures. Export opens with format,
quality, size (full size) and folder; the rest is under **More Options**. Undo once takes the conversion
back and keeps the imported scans.

1. Select the scan and choose **Photo ▸ Convert Negative**. The conversion goes on and the **Convert
   Negative** panel opens. Switching it on measures the scan once: the film base (the unexposed film,
   orange on colour negative film), each channel's black and white point, and a balance that makes the
   scene average grey. The measurement looks inside the crop, 15 % in from each edge, so the film holder
   and the sprocket holes stay out of it.
2. **Simple** shows the film preset (Standard, Portra 160 / 400, Ektar 100, Gold 200, ColorPlus 200,
   UltraMax 400, Superia 400, C200, Pro 400H, CineStill 800, Monochrome) and six sliders: Exposure,
   Brightness, Contrast, Temp, Tint and Saturation.
   **White Balance** under them fixes one frame: click the selector, then something light grey or
   white in the picture (a near-black spot has no colour to read). It applies after the conversion, so
   converting the roll again keeps it. **Clear** goes back to As Shot. For a cast that differs between
   shadows and highlights, use the Color Balance fold.
3. **Advanced** adds:
   - **Film Base**: click the selector, then click the unexposed border of the film on the photo. The
     picked colour is the film base over the measured one; the picture's measured black and white
     points still apply. **Clear** goes back to the measurement.
   - **Gray Point**: the same selector for something in the scene that should come out grey.
   - **Tone** (Lab, Linear and Cinematic profiles) and **Color** (Neutral, Lab Warm, Lab Cool, Print,
     Clean); "From Preset" uses the film preset's own. **White Balance** (As Shot, Warm, Cool, Tungsten
     Film) starts at As Shot: presets carry their warmth in Temp and Tint instead.
   - Highlights, Shadows, Whites, Blacks, Fade, Glow and **Dynamic Range** (stops of scene brightness
     between black and white; fewer render mid-tones brighter, as lab scans do).
   Switching back to Simple ignores the advanced settings without forgetting them.
4. **Measure Again** after cropping to the frame (or when the first measurement took in the holder). A frame converted with its roll is measured together with the other frames of the roll again, and only that frame changes.
   **Done** (or Return) goes back to the Edit panel. Everything else in the Edit panel then edits the
   positive.

The **Film negative** box switches the conversion off and on again without losing its settings, as does
the section's eye (`develop.sectionEnabled` with `negative`); resetting the section switches the whole
conversion off.

Black-and-white film is recognised by its picture, which darkens every colour of the scan alike, and
prints grey with the Standard film: a photo alone by itself, a roll when most of its frames say so. Choose
a colour film to print such a scan in colour; toning colours it as it does the Monochrome film. A photo
converted before this was added stays as it is until its scan is measured again.

A scan converted after the rest of its roll is measured together with the frames of its folder that
were converted as a roll before it (the nearest by file name, up to 36 frames in all), so it gets the
colour it would have had with them from the start. Those frames keep their settings. Measure Each
Frame measures a scan on its own.

To convert a roll, convert one frame, then **Copy Edit Settings** with **Convert Negative** ticked and
paste or sync to the rest: they convert with that frame's measurement, preset, picks and sliders, as a
lab scans a roll. A copy states the whole conversion: copied from a photo that isn't a negative, it
switches the conversion off; copied without picks, it clears the photo's own.

**Film stocks**: once a roll's print sliders (Exposure, Contrast, Saturation, Temp, Tint) are right,
**Save as Film Stock…** beside the **Film stock** menu saves them under a name, such as the stock the
roll was shot on. For the next roll of that stock, pick it in the menu: every selected frame takes its sliders,
and **Convert** passes it so every frame of the roll does. A film stock is a user preset in the **Film
Stocks** group that stores only those five sliders and the red, green and blue point curves of the
**Curve** panel, so it can also be applied from the Presets list. The curves are for what one Temp and
Tint cannot take out, a cast that changes with brightness: whites that print pink while the shadows
lean green. The master curve is not stored.

**Test prints**: the **Test Prints** fold shows the frame as it prints now between a print a step darker
and lighter, cooler and warmer, greener and pinker. Rest on one to see it large; click the one nearest to
what the picture should be and it becomes the frame (Exposure, Temp or Tint moves). The next prints are
smaller steps from there; **Large** goes back to the first size. Once brightness and colour are
close, **Tone** has prints duller and richer and with darker and lighter shadows and highlights. Undo
takes a pick back.

**References**: with a few finished pictures of frames on a converted roll (a lab's scans, prints, an
earlier edit), **Set Sliders from References…** sets Exposure, Contrast, Saturation, Temp and Tint on
the selected frames. Each picture is found among the frames by its shapes, so it may be cropped (to
about 60 % of the width) or turned, and its file name need not say which frame it is; a picture that
shows none of them is left out and said so. A frame with a picture of its own is set to what brings
it closest to that picture. The other frames all get the same values, what the pictures
share: their Saturation, half of their Temp and Tint, and Exposure and Contrast only as far as the
pictures agree on them, since each frame was also printed for itself. Sliders set before do not count, nothing else changes, and one Undo takes it back. Two or
three pictures from different scenes of the roll are a good number; one says little about the roll.
To use the result on the next roll, save a film stock from a frame that has no picture of its own.

### Sliders

| Control | Range | Default | Panel |
|---|---|---|---|
| `negative.exposure` | −5 … 5 stops | 0 | Simple |
| `negative.brightness`, `.contrast`, `.temp`, `.tint`, `.saturation` | −50 … 50 | 0 | Simple |
| `negative.highlights`, `.shadows`, `.whites`, `.blacks` | −50 … 50 | 0 | Advanced |
| `negative.fade`, `.glow` | −100 … 100 | 0 | Advanced |
| `negative.range` (Dynamic Range) | 1 … 10 stops | 3 | Advanced |

The Advanced sliders and choices apply only while the panel is in Advanced. Values from a file, a preset
or a client are kept in these ranges.

## How it works

The conversion is the film model of `lightcraft-film`: density grows with log exposure in the straight
part of the film's characteristic curve, so each channel is read relative to the film base (which also
removes the orange mask), levelled between its black and white points in density space, and then
coloured and toned. A preset carries what belongs to the film (the contrast of each layer, its typical
mask colour, a tone profile, a colour model, warmth and toning); the measurement carries what belongs
to the scan. Without a measurement the preset's typical mask colour stands in for the film base.

The default conversion is a print between two readings of the frame: the paper print, placed by the
roll and the meter, and the frame read by itself between its own extremes. It keeps some of the colour
of warm light. With a picked gray point both readings are balanced on it, more of the frame's own
colour is used and no warmth is kept, so the picked spot is grey. The grey line, or the automatic
balance switched off, use the paper print alone. A photo converted before this was added keeps its look until its scan is measured again
(Convert Roll, or a change to what the measurement reads).

In the pipeline it is the first step of the scene-linear stage ([`crates/pipeline/src/negative.rs`](../crates/pipeline/src/negative.rs)),
before the camera's local tone mapping and white balance, so the measurement, the selectors and the
conversion all read the same scan values, and the automatic adjustments (Auto, auto white balance and
its selector, the B&W mix) see the positive. GPU renders run that stage on the CPU while a negative is
converted.

The measurement and the selectors read the preview-size copy of the scan. When the
uncropped scan shows the film's own edge, a crop that keeps more than half of each side is taken as
composition: the whole frame is measured, so recomposing and measuring again leaves the colours alone.
Otherwise (no film edge, or one frame cropped out of a strip) the measurement uses the crop's box. A
straighten angle is not taken into account, so measure before straightening, or crop
inside the frame.

The film presets are starting points built from the stocks' published characteristics; the film names
are their makers' trademarks and only say which stock a recipe takes after.

## Commands

| Command | What it does |
|---|---|
| `photo.convertNegative` | Photo ▸ Convert Negative: switches the conversion on (measuring it if it has no measurement) and opens the panel. No photo selected: an error. |
| `develop.negative` | Switches the conversion on or off and sets its choices; see the parameters below. Returns the conversion, with `presetName` and, when it measured, the `border` used (%). |
| `develop.negativePick` | `{x, y, target?}`: the film base (`target: "base"`, the default) or the gray point (`"gray"`) from the scan at a normalized point (outside 0 … 1: the nearest edge). Switches to Advanced (a gray point also switches the conversion on), and measures it first if it has no measurement. A film base denser than the thinnest part of the picture is not clear film (the click landed in the picture or on the holder) and prints the picture too dark: it is stored, and the result has `baseWarning` saying so until it is picked again or cleared; the panel shows the same warning with a button back to the measured base. |
| `develop.negativeRoll` | `{ids?, process?, …}` plus the `develop.negative` choices: converts every selected frame (or `ids`) in one undo step with the active photo's conversion settings. Fewer than 36 frames are measured with the converted frames of their roll beside them (`with` in the answer; `withRoll: false` leaves those out). `again: true` instead measures only the active photo again, together with the frames it was converted with (the converted photos of its folder measured the same way), and leaves the others. `process` is `roll` (the default: one film base and colour for the roll, each frame's own density range), `roll_fixed` (one measurement for every frame) or `frame` (each frame measured alone). A film base picked on the active photo goes to every frame on the same film; picked gray points are cleared on every frame, because they belong to one scene. `exposure`, `saturation`, `contrast`, `temp` and `tint` set those sliders on every frame of the roll, and `stock` sets them from a saved film stock (a slider given in the same call wins). Returns `{changed, process, frames: [{id, measuredBase, baseFrom, film}]}`, with `baseWarning` when the picked film base is not clear film. |
| `develop.negativeMatch` | `{ids?}`: Match Frames. Each selected frame takes the active photo's conversion settings and keeps its roll measurement (a frame not converted with its roll is measured on its own), then gets the Exposure, Temp and Tint that give it the active photo's overall brightness and colour, in one undo step. Returns `{changed, frames: [{id, exposure, temp, tint, error, applied}]}`; `applied: false` means no match without a strong colour change, so the frame took the settings alone. A frame that cannot be measured is left as it is: `{id, skipped}` with the reason. |
| `develop.negativeTestPrint` | `{print, small?, ids?}`: Pick Test Print. Prints the active photo (or `ids`) one step `lighter`, `darker`, `warmer`, `cooler`, `greener`, `pinker`, `duller` or `richer` than it is, or with `darkerShadows`, `lighterShadows`, `darkerHighlights` or `lighterHighlights` (`small`: a smaller step), in one undo step. Returns `{changed, frames: [{id, control, value}]}`. Not a converted negative: an error. |
| `develop.negativeReferences` | `{paths, ids?}`: Set Sliders from References, with 1 to 10 picture files. Returns `{changed, values: {exposure, contrast, saturation, temp, tint}, references: [{path, id, match, values, before, after} or {path, skipped}]}`: `values` at the top are the sliders of the frames without a reference, those in a reference its own frame's; `match` is how alike the shapes are (1 at best), `before` and `after` the mean CIEDE2000 difference of the frame to its reference. No usable reference: an error, and nothing changes. |
| `negative.chooseReferences` | `{paths?, ids?}`: the panel's button: `develop.negativeReferences`, asking for the pictures when `paths` is not given. |
| `negative.saveStock` | `{name}`: saves the active converted negative's Exposure, Contrast, Saturation, Temp and Tint and its red, green and blue curves as a film stock, a user preset in the **Film Stocks** group that stores only those. Saving a name again replaces that stock's values. Returns `{id, name, values, curves}`. Not a converted negative: an error. |
| `negative.stocks` | Lists the saved film stocks: `[{id, name, values: {exposure, contrast, saturation, temp, tint}, curves?: {red, green, blue}}]`. |
| `negative.clearStock` | `{stock, ids?}`: takes a film stock off the selected photos (or `ids`) in one undo step: its sliders go back to 0 and, when the stock stores them, the red, green and blue curves to none. Returns `{changed}`. |
| `develop.set` | The sliders above, by id. |

`develop.negative` parameters (each optional; an unknown name or a wrong type is an error, and then
nothing changes):

| Parameter | Type | Default | Meaning |
|---|---|---|---|
| `on` | bool | `true` | Switches the conversion on (`false`: off, still applying the other choices) |
| `advanced` | bool | unchanged | The Advanced panel |
| `preset` | string | unchanged | A film preset, any spelling (`portra400`, `Portra 400`, `PORTRA_400`) |
| `tone` | string | unchanged | `lab_standard`, `lab_soft`, `lab_hard`, `lab_highlight_soft`, `lab_highlight_hard`, `lab_shadow_soft`, `lab_shadow_hard`, `linear`, `linear_deep`, `linear_flat`, `cinematic`, `cinematic_flat`, `cinematic_rich`, `paper` (an optical print on colour paper: exposed from the centre-weighted mean density of the frame, drawn part of the way to the roll's on a roll, with one contrast (paper grade) for the whole roll, with no clip before the paper's curve, so highlights roll into paper white and black is the paper's own; the Standard preset's tone); `""` = the preset's |
| `look` | string | unchanged | `neutral`, `lab_warm`, `lab_cool`, `print`, `clean`, `scan_crisp`, `scan_open`; `""` = the preset's. The two scan looks also set the tone profile when `tone` is `""` |
| `paper` | string | unchanged | `glossy`, `lustre`: the paper the `paper` tone prints on; lustre has softer blacks. `""` = glossy |
| `wb` | string | unchanged | `as_is`, `warm`, `cool`, `tungsten_film`; `""` = As Shot |
| `measure` | bool | `false` | Measure the scan again (also while off) |
| `border` | number | 15 | % of each edge the measurement leaves out, 0 … 45 |
| `clearBase`, `clearGray` | bool | `false` | Forget the picked film base or gray point |
| `exposure` | number | unchanged | The Exposure slider, −5 … 5 stops |
| `contrast`, `saturation`, `temp`, `tint` | number | unchanged | Those sliders, −50 … 50 |
| `stock` | string | none | A saved film stock (`negative.stocks`): its Exposure, Contrast, Saturation, Temp and Tint and its colour curves; a slider given in the same call wins. An unknown name is an error |

Switching on measures the scan when it has no measurement yet.

```sh
lightcraft-cli run --import scan.tif develop.negative preset=portra400 app.export path=positive.jpg
```
