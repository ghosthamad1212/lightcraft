//! Convert Negative: a scan of a film negative rendered as a positive ([`lightcraft_film`]), the
//! first thing the scene-linear stage does, so every later stage (white balance, tone, colour,
//! masks) edits the positive.
//!
//! The film model works per channel on what the scanner saw. For a raw scan with a camera colour
//! matrix that is the camera's own white-balanced channels ([`scan_space_of`]): the source
//! (linear Rec.2020) is taken back through the camera matrix, converted, and the positive goes
//! through the camera matrix again. Mixing the channels with a matrix made for scene colours
//! before the per-channel density maths bends neutrals into a cast that changes with tone; on the
//! spectral film model (`lightcraft_film::spectral`) converting in the camera's channels halves
//! that cast. Other sources, and edits measured before this, convert in linear sRGB. The scan's
//! measurement and the space it was taken in are part of the settings ([`Negative::measured`],
//! [`Negative::scan_space`]), so a draft, a zoomed window and a full-size export all convert with
//! the same numbers.

use lightcraft_color::{Mat3, REC2020, SRGB};
use lightcraft_develop::{DevelopSettings, Negative, NegativeFrame, NegativeMeasurement};
use lightcraft_film::frame::{Fit, Knots};
use lightcraft_film::hues::HueMap;
use lightcraft_film::{
    Analysis, AutoBalance, ClipMethod, Converter, Encoding, Look, MeasureOptions, Measurement, Params, Preset, Samples, Sliders, Tables, Tone,
    WbPreset,
};
use lightcraft_raster::{Rgb32f, par_rows};

pub use lightcraft_film as film;

fn to_srgb() -> Mat3 {
    REC2020.to_space(&SRGB)
}

fn to_rec2020() -> Mat3 {
    SRGB.to_space(&REC2020)
}

/// The scan space of a source, as a matrix from linear Rec.2020: the camera's white-balanced
/// channels for a raw file developed with a colour matrix alone (the inverse of that matrix,
/// [`crate::SourceInfo::develop_matrix`]), else `None` (linear sRGB).
pub fn scan_space_of(info: &crate::SourceInfo) -> Option<[[f64; 3]; 3]> {
    let m = info.develop_matrix?;
    if !info.raw {
        return None;
    }
    valid_space(Mat3(m).inverse()?.0)
}

/// The scan space of a raw source as if it had been developed under the white balance `wb`
/// (multipliers on the camera's channels relative to green) instead of its own as-shot one: the
/// camera's channels under one balance shared by the frames of a roll. A camera's automatic white
/// balance moves from frame to frame although the film's base does not, and the base of each
/// frame then reads in a different colour. `None` where [`scan_space_of`] is.
pub fn scan_space_balanced(info: &crate::SourceInfo, wb: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let space = scan_space_of(info)?;
    let Some(own) = info.develop_wb else { return Some(space) };
    if !wb.iter().all(|v| v.is_finite() && *v > 0.0) {
        return Some(space);
    }
    // developed = M · diag(own) · camera; scan = diag(wb) · camera = diag(wb / own) · M⁻¹ · developed
    valid_space(std::array::from_fn(|i| space[i].map(|v| v * wb[i] / own[i])))
}

/// The white balance the frames of a roll share: per channel, the geometric mean of their sources'
/// as-shot balances. `None` unless every frame has one.
pub fn roll_wb(infos: &[crate::SourceInfo]) -> Option<[f64; 3]> {
    let wbs: Option<Vec<[f64; 3]>> = infos.iter().map(|i| i.develop_wb).collect();
    let wbs = wbs.filter(|w| !w.is_empty())?;
    let n = wbs.len() as f64;
    Some([0, 1, 2].map(|c| (wbs.iter().map(|w| w[c].ln()).sum::<f64>() / n).exp()))
}

/// `m` when it is a usable scan space: finite, invertible, and white (1, 1, 1 in Rec.2020) in the
/// positive octant.
fn valid_space(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let mat = Mat3(m);
    let ok = m.iter().flatten().all(|v| v.is_finite()) && mat.inverse().is_some() && mat.apply([1.0; 3]).iter().all(|v| *v > 1e-3);
    ok.then_some(m)
}

/// How much the per-frame tone's positive is saturated as it is shown: without the camera matrix
/// (see [`spaces`]) its channels sit closer together than the picture's colours do.
const PER_FRAME_SATURATION: f64 = 1.35;

/// How far a per-frame picture's colour goes to that of the same frame's paper print. A frame's
/// own densities say little about its colour when it holds little of it (a night scene, a thinly
/// exposed negative); the print, which balances with its roll, says more. Chosen, like
/// [`PRINT_CHROMA`], against reference pictures of the owner's scans.
const PRINT_COLOUR: f32 = 0.75;
/// The print's colour is taken a little stronger than it is before the finishing stage.
const PRINT_CHROMA: f32 = 1.15;

/// Where the tone the print meters lies in the red layer over where it lies in the green one, each
/// between the frame's own black and white points, tells how warm the light on the scene was: a
/// grey lies at the same place in both, whatever the film's layers do. Above this the light was
/// warmer than the film expects and the picture keeps some of that warmth, which balancing to grey
/// takes away; below it the picture is cooled a little. Chosen, like [`PRINT_CHROMA`], against
/// reference pictures of the owner's scans (two film stocks, one camera).
const WARMTH_PIVOT: f64 = 1.175;
/// How much warmth (the natural log of what blue is divided by) a unit of that ratio away from
/// [`WARMTH_PIVOT`] is worth.
const WARMTH_SLOPE: f64 = 2.5;
/// The least (cooling) and most warmth given.
const WARMTH_RANGE: (f64, f64) = (-0.03, 0.35);

/// The gain on blue that keeps (or removes) some of the warmth of the light in the frame of `n`:
/// 1 when nothing is measured, or for a photo converted before this was done.
fn warmth_gain(n: &Negative) -> f32 {
    let Some((m, key)) = n.measured.filter(|m| m.mixed).and_then(|m| Some((m, m.key?))) else { return 1.0 };
    let place = |i: usize| {
        let density = |v: f64| -v.max(1e-4).log10();
        let black = density(m.black[i]);
        (density(key[i]) - black) / (density(m.white[i]) - black)
    };
    let (red, green) = (place(0), place(1));
    // a key hardly above the black point has no ratio to speak of
    if green.is_nan() || green <= 0.05 {
        return 1.0;
    }
    let warmth = (WARMTH_SLOPE * (red / green - WARMTH_PIVOT)).clamp(WARMTH_RANGE.0, WARMTH_RANGE.1);
    if warmth.is_finite() { (-warmth).exp() as f32 } else { 1.0 }
}

/// `c` (linear Rec.2020) with its blue multiplied by `gain`, at the same luminance.
fn warmed(c: [f32; 3], gain: f32) -> [f32; 3] {
    let luminance = |c: [f32; 3]| 0.2627 * c[0] + 0.678 * c[1] + 0.0593 * c[2];
    let out = [c[0], c[1], c[2] * gain];
    let (before, after) = (luminance(c), luminance(out));
    if before > 0.0 && after > 0.0 { out.map(|v| v * before / after) } else { out }
}

/// How far the paper print's lightness goes to that of the same frame read by itself (the per-frame
/// tone), and how far its colour does. The print places a frame by its roll and its meter, the
/// per-frame tone by the frame's own extremes; they miss in different directions, so a picture
/// between the two is nearer the wanted one than either. Chosen, like [`PRINT_CHROMA`], against
/// reference pictures of the owner's scans, and checked on rolls left out of the choice.
const FRAME_LIGHT: f32 = 0.35;
const FRAME_COLOUR: f32 = 0.3;
/// The per-frame tone is more saturated than the print; its colour comes in at this much of its
/// strength, so strong colours do not print stronger than on the paper alone.
const FRAME_CHROMA: f32 = 0.8;

/// [`FRAME_COLOUR`] once a grey is picked: both readings are then balanced on it, so mixing them
/// keeps it grey, and the paper print alone, which a pick turns as a whole, misses by more than
/// before the pick. Chosen the same way, with picks on what is grey in the reference pictures.
const FRAME_COLOUR_PICKED: f32 = 0.7;

fn grey_picked(n: &Negative) -> bool {
    n.advanced && n.gray.is_some()
}

/// Whether the conversion of `n` is a paper print into which the frame's own reading is mixed: only
/// while the balance is automatic or on a picked grey. The grey line and a balance switched off are
/// the user's word on the colour, and a monochrome positive has none.
fn takes_frame_reading(n: &Negative) -> bool {
    let automatic = !matches!(AutoBalance::parse(&n.auto_balance).unwrap_or_default(), AutoBalance::Off | AutoBalance::GreyLine);
    if !automatic || n.measured.is_none_or(|m| !m.mixed || m.frame.is_none()) {
        return false;
    }
    let p = params(n).0;
    p.tone == Tone::Paper && !p.monochrome
}

