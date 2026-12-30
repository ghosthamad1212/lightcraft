//! Film-negative conversion: a scanned colour or black-and-white negative to a positive.
//!
//! Ported from Film Lab (github.com/smyrgeorge/film-lab, by the same author), whose PhotoCraft
//! plug-ins run the same maths. Hosts hand over RGB samples in 0..1 and say how they are encoded
//! ([`Encoding`]); this crate gives back the positive. Nothing in here knows a host's pixel layout;
//! [`measure`] analyses a whole scan once, so every render (a preview, a zoomed window, an export)
//! uses the same numbers.
//!
//! # The model
//!
//! A negative records scene exposure as density. In the straight part of its characteristic
//! curve, density grows by [`NEGATIVE_GAMMA`] per stop, so the light a scanner sees through the
//! film falls as the scene brightens. Reading that back:
//!
//! 1. **Film base.** The unexposed film (the border, orange on colour negative film) is the
//!    brightest the scan gets and stands for scene black. Every channel is measured relative to
//!    it, which also removes the orange mask ([`film::exposure`]).
//! 2. **Levels.** Each channel's density range between its black and white points is mapped onto
//!    the same [`RANGE_STOPS`] of scene brightness, so channels of unequal range (a scan whose
//!    blue runs much denser than its red) come out balanced, and black and white land on 0 and 1
//!    ([`Analysis`]: the base for black and the fixed range for white when only the base is
//!    known, or scan values for black and white from an analysis of the image).
//! 3. **Colour** in linear light ([`look::Colour`]): exposure, white balance (sliders, a preset,
//!    a neutral sample), the colour model, pre-saturation, mid-tone balance; black-and-white.
//! 4. **Tone** ([`tone::Curve`]): white and black points, brightness as a gamma, then in display
//!    (sRGB-encoded) space a tone profile, contrast, lights / darks, fade / glow and soft ends.
//! 5. **Toning** ([`look::Toning`]): highlight and shadow colour balance and saturation on the
//!    encoded result.
//!
//! The workflow this serves is the usual one for negatives: sample the film border, exclude
//! the border and sprocket holes from the evaluated area, convert, then edit.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod analysis;
pub mod color;
pub mod film;
pub mod frame;
pub mod greyline;
pub mod hues;
mod lanes;
pub mod look;
pub mod measure;
pub mod preset;
pub mod print;
pub mod roll;
pub mod second;
pub mod shader;
pub mod spectral;
mod surround;
pub mod tone;

pub use analysis::{Analysis, ValueHistogram};
pub use color::Encoding;
pub use lanes::cbrtf as cbrt_lanes;
pub use look::{AutoBalance, Look, WbPreset};
pub use measure::{ClipMethod, MeasureOptions, Measurement, Samples};
pub use preset::{PRESETS, Preset, SCAN_SPREAD, Sliders};
pub use tone::Tone;

/// The negative's contrast: density per log-exposure in the straight part of its characteristic
/// curve. Colour negative film sits near 0.6; the brightness and contrast controls absorb the
/// difference for other stocks.
pub const NEGATIVE_GAMMA: f32 = 0.6;

/// Stops of scene brightness between the film base and the positive's white when only the base
/// is known (a density range of about 1.1 at [`NEGATIVE_GAMMA`], typical of a well-exposed
/// colour negative).
pub const RANGE_STOPS: f32 = 6.0;

/// Stops the density range between the black and white points is rendered over by default
/// ([`Params::range`]). Fewer stops than the film's own [`RANGE_STOPS`] render mid-tones the way
/// a lab scan does: measured against a lab-converted reference, 3 matches its mid-tones; 6 is
/// the scene-linear rendition.
pub const DISPLAY_STOPS: f32 = 3.0;

/// Channel indices in the RGB triples.
pub const RED: usize = 0;
pub const GREEN: usize = 1;
pub const BLUE: usize = 2;

/// The user's edits. Slider ranges follow the Convert Negative panel: ±50 for the bipolar controls,
/// 0..100 for amounts, exposure in stops, pre-saturation 1..5.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Stops of scene brightness mapped between the black and white points (default
    /// [`DISPLAY_STOPS`]); fewer stops render mid-tones brighter, as lab scans do, and
    /// [`RANGE_STOPS`] is the scene-linear rendition.
    pub range: f32,
    /// Stops; positive brightens the whole positive.
    pub exposure: f32,
    /// Mid-tone gamma, −50..50; positive brightens mid-tones without moving black or white.
    pub brightness: f32,
    /// Added to the tone profile's contrast, −50..50.
    pub contrast: f32,
    pub tone: Tone,
    /// −50..50; positive brightens the lighter tones.
    pub lights: f32,
    /// −50..50; positive brightens the darker tones.
    pub darks: f32,
    /// −50..50; moves the white point (positive brightens whites; clipped detail stays clipped).
    pub whites: f32,
    /// −50..50; moves the black point (positive lifts it for a faded look).
    pub blacks: f32,
    /// −100..100: positive lifts black for smoother shadows with no pure black; negative
    /// expands the shadow tonality.
    pub fade: f32,
    /// −100..100: positive compresses the highlights into a soft shoulder; negative expands them.
    pub glow: f32,
    /// 0..100: tonal roll-off into white.
    pub soft_highs: f32,
    /// 0..100: tonal roll-off into black.
    pub soft_lows: f32,
    pub wb: WbPreset,
    /// −50..50; positive is warmer.
    pub temp: f32,
    /// −50..50; positive is more magenta, negative more green.
    pub tint: f32,
    /// Per-channel mid-tone gammas (0.4..2.5, 1 = none): a colour balance that leaves black and
    /// white alone, what an automatic neutral balance computes from the channel medians.
    pub balance: [f32; 3],
    /// 1..5, default 3: saturation before the tone curve, which also sets colour separation.
    pub presat: f32,
    /// −50..50: saturation after the tone curve.
    pub saturation: f32,
    pub look: Look,
    /// Mid-tone colour balance, −50..50 each: red / cyan, green / magenta, blue / yellow.
    pub mids_red: f32,
    pub mids_green: f32,
    pub mids_blue: f32,
    /// Highlight toning balance, −50..50 each, and how far down it reaches (0..100).
    pub highs_red: f32,
    pub highs_green: f32,
    pub highs_blue: f32,
    pub highs_range: f32,
    /// Shadow toning balance, −50..50 each, and how far up it reaches (0..100).
    pub lows_red: f32,
    pub lows_green: f32,
    pub lows_blue: f32,
    pub lows_range: f32,
    /// Black-and-white film: the positive is the luminance (toning still colours it).
    pub monochrome: bool,
    /// Density per log-exposure of the red, green and blue channels of the scan, for levels
    /// derived from a base alone ([`Analysis::from_base`]); a measured range makes it irrelevant.
    /// A preset sets it to its [`Preset::scan_gamma`].
    pub film_gamma: [f32; 3],
    /// Where a printer meters the frame, as a scan value per channel in the converter's encoding
    /// ([`Measurement::key`]): [`Tone::Paper`] prints it as a mid-tone. `None` places a key
    /// a little below the middle of the levels.
    pub key: Option<[f32; 3]>,
    /// The key the print's contrast is chosen for ([`Measurement::grade`]): on a roll the roll's,
    /// so every frame prints on one paper grade. `None` chooses it for [`Params::key`].
    pub grade: Option<[f32; 3]>,
    /// The picture's own deep shadows ([`Measurement::shadow`]), which [`Tone::Paper`] takes into
    /// the paper's black. `None` takes the black point there.
    pub shadow: Option<[f32; 3]>,
    /// The scan value [`Tone::Paper`] prints where the key's brightness goes
    /// ([`Measurement::placed`]). `None`: the key itself.
    pub placed: Option<[f32; 3]>,
    /// The frame's ends for the second print ([`Measurement::ends`]) that [`Tone::Paper`] mixes in.
    /// `None` prints on the paper alone.
    pub ends: Option<second::Ends>,
    /// Where [`Tone::PerFrame`]'s curve bends ([`Measurement::frame`]). `None`: typical places.
    pub frame: Option<frame::Knots>,
    /// The paper [`Tone::Paper`] prints on: how deep its black goes.
    pub surface: print::Surface,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            range: DISPLAY_STOPS,
            exposure: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            tone: Tone::LabStandard,
            lights: 0.0,
            darks: 0.0,
            whites: 0.0,
            blacks: 0.0,
            fade: 0.0,
            glow: 0.0,
            soft_highs: 0.0,
            soft_lows: 0.0,
            wb: WbPreset::AsIs,
            temp: 0.0,
            tint: 0.0,
            balance: [1.0; 3],
            presat: 3.0,
            saturation: 0.0,
            look: Look::Neutral,
            mids_red: 0.0,
            mids_green: 0.0,
            mids_blue: 0.0,
            highs_red: 0.0,
            highs_green: 0.0,
            highs_blue: 0.0,
            highs_range: 30.0,
            lows_red: 0.0,
            lows_green: 0.0,
            lows_blue: 0.0,
            lows_range: 30.0,
            monochrome: false,
            film_gamma: [NEGATIVE_GAMMA; 3],
            key: None,
            grade: None,
            shadow: None,
            placed: None,
            ends: None,
            frame: None,
            surface: print::Surface::Glossy,
        }
    }
}

