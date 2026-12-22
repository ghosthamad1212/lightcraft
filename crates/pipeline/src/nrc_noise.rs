//! The joint colour noise reduction's noise measurement, spread over the CPU's cores.
//!
//! The same measurement as `craft_develop::nrc_joint::noise_of_tiles`, bit for bit: the same samples, fitted by the same
//! arithmetic in the same order. There it runs on one core, which was a quarter of each noise reduction pass when a slider
//! changes the image before it. It belongs next to its twin in craft-libs once that can move.

use craft_develop::local::{NrcNoise, fit_nonneg_line};
use craft_develop::nrc_joint::{JointNoise, NoiseSample, noise_sample_stride};
use lightcraft_color::luminance_2020;
use lightcraft_raster::Rgb32f;

use crate::for_rows;

/// Samples measured by one task.
const RUN: usize = 2048;
/// Brightness bands the noise is fitted through, and the fewest samples a band needs.
const BANDS: usize = 16;
const BAND_MIN: usize = 32;

/// The noise model of `tiles` of a frame (linear RGB at output scale), or of a whole image given as the only tile.
pub fn noise_of_tiles(tiles: &[Rgb32f]) -> JointNoise {
    let stride = noise_sample_stride(tiles.iter().map(Rgb32f::len).sum());
    noise_from_samples(&tiles.iter().flat_map(|t| samples(t, stride)).collect::<Vec<_>>())
}

fn yuv(c: [f32; 3]) -> [f32; 3] {
    let y = luminance_2020(c);
    [y, c[0] - y, c[2] - y]
}

/// The noise samples of `img` every `stride` pixels, in pixel order.
fn samples(img: &Rgb32f, stride: usize) -> Vec<NoiseSample> {
    if img.width < 3 || img.height < 3 {
        return Vec::new();
    }
    let mut runs: Vec<Vec<NoiseSample>> = vec![Vec::new(); img.len().div_ceil(stride).div_ceil(RUN)];
    for_rows(&mut runs, 1, |k, run| {
        for run in run {
            run.reserve(RUN);
            run.extend((k * RUN..(k + 1) * RUN).map(|n| n * stride).take_while(|&i| i < img.len()).filter_map(|i| sample(img, i)));
        }
    });
    runs.concat()
}

/// Brightness and squared high-pass residuals at spacings 1, 2 and 4 of pixel `index`; `None` on the border and next to a value
/// that is not finite.
fn sample(img: &Rgb32f, index: usize) -> Option<NoiseSample> {
    let (x, y) = (index % img.width, index / img.width);
    let edge = x.min(y).min((img.width - 1 - x).min(img.height - 1 - y));
    if edge == 0 {
        return None;
    }
    let c = yuv(*img.data.get(index)?);
    let mut residual = [[0.0f32; 3]; 3];
    let mut brightness = 0.0;
    let mut valid = c.iter().all(|v| v.is_finite());
    for (residual, delta) in residual.iter_mut().zip([1usize, 2, 4]) {
        let delta = delta.min(edge);
        let mut m = [0.0f32; 3];
        for n in [index - delta, index + delta, index - delta * img.width, index + delta * img.width] {
            let p = yuv(*img.data.get(n)?);
            m = std::array::from_fn(|i| m[i] + 0.25 * p[i]);
        }
        *residual = std::array::from_fn(|i| (c[i] - m[i]).powi(2));
        brightness += m[0] / 3.0;
        valid &= m.iter().all(|v| v.is_finite());
    }
    valid.then_some((brightness.max(0.0), residual))
}

/// A band's mean brightness, sample count and noise variance of Y, R−Y and B−Y.
type Band = (f64, f64, [f64; 3]);

/// The noise model fitted to `samples`, which are in pixel order.
pub fn noise_from_samples(samples: &[NoiseSample]) -> JointNoise {
    // brightness order, ties in pixel order: compact keys (the bits `total_cmp` compares by, then the index)
    let mut keys: Vec<(i32, u32)> = samples
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let bits = s.0.to_bits() as i32;
            (bits ^ (((bits >> 31) as u32) >> 1) as i32, k as u32)
        })
        .collect();
    sort(&mut keys);
    let per = samples.len().div_ceil(BANDS).max(BAND_MIN);
    let mut bands: Vec<Option<Band>> = vec![None; keys.len().div_ceil(per)];
    for_rows(&mut bands, 1, |k, band| {
        for band in band {
            *band = keys.get(k * per..keys.len().min((k + 1) * per)).and_then(|keys| measure_band(samples, keys));
        }
    });
    let mut noise = JointNoise { model: NrcNoise { alpha: [0.0; 3], beta: [1e-14; 3] }, ymax: [0.0; 3], tolerance: 1.0 };
    for i in 0..3 {
        let pts: Vec<_> = bands.iter().flatten().map(|(y, n, variance)| (*y, variance[i], *n)).collect();
        if pts.is_empty() {
            continue;
        }
        let (a, b, top) = robust_line(&pts);
        noise.ymax[i] = top;
        noise.model.alpha[i] = a as f32;
        noise.model.beta[i] = (b as f32).max(1e-14);
    }
    noise
}