/// The per-frame converter of [`takes_frame_reading`] and its positive's way to Rec.2020.
fn frame_reading(n: &Negative) -> Option<(Converter, [[f32; 3]; 3])> {
    takes_frame_reading(n).then(|| {
        let own = Negative { advanced: true, tone: "per_frame".into(), ..n.clone() };
        (converter(&own), spaces(&own).1.to_f32())
    })
}

/// How far the print's colour goes to the frame's own reading, and the gain on blue ([`warmed`])
/// after two conversions of `n` are mixed.
fn frame_mix(n: &Negative) -> (f32, f32) {
    if prints_grey(n) {
        return (FRAME_COLOUR, 1.0);
    }
    if grey_picked(n) && takes_frame_reading(n) { (FRAME_COLOUR_PICKED, 1.0) } else { (FRAME_COLOUR, warmth_gain(n)) }
}

/// Whether the conversion of `n` is per frame with its colour drawn from the paper print: not
/// without the frame's own measurement, and not for a monochrome positive, which has none.
fn takes_print_colour(n: &Negative) -> bool {
    per_frame(n) && n.measured.is_some_and(|m| m.frame.is_some()) && !params(n).0.monochrome
}

/// The conversion of `n` from scan samples (the source in linear Rec.2020) to the positive.
struct Stage {
    converter: Converter,
    tables: Box<Tables>,
    into: [[f32; 3]; 3],
    back: [[f32; 3]; 3],
    /// The paper print of the same frame, for [`takes_print_colour`].
    print: Option<(Converter, Box<Tables>)>,
    /// The per-frame positive of the same frame and its way to Rec.2020, for [`takes_frame_reading`].
    frame: Option<(Converter, Box<Tables>, [[f32; 3]; 3])>,
    /// How far the colour goes to `frame`'s.
    frame_colour: f32,
    /// [`warmth_gain`] of the frame, applied where the two conversions are mixed. A picked neutral
    /// has to come out grey, so none is kept then.
    warmth: f32,
}

impl Stage {
    fn new(n: &Negative) -> Self {
        let tabled = |c: Converter| {
            let mut tables = Box::new(Tables::blank());
            c.tables(&mut tables);
            (c, tables)
        };
        let print = takes_print_colour(n).then(|| tabled(converter(&Negative { tone: "paper".into(), ..n.clone() })));
        let frame = frame_reading(n).map(|(c, back)| {
            let (c, t) = tabled(c);
            (c, t, back)
        });
        let (converter, tables) = tabled(converter(n));
        let (into, back) = spaces(n);
        let (frame_colour, warmth) = frame_mix(n);
        Self { converter, tables, into: into.to_f32(), back: back.to_f32(), print, frame, frame_colour, warmth }
    }

    /// Converts `row` (linear Rec.2020 samples of the scan) in place.
    fn convert_row(&self, row: &mut [[f32; 3]]) {
        let mul = |m: &[[f32; 3]; 3], v: [f32; 3]| m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
        for px in row.iter_mut() {
            *px = mul(&self.into, *px).map(unit);
        }
        let print = self.print.as_ref().map(|(c, t)| {
            let mut other = row.to_vec();
            c.convert_row(t, &mut other);
            other
        });
        let frame = self.frame.as_ref().map(|(c, t, back)| {
            let mut own = row.to_vec();
            c.convert_row(t, &mut own);
            (own, back)
        });
        self.converter.convert_row(&self.tables, row);
        for px in row.iter_mut() {
            *px = mul(&self.back, *px);
        }
        if let Some(print) = print {
            // read the same way as the per-frame positive, as the constants were chosen
            for (px, other) in row.iter_mut().zip(print) {
                *px = warmed(with_colour_of(*px, mul(&self.back, other)), self.warmth);
            }
        }
        if let Some((own, back)) = frame {
            for (print, own) in row.chunks_mut(LANES).zip(own.chunks(LANES)) {
                toward_frame(print, own, back, self.frame_colour, self.warmth);
            }
        }
    }
}

/// A conversion's numbers for its GPU twin (`lightcraft-gpu`, `wgsl/film.wgsl`), from the same
/// converters, matrices and constants as the CPU stage.
pub struct ShaderStage {
    /// [`Converter::shader_params`] of the conversion.
    pub converter: Vec<u32>,
    /// Those of the paper print whose colour a per-frame picture takes, when it does.
    pub print: Option<Vec<u32>>,
    /// Rec.2020 → scan space, and the converted positive → Rec.2020, row by row.
    pub into: [[f32; 3]; 3],
    pub back: [[f32; 3]; 3],
    /// [`PRINT_COLOUR`] and [`PRINT_CHROMA`].
    pub print_colour: f32,
    pub print_chroma: f32,
    /// [`Converter::shader_params`] of the frame's own reading and its positive → Rec.2020, when
    /// the print is drawn toward it.
    pub frame: Option<(Vec<u32>, [[f32; 3]; 3])>,
    /// [`FRAME_LIGHT`], how far the colour goes, and [`FRAME_CHROMA`].
    pub frame_light: f32,
    pub frame_colour: f32,
    pub frame_chroma: f32,
    /// The gain on blue once `print` or `frame` is mixed in.
    pub warmth: f32,
}

/// The shader form of the conversion `s` asks for; `None` when it converts no negative.
pub fn shader_stage(s: &DevelopSettings) -> Option<ShaderStage> {
    if !enabled(s) {
        return None;
    }
    let n = &s.negative;
    let print = takes_print_colour(n).then(|| converter(&Negative { tone: "paper".into(), ..n.clone() }));
    let print = match print {
        Some(c) => Some(c.shader_params()?),
        None => None,
    };
    let frame = match frame_reading(n) {
        Some((c, back)) => Some((c.shader_params()?, back)),
        None => None,
    };
    let converter = converter(n).shader_params()?;
    let (into, back) = spaces(n);
    let (frame_colour, warmth) = frame_mix(n);
    Some(ShaderStage {
        converter,
        print,
        into: into.to_f32(),
        back: back.to_f32(),
        print_colour: PRINT_COLOUR,
        print_chroma: PRINT_CHROMA,
        frame,
        frame_light: FRAME_LIGHT,
        frame_colour,
        frame_chroma: FRAME_CHROMA,
        warmth,
    })
}

/// `own` with its colour drawn [`PRINT_COLOUR`] of the way to that of `print` (both linear
/// Rec.2020), keeping its lightness. The print's colour is scaled to `own`'s lightness, so that a
/// darker picture does not take a lighter one's amount of colour.
fn with_colour_of(own: [f32; 3], print: [f32; 3]) -> [f32; 3] {
    use lightcraft_color::perceptual::{oklab_from_2020, oklab_to_2020};
    let [l, a, b] = oklab_from_2020(own);
    let [pl, pa, pb] = oklab_from_2020(print);
    let k = PRINT_CHROMA * (l / pl.max(0.05)).clamp(0.0, 1.5);
    let out = oklab_to_2020([l, a + PRINT_COLOUR * (k * pa - a), b + PRINT_COLOUR * (k * pb - b)]);
    if out.iter().all(|v| v.is_finite()) { out } else { own }
}

/// Pixels [`toward_frame`] takes at a time.
const LANES: usize = 32;

/// The paper prints `print` (at most [`LANES`] pixels, linear Rec.2020) drawn [`FRAME_LIGHT`] of the
/// way in lightness and `colour` of it in colour to `frame`, the same pixels of the frame read by
/// itself (`back` takes them to Rec.2020), then [`warmed`]. Each one's colour is first scaled to the
/// lightness of the result, so neither's brightness changes the amount of it.
fn toward_frame(print: &mut [[f32; 3]], frame: &[[f32; 3]], back: &[[f32; 3]; 3], colour: f32, warmth: f32) {
    let [to_lms, from_lms, to_lab, from_lab] = lightcraft_color::perceptual::oklab_matrices();
    let mul = |m: &[[f32; 3]; 3], v: &[[f32; LANES]; 3]| -> [[f32; LANES]; 3] {
        m.map(|r| std::array::from_fn(|i| r[0] * v[0][i] + r[1] * v[1][i] + r[2] * v[2][i]))
    };
    let lanes = |px: &[[f32; 3]]| -> [[f32; LANES]; 3] { std::array::from_fn(|c| std::array::from_fn(|i| px.get(i).map_or(0.5, |p| p[c]))) };
    let lab = |rgb: &[[f32; LANES]; 3]| mul(&to_lab, &mul(&to_lms, rgb).map(|v| film::cbrt_lanes(&v)));
    let p = lab(&lanes(print));
    let f = lab(&mul(back, &lanes(frame)));
    let mut out = [[0.0f32; LANES]; 3];
    for i in 0..LANES {
        let l = p[0][i] + FRAME_LIGHT * (f[0][i] - p[0][i]);
        let scaled = |own: f32| (l / own.max(0.05)).clamp(0.0, 1.5);
        let (kp, kf) = ((1.0 - colour) * scaled(p[0][i]), colour * FRAME_CHROMA * scaled(f[0][i]));
        (out[0][i], out[1][i], out[2][i]) = (l, kp * p[1][i] + kf * f[1][i], kp * p[2][i] + kf * f[2][i]);
    }
    let out = mul(&from_lms, &mul(&from_lab, &out).map(|v| v.map(|v| v * v * v)));
    for (i, px) in print.iter_mut().enumerate() {
        let c = [out[0][i], out[1][i], out[2][i]];
        *px = warmed(if c.iter().all(|v| v.is_finite()) { c } else { *px }, warmth);
    }
}

