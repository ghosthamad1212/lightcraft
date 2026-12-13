//! Print density: the positive the way colour paper renders the negative.
//!
//! In an optical print the paper is exposed through the negative, so the log exposure each paper
//! layer receives falls in a straight line with the negative's density in that channel; the
//! paper's own characteristic curve (a toe out of paper white, a straight part steepest in the
//! mid-tones, a shoulder into its maximum density) turns it into print density, and the print is
//! seen as reflectance `10^−(density − paper white)`. That curve is where a film's intended
//! contrast and colour come from: the negative is made to be printed, not looked at.
//!
//! [`Print`] works on the levelled positive of the converter ([`crate::Converter`]), whose log
//! is the negative's density between the black and white points, per channel (the printer's
//! filtration). Three things set it apart from levels and a tone curve:
//!
//! - **Exposure from the meter, not from the white point.** A printer reads the frame's
//!   centre-weighted mean density (the key, [`crate::Measurement::key`]) and exposes the paper
//!   so that it prints as a mid-tone. Highlights land where they fall and roll into paper white;
//!   a lamp does not set the brightness of a face.
//! - **No clip before the curve.** The paper's toe flattens highlights into white and its
//!   shoulder flattens shadows into its black, so channels converge at both ends on their own
//!   and the glow round a light keeps its gradient. Black is the paper's maximum density, not 0.
//! - **Tone and colour apart.** The neutral (the mean of the channels) gets the contrast that
//!   places the key and fills the paper; the channels' differences from it get a fixed gain, so
//!   a dark frame printed harder does not print more saturated. Paper contrast is fixed; it does
//!   not chase a frame's exposure.
//!
//! The curve is a generic chromogenic paper from textbook shapes (paper white density 0.08, a
//! maximum about 2.9 above it on a glossy surface and less on a lustre one, a mid-tone slope of
//! 2.2 per decade of exposure, a longer toe than shoulder), not any product's curve or table.
//!
//! On this fork the constants below (paper maximum, black and white exposures, the low key, the
//! colour gain and the highlight roll-off) were tuned by comparing whole-roll renders with the
//! repository owner's own scanner-software exports of the same frames, at the owner's request.
//! That is outside the clean-room standard (`standards/clean-room.md` §2.3), so this tuning must
//! not be proposed upstream until a decision there allows it.

/// Density of the paper white.
const DMIN: f32 = 0.08;

/// The paper's surface, which sets how deep its black goes: a glossy surface reflects little
/// stray light from its blacks, a lustre (pearl) surface scatters some, so its blacks are softer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Glossy,
    Lustre,
}

