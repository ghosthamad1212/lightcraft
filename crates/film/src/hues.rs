//! The print's colour rendering by hue: how strongly each hue prints and where it lands.
//!
//! The paper print ([`crate::print`]) gives every hue the same colour gain, so a colour's
//! saturation and hue in the positive follow only the dyes' densities. Real prints do not: reds
//! and blues come out richer than a single gain gives, skin turns warmer, and colour holds up in
//! the shadows. [`HueMap`] is that rendering as a smooth function of hue and lightness, applied to
//! the finished positive in OkLab:
//!
//! - chroma gain by hue, as a short Fourier series (the same at hue and hue + 360°, no seams);
//! - a hue turn by hue, the same kind of series;
//! - chroma gain by lightness, piecewise linear (more colour in the shadows);
//! - a vibrance term that lifts muted colours more than strong ones;
//! - a small lightness offset by lightness (zero at black and white, so greys keep their ends).
//!
//! Greys stay grey: every change scales or turns chroma, and a neutral has none.
//!
//! On this fork the numbers in [`PRINT`] were fitted by comparing whole-roll renders with the
//! repository owner's own scanner-software exports of the same frames, at the owner's request, on
//! the tuning half of the frames only. Like the print's other constants, that is outside the
//! clean-room standard (`standards/clean-room.md` §2.3), so it must not be proposed upstream until
//! a decision there allows it.

use core::f32::consts::PI;

/// Lightness knots (OkLab L) of the lightness-dependent terms; the ends hold the nearest value.
const KNOTS: [f32; 7] = [0.0, 0.2, 0.35, 0.5, 0.65, 0.8, 1.0];

/// Chroma (OkLab) under which [`HueMap::vibrance`] acts.
const MUTED: f32 = 0.04;

/// A hue- and lightness-dependent colour rendering in OkLab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HueMap {
    /// Chroma gain by hue: `1 + g0 + Σ gk·cos(k h) + g'k·sin(k h)`, k = 1..3.
    pub gain: [f32; 7],
    /// Hue turn in radians by hue, the same series without the 1.
    pub turn: [f32; 7],
    /// Log chroma gain at lightness knots 0.2 .. 0.8.
    pub by_lightness: [f32; 5],
    /// Extra gain on muted colours: `1 + v·exp(−C / MUTED)`.
    pub vibrance: f32,
    /// Lightness offset (hundredths of OkLab L) at knots 0.2 .. 0.8; zero at 0 and 1.
    pub lightness: [f32; 5],
}

/// Linear sRGB → linear Rec.2020 and back.
fn srgb_2020() -> ([[f32; 3]; 3], [[f32; 3]; 3]) {
    use lightcraft_color::{Mat3, REC2020, SRGB};
    let to = REC2020.to_xyz().inverse().unwrap_or(Mat3::IDENTITY).mul(&SRGB.to_xyz());
    let back = to.inverse().unwrap_or(Mat3::IDENTITY);
    (to.to_f32(), back.to_f32())
}

fn series(c: &[f32; 7], h: f32) -> f32 {
    let mut v = c[0];
    for k in 1..=3 {
        let (s, co) = libm::sincosf(k as f32 * h);
        v += c[2 * k - 1] * co + c[2 * k] * s;
    }
    v
}

/// Piecewise-linear value at `l` through `inner` at the inner knots, `ends` at 0 and 1 (`None`
/// holds the nearest inner value).
fn knotted(inner: &[f32; 5], ends: Option<f32>, l: f32) -> f32 {
    let mut v = [0.0f32; 7];
    v[1..6].copy_from_slice(inner);
    v[0] = ends.unwrap_or(inner[0]);
    v[6] = ends.unwrap_or(inner[4]);
    let l = l.clamp(0.0, 1.0);
    for i in 0..6 {
        if l <= KNOTS[i + 1] {
            let t = (l - KNOTS[i]) / (KNOTS[i + 1] - KNOTS[i]);
            return v[i] + t * (v[i + 1] - v[i]);
        }
    }
    v[6]
}

