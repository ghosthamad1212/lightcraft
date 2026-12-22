//! Scan Deblur: takes the optical blur of a camera scan (scanning lens, sensor) out of the linear
//! scan before a negative is inverted, by Richardson–Lucy deconvolution (W. H. Richardson, JOSA
//! 62(1), 1972; L. B. Lucy, AJ 79(6), 1974) with a Gaussian point-spread function.
//!
//! The blur happened to the light the camera recorded, which is linear and positive, as
//! Richardson–Lucy needs, so it is removed there rather than sharpened into the positive. It works
//! on luminance only (each pixel's channels are scaled alike, so colour grain is not amplified),
//! and only on edges: film grain is the finest structure of a scan and deconvolving it makes it
//! harsh, so where the local structure is no stronger than the grain around it the scan is left as
//! it is ([`edge_mask`]). The blur's size can be measured on the scan itself ([`estimate`]).

use lightcraft_raster::{Rgb32f, par_rows};

/// Richardson–Lucy iterations. On camera scans of 35 mm film (24 MP, measured blur ≈ 1 px) 10
/// brings edge detail at 0.7–2.8 px to that of a reference lab conversion; 20 overshoots it and
/// lifts the noise along edges.
const ITERATIONS: u32 = 10;
/// Largest change of a pixel's luminance, as a factor either way: bounds ringing at clipped edges.
const MAX_GAIN: f32 = 4.0;
/// Ratio of the local structure (gradient above the grain's scale) to the local grain level that
/// plain film grain shows: measured 0.68–0.78 on Portra 800 and CineStill 800T scans.
const GRAIN_RATIO: f32 = 0.7;
/// Multiple of [`GRAIN_RATIO`] at which an area counts fully as an edge.
const EDGE_RATIO: f32 = 2.0;
/// Smallest PSF sigma (pixels of the image deblurred) worth deblurring: below it the blur is
/// invisible at that size (a fit-to-screen view of a large scan).
pub const MIN_SIGMA: f32 = 0.35;
/// Largest PSF sigma deblurred (a zoomed-in view draws the scan's 1–3 px blur many pixels wide):
/// bounds the work of one render.
pub const MAX_SIGMA: f32 = 12.0;

/// Rec.2020 luminance weights (the pipeline's linear working space).
const WEIGHTS: [f32; 3] = [0.2627, 0.6780, 0.0593];
const FLOOR: f32 = 1e-5;

fn taps(sigma: f32) -> Vec<f32> {
    let r = (3.0 * sigma).ceil().max(1.0) as isize;
    let mut k: Vec<f32> = (-r..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let s: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= s);
    k
}

/// Mirrored index into `0..n` (edge pixels repeated once, then reflected).
fn mirror(i: isize, n: usize) -> usize {
    let n = n as isize;
    let period = 2 * n;
    let mut i = i.rem_euclid(period);
    if i >= n {
        i = period - 1 - i;
    }
    i as usize
}

/// Separable Gaussian of a plane, edges mirrored.
fn blur(src: &[f32], w: usize, h: usize, k: &[f32]) -> Vec<f32> {
    let (mut tmp, mut out) = (vec![0.0f32; w * h], vec![0.0f32; w * h]);
    blur_into(src, w, h, k, &mut tmp, &mut out);
    out
}

/// [`blur`] into `out` with a work plane `tmp`: repeated blurs of a large scan reuse their planes,
/// since asking the system for fresh ones took longer than the arithmetic.
fn blur_into(src: &[f32], w: usize, h: usize, k: &[f32], tmp: &mut [f32], out: &mut [f32]) {
    let r = k.len() / 2;
    par_rows(tmp, w, |y, row| {
        // the line with its mirrored ends, so each tap is one plain pass over it
        let line = &src[y * w..(y + 1) * w];
        let mut wide = Vec::with_capacity(w + 2 * r);
        wide.extend((0..r).map(|i| line[mirror(i as isize - r as isize, w)]));
        wide.extend_from_slice(line);
        wide.extend((0..r).map(|i| line[mirror((w + i) as isize, w)]));
        sum_taps(row, k, |j| &wide[j..j + w]);
    });
    let tmp = &*tmp;
    par_rows(out, w, |y, row| {
        sum_taps(row, k, |j| {
            let sy = mirror(y as isize + j as isize - r as isize, h);
            &tmp[sy * w..(sy + 1) * w]
        });
    });
}

