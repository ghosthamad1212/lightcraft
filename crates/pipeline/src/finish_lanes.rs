//! The SDR display half of the per-pixel stage, [`LANES`] pixels at a time.
//!
//! Every step is the arithmetic of its one-pixel twin (`crate::finish`, `craft_develop::finish`, [`Lut3d::apply`]) in the
//! same order, with branches turned into selects, so the compiler can use the CPU's vector unit and the result is the
//! same bit for bit. Steps that go through a table or the platform's math library stay per pixel.

use lightcraft_color::LUMA_2020;

use crate::finish::{ColourStage, FinishParams, SRGB_LUT_N, add_grain};
use crate::lut::Lut3d;

/// Pixels handled at once.
pub(crate) const LANES: usize = 8;

type Lane = [f32; LANES];
/// A colour per lane, channel first.
type Lane3 = [Lane; 3];

/// The parts of the lane path set up once per render.
pub(crate) struct LaneTail<'a> {
    fp: &'a FinishParams,
    srgb: &'a [f32; SRGB_LUT_N + 1],
    lut: Option<(LaneLut, f32)>,
}

impl<'a> LaneTail<'a> {
    pub(crate) fn new(fp: &'a FinishParams, srgb: &'a [f32; SRGB_LUT_N + 1]) -> LaneTail<'a> {
        LaneTail { fp, srgb, lut: fp.lut.as_ref().map(|(l, k)| (LaneLut::new(l), *k)) }
    }
}

/// One output row of the lane path.
pub(crate) struct LaneRow<'a> {
    pub(crate) stage: &'a ColourStage<'a>,
    pub(crate) tail: &'a LaneTail<'a>,
    pub(crate) crystal_row: &'a [f32],
    pub(crate) vig_row: f32,
    pub(crate) y: usize,
}

impl LaneRow<'_> {
    /// The display-encoded colour of pixels `x0..x0 + n` (`n` ≤ [`LANES`]; the lanes past `n` hold no pixel).
    #[inline]
    pub(crate) fn encoded(&self, x0: usize, n: usize) -> Lane3 {
        let fp = self.tail.fp;
        let r = gamut_map(mul3(&fp.to_out, self.colours(x0, n)), fp.out_luma, fp.peak);
        let mut e = r.map(|v| encode_srgb(self.tail.srgb, v));
        if let Some(l) = &fp.curves {
            let e0 = e;
            for (channel, curve) in e.iter_mut().zip(l) {
                *channel = channel.map(|v| curve.eval(v));
            }
            if fp.refine_sat < 1.0 {
                e = per_pixel(e, |l, after| crate::finish::refine_saturation(pixel(&e0, l), after, fp.refine_sat));
            }
        }
        if fp.grain.is_some() {
            for l in 0..n {
                let grained = add_grain(fp, self.crystal_row, x0 + l, self.y, pixel(&e, l), false);
                set_pixel(&mut e, l, grained);
            }
        }
        if let Some((lut, k)) = &self.tail.lut {
            let m = lut.apply(&e);
            for (e, m) in e.iter_mut().zip(&m) {
                for (e, m) in e.iter_mut().zip(m) {
                    *e += (m - *e) * k;
                }
            }
        }
        e
    }

    /// Display-linear Rec.2020 of pixels `x0..x0 + n`.
    #[inline]
    fn colours(&self, x0: usize, n: usize) -> Lane3 {
        let i0 = self.y * self.stage.width() + x0;
        let mut c = [[0.0; LANES]; 3];
        if let Some(raw) = self.stage.tone_only_pixels(i0, n) {
            for (l, px) in raw.iter().enumerate() {
                set_pixel(&mut c, l, *px);
            }
            return luminance_tone(self.tail.fp, c);
        }
        for l in 0..n {
            set_pixel(&mut c, l, self.stage.colour(i0 + l, self.stage.vig_col(x0 + l) + self.vig_row));
        }
        c
    }
}

#[inline]
fn pixel(c: &Lane3, l: usize) -> [f32; 3] {
    [c[0][l], c[1][l], c[2][l]]
}

#[inline]
fn set_pixel(c: &mut Lane3, l: usize, v: [f32; 3]) {
    for (channel, v) in c.iter_mut().zip(v) {
        channel[l] = v;
    }
}

#[inline]
fn per_pixel(mut c: Lane3, f: impl Fn(usize, [f32; 3]) -> [f32; 3]) -> Lane3 {
    for l in 0..LANES {
        let v = f(l, pixel(&c, l));
        set_pixel(&mut c, l, v);
    }
    c
}

/// Exposure gain and the global tone map: `crate::finish::luminance_tone`.
#[inline]
fn luminance_tone(fp: &FinishParams, mut c: Lane3) -> Lane3 {
    if fp.gain != 1.0 {
        c = c.map(|v| v.map(|v| v * fp.gain));
    }
    let yl: Lane = std::array::from_fn(|l| c[0][l] * LUMA_2020[0] + c[1][l] * LUMA_2020[1] + c[2][l] * LUMA_2020[2]);
    let o = yl.map(|y| fp.tone.apply(y));
    let k = o.map(|o| fp.tone.chroma_scale(o));
    let d: Lane3 = c.map(|v| {
        std::array::from_fn(|l| {
            let d = if yl[l] > 1e-9 { v[l] * o[l] / yl[l] } else { 0.0 };
            if k[l] != 1.0 { o[l] + (d - o[l]) * k[l] } else { d }
        })
    });
    let mx: Lane = std::array::from_fn(|l| d[0][l].max(d[1][l]).max(d[2][l]));
    let t: Lane = std::array::from_fn(|l| ((mx[l] - fp.peak) / (mx[l] - o[l]).max(1e-6)).clamp(0.0, 1.0));
    d.map(|v| std::array::from_fn(|l| if mx[l] > fp.peak { v[l] + (o[l] - v[l]) * t[l] } else { v[l] }))
}

