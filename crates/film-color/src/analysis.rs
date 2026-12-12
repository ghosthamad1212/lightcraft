//! Measuring a frame or a roll once, to fill [`Settings`].
//!
//! Everything is measured in each layer's log10 exposure (after stages 0 to 4), where a grey
//! is a line `x_r = a_r + b_r·x_g`, `x_b = a_b + b_b·x_g` and a white balance is an offset.
//!
//! - **Base** ([`estimate_base`]): the clearest film in the band outside the picture (the
//!   rebate and the gaps between frames), from the brightest few per cent of that band, as the
//!   higher of two robust estimates (median and a one-sigma trimmed mean) so that dust, edge
//!   print and light falloff cannot pull it down.
//! - **Grey candidates** ([`FrameStats::measure`]): inside the border buffer, pixels close to
//!   the grey axis after a first balance. Saturated areas (a lawn, a sky) drop out.
//! - **Balance** ([`Balance`]): a picked neutral, a frame's own grey candidates, or a line fitted
//!   to the grey candidates of the whole roll, which gives each of red and blue an offset and a
//!   slope against green (the slope removes a tone-dependent cast, crossover).
//! - **Illuminant gate**: when nearly all of a frame's grey candidates lean the same way along
//!   the warm–cool axis, the lean is the scene's light (tungsten, shade), not the film; only
//!   part of it is removed ([`MeasureOptions::cast_keep`] stays).
//! - **Exposure**: a frame's typical tone moves toward mid-grey, but only partly away from the
//!   roll's level ([`MeasureOptions::under_correction`], [`MeasureOptions::over_correction`]),
//!   so a night frame stays dark and a snow frame stays bright.
//!
//! The defaults are reasoned starting points, not values fitted to real rolls.

use crate::pipeline::{Front, Settings};
use crate::{MID_GREY, MIN_TRANSMITTANCE};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureOptions {
    /// Fraction of each edge left out of the analysis (the border buffer).
    pub border: f32,
    /// Most samples read from a frame (an even stride over the analysed area).
    pub max_samples: usize,
    /// Largest distance from the grey axis, in log10 exposure, for a grey candidate.
    pub chroma_limit: f32,
    /// Share of grey candidates that must lean the same way for a lean to count as the
    /// scene's light.
    pub cast_agree: f32,
    /// Share of such a lean that is kept (0 removes all of it).
    pub cast_keep: f32,
    /// Share of the gap between a darker-than-roll frame's level and the roll's that exposure
    /// corrects (1: every frame to mid-grey; 0: the roll's exposure for all).
    pub under_correction: f32,
    /// The same for a brighter-than-roll frame.
    pub over_correction: f32,
    /// A frame whose own balance is further than this (log10) from the roll's in any channel is
    /// flagged.
    pub outlier: f32,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            border: 0.08,
            max_samples: 250_000,
            chroma_limit: 0.06,
            cast_agree: 0.75,
            cast_keep: 0.35,
            under_correction: 0.75,
            over_correction: 0.6,
            outlier: 0.15,
        }
    }
}

/// The base: the clearest film in the outer `band` (fraction of each edge) of the scan, linear
/// values after stage 0. `None` when the band holds no usable pixel.
pub fn estimate_base(front: &Front, pixels: &[[f32; 3]], w: usize, h: usize, band: f32) -> Option<[f32; 3]> {
    if w == 0 || h == 0 || pixels.len() < w * h {
        return None;
    }
    let (bx, by) = (((w as f32 * band).ceil() as usize).max(1), ((h as f32 * band).ceil() as usize).max(1));
    let mut ring: Vec<[f32; 3]> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if x < bx || x >= w.saturating_sub(bx) || y < by || y >= h.saturating_sub(by) {
                let p = pixels[y * w + x].map(|v| front.transfer.decode(v));
                if p.iter().all(|v| v.is_finite() && *v > MIN_TRANSMITTANCE) {
                    ring.push(p);
                }
            }
        }
    }
    if ring.is_empty() {
        return None;
    }
    ring.sort_by(|a, b| (b[0] + b[1] + b[2]).total_cmp(&(a[0] + a[1] + a[2])));
    let n = (ring.len() / 50).max(16).min(ring.len());
    let top = &ring[..n];
    Some(core::array::from_fn(|c| {
        let mut v: Vec<f32> = top.iter().map(|p| p[c]).collect();
        v.sort_by(f32::total_cmp);
        let median = v[v.len() / 2];
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let sd = (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / v.len() as f32).sqrt();
        let kept: Vec<f32> = v.iter().copied().filter(|x| (x - mean).abs() <= sd + 1e-9).collect();
        let trimmed = if kept.is_empty() { mean } else { kept.iter().sum::<f32>() / kept.len() as f32 };
        median.max(trimmed)
    }))
}

