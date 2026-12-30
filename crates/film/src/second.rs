//! The second print: another reading of the negative, mixed into the paper print on a roll.
//!
//! The paper print ([`crate::print`]) places each frame by its meter and gives the roll one grade.
//! That is steady, but a frame whose own tones sit unlike the roll's comes out off, and it is off in
//! a different way from a print made the other obvious way: every frame stretched between its own
//! thinnest and densest tones, per channel, through one fixed curve. The two miss independently, so
//! a mix of them is nearer the wanted print than either. [`Second`] is that other print:
//!
//! 1. a fixed matrix on the linear scan, which undoes some of the film dyes' overlap;
//! 2. each channel's density as a position between the frame's thin and dense ends ([`ends`]);
//! 3. one curve per channel from that position to the positive (as its cube root, close to how
//!    light it looks), and a second matrix between the channels.
//!
//! The mix is [`FIRST_SHARE`] of the paper print and the rest of this one, on cube roots, with the
//! paper print alone in the blacks. The sliders act on the result as they do on the paper print.
//!
//! On this fork the numbers here were fitted by comparing whole-roll renders with the repository
//! owner's own scanner-software exports of the same frames, at the owner's request, on the tuning
//! half of the frames only. Like the print's other constants, that is outside the clean-room
//! standard (`standards/clean-room.md` §2.3), so it must not be proposed upstream until a decision
//! there allows it.

use crate::lanes;

/// The paper print's share of the mix.
const FIRST_SHARE: f32 = 0.8;

/// Where (mean of the channels' cube roots) the paper print is dark enough for the second print to
/// start fading out, reaching none at black: the second print's blacks are greyer than the paper's,
/// and a night scene has to stay night.
const DARK: f32 = 0.4;

/// Scan channels to the channels this print reads; rows sum to 1, so an even scan stays even.
const UNMIX: [[f32; 3]; 3] = [[1.3549, -0.3447, -0.0102], [-0.0896, 0.9849, 0.1047], [-0.0758, -0.1271, 1.2029]];

/// Between the channels of the positive (cube roots); rows sum to 1, so greys stay grey.
const MIX: [[f32; 3]; 3] = [[1.0316, -0.0799, 0.0483], [0.049, 0.8567, 0.0943], [-0.0527, 0.2622, 0.7905]];

/// The positive (its cube root) at even steps of position from [`CURVE_FROM`] to [`CURVE_TO`],
/// per channel.
const CURVE: [[f32; 13]; 3] = [
    [0.0267, 0.0534, 0.0818, 0.1528, 0.301, 0.3757, 0.4654, 0.5672, 0.6616, 0.7531, 0.8598, 0.924, 0.9723],
    [0.0806, 0.1078, 0.1364, 0.1977, 0.3033, 0.4088, 0.5155, 0.6158, 0.6859, 0.7589, 0.844, 0.9043, 0.9425],
    [0.0815, 0.1085, 0.1379, 0.1974, 0.3344, 0.4663, 0.5428, 0.6158, 0.6844, 0.752, 0.8045, 0.8474, 0.8877],
];
const CURVE_FROM: f32 = -0.4;
const CURVE_TO: f32 = 1.4;

/// The thin and dense ends as weighted means of the frame's density quantiles (share, weight):
/// steadier than any single one.
const THIN: [(f32, f32); 6] = [(0.003, 0.0146), (0.01, 0.1006), (0.02, 0.0262), (0.05, 0.2252), (0.1, 0.6222), (0.25, 0.0113)];
const DENSE: [(f32, f32); 6] = [(0.75, 0.0266), (0.9, 0.0173), (0.95, 0.0201), (0.98, 0.0215), (0.99, 0.637), (0.997, 0.2776)];

/// The frame's own share of its thin and dense ends' level (mean of the channels) and of their
/// colour (each channel's offset from it); the rest is the mean of its film's frames.
const OWN_LEVEL: [f32; 2] = [0.981, 0.9837];
const OWN_COLOUR: [f32; 2] = [0.9759, 0.6684];

/// The thinnest value read, so an empty channel has a density.
const FLOOR: f32 = 1e-6;
/// The least density range (stops) between the ends that is stretched.
const LEAST_RANGE: f32 = 0.25;
/// At most about this many samples of a frame are sorted.
const MOST_SAMPLES: usize = 60_000;

/// A frame's thin and dense ends, per channel after the matrix: transmittances, 0..1.
pub type Ends = [[f32; 3]; 2];

fn mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

/// Whether every channel has a range worth stretching between the ends `d` (densities).
fn ranged(d: &[[f32; 3]; 2]) -> bool {
    (0..3).all(|ch| d[1][ch] - d[0][ch] > LEAST_RANGE)
}

fn density(scan: [f32; 3]) -> [f32; 3] {
    mul(&UNMIX, scan).map(|v| if v > FLOOR { -libm::log2f(v) } else { -libm::log2f(FLOOR) })
}