impl HueMap {
    /// The identity: changes nothing.
    pub const IDENTITY: Self = Self { gain: [0.0; 7], turn: [0.0; 7], by_lightness: [0.0; 5], vibrance: 0.0, lightness: [0.0; 5] };

    /// An sRGB-encoded display colour (0..1 per channel) as the print renders it: the form the
    /// finishing stage applies a look in. Colours the rendering takes outside sRGB are clipped.
    pub fn apply_srgb(&self, e: [f32; 3]) -> [f32; 3] {
        use lightcraft_color::perceptual::{oklab_from_2020, oklab_to_2020};
        use lightcraft_color::transfer::{linear_to_srgb, srgb_to_linear};
        let (to_2020, from_2020) = srgb_2020();
        let mul = |m: &[[f32; 3]; 3], v: [f32; 3]| m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
        let lin = mul(&to_2020, e.map(|v| srgb_to_linear(v.clamp(0.0, 1.0))));
        let out = mul(&from_2020, oklab_to_2020(self.apply(oklab_from_2020(lin))));
        if out.iter().all(|v| v.is_finite()) { out.map(|v| linear_to_srgb(v.clamp(0.0, 1.0))) } else { e }
    }

    /// An OkLab colour `[L, a, b]` as the print renders it.
    pub fn apply(&self, lab: [f32; 3]) -> [f32; 3] {
        let [l, a, b] = lab;
        if !(l.is_finite() && a.is_finite() && b.is_finite()) {
            return lab;
        }
        let c = libm::hypotf(a, b);
        let h = libm::atan2f(b, a);
        let gain = (1.0 + series(&self.gain, h)).max(0.05)
            * libm::expf(knotted(&self.by_lightness, None, l))
            * (1.0 + self.vibrance * libm::expf(-c / MUTED));
        let h = h + series(&self.turn, h).clamp(-PI / 4.0, PI / 4.0);
        let c = c * gain.clamp(0.0, 4.0);
        let l = l + 0.01 * knotted(&self.lightness, Some(0.0), l);
        let (s, co) = libm::sincosf(h);
        [l, c * co, c * s]
    }
}

/// The paper print's rendering (see the module notes for where the numbers come from).
pub const PRINT: HueMap = HueMap {
    gain: [0.2000, 0.01847, -0.0143, -0.0006446, 0.01486, 0.1461, 0.05094],
    turn: [0.01036, -0.04215, -0.06438, -0.02557, 0.05715, -0.07104, -0.04516],
    by_lightness: [0.4047, -0.1121, -0.1963, -0.313, -0.5371],
    vibrance: 0.6996,
    lightness: [-2.953, 3.847, 2.615, -3.544, -3.962],
};

/// The per-frame tone's rendering ([`crate::Tone::PerFrame`]): richer shadows and mid-tones, and
/// warm colours turned a little from yellow towards red, the mid-tones a little deeper. Its
/// positive has no print and no camera matrix, so warm rooms came out thinner and yellower than the
/// paper print shows them. The light tones lose a little chroma, so pale floors and walls, where
/// what is left of a warm light shows most, do not turn yellow. Black and white keep their
/// lightness. Our own round numbers, chosen against reference pictures of the owner's scans.
pub const PER_FRAME: HueMap = HueMap {
    gain: [0.0; 7],
    // -7 degrees at 70 degrees of hue (orange-yellow), easing to nothing opposite:
    // t·(1 + cos(h - 70°))² / 4
    turn: [-0.0458, -0.0209, -0.0574, 0.0117, -0.0098, 0.0, 0.0],
    by_lightness: [0.26, 0.34, 0.32, -0.10, -0.15],
    vibrance: 0.0,
    lightness: [0.0, -2.0, -3.5, -3.5, -1.0],
};

/// The per-frame tone's rendering when its colour comes from the paper print ([`PRINT`]'s colour),
/// keeping the lightness of [`PER_FRAME`].
pub const PER_FRAME_PRINT_COLOUR: HueMap = HueMap { lightness: PER_FRAME.lightness, ..PRINT };