/// A conversion ready to run on pixels of one encoding: the analysis and the edits folded into
/// per-channel factors, one exponent, one colour pipeline and one tone curve. [`Converter::convert`]
/// is the exact path (two `powf` per channel, and an `expf` when the curve has contrast);
/// [`Converter::convert_with`] runs through [`Tables`] instead, with no transcendental call per
/// sample, for hosts that meter instructions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Converter {
    enc: Encoding,
    /// Per channel, the normalised exposure `2^(u · RANGE_STOPS)` of a scan value `t` is
    /// `factor · t^(−exponent)`, where `u` is the position of its density between the black and
    /// white points (0..1): levels in density space folded into one `powf`.
    factor: [f32; 3],
    exponent: [f32; 3],
    /// `gain / (2^RANGE_STOPS − 1)`: the normalised exposure to a positive, exposure folded in.
    scale: f32,
    colour: look::Colour,
    monochrome: bool,
    /// White point as a gain on the linear positive.
    white_gain: f32,
    /// Black point: lifted (positive) or crushed (negative), as a fraction of the range.
    black_point: f32,
    /// Per-channel gains after the points, from a two-spot neutral pick (1 otherwise).
    post_gain: [f32; 3],
    /// Exponent applied to the levelled positive per channel (brightness and balance).
    gamma: [f32; 3],
    /// [`color::encode_pow_knee`] of each `gamma`.
    knee: [f32; 3],
    curve: tone::Curve,
    /// For [`Tone::PerFrame`]: the frame's curve, and the stops between the points.
    frame: Option<(frame::Curve, f32)>,
    /// The print, for [`Tone::Paper`]: replaces the encoding gamma and lifts the clip at white.
    print: Option<print::Print>,
    /// Where the points clip the linear positive: 1, or [`LEVELS_CAP`] for a print, whose paper
    /// takes highlights into white on its own.
    ceiling: f32,
    toning: look::Toning,
    /// The per-channel gammas are the automatic balance on a paper print (not a picked neutral), so
    /// [`SHADOW_WARMTH`] applies.
    auto_balance: bool,
    /// The second print mixed into the paper print, with its exposure gain per channel (alike
    /// unless a neutral was picked) and brightness gamma.
    second: Option<(second::Second, [f32; 3], f32)>,
}

impl Converter {
    /// `neutral` is a scan sample (host encoding) of something that should come out grey, if the
    /// user picked one with the colour picker.
    pub fn new(a: &Analysis, p: &Params, enc: Encoding, neutral: Option<[f32; 3]>) -> Self {
        let gain = libm::exp2f(finite(p.exposure, 0.0).clamp(-10.0, 10.0));
        let stops = finite(p.range, DISPLAY_STOPS).clamp(1.0, 10.0);
        let scale = gain / (libm::exp2f(stops) - 1.0);
        let mut factor = [0.0; 3];
        let mut exponent = [0.0; 3];
        for ch in 0..3 {
            // Stops between the black and white points; the base-only default is RANGE_STOPS.
            let black = if a.black[ch].is_finite() { a.black[ch].max(1.0) } else { 1.0 };
            let white = if a.white[ch].is_finite() { a.white[ch] } else { 0.0 };
            let range = libm::log2f(white) - libm::log2f(black);
            let range = if range.is_finite() && range > 1e-3 { range } else { RANGE_STOPS };
            // 2^(u · S) = (E / black)^(S / range) = base^(S/(γ range)) · black^(−S/range) · t^(−S/(γ range)).
            let e = stops / (NEGATIVE_GAMMA * range);
            exponent[ch] = e;
            let base = if a.base[ch].is_finite() { a.base[ch].max(film::MIN_TRANSMITTANCE) } else { film::MIN_TRANSMITTANCE };
            factor[ch] = libm::powf(base, e) * libm::powf(black, -stops / range);
        }
        let levelled = |neg: [f32; 3]| {
            let mut out = [0.0; 3];
            for ch in 0..3 {
                let e = film::exposure_encoded(neg[ch], enc, factor[ch], exponent[ch]);
                out[ch] = ((e - 1.0) * scale).max(0.0);
            }
            out
        };
        // A picked grey sets the balance on its own: the automatic one corrects the same cast, and
        // on top of the pick it would tint the picked spot itself. A pick without colour to read
        // (bare film) is none.
        let picked = neutral.map(|at| (at, levelled(at))).filter(|(_, n)| look::neutralise(*n).is_some());
        let neutral = picked.map(|(_, n)| n);
        let auto = if neutral.is_some() { [1.0; 3] } else { p.balance };
        // Brightness, the profile's mid-tone gamma and the per-channel balance as one exponent per
        // channel on the linear positive (a gamma in encoded space is close to the same gamma on
        // the linear value, after encoding).
        let brightness = libm::exp2f(-finite(p.brightness, 0.0).clamp(-50.0, 50.0) / 50.0) * p.tone.gamma();
        // The per-channel balance corrects a colour cast; a monochrome positive has none, and
        // unequal gammas would tint it.
        // On the paper print and the per-frame tone the automatic balance takes out only part of
        // a light's cast: a printer leaves tungsten warm.
        let strength = if matches!(p.tone, Tone::Paper | Tone::PerFrame) { PRINT_BALANCE } else { 1.0 };
        let balance = if p.monochrome { [1.0; 3] } else { partial_balance(auto, strength) };
        let mut gamma = [0.0; 3];
        let mut knee = [0.0; 3];
        for ch in 0..3 {
            gamma[ch] = brightness * finite(balance[ch], 1.0).clamp(0.4, 2.5);
            knee[ch] = color::encode_pow_knee(gamma[ch]);
        }
        // The print's key in levelled density: the metered scan value through the levels and the
        // balance, without the exposure and brightness, which move the print away from it.
        let print = (p.tone == Tone::Paper).then(|| {
            let levels = |k: [f32; 3]| {
                [0, 1, 2].map(|ch| {
                    let e = film::exposure_encoded(k[ch], enc, factor[ch], exponent[ch]);
                    let q = ((e - 1.0) * scale / gain).clamp(0.0, LEVELS_CAP);
                    let g = finite(balance[ch], 1.0).clamp(0.4, 2.5) * p.tone.gamma();
                    libm::log2f(1.0 + libm::powf(q, g) * (libm::exp2f(stops) - 1.0)) / stops
                })
            };
            let metered = |k: [f32; 3]| {
                let u = levels(k);
                (u[0] + u[1] + u[2]) / 3.0
            };
            let key = p.key.map(metered).unwrap_or(DEFAULT_KEY);
            // How much denser the frame's own metering is than its roll's: the key and the grade
            // are the roll's key drawn KEY_OWN and GRADE_OWN of the way to the frame's own, so
            // their difference in density says how far the frame's own lies from the roll's.
            let density = |k: [f32; 3]| -k.iter().map(|v| libm::log2f(v.max(film::MIN_TRANSMITTANCE))).sum::<f32>() / 3.0;
            let over = p.key.zip(p.grade).map_or(0.0, |(k, g)| (density(k) - density(g)) / (roll::KEY_OWN - roll::GRADE_OWN));
            let print = print::Print::new_exposed(key, p.grade.map(metered), p.shadow.map(metered).unwrap_or(0.0), stops, p.surface, over)
                .placed(p.placed.map_or(0.0, |v| metered(v) - key))
                .lit(if p.monochrome { 0.0 } else { auto[0] - auto[2] });
            // A printer's partial correction toward grey from the frame's own metered colour,
            // when no neutral was picked: the rest of a light's colour stays in the print.
            match (p.key, neutral, p.monochrome) {
                (Some(k), None, false) => {
                    let u = levels(k);
                    let m = (u[0] + u[1] + u[2]) / 3.0;
                    print.filtered(u.map(|v| -METER_BALANCE * (v - m)))
                }
                (None, None, false) => print,
                // a picked neutral and a monochrome positive print grey at every tone
                _ => print.grey(),
            }
        });
        Self {
            enc,
            factor,
            exponent,
            scale,
            colour: look::Colour::new(p, neutral),
            monochrome: p.monochrome,
            white_gain: libm::exp2f(finite(p.whites, 0.0).clamp(-50.0, 50.0) / 100.0),
            black_point: finite(p.blacks, 0.0).clamp(-50.0, 50.0) / 100.0 * 0.2,
            post_gain: [1.0; 3],
            gamma,
            knee,
            curve: tone::Curve::new(p),
            frame: (p.tone == Tone::PerFrame).then(|| (frame::Curve::new(p.frame.unwrap_or_default()), stops)),
            ceiling: if print.is_some() { LEVELS_CAP } else { 1.0 },
            print,
            toning: look::Toning::new(p),
            auto_balance: p.tone == Tone::Paper && neutral.is_none() && !p.monochrome,
            second: p.ends.filter(|_| p.tone == Tone::Paper && !p.monochrome).and_then(second::Second::new).and_then(|s| {
                // a picked neutral has to come out grey: there the second print is given the first
                // one's levelled colour, at its own brightness, which the colour stage makes grey
                // (a pick so far from grey there that it would tear the rest leaves the first alone)
                let gains = picked.map_or([gain; 3], |(at, n)| {
                    let scan = match enc {
                        Encoding::Srgb => at.map(color::srgb_decode),
                        Encoding::Linear => at,
                    };
                    let own = s.apply(&scan.map(|v| [v])).map(|[v]| v.max(1e-4));
                    let level = gain * (own[0] + own[1] + own[2]) / (n[0] + n[1] + n[2]).max(1e-6);
                    [0, 1, 2].map(|ch| level * n[ch] / own[ch])
                });
                let usable = gains.iter().all(|g| (0.2..=5.0).contains(&(g / gain)));
                usable.then_some((s, gains, brightness / p.tone.gamma()))
            }),
        }
    }