/// One frame's own ends, as densities (stops). `None` without samples or without a tonal range.
fn own_ends(px: &[[f32; 3]]) -> Option<[[f32; 3]; 2]> {
    let step = px.len().div_ceil(MOST_SAMPLES).max(1);
    let d: Vec<[f32; 3]> = px.iter().step_by(step).map(|p| density(*p)).collect();
    let mut out = [[0.0; 3]; 2];
    for ch in 0..3 {
        let mut v: Vec<f32> = d.iter().map(|p| p[ch]).collect();
        v.sort_by(f32::total_cmp);
        let last = v.len().checked_sub(1)?;
        for (end, at) in out.iter_mut().zip([&THIN, &DENSE]) {
            end[ch] = at.iter().map(|(q, w)| w * v.get((last as f32 * q) as usize).copied().unwrap_or(0.0)).sum();
        }
    }
    ranged(&out).then_some(out)
}

/// The ends of each frame of one film, each drawn a little toward their mean. `None` for a frame
/// without samples or without a tonal range.
pub(crate) fn ends(frames: &[&[[f32; 3]]]) -> Vec<Option<Ends>> {
    let own: Vec<Option<[[f32; 3]; 2]>> = crate::roll::each(frames, |_, f| own_ends(f));
    let n = own.iter().flatten().count().max(1) as f32;
    let film: [[f32; 3]; 2] = [0, 1].map(|e| [0, 1, 2].map(|ch| own.iter().flatten().map(|o| o[e][ch]).sum::<f32>() / n));
    let mean = |v: [f32; 3]| (v[0] + v[1] + v[2]) / 3.0;
    own.into_iter()
        .map(|o| {
            let o = o?;
            let d: [[f32; 3]; 2] = [0, 1].map(|e| {
                let (mo, mf) = (mean(o[e]), mean(film[e]));
                let level = mf + OWN_LEVEL[e] * (mo - mf);
                [0, 1, 2].map(|ch| level + OWN_COLOUR[e] * (o[e][ch] - mo) + (1.0 - OWN_COLOUR[e]) * (film[e][ch] - mf))
            });
            ranged(&d).then(|| d.map(|e| e.map(|v| libm::exp2f(-v).clamp(0.0, 1.0))))
        })
        .collect()
}

pub(crate) const SHADER_CONSTANTS: [(&str, f32); 5] =
    [("FIRST_SHARE", FIRST_SHARE), ("SECOND_DARK", DARK), ("CURVE_FROM", CURVE_FROM), ("CURVE_TO", CURVE_TO), ("SECOND_FLOOR", FLOOR)];

/// The second print of one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Second {
    thin: [f32; 3],
    /// One over the density range between the ends.
    scale: [f32; 3],
}

impl Second {
    /// `None` for ends without a tonal range between them.
    pub fn new(ends: Ends) -> Option<Self> {
        let d = ends.map(|e| e.map(|v| -libm::log2f(v.max(FLOOR))));
        let range = [0, 1, 2].map(|ch| d[1][ch] - d[0][ch]);
        range.iter().all(|r| r.is_finite() && *r > LEAST_RANGE * 0.5).then(|| Self { thin: d[0], scale: range.map(|r| 1.0 / r) })
    }

    /// This print's numbers for the GPU ([`crate::shader`]), its matrices and curves included.
    pub(crate) fn shader_words(&self, w: &mut crate::shader::Words) {
        w.put("S_THIN", &self.thin);
        w.put("S_SCALE", &self.scale);
        w.put("S_UNMIX", UNMIX.as_flattened());
        w.put("S_MIX", MIX.as_flattened());
        w.put("S_CURVE", CURVE.as_flattened());
    }

    /// The linear positive of linear scan samples.
    pub fn apply<const N: usize>(&self, scan: &[[f32; N]; 3]) -> [[f32; N]; 3] {
        let mut unmixed = [[0.0; N]; 3];
        for i in 0..N {
            let v = mul(&UNMIX, [scan[0][i], scan[1][i], scan[2][i]]);
            for ch in 0..3 {
                unmixed[ch][i] = if v[ch] > FLOOR { v[ch] } else { FLOOR };
            }
        }
        let light = unmixed.map(|v| lanes::log2f(&v));
        let mut out = [[0.0; N]; 3];
        for i in 0..N {
            let c = [0, 1, 2].map(|ch| {
                let u = (-light[ch][i] - self.thin[ch]) * self.scale[ch];
                let x = ((u - CURVE_FROM) / (CURVE_TO - CURVE_FROM) * 12.0).clamp(0.0, 12.0);
                let i = (x as usize).min(11);
                let (a, b) = (CURVE[ch][i], CURVE[ch][i + 1]);
                a + (b - a) * (x - i as f32)
            });
            let v = mul(&MIX, c);
            for ch in 0..3 {
                let v = v[ch].clamp(0.0, 1.0);
                out[ch][i] = v * v * v;
            }
        }
        out
    }
}