/// Sets `row` to the sum of each tap of `k` times its line (`line(j)`, as long as `row`).
fn sum_taps<'a>(row: &mut [f32], k: &[f32], line: impl Fn(usize) -> &'a [f32]) {
    row.fill(0.0);
    for (j, kv) in k.iter().enumerate() {
        for (o, v) in row.iter_mut().zip(line(j)) {
            *o += kv * v;
        }
    }
}

/// A plane of `w`-wide rows, each pixel `f(index)`.
fn plane(w: usize, h: usize, f: impl Fn(usize) -> f32 + Sync) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    par_rows(&mut out, w, |y, row| row.iter_mut().enumerate().for_each(|(x, o)| *o = f(y * w + x)));
    out
}

fn luminance(img: &Rgb32f) -> Vec<f32> {
    plane(img.width, img.height, |i| {
        let c = img.data[i];
        (c[0] * WEIGHTS[0] + c[1] * WEIGHTS[1] + c[2] * WEIGHTS[2]).max(FLOOR)
    })
}

/// Deblurs `img` (linear) in place: a Gaussian blur of `sigma` pixels taken out of its edges, by
/// `amount` (0..=1: how much of the change applies). Does nothing below [`MIN_SIGMA`].
pub fn apply(img: &mut Rgb32f, sigma: f32, amount: f32) {
    let (w, h) = (img.width, img.height);
    if w < 8 || h < 8 || sigma.is_nan() || sigma < MIN_SIGMA || amount.is_nan() || amount <= 0.0 {
        return;
    }
    let (sigma, amount) = (sigma.min(MAX_SIGMA), amount.min(1.0));
    let y = luminance(img);
    let k = taps(sigma);
    let mut u = y.clone();
    let (mut tmp, mut blurred, mut ratio) = (vec![0.0f32; w * h], vec![0.0f32; w * h], vec![0.0f32; w * h]);
    for _ in 0..ITERATIONS {
        blur_into(&u, w, h, &k, &mut tmp, &mut blurred);
        par_rows(&mut ratio, w, |yy, row| {
            let i = yy * w;
            row.iter_mut().zip(&y[i..]).zip(&blurred[i..]).for_each(|((o, a), b)| *o = a / b.max(FLOOR));
        });
        blur_into(&ratio, w, h, &k, &mut tmp, &mut blurred);
        par_rows(&mut u, w, |yy, row| {
            row.iter_mut().zip(&blurred[yy * w..]).for_each(|(v, f)| *v = (*v * f).max(FLOOR));
        });
    }
    drop((tmp, blurred, ratio));
    let mask = edge_mask(&y, w, h);
    par_rows(&mut img.data, w, |row_y, row| {
        for (x, px) in row.iter_mut().enumerate() {
            let i = row_y * w + x;
            let g = (u[i] / y[i]).clamp(1.0 / MAX_GAIN, MAX_GAIN).powf(amount * mask[i]);
            // (a NaN or infinite sample nearby leaves the pixel as it is rather than spreading)
            if g.is_finite() {
                *px = px.map(|v| v * g);
            }
        }
    });
}