/// Rec.2020 → scan space, and the converted positive → Rec.2020, for `n`.
///
/// The way back is the scan space's inverse, except for the per-frame tone: its positive is already
/// each channel's finished picture, so it is read as display (linear sRGB) colour with a moderate
/// saturation. A camera matrix on top of it drives blue to nothing in light tones, which turns
/// white clothing and warm walls solid yellow.
///
/// A black-and-white film's way back gives every colour as the grey of its luminance, and a
/// monochrome positive's keeps grey grey (its toning is a display colour): through a scan space
/// balanced for the roll, a grey of a frame the camera balanced otherwise comes back tinted.
fn spaces(n: &Negative) -> (Mat3, Mat3) {
    let (into, back) =
        n.scan_space.and_then(valid_space).and_then(|m| Some((Mat3(m), Mat3(m).inverse()?))).unwrap_or_else(|| (to_srgb(), to_rec2020()));
    let back = if per_frame(n) { shown_per_frame() } else { back };
    let luminance = lightcraft_color::LUMA_2020.map(f64::from);
    let luminance: [f64; 3] = std::array::from_fn(|j| (0..3).map(|i| luminance[i] * back.0[i][j]).sum());
    if prints_grey(n) {
        return (into, Mat3([luminance; 3]));
    }
    if params(n).0.monochrome {
        let white = luminance.iter().sum::<f64>();
        return (into, Mat3(to_rec2020().0.map(|r| r.map(|v| v * white))));
    }
    (into, back)
}

/// Whether `n` is measured as black-and-white film and prints without colour for it: not when a
/// colour film was chosen, which is the user's word, nor toned, which prints as the Monochrome film
/// does.
fn prints_grey(n: &Negative) -> bool {
    black_and_white(n) && !params(n).0.monochrome
}

/// Whether the conversion of `n` has no colour for the colour controls to change: a black-and-white
/// film, chosen or found.
pub fn colourless(n: &Negative) -> bool {
    params(n).0.monochrome || prints_grey(n)
}

/// Whether the film of `n` was found to be black and white, and no other film was chosen for it.
fn black_and_white(n: &Negative) -> bool {
    n.measured.is_some_and(|m| m.silver) && preset_of(n).name == Preset::default_preset().name
}

/// The per-frame positive → Rec.2020: saturated about its luminance, then read as linear sRGB.
fn shown_per_frame() -> Mat3 {
    let k = PER_FRAME_SATURATION;
    let luma = [0.2126, 0.7152, 0.0722];
    let a = to_rec2020();
    let sat: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (1.0 - k) * luma[j] + if i == j { k } else { 0.0 }));
    Mat3(std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|c| a.0[i][c] * sat[c][j]).sum())))
}

/// Rec.2020 → the scan space `space` names (`None`: linear sRGB).
fn into_space(space: Option<[[f64; 3]; 3]>) -> Mat3 {
    space.and_then(valid_space).map_or_else(to_srgb, Mat3)
}

fn f32x3(v: [f64; 3]) -> [f32; 3] {
    v.map(|x| x as f32)
}

/// A scan sample inside 0..1 (not a number: 0).
fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// Whether `s` converts a negative: switched on, and its section not switched off with its eye
/// (`develop.sectionEnabled`), which keeps the settings for switching it on again.
pub fn enabled(s: &DevelopSettings) -> bool {
    s.negative.enabled && s.section_enabled("negative")
}

/// The film preset `n` names (Standard for a name no preset has).
pub fn preset_of(n: &Negative) -> &'static Preset {
    Preset::parse(&n.preset).unwrap_or_else(Preset::default_preset)
}

/// The conversion parameters and levels of `n`: the preset with the sliders on top, the advanced
/// controls when the panel is in Advanced, and the levels from the measurement (with a picked film
/// base as black), else from the film base alone.
pub fn params(n: &Negative) -> (Params, Analysis) {
    // (numbers out of range or not numbers, and scan colours outside 0..1, never reach the film model)
    let n = &n.sanitized();
    let preset = preset_of(n);
    let f = |v: f64| v as f32;
    let sliders = Sliders {
        exposure: f(n.exposure),
        brightness: f(n.brightness),
        contrast: f(n.contrast),
        temp: f(n.temp),
        tint: f(n.tint),
        saturation: f(n.saturation),
        push: f(n.push),
    };
    let mut p = preset.params(&sliders);
    let picked = if n.advanced { n.base.map(f32x3) } else { None };
    if n.advanced {
        if let Some(t) = Tone::parse(&n.tone) {
            p.tone = t;
        }
        if let Some(l) = Look::parse(&n.look) {
            p.look = l;
            // a scan look brings its contrast unless a tone profile is chosen too
            if let (None, Some(t)) = (Tone::parse(&n.tone), l.tone()) {
                p.tone = t;
            }
        }
        if let Some(wb) = WbPreset::parse(&n.wb) {
            p.wb = wb;
        }
        if let Some(s) = lightcraft_film::print::Surface::parse(&n.paper) {
            p.surface = s;
        }
        p.lights = f(n.highlights);
        p.darks = f(n.shadows);
        p.whites = f(n.whites);
        p.blacks = f(n.blacks);
        p.fade = f(n.fade);
        p.glow = f(n.glow);
        p.range = f(n.range);
    }
    // Pre-saturation and the colour tools apply in Simple too: they are the balance and toning
    // tabs, which have no Simple counterpart to fall back on.
    if let Some(v) = n.presat {
        p.presat = f(v);
    }
    p.mids_red += f(n.mids_red);
    p.mids_green += f(n.mids_green);
    p.mids_blue += f(n.mids_blue);
    p.highs_red += f(n.highs_red);
    p.highs_green += f(n.highs_green);
    p.highs_blue += f(n.highs_blue);
    p.highs_range = f(n.highs_range);
    p.lows_red += f(n.lows_red);
    p.lows_green += f(n.lows_green);
    p.lows_blue += f(n.lows_blue);
    p.lows_range = f(n.lows_range);
    p.soft_highs = f(n.soft_highs);
    p.soft_lows = f(n.soft_lows);
    let toned = [p.highs_red, p.highs_green, p.highs_blue, p.lows_red, p.lows_green, p.lows_blue].iter().any(|v| *v != 0.0);
    p.monochrome |= toned && black_and_white(n);
    let auto = AutoBalance::parse(&n.auto_balance).unwrap_or_default();
    p.key = n.measured.and_then(|m| m.key).map(f32x3);
    p.grade = n.measured.and_then(|m| m.grade).map(f32x3);
    p.shadow = n.measured.and_then(|m| m.shadow).map(f32x3);
    p.placed = n.measured.and_then(|m| m.placed).map(f32x3);
    p.ends = n.measured.and_then(|m| m.ends).map(|e| e.map(f32x3));
    let measured = n.measured.and_then(|m| {
        let m = measurement_of(&m);
        Some((m.analysis(picked)?, auto.balance(m.balance, m.balance_mean)))
    });
    if measured.is_some() {
        p.temp += auto.temp();
    }
    let mut analysis = match measured {
        Some((a, balance)) => {
            p.balance = balance;
            a
        }
        None => Analysis::from_base(picked.unwrap_or_else(|| preset.base_linear()), p.film_gamma),
    };
    // The per-frame tone takes its levels, balance and curve from the frame alone. Without them
    // (a roll with fixed points) it keeps the measurement's levels.
    if p.tone == Tone::PerFrame
        && let Some(own) = n.measured.and_then(|m| m.frame)
    {
        let (black, white) = (f32x3(own.black), f32x3(own.white));
        let (base, black) = picked.map_or((black, black), |b| (b, [0, 1, 2].map(|c| black[c].min(b[c]))));
        if let Some(a) = Analysis::from_scan_values(base, black, white, Encoding::Linear) {
            analysis = a;
            p.balance = if auto == AutoBalance::Off { [1.0; 3] } else { f32x3(own.balance) };
            let [low, mid, high] = f32x3(own.knots);
            p.frame = Some(Knots { low, mid, high, lift: own.lift as f32 });
        }
    }
    (p, analysis)
}

/// How far below the picture's thinnest part, in any channel, a picked film base may read: light that
/// falls off towards the scan's edges takes a little off a real film edge.
const PICK_SLACK: f64 = 0.9;

/// Whether the film base picked for `n` is denser than the thinnest part of the picture. Unexposed
/// film is the thinnest there is, so the pick landed in the picture or on the holder, and as the
/// conversion's black it prints everything thinner black: a dark picture. A pick in the picture's
/// deepest shadows reads as the film edge does, and converts as one. False without a measurement.
pub fn picked_too_dense(n: &Negative) -> bool {
    match (n.advanced, n.base, n.measured) {
        (true, Some(base), Some(m)) => base.iter().zip(m.black).any(|(b, black)| *b < black * PICK_SLACK),
        _ => false,
    }
}

