//! Stage 11: tone. Off by default, so the engine's own tone tools work on scene-linear values.
//!
//! [`Tone::Print`] is a print-like rendition: `d = v^c / (v^c + k^c)`, which runs from 0 at
//! black to 1 at infinite exposure, puts scene mid-grey at `mid`, and has a log–log slope at
//! mid-grey of `c·(1 − mid)`. It is applied to the largest and smallest channel; the middle
//! channel keeps its place between them, so the hue of every pixel stays where it was and greys
//! stay grey.

use crate::MID_GREY;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    /// No tone curve: scene-referred output, mid-grey 0.18.
    SceneLinear,
    /// A print curve, display-referred output in 0..1 (linear light).
    Print {
        /// Steepness, 0.5 to 4.
        contrast: f32,
        /// Display value of scene mid-grey, linear (0.18 renders it as scene grey).
        mid: f32,
    },
}

impl Tone {
    /// The default print rendition.
    pub const PRINT: Tone = Tone::Print { contrast: 1.5, mid: MID_GREY };

    /// Compiled parameters: (kind, contrast, k). Kind 0 is scene-linear, 1 the print curve.
    pub fn params(self) -> (u32, f32, f32) {
        match self {
            Tone::SceneLinear => (0, 1.0, 1.0),
            Tone::Print { contrast, mid } => {
                let c = contrast.clamp(0.5, 4.0);
                let m = mid.clamp(0.01, 0.9);
                (1, c, MID_GREY * libm::powf((1.0 - m) / m, 1.0 / c))
            }
        }
    }
}

/// The print curve on one value.
pub fn print_curve(v: f32, c: f32, k: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    // v^c / (v^c + k^c) = 1 / (1 + (k/v)^c)
    1.0 / (1.0 + libm::powf(k / v, c))
}

/// Apply a compiled tone (see [`Tone::params`]) to linear RGB, keeping each pixel's hue.
pub fn apply(kind: u32, c: f32, k: f32, rgb: [f32; 3]) -> [f32; 3] {
    if kind == 0 {
        return rgb;
    }
    let p = rgb.map(|v| v.max(0.0));
    let max = p[0].max(p[1]).max(p[2]);
    let min = p[0].min(p[1]).min(p[2]);
    let (tmax, tmin) = (print_curve(max, c, k), print_curve(min, c, k));
    if max - min <= 1e-12 {
        return [tmax; 3];
    }
    p.map(|v| tmin + (tmax - tmin) * (v - min) / (max - min))
}