    /// A conversion whose colour balance comes from two scan samples that should both come out
    /// grey, a light one and a dark one (a grey card in sun and in shade, a white shirt and a dark
    /// grey coat): per channel, a gain and a mid-tone gamma that make both neutral, which sets
    /// the channels' slopes against each other as well as their balance. A single sample only
    /// fixes the balance at its own tone. When the two are too close in tone to tell a slope
    /// from a gain, this falls back to the one-sample balance on `light`.
    pub fn with_neutral_pair(a: &Analysis, p: &Params, enc: Encoding, light: [f32; 3], dark: [f32; 3]) -> Self {
        let plain = Params { balance: [1.0; 3], ..*p };
        let mut c = Self::new(a, &plain, enc, None);
        if p.monochrome {
            return c;
        }
        let (q1, q2) = (c.positive(light), c.positive(dark));
        let l = |v: f32| libm::logf(v.clamp(1e-4, 1.0));
        let base_gamma = libm::exp2f(-finite(p.brightness, 0.0).clamp(-50.0, 50.0) / 50.0) * p.tone.gamma();
        // The targets: each sample's grey, the geometric mean of its channels after the plain gamma.
        let t1 = (l(q1[0]) + l(q1[1]) + l(q1[2])) / 3.0 * base_gamma;
        let t2 = (l(q2[0]) + l(q2[1]) + l(q2[2])) / 3.0 * base_gamma;
        let mut gamma = [0.0f32; 3];
        let mut gain = [0.0f32; 3];
        for ch in 0..3 {
            let span = l(q1[ch]) - l(q2[ch]);
            if !(span.abs() > 0.1 && (t1 - t2).abs() > 0.1) {
                return Self::new(a, &plain, enc, Some(light));
            }
            let g = ((t1 - t2) / span).clamp(0.4 * base_gamma, 2.5 * base_gamma);
            gamma[ch] = g;
            gain[ch] = libm::expf(t1 / g - l(q1[ch])).clamp(0.2, 5.0);
        }
        c.gamma = gamma;
        c.knee = gamma.map(color::encode_pow_knee);
        c.post_gain = gain;
        c.auto_balance = false;
        c.second = None;
        c.print = c.print.map(print::Print::grey);
        c
    }

    pub fn encoding(&self) -> Encoding {
        self.enc
    }

    /// The levelled linear positive of channel `ch`'s scan value (in the levels' encoding),
    /// exposure folded in, capped at [`LEVELS_CAP`].
    fn levelled(&self, v: f32, ch: usize) -> f32 {
        let e = film::exposure_encoded(v, self.enc, self.factor[ch], self.exponent[ch]);
        ((e - 1.0) * self.scale).clamp(0.0, LEVELS_CAP)
    }

    /// The white and black points on a linear positive, clamped to 0..1 (to the ceiling).
    fn points(&self, v: f32) -> f32 {
        let mut x = v * self.white_gain;
        if self.black_point > 0.0 {
            x = self.black_point + x * (1.0 - self.black_point);
        } else if self.black_point < 0.0 {
            x = (x + self.black_point) / (1.0 + self.black_point);
        }
        x.clamp(0.0, self.ceiling)
    }

    /// The colour stage, monochrome and the points on a levelled positive.
    fn graded(&self, mut p: [f32; 3]) -> [f32; 3] {
        p = self.colour.apply(p);
        if self.monochrome {
            p = [color::luminance(p).max(0.0); 3];
        }
        for (v, g) in p.iter_mut().zip(self.post_gain) {
            *v = (self.points(*v) * g).clamp(0.0, self.ceiling);
        }
        p
    }

    /// One RGB sample of the negative, in the converter's encoding, as the linear positive before
    /// the gammas and the tone curve: levels, exposure, colour, the white and black points.
    fn positive(&self, neg: [f32; 3]) -> [f32; 3] {
        let mut p = [0.0f32; 3];
        for (ch, (v, n)) in p.iter_mut().zip(neg).enumerate() {
            *v = self.levelled(n, ch);
        }
        self.graded(p)
    }