impl Surface {
    pub const ALL: [(Surface, &'static str); 2] = [(Surface::Glossy, "glossy"), (Surface::Lustre, "lustre")];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, name)| *name == s).map(|(t, _)| *t)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _)| *t == self).map_or("glossy", |(_, name)| name)
    }

    /// The paper's maximum density.
    fn dmax(self) -> f32 {
        match self {
            Self::Glossy => 3.0,
            Self::Lustre => 2.4,
        }
    }
}
/// Print density per decade of paper exposure at the middle of the curve.
const SLOPE: f32 = 2.2;
/// The print density a metered key prints at: about 10% of paper white. A frame's mean density
/// is a mean of logs, so it sits below the 18% of an arithmetic mean; printing it at 18% leaves
/// ordinary frames too light.
const GREY: f32 = 1.08;
/// Paper exposure (log10, relative to the curve's centre) the film base must reach at least: the
/// deepest shadows print near the paper's black, not as a grey.
const X_BLACK: f32 = 0.55;
/// Paper exposure the frame's white point must reach at most: highlights come close to paper
/// white, in the paper's toe, where lamps keep a little density and so their colour.
const X_WHITE: f32 = -1.1;
/// The thinnest key the meter places at the mid-tone, in levelled density. A thinner frame is a
/// dark scene (night, a dim room), not an underexposed day: a printer's correction is limited, so
/// it prints dark, with light only where the lamps are.
const LOW_KEY: f32 = 0.35;
/// The thinnest subject the print still places at the mid-tone, in levelled density: far below
/// [`LOW_KEY`], since a face found in the frame says the frame is a portrait, not a dark scene.
const SUBJECT_LOW: f32 = 0.05;
/// Levelled density over which the colour differences fade out toward the black point: the three
/// layers of a print converge into the paper's black, which is neutral.
const SHADOW: f32 = 0.03;
/// The most gain the channels' differences from their mean get, per unit of levelled density:
/// a little more than a normally exposed frame's neutral gets. Up to it the colour follows the
/// neutral, as on paper of one contrast; a thin frame printed harder keeps this, so it does not
/// print more saturated.
const COLOUR_MAX: f32 = 1.6;
/// Bounds on the neutral contrast, per unit of levelled density.
const CONTRAST: (f32, f32) = (1.0, 6.0);
/// The neutral's contrast above the key, as a share of its contrast below: highlights roll off
/// more gently than shadows deepen, as on paper whose toe is long, so lamps and bright walls keep
/// tone and colour instead of burning to white.
const HIGHLIGHTS: f32 = 0.4;

/// How the highlight contrast grows toward the white point: above 1 the tones just above the key
/// stay close to it and the white point is reached late, so bright walls and skin hold tone.
const SHOULDER: f32 = 1.6;
/// How much darker than mid-grey a key thinner than [`LOW_KEY`] prints, per unit it falls short:
/// night frames stay night.
const DARK_SCENE: f32 = 0.3;
/// Share of the colour gain lost between the key and the white point: highlights desaturate on
/// their way to paper white.
const HIGHLIGHT_COLOUR: f32 = 0.8;
/// Gain on the yellow–blue difference (the blue layer against the other two) relative to the
/// red–green one: a colour negative's blue layer spans more density than the others, so leaving
/// both at one gain over-saturates yellows and blues.
const YELLOW_BLUE: f32 = 0.7;
/// Yellow added per unit of red–green difference, on the warm and the cool side: the unwanted
/// absorptions of the dyes, which pull reds and oranges toward magenta and cyans toward blue
/// unless the print corrects them. Zero on a grey, so greys stay grey.
const CROSSTALK: (f32, f32) = (0.3, 0.0);

/// The channels after the dye-crosstalk correction, around their mean `m`: red–green kept,
/// yellow–blue scaled by [`YELLOW_BLUE`] and pushed toward yellow by [`CROSSTALK`].
fn crosstalk(u: [f32; 3], m: f32) -> [f32; 3] {
    let rg = u[0] - u[1];
    let yb = (u[0] + u[1]) / 2.0 - u[2];
    let yb = yb * YELLOW_BLUE + if rg > 0.0 { rg * CROSSTALK.0 } else { -rg * CROSSTALK.1 };
    [m + yb / 3.0 + rg / 2.0, m + yb / 3.0 - rg / 2.0, m - 2.0 * yb / 3.0]
}

/// The logistic's steepness that gives [`SLOPE`] at the centre on a paper of maximum `dmax`.
fn steepness(dmax: f32) -> f32 {
    4.0 * SLOPE / (dmax - DMIN)
}

/// Print density at paper exposure `x` (log10, relative to the curve's centre).
fn paper(x: f32, dmax: f32) -> f32 {
    DMIN + (dmax - DMIN) / (1.0 + libm::expf(-steepness(dmax) * x))
}

/// The paper exposure at which the curve gives [`GREY`].
fn x_grey(dmax: f32) -> f32 {
    let f = (GREY - DMIN) / (dmax - DMIN);
    libm::logf(f / (1.0 - f)) / steepness(dmax)
}

/// A print of one frame: where its key sits and how hard it is printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
    /// Levelled stops ([`Converter`](crate::Converter)'s display range) of the positive.
    stops: f32,
    /// `2^stops − 1`.
    span: f32,
    /// The key in levelled density (0 = the black point, 1 = the white point).
    key: f32,
    /// Neutral contrast: paper exposure per unit of levelled density.
    contrast: f32,
    /// Neutral contrast above the key.
    highlights: f32,
    /// Gain on the channels' differences from their mean.
    colour: f32,
    x_mid: f32,
    dmax: f32,
    /// Per-channel offset in levelled density: the printer's colour filtration.
    filtration: [f32; 3],
    /// Levelled density from the key to the white point (where the highlight contrast is set).
    top: f32,
}