/// The base of a roll: the per-channel median of its frames' bases.
pub fn roll_base(bases: &[[f32; 3]]) -> Option<[f32; 3]> {
    if bases.is_empty() {
        return None;
    }
    Some(core::array::from_fn(|c| median(&mut bases.iter().map(|b| b[c]).collect::<Vec<_>>())))
}

/// One frame's measurement, in log10 exposure (stages 0 to 4).
#[derive(Clone, Debug, PartialEq)]
pub struct FrameStats {
    /// Grey candidates (at most a few thousand, an even subsample).
    pub greys: Vec<[f32; 3]>,
    /// Share of all samples that are grey candidates.
    pub grey_share: f32,
    /// Median of each sample's mean log exposure: the frame's level.
    pub level: f32,
    /// An even subsample of all samples, for pooling over a roll.
    pub kept: Vec<[f32; 3]>,
    /// Number of samples read.
    pub samples: usize,
}

const MAX_KEPT: usize = 4096;

impl FrameStats {
    /// Measure a frame inside the border buffer. `None` when nothing usable is left.
    pub fn measure(front: &Front, pixels: &[[f32; 3]], w: usize, h: usize, o: &MeasureOptions) -> Option<Self> {
        if w == 0 || h == 0 || pixels.len() < w * h {
            return None;
        }
        let b = o.border.clamp(0.0, 0.45);
        let (x0, x1) = ((w as f32 * b) as usize, w - (w as f32 * b) as usize);
        let (y0, y1) = ((h as f32 * b) as usize, h - (h as f32 * b) as usize);
        let area = (x1.saturating_sub(x0)) * (y1.saturating_sub(y0));
        if area == 0 {
            return None;
        }
        let stride = ((area as f64 / o.max_samples.max(1) as f64).sqrt().ceil() as usize).max(1);
        let mut xs: Vec<[f32; 3]> = Vec::new();
        for y in (y0..y1).step_by(stride) {
            for x in (x0..x1).step_by(stride) {
                let v = front.log_exposure(pixels[y * w + x]);
                if v.iter().all(|c| c.is_finite() && *c > crate::curve::X_MIN) {
                    xs.push(v);
                }
            }
        }
        Self::from_samples(&xs, o)
    }

    /// The same from log-exposure samples already taken.
    pub fn from_samples(xs: &[[f32; 3]], o: &MeasureOptions) -> Option<Self> {
        if xs.is_empty() {
            return None;
        }
        let level = median(&mut xs.iter().map(|v| (v[0] + v[1] + v[2]) / 3.0).collect::<Vec<_>>());
        let greys = thin(grey_candidates(xs, o), MAX_KEPT);
        let grey_share = greys.len() as f32 / xs.len() as f32;
        Some(Self { greys, grey_share, level, kept: thin(xs.to_vec(), MAX_KEPT), samples: xs.len() })
    }
}