    /// [`Converter::positive`] of every lane.
    pub(crate) fn positive_lanes<const N: usize>(&self, neg: &[[f32; N]; 3]) -> [[f32; N]; 3] {
        let mut out = match self.enc {
            Encoding::Srgb => [0, 1, 2].map(|ch| lanes::map(&neg[ch], |v| self.levelled(v, ch))),
            Encoding::Linear => [0, 1, 2].map(|ch| {
                let t = lanes::map(&neg[ch], |v| if v.is_finite() { v.max(film::MIN_TRANSMITTANCE) } else { 1.0 });
                let p = lanes::powf(&t, -self.exponent[ch]);
                let mut out = [0.0; N];
                for ((o, p), v) in out.iter_mut().zip(p).zip(neg[ch]) {
                    let e = self.factor[ch] * p;
                    let e = if v.is_finite() && e.is_finite() { e } else { 1.0 };
                    *o = ((e.max(1.0) - 1.0) * self.scale).clamp(0.0, LEVELS_CAP);
                }
                out
            }),
        };
        for i in 0..N {
            let v = self.graded([out[0][i], out[1][i], out[2][i]]);
            for ch in 0..3 {
                out[ch][i] = v[ch];
            }
        }
        out
    }

    /// The gammas alone on linear positives ([`Converter::positive_lanes`]): the whole rest of a
    /// linear conversion with a straight curve and no toning.
    pub(crate) fn balanced_lanes<const N: usize>(&self, p: &[[f32; N]; 3]) -> [[f32; N]; 3] {
        [0, 1, 2].map(|ch| lanes::powf(&p[ch], self.gamma[ch]))
    }

    /// Channel `ch` of a linear positive (after the points) as the sRGB-encoded sample before
    /// toning: brightness (a gamma) and the tone curve, which act in sRGB-encoded space.
    fn encoded(&self, p: f32, ch: usize) -> f32 {
        let x = match &self.frame {
            // the frame's curve reads the position in density between the points
            Some((frame, stops)) => {
                let q = libm::powf(p.max(0.0), self.gamma[ch]);
                frame.apply(libm::log2f(1.0 + q * (libm::exp2f(*stops) - 1.0)) / stops)
            }
            None => color::srgb_encode_pow(p, self.gamma[ch], self.knee[ch]),
        };
        self.curve.apply(x)
    }

    /// Levelled positives (after the points, unclipped) of the scan samples `neg` printed:
    /// brightness and balance, the paper, then the tone curve, the toning and the host's encoding.
    /// The paper mixes the channels (tone and colour apart), so it has no per-channel table.
    fn printed<const N: usize>(&self, print: &print::Print, p: &[[f32; N]; 3], neg: &[[f32; N]; 3]) -> [[f32; N]; 3] {
        let positive = [0, 1, 2].map(|ch| lanes::map(&p[ch], |v| v.max(0.0)));
        // (their logarithms taken once: the shadows' warmth raises them to a second set of gammas)
        let powers = [0, 1, 2].map(|ch| lanes::Powers::of(&positive[ch]));
        let mut density = [0, 1, 2].map(|ch| print.density(&powers[ch].powf(self.gamma[ch])));
        if self.auto_balance {
            // Below the key, part of the balance's correction of a warm light is taken back: the
            // shadows keep some of the light's warmth.
            let g0 = libm::cbrtf(self.gamma[0] * self.gamma[1] * self.gamma[2]);
            let d = self.gamma.map(|g| libm::logf(g / g0));
            let most = ((d[0] + d[1]) / 2.0 - d[2]).max(0.0) * SHADOW_WARMTH;
            let mut warm = [0.0; N];
            for (i, w) in warm.iter_mut().enumerate() {
                *w = most * print.depth_below_key((density[0][i] + density[1][i] + density[2][i]) / 3.0);
            }
            if warm.iter().any(|w| *w > 0.0) {
                for (ch, density) in density.iter_mut().enumerate() {
                    let ease = lanes::map(&warm, |w| d[ch] - if ch == 2 { -2.0 * w / 3.0 } else { w / 3.0 });
                    let gamma = lanes::map(&lanes::expf(&ease), |e| g0 * e);
                    let eased = print.density(&powers[ch].powf_each(&gamma));
                    for ((v, e), w) in density.iter_mut().zip(eased).zip(warm) {
                        *v = if w > 0.0 { e } else { *v };
                    }
                }
            }
        }
        for ch in 0..3 {
            // Film thinner than the black point: the levels clip it to 0, the paper still tells it apart.
            if p[ch].iter().any(|v| *v <= 0.0) {
                let mut thin = [0.0; N];
                for ((t, v), n) in thin.iter_mut().zip(p[ch]).zip(neg[ch]) {
                    if v <= 0.0 {
                        let e = film::exposure_encoded_raw(n, self.enc, self.factor[ch], self.exponent[ch]);
                        *t = ((e - 1.0) * self.scale).min(0.0);
                    }
                }
                for ((d, thin), v) in density[ch].iter_mut().zip(print.density(&thin)).zip(p[ch]) {
                    *d = if v <= 0.0 { thin } else { *d };
                }
            }
        }
        let mut y = print.apply(&density);
        if let Some((second, gain, brightness)) = &self.second {
            // the exposure, colour, points and brightness of the first print, on the second
            let scan = match self.enc {
                Encoding::Srgb => neg.map(|v| color::srgb_decode_lanes(&v)),
                Encoding::Linear => *neg,
            };
            let mut s = second.apply(&scan);
            for i in 0..N {
                let v = self.graded([0, 1, 2].map(|ch| s[ch][i] * gain[ch]));
                for ch in 0..3 {
                    s[ch][i] = v[ch];
                }
            }
            if *brightness != 1.0 {
                s = s.map(|v| lanes::powf(&v, *brightness));
            }
            y = second::mixed(&y, &s);
        }
        let mut out = y.map(|v| self.curve.apply_lanes(&color::srgb_encode_lanes(&v)));
        if !self.toning.is_identity {
            for i in 0..N {
                let v = self.toning.apply([out[0][i], out[1][i], out[2][i]]);
                for ch in 0..3 {
                    out[ch][i] = v[ch];
                }
            }
        }
        match self.enc {
            Encoding::Srgb => out,
            Encoding::Linear => out.map(|v| color::srgb_decode_lanes(&v)),
        }
    }

    /// [`Converter::printed`] of one sample.
    fn printed_one(&self, print: &print::Print, p: [f32; 3], neg: [f32; 3]) -> [f32; 3] {
        self.printed(print, &p.map(|v| [v]), &neg.map(|v| [v])).map(|[v]| v)
    }

    /// The toning and the host's encoding on an sRGB-encoded positive.
    fn finished(&self, mut out: [f32; 3]) -> [f32; 3] {
        out = self.toning.apply(out);
        match self.enc {
            Encoding::Srgb => out,
            Encoding::Linear => [color::srgb_decode(out[0]), color::srgb_decode(out[1]), color::srgb_decode(out[2])],
        }
    }

    /// Whether the positive is a paper print, whose colour rendering by hue ([`hues::PRINT`]) the
    /// host applies once the positive is back in its working space.
    pub fn prints(&self) -> bool {
        self.print.is_some()
    }

    /// One RGB sample of the negative, in the converter's encoding, as the positive in the same
    /// encoding, 0..1: the exact path, two `powf` per channel.
    pub fn convert(&self, neg: [f32; 3]) -> [f32; 3] {
        let p = self.positive(neg);
        if let Some(print) = &self.print {
            return self.printed_one(print, p, neg);
        }
        if self.frame.is_none() && self.enc == Encoding::Linear && self.curve.is_identity() && self.toning.is_identity {
            // Encoding and decoding again would cancel: a gamma on the linear value.
            return [libm::powf(p[0], self.gamma[0]), libm::powf(p[1], self.gamma[1]), libm::powf(p[2], self.gamma[2])];
        }
        self.finished([self.encoded(p[0], 0), self.encoded(p[1], 1), self.encoded(p[2], 2)])
    }

    /// Channel `ch` of a linear positive as the output table holds it: sRGB-encoded, or in the
    /// host's encoding when `folded` (no toning to follow).
    fn output_entry(&self, p: f32, ch: usize, folded: bool) -> f32 {
        let out = self.encoded(p, ch);
        if folded && self.enc == Encoding::Linear { color::srgb_decode(out) } else { out }
    }