impl Print {
    /// A print whose key (levelled density, 0..1 between the black and white points) prints as a
    /// mid-tone. `stops` is the levels' display range. The contrast is the least that takes the black point into the
    /// paper's black and the white point into paper white, within bounds.
    ///
    /// `grade` is the key the contrast is chosen for: on a roll the roll's, so every frame prints
    /// on one paper grade and only its exposure follows its own `key`.
    pub fn new(key: f32, grade: f32, shadow: f32, stops: f32, surface: Surface) -> Self {
        let dmax = surface.dmax();
        let stops = if stops.is_finite() { stops.clamp(1.0, 10.0) } else { crate::DISPLAY_STOPS };
        // A key thinner than LOW_KEY is a dark scene: it prints darker than mid-grey, more so the
        // thinner it is, instead of being lifted to it.
        let guard = |k: f32| if k < LOW_KEY { LOW_KEY + DARK_SCENE * (LOW_KEY - k) } else { k };
        let key = if key.is_finite() { guard(key).clamp(0.05, 0.95) } else { 0.4 };
        let grade = if grade.is_finite() { guard(grade).clamp(0.05, 0.95) } else { key };
        // the picture's deep shadows, below the key
        let shadow = if shadow.is_finite() { shadow.clamp(0.0, 0.5 * grade) } else { 0.0 };
        let x_mid = x_grey(dmax);
        let contrast = ((X_BLACK - x_mid) / (grade - shadow)).clamp(CONTRAST.0, CONTRAST.1);
        // the white point still reaches paper white, however gently the highlights roll off
        let highlights = (HIGHLIGHTS * contrast).max((x_mid - X_WHITE) / (1.0 - grade));
        Self {
            stops,
            span: libm::exp2f(stops) - 1.0,
            key,
            contrast,
            highlights,
            colour: contrast.min(COLOUR_MAX),
            x_mid,
            dmax,
            filtration: [0.0; 3],
            top: 1.0 - grade,
        }
    }

    /// The same print with a colour filtration: per channel, levelled density added before the
    /// paper (positive prints that channel lighter).
    pub fn filtered(self, filtration: [f32; 3]) -> Self {
        Self { filtration: filtration.map(|f| if f.is_finite() { f.clamp(-0.3, 0.3) } else { 0.0 }), ..self }
    }

    /// The same print with its exposure set on the subject (a face) at `key`, levelled density:
    /// the subject prints as the mid-tone, even when it is thinner than [`LOW_KEY`], as a printer
    /// corrects a portrait taken in the dark. A subject denser than the frame's key leaves the
    /// print as it is. The grade is raised where it must be for the
    /// picture's deep shadows (`shadow`, levelled density) still to reach the paper's black.
    pub fn subject(self, key: f32, shadow: f32) -> Self {
        if !key.is_finite() {
            return self;
        }
        let key = key.clamp(SUBJECT_LOW, 0.95);
        // only a subject thinner than the frame's key moves the print: a lit face in a bright
        // frame already prints well where the frame meters it
        if key >= self.key {
            return self;
        }
        let shadow = if shadow.is_finite() { shadow.clamp(0.0, 0.5 * key) } else { 0.0 };
        let contrast = self.contrast.max((X_BLACK - self.x_mid) / (key - shadow)).clamp(CONTRAST.0, CONTRAST.1);
        // the highlights keep the frame's own roll-off: lifting a dark subject must not burn the lamps
        let highlights = 0.5 * (self.x_mid - X_WHITE) / (1.0 - key);
        Self { key, contrast, highlights, ..self }
    }

    /// Levelled density (0 at the black point, 1 at the white point, more past it) of a levelled
    /// linear positive `q` (1 = the white point): the inverse of the levels' `(2^(u·stops) − 1) /
    /// (2^stops − 1)`.
    pub fn density(&self, q: f32) -> f32 {
        let q = if q.is_finite() { q.max(0.0) } else { 0.0 };
        libm::log2f(1.0 + q * self.span) / self.stops
    }

