//! The film colour engine: a linear scan of a colour negative to a positive in the working space
//! (linear Rec.2020, D65), in documented stages with stated units and colour spaces.
//!
//! The design (`docs/film-color-engine.md`) combines two public models. From the DNG
//! specification's camera profiles (chapter 6) it takes the split of colour into a forward
//! matrix with the white held exact, two calibrations blended in inverse colour temperature, a
//! hue/saturation table and a tone curve, all on linear data in a wide-gamut space. From the
//! public guides of negative-conversion tools it takes the scan source (camera or scanner), the
//! film base, the border buffer, density inversion, per-channel normalisation, pre-saturation,
//! colour models per stock, tone profiles and roll-wide analysis. The film is treated as a
//! camera whose sensor is the emulsion: once the negative is turned back into each layer's
//! scene exposure, it is profiled the way a digital sensor is.
//!
//! # Stages
//!
//! | # | Stage | Units after it |
//! |---|---|---|
//! | 0 | [`ScanSource`] decode | linear scan RGB (camera-native, white balanced on the bare light) |
//! | 1 | base division | transmittance relative to the film base (base = 1) |
//! | 2 | density | integral density above base, `−log10 t` |
//! | 3 | dye unmix ([`FilmProfile::unmix`]) | analytic (per-dye) density |
//! | 4 | characteristic curve inverse ([`curve`]) | log10 exposure of each layer |
//! | 5 | balance, stretch and exposure ([`Settings`]) | log10 scene exposure, mid-grey at `log10 0.18` |
//! | 6 | pre-saturation | same, spread around the pixel's own mean |
//! | 7 | `10^y` | scene-linear film RGB, mid-grey 0.18 |
//! | 8 | film forward matrix ([`FilmProfile::forward_for`]) | XYZ D50, `(1,1,1)` at the D50 white |
//! | 9 | to the working space | linear Rec.2020 D65 |
//! | 10 | film look table ([`LookTable`]) | same |
//! | 11 | [`Tone`] | scene-referred (default) or display-referred linear |
//!
//! Stages 0 to 4 are [`Front`]; all twelve compile into [`Compiled`], a flat set of numbers a
//! GPU shader ([`shader::WGSL`]) can take as uniforms. Measuring ([`analysis`]) runs once per
//! frame or roll and is stored with the edit; rendering never measures.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod analysis;
pub mod calibrate;
pub mod curve;
pub mod look;
pub mod metrics;
pub mod pipeline;
pub mod profile;
pub mod shader;
pub mod source;
pub mod tone;

pub use analysis::{Balance, FrameStats, MeasureOptions, RollAnalysis};
pub use look::LookTable;
pub use pipeline::{Compiled, Front, Settings};
pub use profile::{Calibration, FilmProfile};
pub use source::{ScanSource, Transfer};
pub use tone::Tone;

/// Scene mid-grey in linear exposure: where stage 5 puts a frame's typical tone.
pub const MID_GREY: f32 = 0.18;

/// Lowest transmittance relative to the base the density stage reads (a density of 5).
pub const MIN_TRANSMITTANCE: f32 = 1e-5;

/// A 3×3 matrix in `f32`, row-major: what the compiled pipeline and the shader use.
pub type M3 = [[f32; 3]; 3];

pub(crate) fn mul3(m: &M3, v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

pub(crate) fn exp10(x: f32) -> f32 {
    libm::exp10f(x)
}