/// Pixels near the grey axis: a first balance from the channel medians, then three rounds of
/// keeping the samples within [`MeasureOptions::chroma_limit`] of grey and re-balancing on them.
/// When the first balance is too far off for any sample to qualify (a frame or roll dominated
/// by colour), the limit is widened, up to eight times, before narrowing back.
pub fn grey_candidates(xs: &[[f32; 3]], o: &MeasureOptions) -> Vec<[f32; 3]> {
    let med: [f32; 3] = core::array::from_fn(|c| median(&mut xs.iter().map(|v| v[c]).collect::<Vec<_>>()));
    let mut off = neutral_offsets(med);
    let mut limit = o.chroma_limit.max(1e-4);
    let mut greys: Vec<[f32; 3]> = Vec::new();
    let mut rounds = 0;
    while rounds < 3 {
        let next: Vec<[f32; 3]> = xs.iter().copied().filter(|v| distance_from_grey(*v, off) <= limit).collect();
        if next.len() < 8 {
            if limit >= 8.0 * o.chroma_limit {
                break;
            }
            limit *= 2.0;
            continue;
        }
        greys = next;
        let med: [f32; 3] = core::array::from_fn(|c| median(&mut greys.iter().map(|v| v[c]).collect::<Vec<_>>()));
        off = neutral_offsets(med);
        limit = (limit * 0.5).max(o.chroma_limit);
        rounds += 1;
    }
    greys
}

fn thin(v: Vec<[f32; 3]>, max: usize) -> Vec<[f32; 3]> {
    if v.len() <= max {
        return v;
    }
    let step = v.len().div_ceil(max);
    v.into_iter().step_by(step).collect()
}

/// The balance part of [`Settings`]: offsets, stretch and pivot of stage 5.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Balance {
    pub offset: [f32; 3],
    pub stretch: [f32; 3],
}

impl Balance {
    pub const NONE: Balance = Balance { offset: [0.0; 3], stretch: [1.0; 3] };

    /// The balance that makes a picked neutral (its log exposures) grey.
    pub fn from_neutral(x: [f32; 3]) -> Self {
        Self { offset: neutral_offsets(x), stretch: [1.0; 3] }
    }

    /// A frame's own balance, from its grey candidates (offsets only), with the illuminant gate.
    pub fn from_frame(f: &FrameStats, o: &MeasureOptions) -> Self {
        Self::fit(&f.greys, 1).gated(f, &Balance::NONE, o)
    }

    /// A line through grey candidates, red and blue against green. From one frame only offsets
    /// are fitted (its tonal range is too short to trust a slope); from two or more the slopes
    /// too, held to 0.8..1.25.
    pub fn fit(greys: &[[f32; 3]], frames: usize) -> Self {
        if greys.len() < 8 {
            return Self::NONE;
        }
        let gx: Vec<f32> = greys.iter().map(|v| v[1]).collect();
        let mut offset = [0.0; 3];
        let mut stretch = [1.0; 3];
        for c in [0usize, 2] {
            let cx: Vec<f32> = greys.iter().map(|v| v[c]).collect();
            let (a, b) = if frames >= 2 {
                let (_, b) = line(&gx, &cx);
                let b = b.clamp(0.8, 1.25);
                (mean(&cx) - b * mean(&gx), b)
            } else {
                (median(&mut cx.iter().zip(&gx).map(|(c, g)| c - g).collect::<Vec<_>>()), 1.0)
            };
            // channel → green: y = (x − a) / b
            stretch[c] = 1.0 / b;
            offset[c] = -a / b;
        }
        Self { offset, stretch }
    }

    /// The illuminant gate: when the frame's grey candidates nearly all lean the same way along
    /// the warm–cool axis against `reference` (the stock's or roll's own neutral), keep
    /// [`MeasureOptions::cast_keep`] of that lean instead of removing all of it.
    pub fn gated(mut self, f: &FrameStats, reference: &Balance, o: &MeasureOptions) -> Self {
        if f.greys.is_empty() {
            return self;
        }
        let warm = f.greys.iter().filter(|v| {
            let r = reference.apply(**v);
            r[0] > r[2]
        });
        let share = warm.count() as f32 / f.greys.len() as f32;
        if share.max(1.0 - share) >= o.cast_agree {
            let own = self.offset[0] - self.offset[2];
            let refd = reference.offset[0] - reference.offset[2];
            let keep = o.cast_keep.clamp(0.0, 1.0) * (own - refd);
            self.offset[0] -= keep / 2.0;
            self.offset[2] += keep / 2.0;
        }
        self
    }

    /// Log exposure after this balance.
    pub fn apply(&self, x: [f32; 3]) -> [f32; 3] {
        core::array::from_fn(|c| self.stretch[c] * x[c] + self.offset[c])
    }
}

/// The exposure offset that puts a level at mid-grey.
pub fn exposure_for(level: f32) -> f32 {
    libm::log10f(MID_GREY) - level
}