/// 0 (grain) ..= 1 (edge) per pixel: the gradient of log luminance at a scale above the grain's,
/// over the rms of the finest detail around the pixel (the grain's own level there, which follows
/// the density). Local, so a window render and the whole frame agree.
fn edge_mask(y: &[f32], w: usize, h: usize) -> Vec<f32> {
    let l = plane(w, h, |i| y[i].ln());
    let s = blur(&l, w, h, &taps(1.5));
    let mut g = vec![0.0f32; w * h];
    par_rows(&mut g, w, |yy, row| {
        let (up, dn) = (yy.saturating_sub(1), (yy + 1).min(h - 1));
        for (x, o) in row.iter_mut().enumerate() {
            let (lx, rx) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let gx = s[yy * w + rx] - s[yy * w + lx];
            let gy = s[dn * w + x] - s[up * w + x];
            *o = (gx * gx + gy * gy).sqrt();
        }
    });
    let g = blur(&g, w, h, &taps(1.0));
    let b1 = blur(&l, w, h, &taps(1.0));
    let fine = plane(w, h, |i| (l[i] - b1[i]) * (l[i] - b1[i]));
    let grain = blur(&fine, w, h, &taps(4.0));
    plane(w, h, |i| {
        let t = ((g[i] / (grain[i].sqrt() + 1e-4) / GRAIN_RATIO - 1.0) / (EDGE_RATIO - 1.0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    })
}

/// The scan's blur (Gaussian sigma, pixels of `img`), measured on its sharpest edges by re-blurring
/// (H. Hu, G. de Haan, "Low cost robust blur estimator", ICIP 2006): an edge blurred by sigma and
/// blurred again by `a` and by `b` has gradient peaks in the ratio R = sqrt((sigma² + b²) / (sigma² + a²)),
/// so sigma² = (b² − R²·a²) / (R² − 1). Re-blurring both sides keeps pixel noise out of the ratio.
/// Every scene edge carries at least the scan's own blur (lens focus and motion only add to it), so
/// the 10th percentile of the strongest edges' sigmas is taken. `None` without enough strong edges.
pub fn estimate(img: &Rgb32f) -> Option<f32> {
    const A: f32 = 0.5;
    const B: f32 = 1.5;
    let (w, h) = (img.width, img.height);
    if w < 64 || h < 64 {
        return None;
    }
    let lum = luminance(img);
    let l = plane(w, h, |i| lum[i].ln());
    let ia = blur(&l, w, h, &taps(A));
    let ib = blur(&l, w, h, &taps(B));
    let grad = |p: &[f32], x: usize, yy: usize| {
        let gx = (p[yy * w + x + 1] - p[yy * w + x - 1]) * 0.5;
        let gy = (p[(yy + 1) * w + x] - p[(yy - 1) * w + x]) * 0.5;
        (gx, gy)
    };
    let mag = |p: &[f32], x: usize, yy: usize| {
        let (a, b) = grad(p, x, yy);
        (a * a + b * b).sqrt()
    };
    // the strongest 0.5 % of gradients (on a 2-px grid), on the more blurred image
    let mut cand: Vec<(f32, usize)> = Vec::new();
    for yy in (8..h - 8).step_by(2) {
        for x in (8..w - 8).step_by(2) {
            cand.push((mag(&ib, x, yy), yy * w + x));
        }
    }
    let k = (cand.len() / 200).clamp(1, cand.len() - 1);
    cand.select_nth_unstable_by(k, |a, b| b.0.total_cmp(&a.0));
    cand.truncate(k);
    let mut sig = Vec::new();
    for &(_, i) in &cand {
        let (x0, y0) = (i % w, i / w);
        let (gx, gy) = grad(&ib, x0, y0);
        let n = (gx * gx + gy * gy).sqrt();
        if n.is_nan() || n <= 0.0 {
            continue;
        }
        let (dx, dy) = (gx / n, gy / n);
        // each profile's peak across the edge, within ±3 px
        let peak = |p: &[f32]| {
            (-12..=12)
                .map(|t| {
                    let t = t as f32 * 0.25;
                    let fx = (x0 as f32 + dx * t).round().clamp(1.0, (w - 2) as f32) as usize;
                    let fy = (y0 as f32 + dy * t).round().clamp(1.0, (h - 2) as f32) as usize;
                    mag(p, fx, fy)
                })
                .fold(0.0f32, f32::max)
        };
        let (pa, pb) = (peak(&ia), peak(&ib));
        if pb.is_nan() || pb <= 0.0 {
            continue;
        }
        let r2 = (pa / pb).powi(2);
        if r2 > 1.0 + 1e-3 {
            let s2 = (B * B - r2 * A * A) / (r2 - 1.0);
            if s2 > 0.0 {
                sig.push(s2.sqrt());
            }
        }
    }
    if sig.len() < 100 {
        return None;
    }
    let i = sig.len() / 10;
    Some(*sig.select_nth_unstable_by(i, f32::total_cmp).1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(mut seed: u32) -> impl FnMut() -> f32 {
        move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 - 0.5
        }
    }

    /// Discs of several sizes crossed by bars (sharp edges in every direction), blurred by `sigma`.
    fn scene(w: usize, h: usize, sigma: f32) -> Rgb32f {
        let mut v = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let (cx, cy) = ((x % 64) as f32 - 32.0, (y % 64) as f32 - 32.0);
                let disc = cx * cx + cy * cy < (6.0 + (x / 64 % 4) as f32 * 5.0).powi(2);
                let bar = (x / 9 + y / 23) % 7 == 0;
                v[y * w + x] = if disc ^ bar { 0.6 } else { 0.08 };
            }
        }
        let v = blur(&v, w, h, &taps(sigma));
        let mut r = rng(0x2545_f491);
        Rgb32f { width: w, height: h, data: v.iter().map(|&p| [p * (1.0 + 0.02 * r()); 3]).collect() }
    }

    /// Mean absolute horizontal step of log luminance: what deblurring an edge raises.
    fn sharpness(img: &Rgb32f) -> f32 {
        let l: Vec<f32> = luminance(img).iter().map(|v| v.ln()).collect();
        l.windows(2).map(|p| (p[1] - p[0]).abs()).sum::<f32>() / l.len() as f32
    }

    #[test]
    fn measured_blur_follows_the_blur_applied() {
        let s1 = estimate(&scene(384, 384, 1.0)).expect("edges");
        let s2 = estimate(&scene(384, 384, 2.0)).expect("edges");
        assert!(s2 > s1 * 1.4, "twice the blur measures wider: {s1} vs {s2}");
        assert!((0.6..1.5).contains(&s1), "a 1 px blur measures near 1 px: {s1}");
    }

    #[test]
    fn deblur_sharpens_edges_but_not_flat_grain() {
        let blurred = scene(256, 256, 1.2);
        let mut out = blurred.clone();
        apply(&mut out, 1.2, 1.0);
        assert!(sharpness(&out) > sharpness(&blurred) * 1.15, "edges sharper");

        let mut r = rng(7);
        let grain = Rgb32f { width: 128, height: 128, data: (0..128 * 128).map(|_| [0.2 * (1.0 + 0.3 * r()); 3]).collect() };
        let mut g = grain.clone();
        apply(&mut g, 1.2, 1.0);
        let change = g.data.iter().zip(&grain.data).map(|(a, b)| (a[1] / b[1]).ln().abs()).sum::<f32>() / g.data.len() as f32;
        assert!(change < 0.02, "flat grain left as it is: mean change {change}");
    }

    #[test]
    fn deblur_keeps_each_pixels_colour() {
        let mut c = scene(128, 128, 1.2);
        c.data.iter_mut().for_each(|p| *p = [p[0] * 1.5, p[1], p[2] * 0.5]);
        let before = c.data.clone();
        apply(&mut c, 1.2, 1.0);
        assert!(c.data != before, "changed");
        for (a, b) in c.data.iter().zip(&before) {
            assert!((a[0] / a[1] - b[0] / b[1]).abs() < 1e-3 && (a[2] / a[1] - b[2] / b[1]).abs() < 1e-3);
        }
    }
}