fn measurement_of(m: &NegativeMeasurement) -> Measurement {
    Measurement {
        base: f32x3(m.base),
        black: f32x3(m.black),
        white: f32x3(m.white),
        balance: f32x3(m.balance),
        balance_mean: f32x3(m.balance_mean),
        base_from_border: m.base_from_border,
        key: m.key.map(f32x3),
        grade: m.grade.map(f32x3),
        shadow: m.shadow.map(f32x3),
        placed: m.placed.map(f32x3),
        ends: m.ends.map(|e| e.map(f32x3)),
        frame: m.frame.map(|f| Fit {
            black: f32x3(f.black),
            white: f32x3(f.white),
            knots: Knots { low: f.knots[0] as f32, mid: f.knots[1] as f32, high: f.knots[2] as f32, lift: f.lift as f32 },
            balance: f32x3(f.balance),
        }),
        silver: m.silver,
    }
}

/// The converter of `n`, for linear samples in its scan space ([`Negative::scan_space`]).
pub fn converter(n: &Negative) -> Converter {
    let n = &n.sanitized();
    let (mut p, a) = params(n);
    // (a photo whose grey was picked before the second print was balanced on it keeps its look)
    if grey_picked(n) && n.measured.is_none_or(|m| !m.mixed) {
        p.ends = None;
    }
    if n.advanced
        && let (Some(g1), Some(g2)) = (n.gray, n.gray2)
    {
        // the lighter of the two is the light spot
        let (g1, g2) = (f32x3(g1), f32x3(g2));
        let (light, dark) = if g1.iter().sum::<f32>() >= g2.iter().sum::<f32>() { (g1, g2) } else { (g2, g1) };
        // (a negative: the lighter scan value is the darker scene tone)
        return Converter::with_neutral_pair(&a, &p, Encoding::Linear, dark, light);
    }
    let neutral = if n.advanced { n.gray.map(f32x3) } else { None };
    Converter::new(&a, &p, Encoding::Linear, neutral)
}

/// A conversion's colour rendering by hue, applied by the finishing stage ([`look_table`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rendering {
    hues: &'static HueMap,
    /// Take the lightest tones on to white ([`lightcraft_film::hues::lift_paper_white`]).
    lift_white: bool,
    /// The picture has no colour: every entry is a grey, so that none comes in between the entries.
    grey: bool,
}

/// The paper print's rendering.
pub const PRINT_RENDERING: Rendering = Rendering { hues: &lightcraft_film::hues::PRINT, lift_white: true, grey: false };
/// The paper print's rendering of black-and-white film.
pub const GREY_PRINT_RENDERING: Rendering = Rendering { grey: true, ..PRINT_RENDERING };
/// The per-frame tone's rendering.
pub const PER_FRAME_RENDERING: Rendering = Rendering { hues: &lightcraft_film::hues::PER_FRAME, lift_white: false, grey: false };
/// The per-frame tone's rendering when its colour comes from the paper print.
pub const PER_FRAME_PRINT_RENDERING: Rendering = Rendering { hues: &lightcraft_film::hues::PER_FRAME_PRINT_COLOUR, lift_white: false, grey: false };

fn per_frame(n: &Negative) -> bool {
    n.advanced && Tone::parse(&n.tone) == Some(Tone::PerFrame)
}

/// The rendering of the conversion these settings make, if it has one.
pub fn rendering(s: &DevelopSettings) -> Option<Rendering> {
    if !enabled(s) {
        None
    } else if prints_grey(&s.negative) {
        converter(&s.negative).prints().then_some(GREY_PRINT_RENDERING)
    } else if takes_print_colour(&s.negative) {
        Some(PER_FRAME_PRINT_RENDERING)
    } else if per_frame(&s.negative) {
        Some(PER_FRAME_RENDERING)
    } else {
        converter(&s.negative).prints().then_some(PRINT_RENDERING)
    }
}

/// A conversion's colour rendering by hue as a 3D table on the display-encoded output colour
/// (red fastest), the form the finishing stage applies a look in on the CPU and the GPU alike.
///
/// The rendering is defined on sRGB colours, and the finishing stage works in the primaries of
/// what it writes, so there is a table for each: `to_working` is the output's linear RGB →
/// linear Rec.2020 ([`OutputSpace::rgb_space`](crate::OutputSpace::rgb_space), or a display's).
/// A colour sRGB holds then prints the same whatever it is written in; what is outside sRGB takes
/// the change of the nearest sRGB colour. Built once for each.
pub fn look_table(rendering: Rendering, to_working: Mat3) -> std::sync::Arc<crate::lut::Lut3d> {
    use std::sync::{Arc, Mutex, PoisonError};
    /// A rendering, an output's matrix, bit for bit, and their table.
    type Built = (Rendering, [u64; 9], Arc<crate::lut::Lut3d>);
    static LUTS: Mutex<Vec<Built>> = Mutex::new(Vec::new());
    // the output spaces and a few displays, for each rendering
    const KEPT: usize = 16;
    let to_srgb_linear = REC2020.to_space(&SRGB).mul(&to_working);
    let key: [u64; 9] = std::array::from_fn(|i| to_srgb_linear.0[i / 3][i % 3].to_bits());
    let mut luts = LUTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, lut)) = luts.iter().find(|(r, k, _)| *r == rendering && *k == key) {
        return lut.clone();
    }
    let lut = Arc::new(table(rendering, to_srgb_linear));
    if luts.len() >= KEPT {
        luts.remove(0);
    }
    luts.push((rendering, key, lut.clone()));
    lut
}

/// The table of [`look_table`] for an output whose linear RGB `m` takes to linear sRGB.
fn table(rendering: Rendering, m: Mat3) -> crate::lut::Lut3d {
    use lightcraft_color::transfer::{linear_to_srgb, srgb_to_linear};
    let look = |e: [f32; 3]| {
        let grey = |c: [f32; 3]| if rendering.grey { [(c[0] + c[1] + c[2]) / 3.0; 3] } else { c };
        // (the rendering sets the tones too)
        let c = grey(rendering.hues.apply_srgb(grey(e)));
        if rendering.lift_white { lightcraft_film::hues::lift_paper_white(c) } else { c }
    };
    let srgb = m.0.iter().enumerate().all(|(i, r)| r.iter().enumerate().all(|(j, v)| (v - f64::from(u8::from(i == j))).abs() < 1e-4));
    let back = m.inverse().filter(|_| !srgb);
    // sRGB takes up only part of a wider space's table: a finer grid keeps as many points in it
    let n: usize = if back.is_some() { 65 } else { 33 };
    let (m, back) = (m.to_f32(), back.map(|b| b.to_f32()));
    let mul = |m: &[[f32; 3]; 3], v: [f32; 3]| m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
    let data = (0..n * n * n)
        .map(|i| {
            let e = [i % n, (i / n) % n, i / (n * n)].map(|k| k as f32 / (n - 1) as f32);
            let Some(back) = &back else { return look(e) };
            let lin = mul(&m, e.map(srgb_to_linear));
            let held = lin.map(|v| v.clamp(0.0, 1.0));
            let printed = look(held.map(linear_to_srgb)).map(srgb_to_linear);
            let beyond = if rendering.grey { 0.0 } else { 1.0 };
            let out: [f32; 3] = std::array::from_fn(|c| printed[c] + beyond * (lin[c] - held[c]));
            mul(back, out).map(|v| linear_to_srgb(v.clamp(0.0, 1.0)))
        })
        .collect();
    crate::lut::Lut3d { size: n, data, domain_min: [0.0; 3], domain_max: [1.0; 3], title: None }
}

/// Converts `img` (linear Rec.2020) in place when the settings convert a negative.
pub fn apply(img: &mut Rgb32f, s: &DevelopSettings) {
    if !enabled(s) {
        return;
    }
    crate::timed("negative", || {
        let stage = Stage::new(&s.negative);
        let w = img.width;
        par_rows(&mut img.data, w, |_, row| stage.convert_row(row));
    });
}

/// Scan Deblur ([`crate::deblur`]) of a negative's scan `img`, drawn at `scale` output pixels per
/// pixel of the original scan: the blur's radius is in the original's pixels.
pub fn deblur(img: &mut Rgb32f, s: &DevelopSettings, scale: f64) {
    let n = &s.negative;
    if !enabled(s) || n.deblur.is_nan() || n.deblur <= 0.0 {
        return;
    }
    let sigma = (n.deblur_radius * scale) as f32;
    crate::timed("deblur", || crate::deblur::apply(img, sigma, (n.deblur / 100.0) as f32));
}

/// The conversion of one source pixel (linear Rec.2020) to the positive the pipeline sees, for a
/// few samples (a picker): the identity while the settings convert no negative.
pub fn pixel_converter(s: &DevelopSettings) -> impl Fn([f32; 3]) -> [f32; 3] + use<> {
    let stage = enabled(s).then(|| Stage::new(&s.negative));
    move |px| {
        let Some(stage) = &stage else { return px };
        let mut one = [px];
        stage.convert_row(&mut one);
        one[0]
    }
}