fn sort(keys: &mut [(i32, u32)]) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        keys.par_sort_unstable();
    }
    #[cfg(target_arch = "wasm32")]
    keys.sort_unstable();
}

/// The band of the samples at `keys`: per component the largest of the three spacings' median-square variances. Each kernel has
/// norm squared 1.25; larger spacings recover noise hidden by the positive spatial correlations of demosaiced RGB.
fn measure_band(samples: &[NoiseSample], keys: &[(i32, u32)]) -> Option<Band> {
    if keys.len() < BAND_MIN {
        return None;
    }
    let band: Vec<NoiseSample> = keys.iter().filter_map(|&(_, k)| samples.get(k as usize).copied()).collect();
    let y = band.iter().map(|p| p.0 as f64).sum::<f64>() / band.len() as f64;
    let mut r: Vec<f32> = Vec::with_capacity(band.len());
    let variance = std::array::from_fn(|i| {
        (0..3).fold(1e-14f64, |variance, scale| {
            r.clear();
            r.extend(band.iter().map(|p| p.1[scale][i]));
            let middle = r.len() / 2;
            let (_, median, _) = r.select_nth_unstable_by(middle, f32::total_cmp);
            variance.max(*median as f64 / (0.454_936_4 * 1.25))
        })
    });
    Some((y, band.len() as f64, variance))
}

/// The noise line `v = a·y + b` through the bands `(y, variance, weight)` and the brightest band it rests on: seeded from the
/// darker half, then all bands, those far above the line (texture) with a bounded and then fading weight.
fn robust_line(pts: &[(f64, f64, f64)]) -> (f64, f64, f32) {
    let (mut a, mut b) = fit_nonneg_line(&pts[..pts.len().div_ceil(2)]);
    let mut ymax = 0.0;
    for _ in 0..4 {
        let weighted: Vec<_> = pts
            .iter()
            .filter_map(|&(y, v, w)| {
                let excess = v / (a * y + b).max(1e-14);
                let fade = (5.0 - excess).clamp(0.0, 1.0);
                (fade > 0.0).then_some((y, v, w * (2.0 / excess.max(2.0)).powi(4) * fade))
            })
            .collect();
        if !weighted.is_empty() {
            (a, b) = fit_nonneg_line(&weighted);
            ymax = weighted.iter().map(|p| p.0 as f32).fold(0.0, f32::max);
        }
    }
    (a, b, ymax)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gradient with texture and pseudo-random noise that grows with brightness, and a few values that are not finite.
    fn noisy(w: usize, h: usize, seed: u32) -> Rgb32f {
        let mut state = seed;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        let mut img = Rgb32f::new(w, h);
        for (i, p) in img.data.iter_mut().enumerate() {
            let base = (i % w) as f32 / w as f32 + if (i / w) % 40 < 6 { 0.3 } else { 0.0 };
            *p = std::array::from_fn(|c| base * (1.0 + c as f32 * 0.2) + random() * (0.01 + 0.05 * base));
            if i % 9973 == 5000 {
                p[1] = f32::NAN;
            }
        }
        img
    }

    #[test]
    fn measures_exactly_what_the_shared_developer_measures() {
        // one sample per pixel, one in several, tiles, and images too small for a sample or a band
        let sets = [
            vec![noisy(300, 200, 1)],
            vec![noisy(900, 700, 2)],
            vec![noisy(128, 128, 3), noisy(128, 128, 4), noisy(64, 9, 5)],
            vec![noisy(2, 50, 6)],
            vec![noisy(5, 4, 7)],
            vec![],
        ];
        for tiles in sets {
            let shared = craft_develop::nrc_joint::noise_of_tiles(&tiles.iter().map(crate::bridge::to_craft_rgb32f).collect::<Vec<_>>());
            let ours = noise_of_tiles(&tiles);
            let bits = |n: &JointNoise| [n.model.alpha, n.model.beta, n.ymax].map(|v| v.map(f32::to_bits));
            assert_eq!(bits(&ours), bits(&shared), "{ours:?} vs {shared:?}");
        }
    }
}