/// The paper print `first` and the second print `second` (linear) mixed.
pub fn mixed<const N: usize>(first: &[[f32; N]; 3], second: &[[f32; N]; 3]) -> [[f32; N]; 3] {
    let root = |p: &[[f32; N]; 3]| [0, 1, 2].map(|ch| lanes::cbrtf(&lanes::map(&p[ch], |v| v.max(0.0))));
    let (f, s) = (root(first), root(second));
    let mut out = [[0.0; N]; 3];
    for i in 0..N {
        let t = ((f[0][i] + f[1][i] + f[2][i]) / 3.0 / DARK).clamp(0.0, 1.0);
        let share = (1.0 - FIRST_SHARE) * t * t * (3.0 - 2.0 * t);
        for ch in 0..3 {
            let v = f[ch][i] + share * (s[ch][i] - f[ch][i]);
            out[ch][i] = v * v * v;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Analysis, Converter, Encoding, Params, Tone};

    impl Second {
        /// The linear positive of one linear scan sample.
        fn one(&self, scan: [f32; 3]) -> [f32; 3] {
            self.apply(&scan.map(|v| [v])).map(|[v]| v)
        }
    }

    /// A frame of an orange-masked negative: densities evenly spread over `stops`, `offset` stops
    /// denser than the film base.
    fn frame(offset: f32, stops: f32) -> Vec<[f32; 3]> {
        (0..500).map(|i| [0.6, 0.3, 0.15].map(|b| b * libm::exp2f(-offset - stops * i as f32 / 499.0))).collect()
    }

    fn print(ends: Option<Ends>, p: Params) -> Converter {
        let a = Analysis::from_scan_values([0.6, 0.3, 0.15], [0.55, 0.27, 0.13], [0.06, 0.03, 0.015], Encoding::Linear).unwrap();
        Converter::new(&a, &Params { tone: Tone::Paper, ends, ..p }, Encoding::Linear, None)
    }

    #[test]
    fn each_frame_is_read_between_its_own_ends() {
        let (thin, dense) = (frame(0.2, 3.0), frame(1.0, 3.0));
        let e = ends(&[&thin, &dense, &[], &frame(0.5, 0.0)]);
        // nothing to read, or no tonal range: the paper print alone
        assert!(e[2].is_none() && e[3].is_none());
        let (a, b) = (e[0].unwrap(), e[1].unwrap());
        assert!((0..3).all(|c| a[0][c] > a[1][c] && a[0][c] > b[0][c]), "{a:?} {b:?}");
        // so the same scene, exposed a stop differently, prints nearly alike
        let mid = |f: &[[f32; 3]], e: Ends| Second::new(e).unwrap().one(f[250])[1];
        let (x, y) = (mid(&thin, a), mid(&dense, b));
        assert!((libm::cbrtf(x) - libm::cbrtf(y)).abs() < 0.08, "{x} {y}");
        let one = Second::new(a).unwrap();
        assert!((1..500).all(|i| one.one(thin[i])[1] >= one.one(thin[i - 1])[1]), "denser film never prints darker");
        assert!(one.one([0.0, f32::NAN, -1.0]).iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(Second::new([[f32::NAN; 3], [0.0; 3]]).is_none() && Second::new([[0.2; 3]; 2]).is_none());
    }

    #[test]
    fn the_mix_follows_the_sliders_and_keeps_a_picked_neutral_grey() {
        let px = frame(0.2, 3.0);
        let e = ends(&[&px])[0];
        let grey = px[200];
        let green = |p: Params| print(e, p).convert(grey)[1];
        let plain = green(Params::default());
        assert_ne!(print(e, Params::default()).convert(grey), print(None, Params::default()).convert(grey));
        assert!(green(Params { exposure: 0.5, ..Params::default() }) > plain);
        assert!(green(Params { brightness: 20.0, ..Params::default() }) > plain);
        let red_over_blue = |p: Params| {
            let o = print(e, p).convert(grey);
            o[0] / o[2]
        };
        assert!(red_over_blue(Params { temp: 20.0, ..Params::default() }) > red_over_blue(Params::default()));
        // a picked neutral comes out grey, with the second print still in the picture around it;
        // black and white is the paper print's alone
        let a = Analysis::from_scan_values([0.6, 0.3, 0.15], [0.55, 0.27, 0.13], [0.06, 0.03, 0.015], Encoding::Linear).unwrap();
        // (off the film's own grey, so that both prints have something to correct)
        let cast = [grey[0], grey[1] * 0.85, grey[2] * 1.2];
        let picked =
            |ends, at| Converter::new(&a, &Params { tone: Tone::Paper, ends, ..Params::default() }, Encoding::Linear, Some(cast)).convert(at);
        let spot = picked(e, cast);
        assert!(spot.iter().all(|v| (v - spot[1]).abs() < 1e-3) && spot[1] > 0.0, "{spot:?}");
        assert_ne!(picked(e, px[100]), picked(None, px[100]));
        let mono = print(e, Params { monochrome: true, ..Params::default() }).convert(grey);
        assert!((mono[0] - mono[2]).abs() < 1e-5, "{mono:?}");
    }
}