/// How light (the mean of the largest and smallest display channel) a colour of the print is when
/// it starts to be taken to white.
const LAMP_KNEE: f32 = 0.89;
/// The lightness from which it is white: paper white as the tone map after the print shows it.
const LAMP_WHITE: f32 = 0.965;

/// Takes the lightest tones of a print (display encoded, after [`PRINT`]) on to display white.
///
/// The tone map that follows the print shows paper white at about 96 % of display white, so lamp
/// centres came out grey and pink where the scanner software's exports have them white. Only near
/// white is touched, and by the middle of the channels, so bright colours and walls keep theirs.
/// The two constants were chosen against the exports like [`PRINT`], with the same restriction
/// (module docs).
pub fn lift_paper_white(e: [f32; 3]) -> [f32; 3] {
    let lightness = 0.5 * (e[0].max(e[1]).max(e[2]) + e[0].min(e[1]).min(e[2]));
    let x = ((lightness - LAMP_KNEE) / (LAMP_WHITE - LAMP_KNEE)).clamp(0.0, 1.0);
    let t = x * x * (3.0 - 2.0 * x);
    e.map(|v| v + t * (1.0 - v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_per_frame_rendering_enriches_warm_mid_tones_and_calms_light_yellows_and_keeps_greys() {
        let chroma = |c: [f32; 3]| libm::hypotf(c[1], c[2]);
        // a warm wall in the mid-tones: richer, redder and a little deeper
        let wall = [0.55, 0.02, 0.07];
        let o = PER_FRAME.apply(wall);
        assert!(chroma(o) > chroma(wall) && o[1] / o[2] > wall[1] / wall[2] && o[0] < wall[0], "{o:?}");
        for end in [0.0, 1.0] {
            assert!((PER_FRAME.apply([end, 0.0, 0.0])[0] - end).abs() < 1e-6, "black and white stay");
        }
        let cloth = [0.9, 0.0, 0.05];
        assert!(chroma(PER_FRAME.apply(cloth)) < chroma(cloth), "light yellows lose chroma");
        for l in [0.1, 0.5, 0.9] {
            assert!(chroma(PER_FRAME.apply([l, 0.0, 0.0])) < 1e-6, "greys stay grey");
        }
    }

    #[test]
    fn a_lamp_prints_white_while_mid_tones_and_bright_colours_keep_theirs() {
        // paper white, as the tone map after the print shows it, and a pinkish lamp centre just under it
        let white = lift_paper_white([0.964; 3]);
        assert!(white[0] > 0.99, "{white:?}");
        let lamp = [0.96, 0.93, 0.935];
        let o = lift_paper_white(lamp);
        assert!(o[1] > lamp[1] && o[0] - o[1] < 0.6 * (lamp[0] - lamp[1]), "lighter and less pink: {o:?}");
        for same in [[0.5, 0.5, 0.5], [0.85, 0.85, 0.85], [0.98, 0.75, 0.35]] {
            assert_eq!(lift_paper_white(same), same);
        }
        let mut last = 0.0;
        for i in 0..=100 {
            let v = lift_paper_white([0.85 + i as f32 * 0.0015; 3])[0];
            assert!(v >= last && v <= 1.0, "{i}: {v}");
            last = v;
        }
    }

    #[test]
    fn greys_stay_grey_and_keep_their_order_while_colours_change() {
        let mut last = -1.0;
        for i in 0..=20 {
            let v = i as f32 / 20.0;
            let o = PRINT.apply_srgb([v; 3]);
            assert!((o[0] - o[1]).abs() < 2e-3 && (o[1] - o[2]).abs() < 2e-3, "{v}: {o:?}");
            assert!(o[1] >= last, "monotonic at {v}");
            last = o[1];
        }
        // black and white keep their ends
        assert!(PRINT.apply_srgb([0.0; 3])[1] < 0.01 && PRINT.apply_srgb([1.0; 3])[1] > 0.99);
        let red = [0.7, 0.25, 0.2];
        let o = PRINT.apply_srgb(red);
        assert!(o.iter().zip(red).any(|(a, b)| (a - b).abs() > 0.01), "{o:?}");
    }
}
