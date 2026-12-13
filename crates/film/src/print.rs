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
//! maximum about 2.2 above it on a glossy surface and less on a lustre one, a mid-tone slope of 2
//! per decade of exposure), not any product.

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
            Self::Glossy => 2.25,
            Self::Lustre => 1.9,
        }
    }
}
/// Print density per decade of paper exposure at the middle of the curve.
const SLOPE: f32 = 2.0;
/// The print density a metered key prints at: about 12% of paper white. A frame's mean density
/// is a mean of logs, so it sits below the 18% of an arithmetic mean; printing it at 18% leaves
/// ordinary frames too light.
const GREY: f32 = 1.15;
/// Paper exposure (log10, relative to the curve's centre) the film base must reach at least: the
/// deepest shadows print near the paper's black, not as a grey.
const X_BLACK: f32 = 0.55;
/// Paper exposure the frame's white point must reach at most: highlights reach paper white.
const X_WHITE: f32 = -0.75;
/// The most gain the channels' differences from their mean get, per unit of levelled density:
/// a little more than a normally exposed frame's neutral gets. Up to it the colour follows the
/// neutral, as on paper of one contrast; a thin frame printed harder keeps this, so it does not
/// print more saturated.
const COLOUR_MAX: f32 = 1.6;
/// Bounds on the neutral's gamma (print reflectance against scene light, at the nominal film
/// gamma) in the mid-tones. A thin frame's subject lies in the film's toe, where the film's own
/// gamma is far below nominal, so the upper bound is high.
const GAMMA: (f32, f32) = (1.5, 3.5);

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
    /// Gain on the channels' differences from their mean.
    colour: f32,
    x_mid: f32,
    dmax: f32,
}

impl Print {
    /// A print whose key (levelled density, 0..1 between the black and white points) prints as a
    /// mid-tone. `stops` is the levels' display range, `scene` the scene's stops between the
    /// black and white points. The contrast is the least that takes the black point into the
    /// paper's black and the white point into paper white, within bounds on the print's gamma.
    ///
    /// `grade` is the key the contrast is chosen for: on a roll the roll's, so every frame prints
    /// on one paper grade and only its exposure follows its own `key`.
    pub fn new(key: f32, grade: f32, stops: f32, scene: f32, surface: Surface) -> Self {
        let dmax = surface.dmax();
        let stops = if stops.is_finite() { stops.clamp(1.0, 10.0) } else { crate::DISPLAY_STOPS };
        let scene = if scene.is_finite() { scene.clamp(2.0, 16.0) } else { crate::RANGE_STOPS };
        let key = if key.is_finite() { key.clamp(0.05, 0.95) } else { 0.4 };
        let grade = if grade.is_finite() { grade.clamp(0.05, 0.95) } else { key };
        let x_mid = x_grey(dmax);
        // paper exposure per unit of levelled density that gives a print gamma `g`: one unit is
        // `scene` stops, and the paper turns exposure into density at SLOPE
        let per_gamma = core::f32::consts::LOG10_2 * scene / SLOPE;
        let contrast = ((X_BLACK - x_mid) / grade).max((x_mid - X_WHITE) / (1.0 - grade)).clamp(GAMMA.0 * per_gamma, GAMMA.1 * per_gamma);
        Self { stops, span: libm::exp2f(stops) - 1.0, key, contrast, colour: contrast.min(COLOUR_MAX), x_mid, dmax }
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
        let u = q.map(|v| self.density(v));
        let m = (u[0] + u[1] + u[2]) / 3.0;
        u.map(|d| {
            let x = self.x_mid - self.contrast * (m - self.key) - self.colour * (d - m);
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
    fn the_key_prints_as_a_mid_grey_whatever_its_density() {
        // a thin frame (key near the black point) and a dense one both print their key mid-grey
        for key in [0.1f32, 0.3, 0.6, 0.85] {
            let p = Print::new(key, key, 3.0, 7.0, Surface::Glossy);
            let q = (libm::exp2f(key * 3.0) - 1.0) / 7.0;
            let y = p.apply([q; 3])[1];
            assert!(y > 0.08 && y < 0.2, "{key}: {y}");
        }
    }

    #[test]
    fn grey_stays_grey_and_tones_run_from_paper_black_into_white_without_a_clip() {
        let p = Print::new(0.3, 0.3, 3.0, 7.0, Surface::Glossy);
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
    fn a_dark_frame_printed_harder_is_not_printed_more_saturated() {
        // the same colour difference around each frame's key: the thin frame needs more contrast
        let (thin, dense) = (Print::new(0.1, 0.1, 3.0, 7.0, Surface::Glossy), Print::new(0.2, 0.2, 3.0, 7.0, Surface::Glossy));
        assert!(thin.contrast > dense.contrast);
        let chroma = |p: &Print, key: f32| {
            let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
            let y = p.apply([q(key + 0.03), q(key), q(key - 0.03)]);
            (y[0] - y[2]) / lum(y)
        };
        let (a, b) = (chroma(&thin, 0.1), chroma(&dense, 0.2));
        assert!(a < 1.3 * b, "{a} {b}");
    }
}
