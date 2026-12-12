//! A synthetic negative: the engine's stages 0 to 4 run backwards, from each layer's log10
//! exposure to scan values, for a film with given gammas, toe, dye mixing and base.

use lightcraft_color::Mat3;
use lightcraft_film_color::{FilmProfile, Transfer, curve};

pub struct Film {
    pub gamma: [f32; 3],
    pub toe: f32,
    /// Analytic → integral density (the inverse of the profile's unmix).
    pub mix: Mat3,
    pub base: [f32; 3],
    pub transfer: Transfer,
}

impl Film {
    /// An orange-masked negative with unequal layer gammas and some dye side absorption.
    pub fn orange() -> Self {
        Self {
            gamma: [0.55, 0.62, 0.7],
            toe: 0.2,
            mix: Mat3([[1.0, 0.08, 0.02], [0.1, 1.0, 0.06], [0.03, 0.15, 1.0]]),
            base: [0.82, 0.46, 0.24],
            transfer: Transfer::Linear,
        }
    }

    /// The profile that inverts this film exactly.
    pub fn profile(&self) -> FilmProfile {
        FilmProfile { gamma: self.gamma, toe: self.toe, unmix: self.mix.inverse().unwrap(), ..FilmProfile::generic_negative() }
    }

    /// Scan values of a pixel whose layers saw log10 exposures `x`.
    pub fn scan(&self, x: [f32; 3]) -> [f32; 3] {
        let a: [f64; 3] = core::array::from_fn(|c| curve::density(x[c], self.gamma[c], self.toe) as f64);
        let d = self.mix.apply(a);
        core::array::from_fn(|c| self.transfer.encode(self.base[c] * 10f32.powf(-d[c] as f32)))
    }

    /// Scan values of a scene colour in film RGB (linear, mid-grey 0.18), exposed so that
    /// mid-grey sits `above_toe` log10 above the toe.
    pub fn scan_rgb(&self, e: [f32; 3], above_toe: f32) -> [f32; 3] {
        self.scan(e.map(|v| (v / 0.18).max(1e-9).log10() + above_toe))
    }
}