    /// The print of a levelled linear positive (per channel, 1 = the white point, unclipped) as
    /// linear reflectance, 1 = paper white.
    pub fn apply(&self, q: [f32; 3]) -> [f32; 3] {
        let u = [0, 1, 2].map(|ch| self.density(q[ch]) + self.filtration[ch]);
        let m = (u[0] + u[1] + u[2]) / 3.0;
        // colour fades into the paper's black and, partly, into its white
        let fade = (m / SHADOW).clamp(0.0, 1.0) * (1.0 - HIGHLIGHT_COLOUR * ((m - self.key) / self.top).clamp(0.0, 1.0));
        let colour = self.colour * fade;
        let u = crosstalk(u, m);
        u.map(|d| {
            let dm = m - self.key;
            let x = self.x_mid
                - if dm > 0.0 { self.highlights * libm::powf(dm / self.top, SHOULDER) * self.top } else { self.contrast * dm }
                - colour * (d - m);
            libm::powf(10.0, -(paper(x, self.dmax) - DMIN)).clamp(0.0, 1.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(v: [f32; 3]) -> f32 {
        v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722
    }

    #[test]
    fn the_key_prints_as_a_mid_grey_and_a_dark_scene_stays_dark() {
        let at = |key: f32| {
            let p = Print::new(key, key, 0.0, 3.0, Surface::Glossy);
            p.apply([(libm::exp2f(key * 3.0) - 1.0) / 7.0; 3])[1]
        };
        for key in [0.4f32, 0.6, 0.85] {
            assert!(at(key) > 0.08 && at(key) < 0.2, "{key}: {}", at(key));
        }
        // a night frame (its mean far below the middle of its range) is not lifted to mid-grey
        assert!(at(0.08) < 0.5 * at(0.4), "{} {}", at(0.08), at(0.4));
    }

    #[test]
    fn the_deepest_shadows_print_neutral_while_mid_tones_keep_their_colour() {
        let p = Print::new(0.4, 0.4, 0.0, 3.0, Surface::Glossy);
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let chroma = |u: f32| {
            let y = p.apply([q(u + 0.01), q(u), q(u - 0.01)]);
            (y[0] - y[2]) / lum(y)
        };
        // the three layers converge into the paper's black, close to the base
        assert!(chroma(0.01) < 0.5 * chroma(0.4), "{} {}", chroma(0.01), chroma(0.4));
    }

    #[test]
    fn grey_stays_grey_and_tones_run_from_paper_black_into_white_without_a_clip() {
        let p = Print::new(0.3, 0.3, 0.0, 3.0, Surface::Glossy);
        let mut last = -1.0;
        let mut steps = Vec::new();
        for i in 0..=60 {
            // a ramp past the white point (lamps, their glow)
            let u = i as f32 / 40.0;
            let q = (libm::exp2f(u * 3.0) - 1.0) / 7.0;
            let y = p.apply([q; 3]);
            assert!((y[0] - y[1]).abs() < 1e-6 && (y[1] - y[2]).abs() < 1e-6, "grey");
            assert!(y[1] >= last, "monotonic");
            steps.push(y[1] - last.max(0.0));
            last = y[1];
        }
        // the base prints near the paper's black, but not at 0: paper has a maximum density
        let black = p.apply([0.0; 3])[1];
        assert!(black > 0.0 && black < 0.03, "{black}");
        // past the white point the print still rises (no hard clip) and stays under paper white
        let at_white = p.apply([1.0; 3])[1];
        let past = p.apply([3.0; 3])[1];
        assert!(past > at_white && past <= 1.0, "{at_white} {past}");
        // steepest in the mid-tones, flat at both ends
        let mid = steps[10..30].iter().cloned().fold(0.0, f32::max);
        assert!(mid > 4.0 * steps[1] && mid > 4.0 * steps[59], "{steps:?}");
    }

    #[test]
    fn a_picture_whose_shadows_sit_above_the_base_still_prints_them_near_black() {
        // a hazy frame: nothing in it is as thin as the base, its darkest 2% at 0.2
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let (plain, anchored) = (Print::new(0.5, 0.5, 0.0, 3.0, Surface::Glossy), Print::new(0.5, 0.5, 0.2, 3.0, Surface::Glossy));
        let (a, b) = (plain.apply([q(0.2); 3])[1], anchored.apply([q(0.2); 3])[1]);
        assert!(b < 0.5 * a, "{a} {b}");
        // the key still prints as the same mid-grey
        assert!((plain.apply([q(0.5); 3])[1] - anchored.apply([q(0.5); 3])[1]).abs() < 1e-6);
    }

    #[test]
    fn a_dark_frame_printed_harder_is_not_printed_more_saturated() {
        // the same colour difference around each frame's key: the thin frame needs more contrast
        let (thin, dense) = (Print::new(0.36, 0.36, 0.0, 3.0, Surface::Glossy), Print::new(0.4, 0.4, 0.0, 3.0, Surface::Glossy));
        assert!(thin.contrast > dense.contrast);
        let chroma = |p: &Print, key: f32| {
            let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
            let y = p.apply([q(key + 0.03), q(key), q(key - 0.03)]);
            (y[0] - y[2]) / lum(y)
        };
        let (a, b) = (chroma(&thin, 0.36), chroma(&dense, 0.4));
        assert!(a < 1.3 * b, "{a} {b}");
    }
}