/// `src` as the rest of the pipeline sees it: converted to a positive when the settings convert a
/// negative. For the automatic adjustments (Auto, auto white balance and its selector, the B&W
/// mix), which measure the source directly.
pub fn positive<'a>(src: &'a Rgb32f, s: &DevelopSettings) -> std::borrow::Cow<'a, Rgb32f> {
    if !enabled(s) {
        return std::borrow::Cow::Borrowed(src);
    }
    let mut img = src.clone();
    apply(&mut img, s);
    std::borrow::Cow::Owned(img)
}

/// The linear sRGB colour of a source pixel (linear Rec.2020), as the panel's picker stores it.
pub fn scan_colour(rec2020: [f32; 3]) -> [f64; 3] {
    scan_colour_in(rec2020, None)
}

/// The colour of a source pixel (linear Rec.2020) in the scan space `space` ([`scan_space_of`];
/// `None`: linear sRGB), as the panel's picker stores it.
pub fn scan_colour_in(rec2020: [f32; 3], space: Option<[[f64; 3]; 3]>) -> [f64; 3] {
    into_space(space).apply(rec2020.map(f64::from)).map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
}

/// A scan colour read in the scan space `from`, as the same source reads in the space `to`: a film
/// base picked under a frame's own white balance, for a roll measured under a shared one.
pub fn recoloured(c: [f64; 3], from: Option<[[f64; 3]; 3]>, to: Option<[[f64; 3]; 3]>) -> [f64; 3] {
    let Some(back) = into_space(from).inverse() else { return c };
    into_space(to).apply(back.apply(c)).map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
}

/// The measurement options `n` stores: its border, clips, clip method and whether the balance
/// fits a grey line.
pub fn measure_options(n: &Negative) -> MeasureOptions {
    let n = n.sanitized();
    MeasureOptions {
        border: (n.border / 100.0) as f32,
        black_clip: (n.black_clip / 100.0) as f32,
        white_clip: (n.white_clip / 100.0) as f32,
        base_from_border: n.base_from_border,
        clip: ClipMethod::parse(&n.clip_method).unwrap_or_default(),
        grey_line: AutoBalance::parse(&n.auto_balance) == Some(AutoBalance::GreyLine),
        // on a roll, frames follow their own exposure only part of the way (night frames stay
        // dark): better neutrals on the spectral model's rolls (3.26 to 2.69), so always on
        partial_exposure: true,
        ..MeasureOptions::default()
    }
}

/// The samples a measurement reads from `src` (linear Rec.2020, the whole scan), in linear sRGB.
pub fn samples(src: &Rgb32f, o: &MeasureOptions) -> Result<Samples, String> {
    samples_in(src, o, None)
}

/// The samples a measurement reads from `src` (linear Rec.2020, the whole scan) in the scan space
/// `space` ([`scan_space_of`]; `None`: linear sRGB).
pub fn samples_in(src: &Rgb32f, o: &MeasureOptions, space: Option<[[f64; 3]; 3]>) -> Result<Samples, String> {
    use rayon::prelude::*;
    if !o.border.is_finite() || !(0.0..=0.45).contains(&o.border) {
        return Err(format!("the border must be between 0 and 0.45 of each edge, not {}", o.border));
    }
    let m = into_space(space).to_f32();
    let px: Vec<[f32; 3]> = src.data.par_iter().map(|v| m.map(|r| unit(r[0] * v[0] + r[1] * v[1] + r[2] * v[2]))).collect();
    lightcraft_film::measure::sample(&px, src.width, src.height, o)
}

/// A film measurement as the settings store it.
pub fn stored(m: &Measurement) -> NegativeMeasurement {
    let d = |v: [f32; 3]| v.map(f64::from);
    NegativeMeasurement {
        base: d(m.base),
        black: d(m.black),
        white: d(m.white),
        balance: d(m.balance),
        balance_mean: d(m.balance_mean),
        base_from_border: m.base_from_border,
        key: m.key.map(d),
        grade: m.grade.map(d),
        shadow: m.shadow.map(d),
        placed: m.placed.map(d),
        ends: m.ends.map(|e| e.map(d)),
        frame: m.frame.map(|f| NegativeFrame {
            black: d(f.black),
            white: d(f.white),
            knots: d([f.knots.low, f.knots.mid, f.knots.high]),
            balance: d(f.balance),
            lift: f64::from(f.knots.lift),
        }),
        mixed: true,
        silver: m.silver,
    }
}

/// Measures `src` (linear Rec.2020, the whole scan) as a negative with `o`.
pub fn measure_with(src: &Rgb32f, o: &MeasureOptions) -> Result<NegativeMeasurement, String> {
    let s = samples(src, o)?;
    Ok(stored(&lightcraft_film::measure::measure_samples(&s, None, o)?))
}

/// Measures `src` (linear Rec.2020, the whole scan) as a negative, leaving `border` (a fraction of
/// each edge) out.
///
/// `border` is 0 to 0.45 (the film model's limit); anything else, including not a number, is an
/// error.
pub fn measure(src: &Rgb32f, border: f64) -> Result<NegativeMeasurement, String> {
    if !border.is_finite() || !(0.0..=0.45).contains(&border) {
        return Err(format!("the border must be between 0 and 0.45 of each edge, not {border}"));
    }
    measure_with(src, &MeasureOptions { border: border as f32, ..Default::default() })
}

#[cfg(test)]
mod accuracy;

#[cfg(test)]
mod tests {
    use super::*;
    use lightcraft_film::{RANGE_STOPS, film};

    #[test]
    fn frames_shot_under_different_camera_balances_read_one_film_base_in_the_roll_space() {
        // One film base in the camera's channels, developed by two frames whose automatic white
        // balance differed: each frame's own scan space sees the base in a different colour, the
        // roll's shared balance sees one colour.
        let m = [[1.6, -0.45, -0.15], [-0.2, 1.45, -0.25], [0.0, -0.35, 1.35]];
        let camera = [0.21f64, 0.34, 0.47];
        let ratio = |info: &crate::SourceInfo, space: [[f64; 3]; 3]| {
            let own = info.develop_wb.unwrap_or([1.0; 3]);
            let developed = Mat3(m).apply(std::array::from_fn(|c| camera[c] * own[c]));
            let v = Mat3(space).apply(developed);
            [(v[0] / v[1]).log2(), (v[2] / v[1]).log2()]
        };
        let frame = |wb: [f64; 3]| crate::SourceInfo { raw: true, develop_matrix: Some(m), develop_wb: Some(wb), ..Default::default() };
        let (a, b) = (frame([2.11, 1.0, 1.38]), frame([1.91, 1.0, 1.47]));
        let own = |i: &crate::SourceInfo| ratio(i, scan_space_of(i).expect("a space"));
        let apart = (own(&a)[0] - own(&b)[0]).abs() + (own(&a)[1] - own(&b)[1]).abs();
        let wb = roll_wb(&[a.clone(), b.clone()]).expect("a roll balance");
        let shared = |i: &crate::SourceInfo| ratio(i, scan_space_balanced(i, wb).expect("a space"));
        let together = (shared(&a)[0] - shared(&b)[0]).abs() + (shared(&a)[1] - shared(&b)[1]).abs();
        assert!(apart > 0.1, "{apart}");
        assert!(together < 0.01 * apart, "{together} {apart}");
        // a base picked on one frame in its own space is the roll's base in the shared space
        let seen = |i: &crate::SourceInfo, space: [[f64; 3]; 3]| {
            let own = i.develop_wb.unwrap_or([1.0; 3]);
            Mat3(space).apply(Mat3(m).apply(std::array::from_fn(|c| camera[c] * own[c])))
        };
        let picked = seen(&a, scan_space_of(&a).expect("a space"));
        let carried = recoloured(picked, scan_space_of(&a), scan_space_balanced(&a, wb));
        let there = seen(&b, scan_space_balanced(&b, wb).expect("a space"));
        assert!((0..3).all(|c| (carried[c] / there[c] - 1.0).abs() < 1e-6), "{carried:?} {there:?}");
    }

