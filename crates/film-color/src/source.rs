//! Stage 0: what the scan values mean, and turning them into linear light.
//!
//! A camera scan arrives from the raw developer as linear camera RGB, white balanced on the bare
//! backlight, with no colour matrix, look table or tone curve (those are made for reflective
//! scenes and bend transmittance in ways the density maths cannot undo). A scanner hands over a
//! file whose values usually carry a transfer curve; it is undone here.

/// The transfer curve of the values a scan file holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transfer {
    /// Already linear.
    Linear,
    /// The sRGB curve (IEC 61966-2-1).
    Srgb,
    /// A pure power curve: linear = value^gamma (for example 1.8 or 2.2).
    Gamma(f32),
}

impl Transfer {
    /// Linear light of one encoded value. Negative values pass through as negative linear
    /// values (they stay below the base and read as maximum density).
    pub fn decode(self, v: f32) -> f32 {
        match self {
            Transfer::Linear => v,
            Transfer::Srgb => {
                let a = v.abs();
                let l = if a <= 0.04045 { a / 12.92 } else { libm::powf((a + 0.055) / 1.055, 2.4) };
                l.copysign(v)
            }
            Transfer::Gamma(g) => libm::powf(v.abs(), g.max(0.1)).copysign(v),
        }
    }

    /// The encoded value of linear light: the inverse of [`Transfer::decode`].
    pub fn encode(self, l: f32) -> f32 {
        match self {
            Transfer::Linear => l,
            Transfer::Srgb => {
                let a = l.abs();
                let v = if a <= 0.0031308 { a * 12.92 } else { 1.055 * libm::powf(a, 1.0 / 2.4) - 0.055 };
                v.copysign(l)
            }
            Transfer::Gamma(g) => libm::powf(l.abs(), 1.0 / g.max(0.1)).copysign(l),
        }
    }

    /// Shader code: 0 linear, 1 sRGB, 2 power curve.
    pub fn code(self) -> (u32, f32) {
        match self {
            Transfer::Linear => (0, 1.0),
            Transfer::Srgb => (1, 2.4),
            Transfer::Gamma(g) => (2, g.max(0.1)),
        }
    }
}

/// Where the scan came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScanSource {
    /// A digital camera with a backlight: linear camera-native RGB from the raw developer.
    Camera,
    /// A film scanner's file, decoded through its transfer curve.
    Scanner { transfer: Transfer },
}

impl ScanSource {
    pub fn transfer(self) -> Transfer {
        match self {
            ScanSource::Camera => Transfer::Linear,
            ScanSource::Scanner { transfer } => transfer,
        }
    }
}
