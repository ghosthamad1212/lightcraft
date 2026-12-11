//! Channel crosstalk: how much of each dye layer a scan's red, green and blue channels see.
//!
//! A colour negative holds three dye images (cyan, magenta, yellow), each meant to be read by one
//! channel. A digitising setup reads them through its light and its sensor, and the two overlap
//! the dyes' absorption bands differently: a narrow-band red, green and blue light sees each dye
//! almost alone; a broad white light read by a camera's colour filters lets each channel see some
//! of its neighbours' dyes too. In density (log transmittance) the overlap is close to linear
//! (Hunt, *The Reproduction of Colour*, 6th ed., ch. 15; Giorgianni and Madden, *Digital Colour
//! Management*, 2nd ed., ch. 8 on scanner densities against printing densities): the densities a
//! channel reads are a mix `D_scan = A · D_dye` of the three dye densities, with ones on the
//! diagonal of `A`. Its inverse takes the mix back out, which shows as cleaner, better separated
//! colour in the positive, the thing that otherwise only a higher pre-saturation hides.
//!
//! The densities are taken relative to the film base, so the base itself (zero density on every
//! channel) never moves and the mask removal is unaffected.
//!
//! The light matrices below are this project's own, provisional estimates of the size of the
//! overlap of a broad white light read by a camera, and of a film scanner's light, not fits to
//! measured spectra: a strength slider scales them, and a measured matrix for a known setup is
//! the open item (docs/film-workflow.md).

use crate::{film::MIN_TRANSMITTANCE, finite};

/// What lit and read the negative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Light {
    /// No correction: the scan is used as it is.
    #[default]
    None,
    /// Narrow-band red, green and blue light: the channels see their own dyes; no correction.
    Narrowband,
    /// A broad (high-CRI) white light read by a camera: the most overlap.
    White,
    /// A dedicated film scanner: its light and sensor overlap less than a camera's.
    Scanner,
}

impl Light {
    pub const ALL: [(Light, &'static str); 4] =
        [(Light::None, "none"), (Light::Narrowband, "narrowband"), (Light::White, "white"), (Light::Scanner, "scanner")];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, name)| *name == s).map(|(t, _)| *t)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _)| *t == self).map_or("none", |(_, name)| name)
    }

    /// The overlap `A`: row = scan channel (red, green, blue), column = the dye that channel is
    /// meant to read (cyan, magenta, yellow). Ones on the diagonal.
    pub fn overlap(self) -> [[f32; 3]; 3] {
        match self {
            Self::None | Self::Narrowband => IDENTITY,
            // The magenta dye's blue absorption and the green filter's reach into both
            // neighbours dominate; red sees little of the yellow dye.
            Self::White => [[1.0, 0.10, 0.02], [0.08, 1.0, 0.12], [0.03, 0.18, 1.0]],
            Self::Scanner => [[1.0, 0.05, 0.01], [0.04, 1.0, 0.06], [0.015, 0.09, 1.0]],
        }
    }
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The correction of one conversion: the inverse of a light's overlap at a strength, applied to
/// densities relative to the film base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unmix {
    /// `A⁻¹`, rows sum to roughly 1 so a neutral density stays near neutral.
    matrix: [[f32; 3]; 3],
    /// The film base (linear), zero density.
    base: [f32; 3],
    pub is_identity: bool,
}

