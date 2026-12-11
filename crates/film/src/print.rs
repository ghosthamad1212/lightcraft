//! Print density: the positive the way colour paper renders the negative.
//!
//! In an optical print the paper is exposed through the negative, so the log exposure each paper
//! layer receives falls in a straight line with the negative's density in that channel; the
//! paper's own characteristic curve (a toe, a steep straight part, a shoulder up to its maximum
//! density) turns it into print density, and the print is seen as reflectance `10^−density`.
//! That curve is where a film's intended contrast and colour come from: the negative is made to
//! be printed, not looked at.
//!
//! The levelled positive of the converter ([`crate::Converter`]) is already a straight line in
//! density: its log is the negative's density between the black and white points, scaled per
//! channel, which is the printer's filtration. [`Paper`] applies the paper's curve to it, per
//! channel, in linear light. Its numbers describe a generic chromogenic paper (a maximum density
//! a little over 2 above the paper white, a straight-part contrast near 3), not any product.

/// A paper's characteristic curve, as print density over the paper white against the log10 of
/// the levelled positive (1 = the white point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    /// Density range between the paper white and its deepest black.
    pub range: f32,
    /// Steepness of the curve against log10 of the positive: density per decade at the middle
    /// is `range · contrast / 4`.
    pub contrast: f32,
    /// log10 of the positive the curve is centred on.
    pub centre: f32,
    /// Reflectance at the white and black points, for normalising to 0..1.
    white: f32,
    black: f32,
}

impl Paper {
    pub fn new(range: f32, contrast: f32, centre: f32) -> Self {
        let mut p = Self { range, contrast, centre, white: 1.0, black: 0.0 };
        p.white = p.raw(1.0);
        p.black = libm::powf(10.0, -range);
        p
    }

    /// A generic glossy colour paper.
    pub fn standard() -> Self {
        Self::new(2.6, 1.0, 0.14)
    }

    /// Print reflectance (before normalising) of a levelled positive `x`.
    fn raw(&self, x: f32) -> f32 {
        let l = libm::log10f(x.max(1e-6));
        let density = self.range / (1.0 + libm::expf(self.contrast * core::f32::consts::LN_10 * (l - self.centre)));
        libm::powf(10.0, -density)
    }

    /// The print of a levelled linear positive `x` (0..1), as linear light 0..1: the paper white
    /// is 1, its deepest black 0.
    pub fn apply(&self, x: f32) -> f32 {
        if !x.is_finite() || x <= 0.0 {
            return 0.0;
        }
        ((self.raw(x.min(1.0)) - self.black) / (self.white - self.black)).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_print_runs_from_black_to_white_and_is_steeper_than_the_negative_in_the_middle() {
        let p = Paper::standard();
        assert_eq!(p.apply(0.0), 0.0);
        assert!((p.apply(1.0) - 1.0).abs() < 1e-5);
        let mut last = 0.0;
        for i in 1..=100 {
            let y = p.apply(i as f32 / 100.0);
            assert!(y >= last, "monotonic");
            last = y;
        }
        // in the middle the print separates tones more than the positive does (a print's contrast)
        let (a, b) = (0.15f32, 0.3f32);
        let slope = libm::log10f(p.apply(b) / p.apply(a)) / libm::log10f(b / a);
        assert!(slope > 1.2, "{slope}");
        assert_eq!(p.apply(f32::NAN), 0.0);
    }
}