    /// A grey ramp negative made in a camera's own channels (straight-line film, each channel its
    /// own density range) and developed with `develop` (white-balanced camera RGB → Rec.2020), as
    /// a raw decoder hands it over; the conversion measured and run in `space`. The largest
    /// spread between the channels of the converted ramp.
    fn ramp_cast(develop: [[f64; 3]; 3], space: Option<[[f64; 3]; 3]>) -> f32 {
        let (w, h) = (120, 60);
        let base = [0.55f32, 0.30, 0.16];
        let stops = [4.5f32, 6.0, 6.8];
        let m = Mat3(develop).to_f32();
        let mut img = Rgb32f::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let inside = x >= w / 10 && x < w - w / 10 && y >= h / 10 && y < h - h / 10;
                let s = (x as f32 / (w - 1) as f32 - 0.1).max(0.0) / 0.8;
                let cam: [f32; 3] = core::array::from_fn(|ch| if inside { film::transmittance((s * stops[ch]).exp2(), base[ch]) } else { base[ch] });
                img.data[y * w + x] = m.map(|r| r[0] * cam[0] + r[1] * cam[1] + r[2] * cam[2]);
            }
        }
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        s.negative.measured = Some(stored(
            &lightcraft_film::measure::measure_samples(
                &samples_in(&img, &measure_options(&s.negative), space).unwrap(),
                None,
                &measure_options(&s.negative),
            )
            .unwrap(),
        ));
        s.negative.scan_space = space;
        s.negative.tone = "linear".into();
        apply(&mut img, &s);
        (w * 3 / 10..w * 8 / 10)
            .map(|x| {
                let p = to_srgb()
                    .to_f32()
                    .map(|r| r[0] * img.data[h / 2 * w + x][0] + r[1] * img.data[h / 2 * w + x][1] + r[2] * img.data[h / 2 * w + x][2]);
                let p = p.map(|v| v.max(1e-4).powf(1.0 / 2.2));
                p.iter().cloned().fold(f32::MIN, f32::max) - p.iter().cloned().fold(f32::MAX, f32::min)
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn converting_in_the_camera_channels_keeps_a_grey_ramp_grey() {
        // A camera matrix with the usual negative off-diagonals; rows sum to 1 (white stays white).
        let develop = [[1.62, -0.48, -0.14], [-0.21, 1.52, -0.31], [0.02, -0.43, 1.41]];
        let space = Mat3(develop).inverse().map(|m| m.0);
        assert!(space.is_some() && valid_space(develop).is_some());
        let mixed = ramp_cast(develop, None);
        let native = ramp_cast(develop, space);
        assert!(native < 0.02, "in the camera's channels the ramp stays grey: spread {native}");
        assert!(mixed > native * 3.0, "after the camera matrix the ramp takes a cast that changes with tone: {mixed} vs {native}");
    }

    #[test]
    fn a_camera_matrix_does_not_turn_the_per_frame_tones_light_colours_yellow() {
        // a light warm tone, as white cloth comes out of the conversion, and a scan space whose
        // blue channel is nearly half green, as a camera's is
        let space = [[0.85, 0.16, -0.02], [0.06, 0.9, 0.05], [0.01, 0.43, 0.55]];
        let mut n = Negative { advanced: true, scan_space: Some(space), ..Negative::default() };
        let tone = [0.9, 0.9, 0.6];
        let blue = |n: &Negative| spaces(n).1.apply(tone)[2] / spaces(n).1.apply(tone)[1];
        let camera = blue(&n);
        n.tone = "per_frame".into();
        assert!(camera < 0.5 && blue(&n) > 0.5, "camera {camera}, per frame {}", blue(&n));
        let white = spaces(&n).1.apply([1.0; 3]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-3), "white stays white: {white:?}");
    }

    #[test]
    fn black_and_white_film_prints_grey_and_as_bright_as_before() {
        // a camera's scan space, balanced for the roll and not for this frame
        let space = [[0.85, 0.16, -0.02], [0.06, 0.9, 0.05], [0.01, 0.43, 0.50]];
        let silver = NegativeMeasurement { silver: true, ..measure(&scan(120, 80), 0.12).unwrap() };
        let set = |n: Negative| DevelopSettings { negative: Negative { enabled: true, scan_space: Some(space), ..n }, ..DevelopSettings::default() };
        let luma = |c: [f32; 3]| 0.2627 * c[0] + 0.678 * c[1] + 0.0593 * c[2];
        let tint = |s: &DevelopSettings| {
            let convert = pixel_converter(s);
            let spread = |c: [f32; 3]| (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) / luma(c).max(0.01);
            scan(120, 80).data.iter().step_by(37).map(|p| spread(convert(*p))).fold(0.0f32, f32::max)
        };
        let auto = Negative { measured: Some(silver), ..Negative::default() };
        let colour = Negative { measured: Some(NegativeMeasurement { silver: false, ..silver }), ..Negative::default() };
        assert!(tint(&set(colour.clone())) > 0.05);
        let per_frame = Negative { advanced: true, tone: "per_frame".into(), ..auto.clone() };
        for n in [auto.clone(), per_frame, Negative { preset: "Monochrome".into(), ..colour.clone() }, Negative { saturation: 30.0, ..auto.clone() }]
        {
            let t = tint(&set(n.clone()));
            assert!(t < 1e-3, "{t}: {} on {:?}", n.tone, n.preset);
        }
        let (grey, was) = (pixel_converter(&set(auto.clone())), pixel_converter(&set(colour.clone())));
        for p in scan(120, 80).data.iter().step_by(37) {
            let (g, w) = (luma(grey(*p)), luma(was(*p)));
            assert!((g - w).abs() < 0.03, "{g} {w}");
        }
        // and in the finished picture, whatever space it is written in
        for space in [crate::OutputSpace::Srgb, crate::OutputSpace::DisplayP3] {
            let request = crate::RenderRequest { space, ..crate::RenderRequest::fit(120, 120) };
            // (the scan read in its own colours: a grey ramp, which the colour print leaves near grey)
            let print = |n: &Negative| {
                let s = DevelopSettings { negative: Negative { enabled: true, ..n.clone() }, ..DevelopSettings::default() };
                crate::render(&scan(120, 80), &crate::SourceInfo::default(), &s, &request).image.data
            };
            let (grey, was) = (print(&auto), print(&colour));
            assert!(grey.iter().all(|p| p[0].abs_diff(p[1]).max(p[2].abs_diff(p[1])) <= 1), "{space:?}");
            let apart = grey.iter().zip(&was).map(|(g, w)| f32::from(g[1].abs_diff(w[1]))).sum::<f32>() / grey.len() as f32;
            assert!(apart < 3.0, "{space:?}: the tones moved by {apart} levels of 255");
        }
        // toning still colours it, and a colour film chosen for it is the user's word
        assert!(tint(&set(Negative { lows_blue: 40.0, ..auto.clone() })) > 0.05);
        assert!(tint(&set(Negative { preset: "Portra 400".into(), ..auto })) > 0.05);
    }

    #[test]
    fn a_per_frame_picture_takes_the_prints_colour_and_keeps_its_lightness() {
        use lightcraft_color::perceptual::oklab_from_2020;
        let (own, print) = ([0.2, 0.2, 0.2], [0.5, 0.3, 0.15]);
        let [l, a, b] = oklab_from_2020(with_colour_of(own, print));
        let [own_l, ..] = oklab_from_2020(own);
        let [_, print_a, print_b] = oklab_from_2020(print);
        assert!((l - own_l).abs() < 1e-3, "lightness stays: {l} {own_l}");
        assert!(a * print_a + b * print_b > 0.0, "a grey takes the warm print's hue: {a} {b}");

        // only with the frame's own measurement, and never on a monochrome positive
        let measured = measure(&scan(120, 80), 0.12).unwrap();
        let n = Negative { enabled: true, advanced: true, tone: "per_frame".into(), measured: Some(measured), ..Negative::default() };
        assert_eq!(takes_print_colour(&n), measured.frame.is_some());
        assert!(!takes_print_colour(&Negative { measured: None, ..n.clone() }));
        assert!(!takes_print_colour(&Negative { tone: "paper".into(), ..n }));
    }

    #[test]
    fn a_print_is_drawn_toward_the_frames_own_reading_while_its_balance_is_automatic_or_picked() {
        use lightcraft_color::perceptual::oklab_from_2020;
        let (print, own) = ([0.3, 0.2, 0.1], [0.5, 0.5, 0.45]);
        let l = |c| oklab_from_2020(c)[0];
        let mixed = |print: [f32; 3], own: [f32; 3]| {
            let mut px = [print];
            toward_frame(&mut px, &[own], &Mat3::IDENTITY.to_f32(), FRAME_COLOUR, 1.0);
            px[0]
        };
        let out = mixed(print, own);
        assert!(l(out) > l(print) && l(out) < l(own), "between the two: {out:?}");
        let grey = mixed([0.2; 3], [0.4; 3]);
        assert!((grey[0] - grey[2]).abs() < 1e-3, "greys stay grey: {grey:?}");

        let measured = measure(&scan(120, 80), 0.12).unwrap();
        assert!(measured.frame.is_some());
        let n = Negative { enabled: true, measured: Some(measured), ..Negative::default() };
        assert!(takes_frame_reading(&n));
        assert!(takes_frame_reading(&Negative { advanced: true, gray: Some([0.3, 0.2, 0.1]), ..n.clone() }));
        let not = [
            Negative { measured: None, ..n.clone() },
            // converted before the mix: keeps its look
            Negative { measured: Some(NegativeMeasurement { mixed: false, ..measured }), ..n.clone() },
            Negative { auto_balance: "off".into(), ..n.clone() },
            Negative { advanced: true, tone: "per_frame".into(), ..n.clone() },
            Negative { advanced: true, tone: "linear".into(), ..n },
        ];
        assert!(not.iter().all(|n| !takes_frame_reading(n)));
    }

    #[test]
    fn a_frame_in_warm_light_keeps_some_of_its_warmth() {
        let (black, white) = ([0.6, 0.35, 0.15], [0.12, 0.05, 0.02]);
        // the key of a frame at these shares of the red and green layers' ranges
        let frame = |red: f64, green: f64| {
            let mut m = measure(&scan(120, 80), 0.12).unwrap();
            (m.black, m.white) = (black, white);
            let at = |i: usize, share: f64| black[i] * (white[i] / black[i]).powf(share);
            m.key = Some([at(0, red), at(1, green), at(2, green)]);
            warmth_gain(&Negative { measured: Some(m), ..Negative::default() })
        };
        assert!(frame(0.55, 0.4) < 1.0, "warm light: less blue");
        assert!(frame(0.3, 0.4) > 1.0, "cold light: a little more blue");
        assert!(frame(0.52, 0.4) < frame(0.48, 0.4), "the warmer the light, the more is kept");
        assert_eq!(frame(0.01, 0.01), 1.0);
        assert_eq!(warmth_gain(&Negative::default()), 1.0);

        let grey = warmed([0.3, 0.3, 0.3], 0.8);
        assert!(grey[0] > grey[2], "warmer: {grey:?}");
        assert!((0.2627 * grey[0] + 0.678 * grey[1] + 0.0593 * grey[2] - 0.3).abs() < 1e-4, "same luminance: {grey:?}");
    }

    #[test]
    fn an_unusable_scan_space_falls_back_to_srgb() {
        for bad in [[[f64::NAN; 3]; 3], [[0.0; 3]; 3], [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]] {
            let n = Negative { scan_space: Some(bad), ..Negative::default() };
            assert_eq!(spaces(&n), (to_srgb(), to_rec2020()));
        }
    }

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];

    /// A negative of a grey ramp (left dark, right bright), in linear Rec.2020, with a border of
    /// unexposed film.
    fn scan(w: usize, h: usize) -> Rgb32f {
        let back = to_rec2020().to_f32();
        let mut img = Rgb32f::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let inside = x >= w / 10 && x < w - w / 10 && y >= h / 10 && y < h - h / 10;
                let s = x as f32 / (w - 1) as f32;
                let e = (s * RANGE_STOPS).exp2();
                let srgb = if inside { [0, 1, 2].map(|ch| film::transmittance(e, BASE[ch])) } else { BASE };
                img.data[y * w + x] = back.map(|r| r[0] * srgb[0] + r[1] * srgb[1] + r[2] * srgb[2]);
            }
        }
        img
    }

    #[test]
    fn a_print_exports_the_same_colours_in_a_wider_colour_space() {
        use crate::{OutputDepth, OutputSpace, RenderRequest, SourceInfo};
        // a negative with many colours: the grey ramp, each channel pushed its own way by row
        let mut img = scan(96, 64);
        for y in 8..56 {
            let k = y as f32 / 64.0;
            for x in 10..86 {
                let p = &mut img.data[y * 96 + x];
                *p = [p[0] * (0.6 + 0.8 * k), p[1], p[2] * (1.4 - 0.8 * k)];
            }
        }
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        s.negative.measured = Some(measure(&img, 0.12).unwrap());
        assert_eq!(rendering(&s), Some(PRINT_RENDERING), "the default conversion is a paper print");
        let render = |space: OutputSpace| {
            let req = RenderRequest { space, depth: OutputDepth::U16, ..RenderRequest::fit(96, 64) };
            let deep = crate::render(&img, &SourceInfo::default(), &s, &req).deep.unwrap();
            let crate::DeepSamples::U16(v) = deep.samples else { panic!("16-bit") };
            v
        };
        let srgb = render(OutputSpace::Srgb);
        for space in [OutputSpace::DisplayP3, OutputSpace::AdobeRgb, OutputSpace::ProPhoto] {
            let m = space.rgb_space().to_space(&SRGB).to_f32();
            let trc = space.trc();
            let (mut sum, mut n) = (0.0f32, 0);
            for (a, b) in srgb.as_chunks::<3>().0.iter().zip(render(space).as_chunks::<3>().0) {
                let a = a.map(|v| f32::from(v) / 65535.0);
                // only colours sRGB holds well inside its range
                if a.iter().any(|v| !(0.05..0.95).contains(v)) {
                    continue;
                }
                let lin = b.map(|v| trc.decode(f32::from(v) / 65535.0));
                let b = m.map(|r| lightcraft_color::transfer::linear_to_srgb((r[0] * lin[0] + r[1] * lin[1] + r[2] * lin[2]).clamp(0.0, 1.0)));
                sum += (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>() * 255.0 / 3.0;
                n += 1;
            }
            assert!(n > 500, "{n}");
            let mean = sum / n as f32;
            assert!(mean < 0.6, "{space:?}: {mean} levels of 255 from the sRGB export");
        }
    }

    #[test]
    fn off_leaves_the_image_alone() {
        let mut img = scan(60, 40);
        let before = img.clone();
        apply(&mut img, &DevelopSettings::default());
        assert_eq!(img.data, before.data);
    }

    #[test]
    fn a_measured_negative_turns_positive_and_grey_stays_grey() {
        let (w, h) = (120, 80);
        let mut img = scan(w, h);
        let measured = measure(&img, 0.12).unwrap();
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        s.negative.measured = Some(measured);
        apply(&mut img, &s);
        let at = |x: usize| img.data[h / 2 * w + x];
        let (dark, bright) = (at(w / 5), at(w - w / 5));
        let luma = |c: [f32; 3]| c[0] + c[1] + c[2];
        assert!(luma(bright) > luma(dark) + 0.3, "the denser side is the brighter one now: {dark:?} {bright:?}");
        let mid = at(w / 2);
        for (a, b) in [(0, 1), (1, 2), (0, 2)] {
            assert!((mid[a] - mid[b]).abs() < 0.03, "a grey scene stays grey: {mid:?}");
        }
        assert!(img.data.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn a_lustre_paper_prints_softer_blacks_than_a_glossy_one() {
        let (w, h) = (60, 40);
        let darkest = |paper: &str| {
            let mut img = scan(w, h);
            let mut s = DevelopSettings::default();
            s.negative.enabled = true;
            s.negative.advanced = true;
            s.negative.base = Some(scan_colour(img.data[0]));
            s.negative.paper = paper.into();
            apply(&mut img, &s);
            img.data.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min)
        };
        let (glossy, lustre) = (darkest(""), darkest("lustre"));
        assert!(lustre > 1.5 * glossy && lustre < 0.05, "glossy {glossy}, lustre {lustre}");
    }

    #[test]
    fn the_border_is_the_base_and_converts_to_black() {
        let (w, h) = (60, 40);
        let mut img = scan(w, h);
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        s.negative.advanced = true;
        s.negative.base = Some(scan_colour(img.data[0]));
        apply(&mut img, &s);
        // (the print's black: the paper's maximum density, a little above 0, and neutral)
        let b = img.data[0];
        assert!(b.iter().all(|v| (0.0..0.02).contains(v)) && (b[0] - b[1]).abs() < 1e-3 && (b[1] - b[2]).abs() < 1e-3, "{b:?}");
        // The same base ignored by the Simple panel: the preset's base is not this scan's.
        let mut simple = scan(w, h);
        s.negative.advanced = false;
        apply(&mut simple, &s);
        // (compared over the frame: at the base both print near the paper's black, whose shoulder
        // flattens differences)
        let gap = simple.data.iter().zip(&img.data).flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs())).fold(0.0, f32::max);
        assert!(gap > 1e-2, "the Simple panel used the picked base: {gap}");
        let mid = scan(w, h).data[h / 2 * w + w / 2];
        let mut inner = scan(w, h);
        s.negative.advanced = true;
        apply(&mut inner, &s);
        assert!(inner.data[h / 2 * w + w / 2].iter().sum::<f32>() > 0.05, "the interior is not black (scan {mid:?})");
    }

    #[test]
    fn a_picked_gray_is_gray_in_advanced_and_ignored_in_simple() {
        let (w, h) = (60, 40);
        let at = w * h / 2 + w / 3;
        let raw = scan(w, h);
        let pick = scan_colour(raw.data[at]);
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        s.negative.gray = Some(pick);
        let spread = |c: [f32; 3]| c.iter().cloned().fold(f32::MIN, f32::max) - c.iter().cloned().fold(f32::MAX, f32::min);
        let (mut simple, mut adv) = (raw.clone(), raw.clone());
        apply(&mut simple, &s);
        s.negative.advanced = true;
        apply(&mut adv, &s);
        assert!(spread(adv.data[at]) < 0.02, "{:?}", adv.data[at]);
        let mut none = raw.clone();
        s.negative.advanced = false;
        s.negative.gray = None;
        apply(&mut none, &s);
        assert_eq!(simple.data, none.data, "Simple ignores the gray point");
    }

    #[test]
    fn a_picked_gray_is_gray_with_the_frames_own_reading_in_the_print_too() {
        let (w, h) = (120, 80);
        let raw = scan(w, h);
        let (one, two) = (w * h / 2 + w / 3, w * h / 3 + w * 2 / 3);
        let mut s = DevelopSettings::default();
        s.negative = Negative { enabled: true, advanced: true, measured: Some(measure(&raw, 0.12).unwrap()), ..s.negative };
        s.negative.gray = Some(scan_colour(raw.data[one]));
        assert!(takes_frame_reading(&s.negative));
        let spread = |c: [f32; 3]| c.iter().cloned().fold(f32::MIN, f32::max) - c.iter().cloned().fold(f32::MAX, f32::min);
        let check = |s: &DevelopSettings, spots: &[usize]| {
            let mut out = raw.clone();
            apply(&mut out, s);
            for at in spots {
                assert!(spread(out.data[*at]) < 0.02, "{:?}", out.data[*at]);
            }
        };
        check(&s, &[one]);

        // a grey picked before the second print was balanced on it: still the paper print alone
        let converted = |mixed: bool, second: bool| {
            let mut s = s.clone();
            s.negative.measured.iter_mut().for_each(|m| {
                m.mixed = mixed;
                m.ends = second.then_some([[0.5, 0.25, 0.12], [0.06, 0.03, 0.015]]);
            });
            let mut out = raw.clone();
            apply(&mut out, &s);
            out.data
        };
        assert!(converted(false, true) == converted(false, false));
        assert!(converted(true, true) != converted(true, false));
        s.negative.gray2 = Some(scan_colour(raw.data[two]));
        check(&s, &[one, two]);
    }

    #[test]
    fn a_scan_look_brings_its_contrast_unless_a_tone_is_chosen() {
        let tone = |look: &str, tone: &str| {
            params(&Negative { enabled: true, advanced: true, look: look.into(), tone: tone.into(), ..Negative::default() }).0.tone
        };
        let (crisp, open, plain) = (tone("scan_crisp", ""), tone("scan_open", ""), tone("lab_warm", ""));
        assert!(crisp != plain && open != plain && crisp != open, "{crisp:?} {open:?} {plain:?}");
        assert_eq!(tone("scan_crisp", "linear"), lightcraft_film::tone::Tone::Linear);
    }

    #[test]
    fn simple_ignores_the_advanced_choices_and_advanced_applies_them() {
        let raw = scan(60, 40);
        let run = |advanced: bool| {
            let mut img = raw.clone();
            let negative = Negative { enabled: true, advanced, tone: "linear".into(), blacks: 40.0, fade: 80.0, ..Negative::default() };
            apply(&mut img, &DevelopSettings { negative, ..DevelopSettings::default() });
            img
        };
        let plain = {
            let mut img = raw.clone();
            apply(&mut img, &DevelopSettings { negative: Negative { enabled: true, ..Negative::default() }, ..DevelopSettings::default() });
            img
        };
        assert_eq!(run(false).data, plain.data);
        assert_ne!(run(true).data, plain.data);
    }

    #[test]
    fn the_sections_eye_switches_the_conversion_off_and_keeps_it() {
        let raw = scan(30, 20);
        let mut s = DevelopSettings { negative: Negative { enabled: true, ..Negative::default() }, ..DevelopSettings::default() };
        assert!(enabled(&s));
        s.disabled_sections.push("negative".into());
        assert!(!enabled(&s), "the eye is off");
        assert!(matches!(positive(&raw, &s), std::borrow::Cow::Borrowed(_)), "the automatic adjustments see the scan");
        let mut img = raw.clone();
        apply(&mut img, &s);
        assert_eq!(img.data, raw.data, "renders show the scan");
        assert!(!crate::lin_needs_cpu_stage(&crate::SourceInfo::default(), &s));
        assert!(s.negative.enabled, "the conversion is kept for switching the section on again");
    }

    #[test]
    fn an_unknown_preset_is_standard() {
        let n = Negative { preset: "no such film".into(), ..Negative::default() };
        assert_eq!(preset_of(&n).name, preset_of(&Negative::default()).name);
    }

    #[test]
    fn positive_borrows_when_off_and_matches_apply_when_on() {
        let raw = scan(30, 20);
        assert!(matches!(positive(&raw, &DevelopSettings::default()), std::borrow::Cow::Borrowed(_)));
        let mut s = DevelopSettings::default();
        s.negative.enabled = true;
        let mut applied = raw.clone();
        apply(&mut applied, &s);
        assert_eq!(positive(&raw, &s).data, applied.data);
    }

    #[test]
    fn a_pixel_converts_as_the_image_does() {
        let raw = scan(30, 20);
        let mut s = DevelopSettings::default();
        let off = pixel_converter(&s);
        assert_eq!(off(raw.data[40]), raw.data[40]);
        s.negative.enabled = true;
        let mut img = raw.clone();
        apply(&mut img, &s);
        let on = pixel_converter(&s);
        assert_eq!(on(raw.data[40]), img.data[40]);
    }

    #[test]
    fn the_cpu_stage_runs_for_a_negative_only_when_it_is_on() {
        let info = crate::SourceInfo::default();
        let mut s = DevelopSettings::default();
        assert!(!crate::lin_needs_cpu_stage(&info, &s) && !crate::lin_needs_cpu(&s, &info));
        s.negative.enabled = true;
        assert!(crate::lin_needs_cpu_stage(&info, &s) && crate::lin_needs_cpu(&s, &info));
    }

    #[test]
    fn measure_rejects_a_border_that_is_not_one_and_ignores_bad_pixels() {
        let mut img = scan(60, 40);
        for b in [f64::NAN, -0.1, 0.5, f64::INFINITY] {
            assert!(measure(&img, b).is_err(), "{b}");
        }
        img.data[100] = [f32::NAN, f32::INFINITY, -5.0];
        let m = measure(&img, 0.12).unwrap();
        for c in [m.base, m.black, m.white, m.balance].into_iter().flatten() {
            assert!(c.is_finite());
        }
    }

    #[test]
    fn hostile_settings_never_poison_the_image() {
        let mut img = scan(30, 20);
        img.data[3] = [f32::NAN, f32::INFINITY, -5.0];
        img.data[4] = [f32::NEG_INFINITY, f32::NAN, 1e30];
        let negative = Negative {
            enabled: true,
            advanced: true,
            preset: "no such film".into(),
            tone: "nope".into(),
            exposure: f64::NAN,
            range: f64::INFINITY,
            brightness: 1e300,
            contrast: f64::NEG_INFINITY,
            temp: f64::NAN,
            tint: -1e9,
            saturation: f64::INFINITY,
            highlights: f64::NAN,
            shadows: 1e9,
            whites: f64::NAN,
            blacks: -1e9,
            fade: f64::INFINITY,
            glow: f64::NAN,
            wb: "nope".into(),
            look: "nope".into(),
            paper: "nope".into(),
            base: Some([f64::NAN, -1.0, 1e30]),
            gray: Some([f64::NAN, 0.0, 9.0]),
            gray2: Some([0.5, f64::INFINITY, -1.0]),
            scan_space: Some([[f64::NAN, 1e300, -1e300], [0.0; 3], [1.0, f64::INFINITY, 0.0]]),
            measured: Some(NegativeMeasurement {
                base: [0.0; 3],
                black: [f64::NAN; 3],
                white: [1.0; 3],
                balance: [f64::INFINITY; 3],
                balance_mean: [f64::NAN, -1.0, 1e300],
                base_from_border: true,
                key: Some([f64::NAN, -1.0, 1e300]),
                grade: Some([1e300, f64::NAN, -1.0]),
                shadow: Some([-1.0, 1e300, f64::NAN]),
                placed: Some([1e300, -1.0, f64::NAN]),
                ends: Some([[f64::NAN, -1.0, 1e300], [f64::NEG_INFINITY, 0.0, 1.0]]),
                frame: Some(NegativeFrame {
                    black: [f64::NAN, -1.0, 1e300],
                    white: [1e300, 0.0, f64::INFINITY],
                    knots: [f64::NAN, 1e300, -1.0],
                    balance: [f64::INFINITY, 0.0, f64::NAN],
                    lift: f64::NAN,
                }),
                mixed: true,
                silver: false,
            }),
            presat: Some(f64::NAN),
            auto_balance: "blend".into(),
            border: f64::NAN,
            white_clip: -1.0,
            black_clip: 1e9,
            clip_method: "nope".into(),
            base_from_border: true,
            roll: "nope".into(),
            mids_red: f64::NAN,
            mids_green: 1e9,
            mids_blue: -1e9,
            highs_red: f64::INFINITY,
            highs_green: 0.0,
            highs_blue: f64::NAN,
            highs_range: -5.0,
            lows_red: 1e9,
            lows_green: f64::NAN,
            lows_blue: 0.0,
            lows_range: f64::INFINITY,
            soft_highs: f64::NAN,
            soft_lows: 1e9,
            deblur: 1e9,
            deblur_radius: f64::INFINITY,
            push: f64::NEG_INFINITY,
        };
        let s = DevelopSettings { negative, ..DevelopSettings::default() };
        deblur(&mut img, &s, 1.0);
        apply(&mut img, &s);
        assert!(img.data.iter().flatten().all(|v| v.is_finite()), "{:?}", &img.data[..6]);
        // and through the per-frame tone, which reads the hostile frame numbers
        let s = DevelopSettings { negative: Negative { tone: "per_frame".into(), ..s.negative }, ..s };
        apply(&mut img, &s);
        assert!(img.data.iter().flatten().all(|v| v.is_finite()), "{:?}", &img.data[..6]);
        assert!(measure(&Rgb32f::new(0, 0), 0.08).is_err());
    }
}