impl Unmix {
    /// The correction for `light` at `strength` (0..1 of its overlap) relative to `base`.
    pub fn new(light: Light, strength: f32, base: [f32; 3]) -> Self {
        let k = finite(strength, 1.0).clamp(0.0, 2.0);
        let a = light.overlap();
        let mut scaled = IDENTITY;
        for (r, row) in scaled.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                if r != c {
                    *v = a[r][c] * k;
                }
            }
        }
        let matrix = invert(scaled).unwrap_or(IDENTITY);
        let base = base.map(|b| if b.is_finite() { b.max(MIN_TRANSMITTANCE) } else { MIN_TRANSMITTANCE });
        Self { matrix, base, is_identity: matrix == IDENTITY }
    }

    pub fn identity() -> Self {
        Self { matrix: IDENTITY, base: [1.0; 3], is_identity: true }
    }

    /// The overlap itself at the same strength (what a scan through this light does to clean dye
    /// densities): for synthesising test negatives and checking the round trip.
    pub fn mix(light: Light, strength: f32, base: [f32; 3]) -> Self {
        let mut u = Self::new(light, strength, base);
        u.matrix = invert(u.matrix).unwrap_or(IDENTITY);
        u
    }

    /// A linear scan sample with the overlap taken out, linear, 0..1.
    pub fn apply(&self, t: [f32; 3]) -> [f32; 3] {
        if self.is_identity {
            return t;
        }
        let mut d = [0.0f32; 3];
        for ch in 0..3 {
            let v = if t[ch].is_finite() { t[ch].clamp(MIN_TRANSMITTANCE, 1.0) } else { self.base[ch] };
            d[ch] = libm::log2f(self.base[ch] / v);
        }
        let m = &self.matrix;
        let mut out = [0.0f32; 3];
        for ch in 0..3 {
            let dc = m[ch][0] * d[0] + m[ch][1] * d[1] + m[ch][2] * d[2];
            out[ch] = (self.base[ch] * libm::exp2f(-dc)).clamp(MIN_TRANSMITTANCE, 1.0);
        }
        out
    }
}

/// The inverse of a 3 × 3 matrix (`None` when it is singular).
pub fn invert(m: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let m = m.map(|r| r.map(f64::from));
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    let c = |a: usize, b: usize, x: usize, y: usize| m[a][b] * m[x][y] - m[a][y] * m[x][b];
    let inv = [
        [c(1, 1, 2, 2), -c(0, 1, 2, 2), c(0, 1, 1, 2)],
        [-c(1, 0, 2, 2), c(0, 0, 2, 2), -c(0, 0, 1, 2)],
        [c(1, 0, 2, 1), -c(0, 0, 2, 1), c(0, 0, 1, 1)],
    ];
    Some(inv.map(|r| r.map(|v| (v / det) as f32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];

    #[test]
    fn names_round_trip_and_clean_lights_change_nothing() {
        for (l, name) in Light::ALL {
            assert_eq!(Light::parse(name), Some(l));
            assert_eq!(l.name(), name);
        }
        assert!(Unmix::new(Light::None, 1.0, BASE).is_identity);
        assert!(Unmix::new(Light::Narrowband, 1.0, BASE).is_identity);
        assert!(Unmix::new(Light::White, 0.0, BASE).is_identity);
        assert_eq!(Unmix::identity().apply([0.3, 0.2, 0.1]), [0.3, 0.2, 0.1]);
    }

    #[test]
    fn unmixing_undoes_the_overlap_and_keeps_the_base() {
        for light in [Light::White, Light::Scanner] {
            let (mix, unmix) = (Unmix::mix(light, 1.0, BASE), Unmix::new(light, 1.0, BASE));
            let base = unmix.apply(BASE);
            assert!(base.iter().zip(BASE).all(|(a, b)| (a - b).abs() < 1e-5), "{base:?}");
            // A dye image in the cyan layer alone: the mix leaks it into green and blue.
            let clean = [BASE[0] * 0.1, BASE[1], BASE[2]];
            let mixed = mix.apply(clean);
            assert!(mixed[1] < BASE[1] * 0.98 && mixed[2] < BASE[2] * 0.99, "{light:?}: {mixed:?}");
            let back = unmix.apply(mixed);
            for ch in 0..3 {
                assert!((back[ch] - clean[ch]).abs() / clean[ch] < 1e-3, "{light:?}: {back:?} vs {clean:?}");
            }
        }
        assert!(invert([[1.0, 2.0, 3.0], [2.0, 4.0, 6.0], [0.0, 0.0, 1.0]]).is_none());
        let out = Unmix::new(Light::White, f32::NAN, [f32::NAN; 3]).apply([f32::NAN, -1.0, 2.0]);
        assert!(out.iter().all(|v| v.is_finite()), "{out:?}");
    }
}
