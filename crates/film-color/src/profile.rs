//! A film profile: what is fixed for a stock, as a camera profile is fixed for a sensor.
//!
//! - **Characteristic curves** (stage 4): density per log10 exposure of each layer and the
//!   width of the toe.
//! - **Dye unmix** (stage 3): each scan channel sees mostly one dye but some of the others too;
//!   dye densities add (Beer–Lambert), so a 3×3 on density separates them.
//! - **Forward matrices** (stage 8): scene-linear film RGB to XYZ D50 with `(1,1,1)` held at the
//!   D50 white, so greys stay grey. Up to two, each for the colour temperature of the light the
//!   *scene* was lit by (film renders a tungsten scene differently from a daylight one), blended
//!   linearly in inverse temperature as the DNG specification does for camera profiles.
//! - **Look table** (stage 10), optional.
//!
//! [`FilmProfile::generic_negative`] is a starting point with textbook numbers, not a measured
//! stock. Real profiles come from [`crate::calibrate`] and a chart shot on the stock.

use lightcraft_color::{Mat3, REC2020, Xy, bradford};

use crate::look::LookTable;

/// XYZ of the D50 white (Y = 1): where a forward matrix sends `(1,1,1)`.
pub fn d50_white() -> [f64; 3] {
    lightcraft_color::D50.to_xyz()
}

/// One calibration of a forward matrix, for a scene lit at `kelvin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub kelvin: f64,
    /// Scene-linear film RGB (balanced, mid-grey 0.18) → XYZ D50.
    pub forward: Mat3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FilmProfile {
    pub name: String,
    /// Density per log10 exposure of the red-, green- and blue-recording layers.
    pub gamma: [f32; 3],
    /// Width of the toe in log10 exposure (0: a straight line).
    pub toe: f32,
    /// Integral (scan) density → analytic (per-dye) density.
    pub unmix: Mat3,
    /// One or two forward-matrix calibrations.
    pub calibrations: Vec<Calibration>,
    pub look: Option<LookTable>,
}

impl FilmProfile {
    /// A generic colour negative: layer gammas of 0.6, a toe of 0.2 log10, no unmixing, and film
    /// RGB read as Rec.2020 primaries adapted to D50 for both daylight and tungsten scenes.
    pub fn generic_negative() -> Self {
        Self {
            name: "Generic colour negative".into(),
            gamma: [0.6; 3],
            toe: 0.2,
            unmix: Mat3::IDENTITY,
            calibrations: vec![Calibration { kelvin: 5500.0, forward: rec2020_forward() }],
            look: None,
        }
    }

    /// The forward matrix for a scene lit at `kelvin`: one calibration as it is; two blended by
    /// inverse colour temperature, held at the nearer one outside their range.
    pub fn forward_for(&self, kelvin: f64) -> Mat3 {
        match self.calibrations.as_slice() {
            [] => rec2020_forward(),
            [one] => one.forward,
            [a, b, ..] => {
                let (lo, hi) = if a.kelvin <= b.kelvin { (a, b) } else { (b, a) };
                let inv = |k: f64| 1.0 / k.max(1.0);
                let span = inv(lo.kelvin) - inv(hi.kelvin);
                let w = if span.abs() < 1e-12 { 0.5 } else { ((inv(kelvin) - inv(hi.kelvin)) / span).clamp(0.0, 1.0) };
                let mut m = [[0.0; 3]; 3];
                for (r, row) in m.iter_mut().enumerate() {
                    for (c, v) in row.iter_mut().enumerate() {
                        *v = w * lo.forward.0[r][c] + (1.0 - w) * hi.forward.0[r][c];
                    }
                }
                Mat3(m)
            }
        }
    }
}

/// Film RGB as Rec.2020 primaries, adapted from D65 to D50: `(1,1,1)` lands on the D50 white.
pub fn rec2020_forward() -> Mat3 {
    bradford(REC2020.white, lightcraft_color::D50).mul(&REC2020.to_xyz())
}

/// XYZ D50 → linear working space (Rec.2020, D65).
pub fn xyz_d50_to_working() -> Mat3 {
    let d65: Xy = REC2020.white;
    REC2020.from_xyz().mul(&bradford(lightcraft_color::D50, d65))
}