    /// Where a scan value sits in the levels table: as it is for an sRGB host, whose samples are
    /// already spaced the way the levels curve bends; by its square root for a linear host, so
    /// that the dense end (small values, the highlights) gets most of the entries.
    fn levels_index(&self, v: f32) -> f32 {
        match self.enc {
            Encoding::Srgb => v,
            Encoding::Linear => libm::sqrtf(v.max(0.0)),
        }
    }

    /// Fills `t` with this conversion's transfer functions, for [`Converter::convert_with`].
    pub fn tables(&self, t: &mut Tables) {
        let step = 1.0 / (TABLE_SIZE - 1) as f32;
        t.folded = self.toning.is_identity;
        for (ch, (levels, output)) in t.levels.iter_mut().zip(t.output.iter_mut()).enumerate() {
            // The scan value at which the relative exposure is 1: the black point.
            let black = libm::powf(self.factor[ch], 1.0 / self.exponent[ch]);
            t.black[ch] = self.levels_index(match self.enc {
                Encoding::Srgb => color::srgb_encode(black),
                Encoding::Linear => black,
            });
            for (i, v) in levels.iter_mut().enumerate() {
                let u = i as f32 * step;
                let scan = match self.enc {
                    Encoding::Srgb => u,
                    Encoding::Linear => u * u,
                };
                // Unfloored, so the entries run straight through the black point and an
                // interpolation lands on it; `convert_with` floors the result.
                let e = film::exposure_encoded_raw(scan, self.enc, self.factor[ch], self.exponent[ch]);
                *v = ((e - 1.0) * self.scale).min(LEVELS_CAP);
            }
            let capped = levels.iter().take_while(|v| **v >= LEVELS_CAP).count();
            // (never capped: a corner no scan value reaches)
            t.cap[ch] = capped.checked_sub(1).map_or(2.0, |i| i as f32 * step);
            for (i, v) in output.iter_mut().enumerate() {
                *v = self.output_entry(i as f32 * step, ch, t.folded);
            }
        }
    }

    /// [`Converter::convert`] through `t`, filled by [`Converter::tables`] for this converter:
    /// the same positive to within the tables' interpolation (under a thousandth of the range)
    /// with no transcendental call per sample, which is what counts under an interpreter. The
    /// darkest inputs, where a steep gamma or a dense highlight outruns any table, take the
    /// exact path: few pixels, so little cost.
    pub fn convert_with(&self, t: &Tables, neg: [f32; 3]) -> [f32; 3] {
        let p = self.graded_with(t, neg);
        if let Some(print) = &self.print {
            return self.printed_one(print, p, neg);
        }
        let mut out = [0.0f32; 3];
        for (ch, (o, (table, v))) in out.iter_mut().zip(t.output.iter().zip(p)).enumerate() {
            *o = if v < EXACT_BELOW { self.output_entry(v, ch, t.folded) } else { lookup(table, v) };
        }
        if t.folded { out } else { self.finished(out) }
    }

    /// [`Converter::convert_with`] of every sample of `row`, in place: the same bits, several
    /// samples at a time through the print.
    pub fn convert_row(&self, t: &Tables, row: &mut [[f32; 3]]) {
        let Some(print) = &self.print else {
            for px in row {
                *px = self.convert_with(t, *px);
            }
            return;
        };
        for run in row.chunks_mut(lanes::LANES) {
            let (mut p, mut neg) = ([[1.0; lanes::LANES]; 3], [[1.0; lanes::LANES]; 3]);
            for (i, px) in run.iter().enumerate() {
                let v = self.graded_with(t, *px);
                for ch in 0..3 {
                    (p[ch][i], neg[ch][i]) = (v[ch], px[ch]);
                }
            }
            let out = self.printed(print, &p, &neg);
            for (i, px) in run.iter_mut().enumerate() {
                *px = [out[0][i], out[1][i], out[2][i]];
            }
        }
    }

    /// The levels of one sample through `t`, then the colour stage and the points.
    #[inline(always)]
    fn graded_with(&self, t: &Tables, neg: [f32; 3]) -> [f32; 3] {
        let index = match self.enc {
            Encoding::Srgb => neg,
            Encoding::Linear => [libm::sqrtf(neg[0].max(0.0)), libm::sqrtf(neg[1].max(0.0)), libm::sqrtf(neg[2].max(0.0))],
        };
        let mut p = [0.0f32; 3];
        for (ch, (v, (table, (n, u)))) in p.iter_mut().zip(t.levels.iter().zip(neg.into_iter().zip(index))).enumerate() {
            // At and past the black point (and for NaN) the positive is 0; the darkest inputs
            // take the exact path; the rest interpolate.
            *v = if u >= t.black[ch] || u.is_nan() {
                0.0
            } else if u < LEVELS_EXACT_BELOW || (u >= t.cap[ch] && u < t.cap[ch] + 1.0 / (TABLE_SIZE - 1) as f32) {
                self.levelled(n, ch)
            } else {
                lookup(table, u).max(0.0)
            };
        }
        self.graded(p)
    }
}

/// Share of the metered key's colour the print corrects toward grey, on top of the levels'
/// balance.
const METER_BALANCE: f32 = 0.15;

/// Share of the automatic balance's correction of a warm light (blue gamma below the others') that
/// is taken back at the black point, growing linearly from none at the key: shadows lit by tungsten
/// or a warm hall keep some of its warmth, as in the reference renderings, where our shadows came out
/// bluer by b* 4–9 on the warm-lit rolls. Cool or green casts are corrected in full.
const SHADOW_WARMTH: f32 = 0.55;
/// Share of the automatic balance (as an exponent on its per-channel gammas) the paper print
/// applies when no neutral was picked: the owner's exports keep most of a tungsten light's warmth.
const PRINT_BALANCE: f32 = 0.6;

/// `balance` (per-channel gammas) taken `strength` of the way to neutral.
fn partial_balance(balance: [f32; 3], strength: f32) -> [f32; 3] {
    balance.map(|b| if b.is_finite() && b > 0.0 { libm::powf(b, strength) } else { b })
}

/// The print's key, in levelled density, when the frame was not metered: a little below the
/// middle, where the mean density of an ordinary scene sits between its black and white points.
const DEFAULT_KEY: f32 = 0.4;

/// Entries per channel in [`Tables`].
pub const TABLE_SIZE: usize = 2048;

/// Where the levelled positive stops: four stops over white, deep in what the white point clips.
/// Without it a scan value near zero puts a channel at 10⁸ and the colour stage's rounding
/// then zeroes the other two.
const LEVELS_CAP: f32 = 16.0;

/// Inputs below this (the tables' first eight entries) take the exact path in
/// [`Converter::convert_with`]: a gamma of 0.2 or a highlight denser than the second entry
/// changes faster there than an interpolation can follow.
const EXACT_BELOW: f32 = 8.0 / (TABLE_SIZE - 1) as f32;

/// The same for the levels table, which reaches further: there a film's colour matrix magnifies an
/// interpolation's error in the densest highlights to a visible step.
const LEVELS_EXACT_BELOW: f32 = 128.0 / (TABLE_SIZE - 1) as f32;

/// The per-channel transfer functions of a [`Converter`] sampled over their input range, so that
/// a sample costs an interpolation per channel and stage instead of a `powf`. 48 KiB: keep one
/// in static memory and refill it per converter with [`Converter::tables`].
pub struct Tables {
    /// Host-encoded scan value (0..1; its square root for a linear host) → levelled linear
    /// positive, exposure folded in, unfloored (negative past the black point).
    levels: [[f32; TABLE_SIZE]; 3],
    /// Linear positive after the colour stage and the points (0..1) → the output sample: the
    /// brightness gamma and the tone curve, and the host's encoding when `folded`.
    output: [[f32; TABLE_SIZE]; 3],
    /// Where in `levels` each channel reaches its black point: at and past it the positive is
    /// exactly 0, as on the exact path, rather than an interpolation's few millionths (which a
    /// lifting gamma would make visible).
    black: [f32; 3],
    /// Per channel, the last entry of `levels` at [`LEVELS_CAP`]: the curve turns a corner between
    /// it and the next, which an interpolation would cut (and a film's colour matrix magnifies), so
    /// scan values there take the exact path too.
    cap: [f32; 3],
    /// The toning (which mixes channels, so cannot be a table) is identity, and `output` ends
    /// in the host's encoding; otherwise it ends sRGB-encoded for the toning to follow.
    folded: bool,
}