#[inline]
fn mul3(m: &[[f32; 3]; 3], d: Lane3) -> Lane3 {
    m.map(|m| std::array::from_fn(|l| m[0] * d[0][l] + m[1] * d[1][l] + m[2] * d[2][l]))
}

/// `craft_develop::finish::gamut_map_to`.
#[inline]
fn gamut_map(r: Lane3, luma: [f32; 3], peak: f32) -> Lane3 {
    let yy: Lane = std::array::from_fn(|l| (luma[0] * r[0][l] + luma[1] * r[1][l] + luma[2] * r[2][l]).clamp(0.0, peak));
    let mut t = [1.0f32; LANES];
    for c in &r {
        t = std::array::from_fn(|l| {
            let below = t[l].min(yy[l] / (yy[l] - c[l]).max(1e-9));
            let above = t[l].min((peak - yy[l]) / (c[l] - yy[l]).max(1e-9));
            if c[l] < 0.0 {
                below
            } else if c[l] > peak {
                above
            } else {
                t[l]
            }
        });
    }
    r.map(|c| std::array::from_fn(|l| if t[l] < 1.0 { yy[l] + (c[l] - yy[l]) * t[l] } else { c[l] }))
}

/// `crate::finish::encode_srgb`.
#[inline]
fn encode_srgb(lut: &[f32; SRGB_LUT_N + 1], v: Lane) -> Lane {
    let f = v.map(|v| v.clamp(0.0, 1.0) * SRGB_LUT_N as f32);
    let i = f.map(|f| (f as i32).min(SRGB_LUT_N as i32 - 1));
    let ends = i.map(|i| (lut[i as usize & (SRGB_LUT_N - 1)], lut[(i as usize & (SRGB_LUT_N - 1)) + 1]));
    std::array::from_fn(|l| ends[l].0 + (ends[l].1 - ends[l].0) * (f[l] - i[l] as f32))
}

/// A [`Lut3d`] whose entries can be read four values at a time: the table end to end, with one value more than it holds.
struct LaneLut {
    size: usize,
    flat: Vec<f32>,
    min: [f32; 3],
    span: [f32; 3],
}

impl LaneLut {
    fn new(l: &Lut3d) -> LaneLut {
        let mut flat = Vec::with_capacity(l.data.len() * 3 + 1);
        flat.extend_from_slice(l.data.as_flattened());
        flat.push(0.0);
        LaneLut { size: l.size, flat, min: l.domain_min, span: std::array::from_fn(|k| (l.domain_max[k] - l.domain_min[k]).max(1e-6)) }
    }

    /// [`Lut3d::apply`] on every lane of `e` clamped to 0..1.
    #[inline]
    fn apply(&self, e: &Lane3) -> Lane3 {
        let (n, s) = (self.size, (self.size - 1) as f32);
        let mut idx = [[0i32; LANES]; 3];
        let mut frac = [[0.0f32; LANES]; 3];
        for k in 0..3 {
            let x = e[k].map(|v| ((v.clamp(0.0, 1.0) - self.min[k]) / self.span[k]).clamp(0.0, 1.0) * s);
            idx[k] = x.map(|x| (x as i32).min(n as i32 - 2));
            frac[k] = std::array::from_fn(|l| x[l] - idx[k][l] as f32);
        }
        let mut out = [[0.0; LANES]; 3];
        for l in 0..LANES {
            let at = 3 * (idx[0][l] as usize + n * (idx[1][l] as usize + n * idx[2][l] as usize));
            let edge = |at: usize| lerp(self.entry(at), self.entry(at + 3), frac[0][l]);
            let near = lerp(edge(at), edge(at + 3 * n), frac[1][l]);
            let far = lerp(edge(at + 3 * n * n), edge(at + 3 * n * (n + 1)), frac[1][l]);
            let [r, g, b, _] = lerp(near, far, frac[2][l]);
            set_pixel(&mut out, l, [r, g, b]);
        }
        out
    }

    /// The entry that starts at `at`, and one value past it.
    #[inline]
    fn entry(&self, at: usize) -> [f32; 4] {
        self.flat.get(at..at + 4).and_then(|v| v.try_into().ok()).unwrap_or_default()
    }
}

#[inline]
fn lerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_lookup_matches_the_one_pixel_lookup() {
        let n = 5;
        let data = (0..n * n * n).map(|i| std::array::from_fn(|k| ((i * 7919 + k * 104_729) % 1000) as f32 / 999.0)).collect();
        let lut = Lut3d { size: n, data, domain_min: [0.0, 0.1, -0.2], domain_max: [1.0, 0.9, 1.3], title: None };
        let lanes = LaneLut::new(&lut);
        for step in 0..500usize {
            // from below 0 to above 1, with both ends of the table among them
            let e: Lane3 = std::array::from_fn(|k| std::array::from_fn(|l| ((step * (l + 3) * (k + 1)) % 141) as f32 / 100.0 - 0.2));
            let got = lanes.apply(&e);
            for l in 0..LANES {
                assert_eq!(pixel(&got, l), lut.apply(pixel(&e, l).map(|v| v.clamp(0.0, 1.0))));
            }
        }
    }
}