/// A roll: one base and one balance for all frames, exposure per frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RollAnalysis {
    pub base: [f32; 3],
    pub balance: Balance,
    /// Per frame: the exposure offset (stage 5) and whether the frame's own balance is far from
    /// the roll's.
    pub frames: Vec<(f32, bool)>,
}

impl RollAnalysis {
    /// Pool the frames' samples (measured with the same base), find the grey candidates of the
    /// whole roll, fit one balance, and set
    /// each frame's exposure with partial correction toward the roll's level.
    pub fn new(base: [f32; 3], frames: &[FrameStats], o: &MeasureOptions) -> Option<Self> {
        let usable = frames.iter().filter(|f| !f.kept.is_empty()).count();
        let pooled: Vec<[f32; 3]> = frames.iter().flat_map(|f| f.kept.iter().copied()).collect();
        let greys = grey_candidates(&pooled, o);
        if greys.len() < 8 {
            return None;
        }
        let balance = Balance::fit(&greys, usable);
        let levels: Vec<f32> = frames.iter().map(|f| level_after(f, &balance)).collect();
        let roll_level = median(&mut levels.clone());
        let frames = frames
            .iter()
            .zip(&levels)
            .map(|(f, &lv)| {
                let k = if lv < roll_level { o.under_correction } else { o.over_correction };
                let target = roll_level + k.clamp(0.0, 1.0) * (lv - roll_level);
                let own = Balance::from_frame(f, o);
                let far = own.offset.iter().zip(balance.offset).any(|(a, b)| (a - b).abs() > o.outlier);
                (exposure_for(target), far)
            })
            .collect();
        Some(Self { base, balance, frames })
    }

    /// Settings for frame `i` of the roll, on top of `user` (the user's own controls).
    pub fn settings_for(&self, i: usize, user: &Settings) -> Settings {
        let (exposure, _) = self.frames.get(i).copied().unwrap_or((0.0, false));
        Settings { base: self.base, balance: self.balance.offset, stretch: self.balance.stretch, pivot: [0.0; 3], exposure, ..*user }
    }
}

/// Settings for a single frame from its own measurement: own balance, full exposure correction.
pub fn frame_settings(base: [f32; 3], f: &FrameStats, o: &MeasureOptions, user: &Settings) -> Settings {
    let b = Balance::from_frame(f, o);
    Settings { base, balance: b.offset, stretch: b.stretch, pivot: [0.0; 3], exposure: exposure_for(level_after(f, &b)), ..*user }
}

/// The frame's level after a balance: its level as a grey, through the balance.
fn level_after(f: &FrameStats, b: &Balance) -> f32 {
    mean(&b.apply([f.level; 3]))
}

fn mean(v: &[f32]) -> f32 {
    if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 }
}

/// Offsets that make `x` grey, summing to zero (the mean is left to exposure).
fn neutral_offsets(x: [f32; 3]) -> [f32; 3] {
    let m = (x[0] + x[1] + x[2]) / 3.0;
    x.map(|v| m - v)
}

fn distance_from_grey(v: [f32; 3], off: [f32; 3]) -> f32 {
    let y: [f32; 3] = core::array::from_fn(|c| v[c] + off[c]);
    let m = (y[0] + y[1] + y[2]) / 3.0;
    y.iter().map(|c| (c - m).abs()).fold(0.0, f32::max)
}

/// Least-squares line `y = a + b·x`.
fn line(x: &[f32], y: &[f32]) -> (f32, f32) {
    let n = x.len() as f64;
    let (sx, sy) = (x.iter().map(|v| *v as f64).sum::<f64>(), y.iter().map(|v| *v as f64).sum::<f64>());
    let (mx, my) = (sx / n, sy / n);
    let sxx: f64 = x.iter().map(|v| (*v as f64 - mx).powi(2)).sum();
    let sxy: f64 = x.iter().zip(y).map(|(a, b)| (*a as f64 - mx) * (*b as f64 - my)).sum();
    if sxx < 1e-9 {
        return ((my - mx) as f32, 1.0);
    }
    let b = sxy / sxx;
    ((my - b * mx) as f32, b as f32)
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) }
}