impl Tables {
    pub const fn blank() -> Self {
        Self { levels: [[0.0; TABLE_SIZE]; 3], output: [[0.0; TABLE_SIZE]; 3], black: [0.0; 3], cap: [0.0; 3], folded: false }
    }
}

impl Default for Tables {
    fn default() -> Self {
        Self::blank()
    }
}

/// `table` at `x` (0..1, finite), linearly interpolated.
fn lookup(table: &[f32; TABLE_SIZE], x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0) * (TABLE_SIZE - 1) as f32;
    let i = x as usize;
    match (table.get(i), table.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * (x - i as f32),
        (Some(a), None) => *a,
        _ => 0.0,
    }
}

/// `v`, or `fallback` when it is NaN or infinite.
pub(crate) fn finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];

    /// No edits and the scene-linear rendition: the film model's round trip.
    fn neutral() -> Params {
        Params { tone: Tone::Linear, range: RANGE_STOPS, ..Params::default() }
    }

    /// The linear scan value a scene value `s` (0..1 of the positive's range) leaves, per channel.
    fn negative(s: f32, ch: usize) -> f32 {
        let white = libm::exp2f(RANGE_STOPS);
        film::transmittance(1.0 + s * (white - 1.0), BASE[ch])
    }

    fn scan(s: f32, enc: Encoding) -> [f32; 3] {
        [enc.encode(negative(s, 0)), enc.encode(negative(s, 1)), enc.encode(negative(s, 2))]
    }

    fn convert(p: &Params, s: f32) -> [f32; 3] {
        Converter::new(&Analysis::manual(BASE), p, Encoding::Srgb, None).convert(scan(s, Encoding::Srgb))
    }

    #[test]
    fn manual_conversion_inverts_the_film_model_in_both_encodings() {
        for enc in [Encoding::Srgb, Encoding::Linear] {
            let c = Converter::new(&Analysis::manual(BASE), &neutral(), enc, None);
            assert_eq!(c.encoding(), enc);
            for s in [0.0, 0.01, 0.1, 0.18, 0.5, 0.9, 1.0] {
                let out = c.convert(scan(s, enc));
                let want = enc.encode(s);
                for v in out {
                    assert!((v - want).abs() < 2e-3, "{enc:?} scene {s}: got {out:?}, want {want}");
                }
            }
        }
    }

    #[test]
    fn base_is_black_and_brighter_than_base_stays_black() {
        let c = Converter::new(&Analysis::manual(BASE), &neutral(), Encoding::Linear, None);
        assert_eq!(c.convert(BASE), [0.0; 3]);
        assert_eq!(c.convert([0.9, 0.9, 0.9]), [0.0; 3]);
        // Nothing transmitted at all: the brightest possible scene tone.
        assert!(c.convert([0.0; 3]).iter().all(|v| (v - 1.0).abs() < 1e-6));
    }

    #[test]
    fn exposure_brightness_whites_and_blacks_move_tones_the_right_way() {
        let base = convert(&neutral(), 0.18)[0];
        let up = convert(&Params { exposure: 1.0, ..neutral() }, 0.18)[0];
        let bright = convert(&Params { brightness: 25.0, ..neutral() }, 0.18)[0];
        let dark = convert(&Params { brightness: -25.0, ..neutral() }, 0.18)[0];
        assert!(up > base && bright > base && dark < base, "{base} {up} {bright} {dark}");
        assert!((color::srgb_decode(up) / color::srgb_decode(base) - 2.0).abs() < 0.02, "one stop doubles linear light");
        // Brightness is a gamma: black and white stay put.
        assert_eq!(convert(&Params { brightness: 40.0, ..neutral() }, 0.0)[0], 0.0);
        assert!((convert(&Params { brightness: 40.0, ..neutral() }, 1.0)[0] - 1.0).abs() < 1e-5);
        // Whites scale towards white, blacks lift or crush the black point.
        assert!(convert(&Params { whites: 50.0, ..neutral() }, 0.5)[0] > convert(&neutral(), 0.5)[0]);
        assert!(convert(&Params { whites: 50.0, ..neutral() }, 0.0)[0] == 0.0);
        assert!(convert(&Params { blacks: 50.0, ..neutral() }, 0.0)[0] > 0.05, "lifted black");
        assert!(convert(&Params { blacks: -50.0, ..neutral() }, 0.05)[0] == 0.0, "crushed black");
        assert!((convert(&Params { blacks: -50.0, ..neutral() }, 1.0)[0] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn white_balance_presets_looks_and_monochrome() {
        let warm = convert(&Params { temp: 50.0, ..neutral() }, 0.3);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "{warm:?}");
        let magenta = convert(&Params { tint: 50.0, ..neutral() }, 0.3);
        assert!(magenta[1] < magenta[0] && magenta[1] < magenta[2], "{magenta:?}");
        let preset = convert(&Params { wb: WbPreset::Warm, ..neutral() }, 0.3);
        assert!(preset[0] > preset[2], "{preset:?}");
        let lab = convert(&Params { look: Look::LabWarm, ..neutral() }, 0.3);
        assert!(lab[0] > lab[2], "{lab:?}");
        assert!(convert(&Params { tone: Tone::LinearDeep, ..neutral() }, 0.3)[0] < convert(&neutral(), 0.3)[0], "deep darkens mid-tones");
        let mono = convert(&Params { monochrome: true, temp: 50.0, ..neutral() }, 0.3);
        assert!(mono[0] == mono[1] && mono[1] == mono[2], "{mono:?}");
        let toned = convert(&Params { monochrome: true, lows_blue: 50.0, lows_range: 100.0, ..neutral() }, 0.1);
        assert!(toned[2] > toned[0], "toning colours a black-and-white positive: {toned:?}");
        let grey = convert(&Params { saturation: -50.0, temp: 50.0, ..neutral() }, 0.3);
        assert!((grey[0] - grey[2]).abs() < 1e-5, "{grey:?}");
    }

    #[test]
    fn unequal_channel_ranges_are_balanced_by_the_levels() {
        // A scan whose blue runs twice as dense as its red for the same scene: with black and
        // white points per channel, a scene grey still comes out grey at every tone.
        let stops = [4.0f32, 6.0, 8.0];
        let scan = |s: f32| {
            let mut v = [0.0; 3];
            for ch in 0..3 {
                v[ch] = Encoding::Srgb.encode(film::transmittance(libm::exp2f(s * stops[ch]), BASE[ch]));
            }
            v
        };
        let a = Analysis::from_scan_values(
            [Encoding::Srgb.encode(BASE[0]), Encoding::Srgb.encode(BASE[1]), Encoding::Srgb.encode(BASE[2])],
            scan(0.0),
            scan(1.0),
            Encoding::Srgb,
        )
        .unwrap();
        let c = Converter::new(&a, &neutral(), Encoding::Srgb, None);
        for s in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let out = c.convert(scan(s));
            assert!((out[0] - out[1]).abs() < 4e-3 && (out[1] - out[2]).abs() < 4e-3, "scene {s}: {out:?}");
            let want = color::srgb_encode((libm::exp2f(s * RANGE_STOPS) - 1.0) / (libm::exp2f(RANGE_STOPS) - 1.0));
            assert!((out[1] - want).abs() < 4e-3, "scene {s}: {out:?} vs {want}");
        }
    }

    #[test]
    fn range_and_balance_move_midtones_without_moving_the_ends() {
        let wide = convert(&neutral(), 0.18)[0];
        let narrow = convert(&Params { range: 3.0, ..neutral() }, 0.18)[0];
        assert!(narrow > wide, "fewer stops between black and white render mid-tones brighter: {narrow} vs {wide}");
        assert_eq!(Params::default().range, DISPLAY_STOPS);
        assert_eq!(convert(&Params { range: 3.0, ..neutral() }, 0.0)[0], 0.0);
        assert!((convert(&Params { range: 3.0, ..neutral() }, 1.0)[0] - 1.0).abs() < 1e-5);
        let balanced = convert(&Params { balance: [0.8, 1.0, 1.25], ..neutral() }, 0.3);
        assert!(balanced[0] > balanced[1] && balanced[1] > balanced[2], "{balanced:?}");
        assert_eq!(convert(&Params { balance: [0.8, 1.0, 1.25], ..neutral() }, 0.0), [0.0; 3]);
        assert!(convert(&Params { balance: [0.8, 1.0, 1.25], ..neutral() }, 1.0).iter().all(|v| (v - 1.0).abs() < 1e-5));
    }

    #[test]
    fn neutral_sample_balances_the_positive() {
        // A scene grey that the scan renders with a cast (a stronger red mask than the base says).
        let a = Analysis::manual(BASE);
        let cast = [0.8, 1.0, 1.0];
        let scan_of =
            |s: f32| [Encoding::Srgb.encode(negative(s, 0) * cast[0]), Encoding::Srgb.encode(negative(s, 1)), Encoding::Srgb.encode(negative(s, 2))];
        let before = Converter::new(&a, &neutral(), Encoding::Srgb, None).convert(scan_of(0.4));
        assert!(before[0] > before[1] + 0.02, "the cast shows: {before:?}");
        let after = Converter::new(&a, &neutral(), Encoding::Srgb, Some(scan_of(0.4))).convert(scan_of(0.4));
        assert!((after[0] - after[1]).abs() < 2e-3 && (after[1] - after[2]).abs() < 2e-3, "{after:?}");
    }

    #[test]
    fn a_picked_grey_replaces_the_automatic_balance() {
        // The measured balance corrects the same cast the pick does: applied on top of the pick, it
        // would tint the very spot that was picked, and the darker greys more.
        let a = Analysis::manual(BASE);
        let cast = [1.0, 0.93, 0.8];
        let scan_of = |s: f32| [0, 1, 2].map(|ch| Encoding::Srgb.encode(negative(s * cast[ch], ch)));
        for tone in [Tone::Paper, Tone::Linear] {
            let p = Params { balance: [1.2, 1.0, 0.8], tone, ..neutral() };
            let c = Converter::new(&a, &p, Encoding::Srgb, Some(scan_of(0.6)));
            for s in [0.6, 0.15] {
                let out = c.convert(scan_of(s));
                assert!((out[0] - out[1]).abs() < 0.02 && (out[1] - out[2]).abs() < 0.02, "{tone:?} {s}: {out:?}");
            }
        }
        // A pick with no colour to read (bare film) leaves the automatic balance alone.
        let p = Params { balance: [1.2, 1.0, 0.8], ..neutral() };
        let bare = BASE.map(|v| Encoding::Srgb.encode(v));
        let (with, without) = (Converter::new(&a, &p, Encoding::Srgb, Some(bare)), Converter::new(&a, &p, Encoding::Srgb, None));
        assert_eq!(with.convert(scan_of(0.3)), without.convert(scan_of(0.3)));
    }

    #[test]
    fn a_balance_never_tints_a_monochrome_positive() {
        let p = Params { monochrome: true, balance: [0.7, 1.0, 1.5], ..neutral() };
        for s in [0.05, 0.3, 0.7] {
            let out = convert(&p, s);
            assert!((out[0] - out[1]).abs() < 1e-6 && (out[1] - out[2]).abs() < 1e-6, "{out:?}");
        }
        let colour = convert(&Params { balance: [0.7, 1.0, 1.5], ..neutral() }, 0.3);
        assert!(colour[0] > colour[2] + 0.02, "the same balance does tint a colour positive: {colour:?}");
    }

    #[test]
    fn tables_match_the_exact_conversion() {
        let mut t = std::boxed::Box::new(Tables::blank());
        let cases = [
            Params::default(),
            neutral(),
            Params {
                brightness: 20.0,
                contrast: 25.0,
                temp: 15.0,
                tint: -10.0,
                saturation: 20.0,
                lows_blue: 30.0,
                lows_range: 40.0,
                ..Params::default()
            },
            Params { monochrome: true, balance: [0.8, 1.0, 1.3], ..Params::default() },
            // The steepest gammas the sliders and a balance reach, and the hardest curve.
            Params { brightness: 50.0, balance: [0.4, 1.0, 2.5], contrast: 50.0, ..Params::default() },
            Params { brightness: -50.0, balance: [2.5, 1.0, 0.4], whites: 30.0, blacks: -20.0, ..Params::default() },
        ];
        for enc in [Encoding::Srgb, Encoding::Linear] {
            // The base alone, and a measurement whose blue highlight sits two entries from black.
            let dense = [0.2, 0.1, if enc == Encoding::Linear { 0.001 } else { 0.03 }];
            let analyses = [Analysis::manual(BASE), Analysis::from_scan_values(enc.encode3(BASE), enc.encode3(BASE), dense, enc).unwrap()];
            for (p, a) in cases.iter().flat_map(|p| analyses.iter().map(move |a| (p, a))) {
                let c = Converter::new(a, p, enc, None);
                c.tables(&mut t);
                // Compared as displayed: a linear host's output is sRGB-encoded first.
                let shown = |v: f32| if enc == Encoding::Linear { color::srgb_encode(v) } else { v };
                let (mut worst, mut at) = (0.0f32, [0.0f32; 3]);
                for i in 0..=255u32 {
                    for j in (0..=255u32).step_by(15) {
                        for k in (0..=255u32).step_by(15) {
                            let neg = [i as f32 / 255.0, j as f32 / 255.0, k as f32 / 255.0];
                            // A hair above the black point no path is stable: a lifting gamma
                            // turns the rounding of a millionth into percents.
                            if (0..3).any(|ch| (0.0..1e-5).contains(&c.levelled(neg[ch], ch)) && c.levelled(neg[ch], ch) > 0.0) {
                                continue;
                            }
                            let exact = c.convert(neg);
                            let fast = c.convert_with(&t, neg);
                            for ch in 0..3 {
                                let d = (shown(exact[ch]) - shown(fast[ch])).abs();
                                if d > worst {
                                    (worst, at) = (d, neg);
                                }
                            }
                        }
                    }
                }
                let (exact, fast) = (c.convert(at), c.convert_with(&t, at));
                std::eprintln!(
                    "{enc:?}, brightness {}, contrast {}, white {:?}: the tables stray by {worst} at {at:?}: {exact:?} vs {fast:?}",
                    p.brightness,
                    p.contrast,
                    a.white
                );
                assert!(worst < 1e-3, "{enc:?}: the tables stray by {worst} (an 8-bit level is 0.0039)");
            }
        }
        // Non-finite input is black, as on the exact path.
        let c = Converter::new(&Analysis::manual(BASE), &Params::default(), Encoding::Srgb, None);
        c.tables(&mut t);
        let odd = [f32::NAN, 0.5, f32::INFINITY];
        assert!(c.convert_with(&t, odd).iter().zip(c.convert(odd)).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn tables_hold_where_the_levels_stop() {
        // The densest film, where the levels meet their cap: a film's colour matrix magnifies what
        // an interpolation across that corner gets wrong, to a visible step in bright lamps.
        let mut t = std::boxed::Box::new(Tables::blank());
        for preset in preset::PRESETS {
            let c = Converter::new(&Analysis::manual(BASE), &preset.params(&Sliders::default()), Encoding::Linear, None);
            c.tables(&mut t);
            let mut worst = 0.0f32;
            for ch in 0..3 {
                // (where this channel's levels stop, by halving)
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if c.levelled(mid, ch) >= LEVELS_CAP { lo = mid } else { hi = mid }
                }
                for i in 0..80 {
                    let mut neg = [0.0f32; 3];
                    neg[ch] = hi * (0.97 + 0.001 * i as f32);
                    for j in 1..=12 {
                        for k in 1..=12 {
                            neg[(ch + 1) % 3] = hi * 0.4 * j as f32;
                            neg[(ch + 2) % 3] = hi * 0.4 * k as f32;
                            let (exact, fast) = (c.convert(neg), c.convert_with(&t, neg));
                            for o in 0..3 {
                                worst = worst.max((color::srgb_encode(exact[o]) - color::srgb_encode(fast[o])).abs());
                            }
                        }
                    }
                }
            }
            assert!(worst < 2e-3, "{}: the tables stray by {worst} (an 8-bit level is 0.0039)", preset.name);
        }
    }

    #[test]
    fn tone_curves_reach_linear_documents_too() {
        let strong = Params { tone: Tone::LabHard, range: RANGE_STOPS, ..Params::default() };
        let lin = Converter::new(&Analysis::manual(BASE), &strong, Encoding::Linear, None).convert(scan(0.05, Encoding::Linear))[0];
        let srgb = Converter::new(&Analysis::manual(BASE), &strong, Encoding::Srgb, None).convert(scan(0.05, Encoding::Srgb))[0];
        assert!((color::srgb_encode(lin) - srgb).abs() < 2e-3, "{lin} vs {srgb}");
        assert!(lin < 0.05, "a dark tone drops under a hard curve: {lin}");
    }

    #[test]
    fn hostile_parameters_do_not_poison_the_output() {
        let p = Params {
            exposure: f32::NAN,
            brightness: f32::INFINITY,
            temp: -1e9,
            saturation: f32::NEG_INFINITY,
            presat: f32::NAN,
            whites: 1e9,
            ..Params::default()
        };
        let out = convert(&p, 0.5);
        assert!(out.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{out:?}");
        let c = Converter::new(&Analysis::manual([f32::NAN, 0.0, f32::INFINITY]), &Params::default(), Encoding::Srgb, Some([f32::NAN; 3]));
        let out = c.convert([f32::NAN, -1.0, 2.0]);
        assert!(out.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{out:?}");
    }

    #[test]
    fn a_neutral_pair_makes_both_greys_grey_on_the_paper_print_too() {
        // The print mixes the channels (tone and colour apart), so the pair's per-channel slopes
        // must still reach it: a shadow grey and a light grey both print grey.
        let gamma = [0.5, 0.6, 0.75];
        let neg = |s: f32| {
            let e = 1.0 + s * (libm::exp2f(RANGE_STOPS) - 1.0);
            [0, 1, 2].map(|ch| Encoding::Srgb.encode(film::transmittance_at(e, BASE[ch], gamma[ch])))
        };
        let a = Analysis::manual(BASE);
        let spread = |c: [f32; 3]| {
            let l = c.map(|v| libm::log2f(v.max(1e-3)));
            (l[0] - l[1]).abs().max((l[1] - l[2]).abs()).max((l[0] - l[2]).abs())
        };
        let p = Params { tone: Tone::Paper, ..Params::default() };
        let (light, dark) = (neg(0.5), neg(0.05));
        let one = Converter::new(&a, &p, Encoding::Srgb, Some(light));
        let pair = Converter::with_neutral_pair(&a, &p, Encoding::Srgb, light, dark);
        assert!(spread(one.convert(dark)) > 0.2, "one spot leaves the shadow cast: {:?}", one.convert(dark));
        for s in [0.05, 0.15, 0.5] {
            assert!(spread(pair.convert(neg(s))) < 0.08, "{s}: {:?}", pair.convert(neg(s)));
        }
    }

    #[test]
    fn picked_greys_and_monochrome_print_grey_highlights_on_a_roll() {
        let a = Analysis::manual(BASE);
        let cast = [1.0, 0.93, 0.8];
        let scan_of = |s: f32, cast: [f32; 3]| [0, 1, 2].map(|ch| Encoding::Srgb.encode(negative(s * cast[ch], ch)));
        let spread = |c: [f32; 3]| c.iter().fold(0.0f32, |m, v| m.max(*v)) - c.iter().fold(1.0f32, |m, v| m.min(*v));
        // a roll's frame: a metered key, and the roll's grade
        let key = Some(scan_of(0.18, cast));
        let p = Params { tone: Tone::Paper, key, grade: key, ..neutral() };
        let (light, dark) = (scan_of(0.85, cast), scan_of(0.05, cast));
        let one = Converter::new(&a, &p, Encoding::Srgb, Some(light));
        assert!(spread(one.convert(light)) < 2e-3, "one spot: {:?}", one.convert(light));
        let pair = Converter::with_neutral_pair(&a, &p, Encoding::Srgb, light, dark);
        for spot in [light, dark] {
            assert!(spread(pair.convert(spot)) < 5e-3, "a pair: {:?}", pair.convert(spot));
        }
        let mono = Converter::new(&a, &Params { monochrome: true, ..p }, Encoding::Srgb, None);
        assert!(spread(mono.convert(light)) < 1e-5, "monochrome: {:?}", mono.convert(light));
    }

    #[test]
    fn a_neutral_pair_makes_a_light_and_a_dark_grey_both_grey() {
        // A scan whose channels run at unequal slopes the levels do not know about (the base
        // alone gives them): one neutral sample balances its own tone and leaves the other cast.
        let gamma = [0.5, 0.6, 0.75];
        let neg = |s: f32| {
            let e = 1.0 + s * (libm::exp2f(RANGE_STOPS) - 1.0);
            [0, 1, 2].map(|ch| Encoding::Srgb.encode(film::transmittance_at(e, BASE[ch], gamma[ch])))
        };
        let a = Analysis::manual(BASE);
        let spread = |c: [f32; 3]| {
            let l = c.map(|v| libm::log2f(v.max(1e-4)));
            (l[0] - l[1]).abs().max((l[1] - l[2]).abs()).max((l[0] - l[2]).abs())
        };
        let (light, dark) = (neg(0.5), neg(0.03));
        let one = Converter::new(&a, &neutral(), Encoding::Srgb, Some(light));
        let pair = Converter::with_neutral_pair(&a, &neutral(), Encoding::Srgb, light, dark);
        let (o1, p1, o2, p2) = (one.convert(light), pair.convert(light), one.convert(dark), pair.convert(dark));
        std::eprintln!("light grey: one spot {o1:?}, pair {p1:?}; dark grey: one spot {o2:?}, pair {p2:?}");
        assert!(spread(o1) < 0.05 && spread(p1) < 0.05, "both balance the light sample");
        assert!(spread(o2) > 0.3, "one spot leaves the dark grey cast: {o2:?}");
        assert!(spread(p2) < 0.05, "the pair makes it grey too: {p2:?}");
        // And a grey between them comes out grey as well.
        assert!(spread(pair.convert(neg(0.15))) < 0.1, "{:?}", pair.convert(neg(0.15)));
        // The same pair twice (no tonal difference) falls back to the single spot.
        let same = Converter::with_neutral_pair(&a, &neutral(), Encoding::Srgb, light, light);
        assert!(spread(same.convert(light)) < 0.05);
        let mut t = std::boxed::Box::new(Tables::blank());
        pair.tables(&mut t);
        let (exact, fast) = (pair.convert(neg(0.15)), pair.convert_with(&t, neg(0.15)));
        assert!(exact.iter().zip(fast).all(|(x, y)| (x - y).abs() < 1e-3), "{exact:?} vs {fast:?}");
    }
}
