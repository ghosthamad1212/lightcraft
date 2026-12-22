//! What belongs to the scan rather than the film, measured once on the whole image: the film base
//! and each channel's black and white point, and a mid-tone balance that makes the scene average
//! grey. A host stores the result with the photo's settings, so every render of it (a draft, a
//! zoomed window, a full-size export) converts with the same numbers.

use crate::{
    Analysis, Converter, Encoding, Params, Tone, ValueHistogram, color,
    lanes::{self, LANES},
};

/// How the black and white points are found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipMethod {
    /// Each channel clips its own share of samples: the most contrast per channel, but a scene
    /// whose densest part is strongly coloured shifts that channel's point and tints the rest.
    #[default]
    Channel,
    /// The points are the colour of the samples that clip together, ranked by their overall
    /// density: black and white stay the colour the scene has there, so the clip leaves the
    /// colour balance alone.
    Shared,
}

impl ClipMethod {
    pub const ALL: [(ClipMethod, &'static str); 2] = [(ClipMethod::Channel, "channel"), (ClipMethod::Shared, "shared")];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, name)| *name == s).map(|(t, _)| *t)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _)| *t == self).map_or("channel", |(_, name)| name)
    }
}

/// The deepest the rebate search looks in from each edge, as a fraction of the side.
const REBATE_DEPTH: f32 = 0.10;

/// How a scan is measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureOptions {
    /// Fraction of each edge left out (film holder, sprocket holes, the border itself), 0..0.45.
    pub border: f32,
    /// Share of the brightest samples that may lie above the film base (dust, hot pixels).
    pub base_clip: f32,
    /// Shares of samples allowed beyond black and white.
    pub black_clip: f32,
    pub white_clip: f32,
    /// Bring each channel's median to the common one with a per-channel gamma (a grey scene
    /// average). Off: the black and white points are neutral and the scene keeps its own colour.
    pub neutral: bool,
    /// At most this many pixels are sampled (a regular grid over the image).
    pub max_samples: usize,
    /// Look for unexposed film in the strip the border leaves out, and take the film base from
    /// it when there is some; otherwise (and when off) the base is the brightest of the image.
    pub base_from_border: bool,
    pub clip: ClipMethod,
    /// Fit the grey line ([`crate::greyline`]) and write it into red's and blue's points; the
    /// balance then comes from the grey candidates. Falls back to the plain balance when the
    /// samples do not fix a line.
    pub grey_line: bool,
    /// On a roll (Adaptive): frames follow their own exposure only part of the way, so night
    /// frames stay dark.
    pub partial_exposure: bool,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            border: 0.15,
            base_clip: 0.001,
            black_clip: 0.01,
            white_clip: 0.003,
            neutral: true,
            max_samples: 1_000_000,
            base_from_border: true,
            clip: ClipMethod::Channel,
            grey_line: false,
            partial_exposure: false,
        }
    }
}

/// A measured scan: scan values in linear light, 0..1, per channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    /// The film base: the unexposed film, scene black.
    pub base: [f32; 3],
    /// The brightest value that still counts as exposed (the positive's black).
    pub black: [f32; 3],
    /// The densest value (the positive's white).
    pub white: [f32; 3],
    /// Per-channel mid-tone gammas that neutralise the scene's near-grey colours, or its median
    /// when it has too few (1 = none); see [`grey_balance`].
    pub balance: [f32; 3],
    /// The same from the scene's average density instead of its median: steadier on scenes
    /// with a large area of one colour, which pulls a median.
    pub balance_mean: [f32; 3],
    /// The base came from unexposed film in the border strip, not from the image.
    pub base_from_border: bool,
    /// Where a printer meters the frame: the centre-weighted mean density, as a scan value per
    /// channel ([`Samples::key`]); on a roll, drawn part of the way to the roll's. The print
    /// ([`crate::Tone::Paper`]) places it at a mid-tone. `None` when not measured.
    pub key: Option<[f32; 3]>,
    /// The key a frame is judged a dark scene against, and the print's contrast (its paper grade)
    /// is chosen for, as a scan value per channel: on a roll one between the roll's key and the
    /// frame's own. `None` for a frame measured alone: its own key.
    pub grade: Option<[f32; 3]>,
    /// The picture's own deep shadows, per channel: the scan value [`SHADOW_SHARE`] of the
    /// picture is thinner than. The print takes them into the paper's black, as a printer sets
    /// the exposure time so the darkest detail prints black. `None` when not measured.
    pub shadow: Option<[f32; 3]>,
    /// The scan value, per channel, that prints as bright as the key is meant to: on a roll, the
    /// key moved by how much denser or thinner the frame is than the frames showing the same
    /// scene, so near-identical pictures print alike however each was exposed. `None`: the key.
    pub placed: Option<[f32; 3]>,
    /// The frame's thin and dense ends for the second print ([`crate::second`]), on a roll only.
    pub ends: Option<crate::second::Ends>,
}

/// The share of the picture the print takes into the paper's black.
pub const SHADOW_SHARE: f32 = 0.02;

impl Measurement {
    /// The levels of this measurement for linear samples; with a `base` picked from the border,
    /// that base is black and the measured white point still applies. `None` when a channel has
    /// no range left between black and white.
    pub fn analysis(&self, base: Option<[f32; 3]>) -> Option<Analysis> {
        match base {
            Some(b) => Analysis::from_scan_values(b, b, self.white, Encoding::Linear),
            None => Analysis::from_scan_values(self.base, self.black, self.white, Encoding::Linear),
        }
    }
}

/// What a measurement reads from one scan: a grid of linear samples inside the border, and the
/// film base found in the border strip, if any. A roll combines several ([`crate::roll`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Samples {
    pub inner: Vec<[f32; 3]>,
    pub ring_base: Option<[f32; 3]>,
    /// The frame's mean density, weighted toward its centre (a Gaussian of 0.3 of the width and
    /// height around the middle), as a scan value per channel: what a printer's meter reads, the
    /// subject more than the corners.
    pub key: Option<[f32; 3]>,
    /// The picture in miniature: the mean density (log2, per channel) of each cell of a [`LAYOUT`]
    /// grid, row by row. Frames of one scene have alike layouts however they were
    /// exposed. Empty when not measured.
    pub layout: Vec<[f32; 3]>,
}

/// Columns and rows of [`Samples::layout`].
pub const LAYOUT: (usize, usize) = (12, 8);

/// Reads the samples of a `w × h` scan of linear samples (row-major, 0..1 per channel).
pub fn sample(pixels: &[[f32; 3]], w: usize, h: usize, o: &MeasureOptions) -> Result<Samples, String> {
    if pixels.len() < w.saturating_mul(h) {
        return Err("the image is smaller than its size says".into());
    }
    let border = if o.border.is_finite() { o.border.clamp(0.0, 0.45) } else { 0.0 };
    let (bx, by) = ((w as f32 * border) as usize, (h as f32 * border) as usize);
    let (x0, x1, y0, y1) = (bx, w.saturating_sub(bx), by, h.saturating_sub(by));
    if x1 <= x0 || y1 <= y0 {
        return Err("the border leaves no pixels to measure".into());
    }
    let area = (x1 - x0).saturating_mul(y1 - y0);
    let step = (libm::ceil(libm::sqrt(area as f64 / o.max_samples.max(1) as f64)) as usize).max(1);
    let mut inner = Vec::with_capacity(area / (step * step) + 1);
    let (cx, cy, sx, sy) = (w as f32 * 0.5, h as f32 * 0.5, w as f32 * 0.3, h as f32 * 0.3);
    let (mut wsum, mut lsum) = (0.0f64, [0.0f64; 3]);
    let mut cells = vec![(0.0f32, [0.0f32; 3]); LAYOUT.0 * LAYOUT.1];
    for y in (y0..y1).step_by(step) {
        let row = pixels.get(y * w..(y + 1) * w).unwrap_or_default();
        let dy = (y as f32 - cy) / sy;
        let mut from = x0;
        while from < x1 {
            let xs: [usize; LANES] = core::array::from_fn(|i| from + i * step);
            from += LANES * step;
            let start = inner.len();
            inner.extend(
                xs.iter()
                    .take_while(|x| **x < x1)
                    .filter_map(|x| row.get(*x))
                    .map(|p| p.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })),
            );
            let run = inner.get(start..).unwrap_or_default();
            let away = xs.map(|x| {
                let dx = (x as f32 - cx) / sx;
                -(dx * dx + dy * dy)
            });
            let weight = lanes::expf(&away);
            let density = log2_floored(run).map(|l| l.map(|v| -v));
            for (i, x) in xs.iter().enumerate().take(run.len()) {
                let wt = f64::from(weight[i]);
                wsum += wt;
                for (acc, d) in lsum.iter_mut().zip(&density) {
                    *acc -= wt * f64::from(d[i]);
                }
                let cell = (y - y0) * LAYOUT.1 / (y1 - y0) * LAYOUT.0 + (x - x0) * LAYOUT.0 / (x1 - x0);
                if let Some((n, sum)) = cells.get_mut(cell) {
                    *n += 1.0;
                    for (acc, d) in sum.iter_mut().zip(&density) {
                        *acc += d[i];
                    }
                }
            }
        }
    }
    let key = (wsum > 0.0).then(|| lsum.map(|l| libm::exp2f((l / wsum) as f32)));
    if inner.is_empty() {
        return Err("no pixels to measure".into());
    }
    let ring_base = if o.base_from_border && border > 0.0 {
        let bright = quantiles(&histogram(&inner), 1.0 - o.base_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?;
        // The rebate lies at the outer edge: search at most the outer tenth, so a wide buffer
        // does not bring picture into the search.
        let edge = border.min(REBATE_DEPTH);
        let (ex, ey) = ((w as f32 * edge) as usize, (h as f32 * edge) as usize);
        rebate_base(pixels, w, h, (ex, w.saturating_sub(ex), ey, h.saturating_sub(ey)), bright)
    } else {
        None
    };
    // a scan too small to fill the grid has no layout
    let layout = if cells.iter().all(|(n, _)| *n > 0.0) { cells.iter().map(|(n, sum)| sum.map(|d| d / n)).collect() } else { Vec::new() };
    Ok(Samples { inner, ring_base, key, layout })
}

/// Unexposed film (the rebate) in the strip outside `inner` (x0, x1, y0, y1), looked for block
/// by block and judged against the image right next to it, not against the whole image: a light
/// table or a lens is brighter in the middle than at the edges, so the rebate can be darker than
/// the brightest picture pixels in the centre and still be the thinnest film at the edge. A block
/// counts when it is flat (film base has no detail), short of clipping and not dark (the light
/// through sprocket holes clips or comes near it; the holder is black), and at least as bright on
/// every channel as nearly all of the picture beside it. Of those, the brightest cluster (bare
/// light through unclipped sprocket holes) is dropped. `None` when too few blocks qualify, or the
/// result is far darker than the picture's brightest (a strip of picture, not film).
fn rebate_base(pixels: &[[f32; 3]], w: usize, h: usize, inner: (usize, usize, usize, usize), bright: [f32; 3]) -> Option<[f32; 3]> {
    let (x0, x1, y0, y1) = inner;
    let strip = x0.min(y0);
    // blocks sized to the scan, not the strip: a rebate is a few percent of the frame however wide
    // a strip the buffer leaves out
    let bs = (w.min(h) / 60).clamp(4, (strip / 3).max(4));
    if strip < 4 || w < 2 * bs || h < 2 * bs {
        return None;
    }
    let at = |x: usize, y: usize| pixels.get(y * w + x).copied().filter(|p| p.iter().all(|v| v.is_finite()));
    // per-channel mean of a square of pixels
    let cell_mean = |x0: usize, y0: usize, size: usize| -> Option<[f32; 3]> {
        let (mut n, mut sum) = (0f32, [0f32; 3]);
        for y in y0..(y0 + size).min(h) {
            for x in x0..(x0 + size).min(w) {
                let p = at(x, y)?;
                for ch in 0..3 {
                    sum[ch] += p[ch];
                }
                n += 1.0;
            }
        }
        (n > 0.0).then(|| sum.map(|v| v / n))
    };
    // per-channel mean of a block, and the spread between the means of its 4x4 cells: averaging
    // each cell first keeps sensor noise in a thin channel (a camera scan's blue rebate is a few
    // percent of full scale) from hiding a flat rebate, while edges, holes and gradients still show
    let stats = |bx: usize, by: usize, size: usize| -> Option<([f32; 3], [f32; 3])> {
        let cell = (size / 4).max(1);
        let mut cells: Vec<[f32; 3]> = Vec::with_capacity(16);
        for cy in 0..4 {
            for cx in 0..4 {
                cells.push(cell_mean(bx + cx * cell, by + cy * cell, cell)?);
            }
        }
        let mean = [0, 1, 2].map(|ch| cells.iter().map(|c| c[ch]).sum::<f32>() / 16.0);
        let cv = [0, 1, 2].map(|ch| {
            let var = cells.iter().map(|c| (c[ch] - mean[ch]).powi(2)).sum::<f32>() / 16.0;
            var.sqrt() / mean[ch].max(1e-6)
        });
        Some((mean, cv))
    };
    // the thinnest picture beside a point: the 99th percentile, per channel and of the channel
    // sum, of cell means (the same size as a block's cells, so both sides carry the same noise) in
    // a window just inside
    let beside = |cx: usize, cy: usize| -> Option<([f32; 3], f32)> {
        let (r, cell) = (3 * bs, (bs / 4).max(1));
        let (ix, iy) = (cx.clamp(x0, x1 - 1), cy.clamp(y0, y1 - 1));
        let (wx0, wx1) = (ix.saturating_sub(r).max(x0), (ix + r).min(x1));
        let (wy0, wy1) = (iy.saturating_sub(r).max(y0), (iy + r).min(y1));
        let mut v: [Vec<f32>; 3] = Default::default();
        let mut sums = Vec::new();
        for y in (wy0..wy1.saturating_sub(cell - 1)).step_by(cell) {
            for x in (wx0..wx1.saturating_sub(cell - 1)).step_by(cell) {
                let Some(p) = cell_mean(x, y, cell) else { continue };
                for ch in 0..3 {
                    v[ch].push(p[ch]);
                }
                sums.push(p[0] + p[1] + p[2]);
            }
        }
        sums.sort_by(f32::total_cmp);
        let mut out = [0.0; 3];
        for ch in 0..3 {
            v[ch].sort_by(f32::total_cmp);
            out[ch] = *v[ch].get(v[ch].len() * 99 / 100)?;
        }
        Some((out, *sums.get(sums.len() * 99 / 100)?))
    };
    let mut blocks: Vec<[f32; 3]> = Vec::new();
    // how much brighter than the thinnest picture beside it each block is
    let mut clear: Vec<(usize, usize, [f32; 3], f32)> = Vec::new();
    for by in (0..h - bs + 1).step_by(bs) {
        for bx in (0..w - bs + 1).step_by(bs) {
            let outside = bx + bs <= x0 || bx >= x1 || by + bs <= y0 || by >= y1;
            if !outside {
                continue;
            }
            let Some((mean, cv)) = stats(bx, by, bs) else { continue };
            let flat = cv.iter().all(|c| *c < 0.04);
            let usable = mean.iter().all(|v| (0.002..0.97).contains(v));
            if !(flat && usable) {
                continue;
            }
            // as bright overall as the thinnest picture beside it, and close in every channel: a
            // scene's deepest shadows reach the base in one layer, and the light still varies a
            // little between the rebate and the window
            let Some((near, near_sum)) = beside(bx + bs / 2, by + bs / 2) else { continue };
            let level = mean.iter().sum::<f32>() >= near_sum * 0.97;
            if level && mean.iter().zip(near).all(|(m, n)| *m >= n * 0.9) {
                blocks.push(mean);
                clear.push((bx, by, mean, mean.iter().sum::<f32>() / near_sum.max(1e-6)));
            }
        }
    }
    if blocks.len() < 3 {
        return None;
    }
    let sum = |p: &[f32; 3]| p[0] + p[1] + p[2];
    // the fallback below takes only blocks clearly brighter than the picture beside them: unexposed
    // film is, a flat bright sky running into the strip is not
    // and even across the strip, as a block next to it is (unexposed film is; a gradient of the
    // picture running into the edge is not)
    let even = |a: &[f32; 3], b: &[f32; 3]| (0..3).all(|ch| (a[ch] / b[ch].max(1e-6) - 1.0).abs() < 0.01);
    let clear_blocks: Vec<[f32; 3]> = clear
        .iter()
        .filter(|(bx, by, m, c)| {
            *c >= 1.1
                && clear.iter().any(|(ox, oy, om, _)| {
                    let across = if *bx < x0 || *bx >= x1 { *oy == *by && ox.abs_diff(*bx) == bs } else { *ox == *bx && oy.abs_diff(*by) == bs };
                    across && even(m, om)
                })
        })
        .map(|(_, _, m, _)| *m)
        .collect();
    blocks.sort_by(|a, b| sum(a).total_cmp(&sum(b)));
    // per channel, the median of the blocks within 25 % (darker side) or 10 % of `reference`
    let base_near = |reference: f32, below: f32, above: f32| -> Option<[f32; 3]> {
        let near: Vec<&[f32; 3]> = blocks.iter().filter(|p| sum(p) >= reference * below && sum(p) <= reference * above).collect();
        let mut base = [0.0f32; 3];
        for (ch, b) in base.iter_mut().enumerate() {
            let mut v: Vec<f32> = near.iter().map(|p| p[ch]).collect();
            v.sort_by(f32::total_cmp);
            *b = *v.get(v.len() / 2)?;
        }
        Some(base)
    };
    // The darker part of the rebate first: a light leak or a sprocket hole only brightens it.
    let base = base_near(sum(blocks.get(blocks.len() * 3 / 10)?), 0.0, 1.25)?;
    if sum(&base) >= sum(&bright) * 0.8 {
        return Some(base);
    }
    // Under light that falls off towards the scan's edges, part of the rebate (a corner, the
    // middle of a long side) reads well below the picture's thinnest areas: then the brightest
    // part of the rebate, nearest the light the picture had, if it is a part, not a few blocks.
    let mut blocks = clear_blocks;
    if blocks.len() < 3 {
        return None;
    }
    blocks.sort_by(|a, b| sum(a).total_cmp(&sum(b)));
    let top = sum(blocks.get(blocks.len() * 9 / 10)?);
    let near: Vec<[f32; 3]> = blocks.into_iter().filter(|p| sum(p) >= top * 0.9 && sum(p) <= top * 1.1).collect();
    if near.len() < 3 {
        return None;
    }
    let mut base = [0.0f32; 3];
    for (ch, b) in base.iter_mut().enumerate() {
        let mut v: Vec<f32> = near.iter().map(|p| p[ch]).collect();
        v.sort_by(f32::total_cmp);
        *b = *v.get(v.len() / 2)?;
    }
    (sum(&base) >= sum(&bright) * 0.8).then_some(base)
}

/// The share of the picture whose density tells whether it holds a small lamp.
const LAMP_SHARE: f32 = 0.0003;
/// How far (stops of density, mean of the channels) the densest [`LAMP_SHARE`] may lie past the
/// white point before it counts as a lamp: a picture of cloth and walls stays under it.
const LAMP_FROM: f32 = 0.3;
/// The most density past [`LAMP_FROM`] that counts, in stops.
const LAMP_MOST: f32 = 1.0;
/// How far the white point moves toward a lamp, per stop of density counted. Tuned like the
/// print's constants ([`crate::print`]).
const LAMP_ROOM: f32 = 0.5;

/// How much denser (stops, mean of the channels) the white point of the frame binned in `px`, measured alone
/// as `own`, should lie to leave room for a small lamp in the picture; 0 without one. A chandelier
/// or a street light covers less of the frame than the white clip leaves out, so the levels ignore
/// it and take the next brightest thing, white clothes or a lit wall, to paper white; a print
/// holds those below the lamp.
pub(crate) fn lamp_room(px: &ValueHistogram, own: &Measurement) -> f32 {
    let Some(densest) = quantiles(px, LAMP_SHARE) else { return 0.0 };
    let l = |v: f32| libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE));
    let past = (0..3).map(|c| l(own.white[c]) - l(densest[c])).sum::<f32>() / 3.0;
    if past.is_finite() { LAMP_ROOM * (past - LAMP_FROM).clamp(0.0, LAMP_MOST) } else { 0.0 }
}

/// `white` moved `room` stops denser ([`lamp_room`]), every channel's range growing by the same
/// share, so the picture's colours stay.
pub(crate) fn raise_white(black: [f32; 3], white: [f32; 3], room: f32) -> [f32; 3] {
    let l = |v: f32| libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE));
    let span = [0, 1, 2].map(|c| l(black[c]) - l(white[c]));
    let mean = (span[0] + span[1] + span[2]) / 3.0;
    if !(mean > 0.0 && room > 0.0) {
        return white;
    }
    [0, 1, 2].map(|c| libm::exp2f(l(white[c]) - room / mean * span[c]).max(crate::film::MIN_TRANSMITTANCE))
}

/// log2 of up to [`LANES`] samples per channel, no less than the thinnest transmittance; the lanes
/// past the end of `run` hold no sample.
fn log2_floored(run: &[[f32; 3]]) -> [[f32; LANES]; 3] {
    channels(run).map(|c| lanes::log2f(&lanes::map(&c, |v| v.max(crate::film::MIN_TRANSMITTANCE))))
}

/// Up to [`LANES`] samples channel by channel, 1 past the end of `run`.
fn channels(run: &[[f32; 3]]) -> [[f32; LANES]; 3] {
    let mut out = [[1.0; LANES]; 3];
    for (i, p) in run.iter().enumerate().take(LANES) {
        for ch in 0..3 {
            out[ch][i] = p[ch];
        }
    }
    out
}

/// The values of linear samples, binned on their sRGB encoding, which spreads the dense end over
/// many more bins than a linear scale would.
pub(crate) fn histogram(samples: &[[f32; 3]]) -> ValueHistogram {
    let mut hist = ValueHistogram::new();
    for run in samples.chunks(LANES) {
        let c = channels(run).map(|c| color::srgb_encode_lanes(&c));
        for i in 0..run.len() {
            hist.push([c[0][i], c[1][i], c[2][i]]);
        }
    }
    hist
}

/// Per-channel quantile `q`, in linear light, of a [`histogram`].
fn quantiles(hist: &ValueHistogram, q: f32) -> Option<[f32; 3]> {
    let mut out = [0.0; 3];
    for (ch, o) in out.iter_mut().enumerate() {
        *o = color::srgb_decode(hist.quantile(ch, q)?);
    }
    Some(out)
}

/// Measures a `w × h` scan of linear samples (row-major, 0..1 per channel).
pub fn measure(pixels: &[[f32; 3]], w: usize, h: usize, o: &MeasureOptions) -> Result<Measurement, String> {
    measure_samples(&sample(pixels, w, h, o)?, None, o)
}

/// Measures samples read by [`sample`]; `base` overrides the film base (a roll's shared one).
pub fn measure_samples(s: &Samples, base: Option<[f32; 3]>, o: &MeasureOptions) -> Result<Measurement, String> {
    measure_binned(s, &histogram(&s.inner), base, o)
}

/// [`measure_samples`] with the [`histogram`] of the samples.
pub(crate) fn measure_binned(s: &Samples, hist: &ValueHistogram, base: Option<[f32; 3]>, o: &MeasureOptions) -> Result<Measurement, String> {
    if s.inner.is_empty() {
        return Err("no pixels to measure".into());
    }
    let from_border = base.is_none() && s.ring_base.is_some();
    let base = match base.or(s.ring_base) {
        Some(b) => b,
        None => quantiles(hist, 1.0 - o.base_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
    };
    let px = s.inner.as_slice();
    let (mut black, white) = match o.clip {
        ClipMethod::Channel => (
            quantiles(hist, 1.0 - o.black_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
            quantiles(hist, o.white_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
        ),
        ClipMethod::Shared => shared_points(px, o.black_clip, o.white_clip).ok_or("empty histogram")?,
    };
    for (b, base) in black.iter_mut().zip(base) {
        *b = b.min(base);
    }
    let median = quantiles(hist, 0.5).ok_or("empty histogram")?;
    let mut m = Measurement {
        base,
        black,
        white,
        balance: [1.0; 3],
        balance_mean: [1.0; 3],
        base_from_border: from_border,
        key: s.key,
        grade: None,
        shadow: quantiles(hist, 1.0 - SHADOW_SHARE),
        placed: None,
        ends: None,
    };
    for ch in 0..3 {
        if m.white[ch] >= m.black[ch] {
            return Err("the scan has no tonal range between black and white (a flat image, or the border leaves too little)".into());
        }
    }
    if o.neutral
        && o.grey_line
        && let Some(fit) = crate::greyline::fit(&[s.inner.as_slice()], &m)
    {
        let mut lined = fit.apply(&m);
        // then the near-grey colours made grey: the bend the line leaves in the mid-tones
        lined.balance = grey_balance(&lined, px).unwrap_or_else(|| neutral_balance(&lined, fit.typical));
        lined.balance_mean = lined.balance;
        return Ok(lined);
    }
    if o.neutral {
        m.balance = grey_balance(&m, px).unwrap_or_else(|| neutral_balance(&m, median));
        m.balance_mean = neutral_balance(&m, log_mean(px));
    }
    Ok(m)
}

/// The geometric mean of linear samples, per channel: their mean density.
pub(crate) fn log_mean(px: &[[f32; 3]]) -> [f32; 3] {
    let mut log_sum = [0.0f64; 3];
    for run in px.chunks(LANES) {
        for (acc, l) in log_sum.iter_mut().zip(log2_floored(run)) {
            for v in l.iter().take(run.len()) {
                *acc += f64::from(*v);
            }
        }
    }
    log_sum.map(|v| libm::exp2f((v / px.len().max(1) as f64) as f32))
}

/// The scene medians and mean densities of `s`, whose [`histogram`] is `hist`.
pub(crate) fn typical(s: &Samples, hist: &ValueHistogram) -> Option<([f32; 3], [f32; 3])> {
    Some((quantiles(hist, 0.5)?, log_mean(&s.inner)))
}

/// Black and white for [`ClipMethod::Shared`]: samples ranked by overall density (the sum of
/// their log values); each point is the mean colour of a narrow band of samples at the clip
/// share from its end.
fn shared_points(px: &[[f32; 3]], black_clip: f32, white_clip: f32) -> Option<([f32; 3], [f32; 3])> {
    let key = |p: &[f32; 3]| p.iter().map(|v| libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE))).sum::<f32>();
    let mut order: Vec<(f32, usize)> = px.iter().enumerate().map(|(i, p)| (key(p), i)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = order.len();
    if n == 0 {
        return None;
    }
    let band = (n / 500).max(8).min(n);
    let mean_of = |from: usize| {
        let from = from.min(n - band);
        let mut acc = [0.0f64; 3];
        for (_, i) in &order[from..from + band] {
            for (a, v) in acc.iter_mut().zip(px[*i]) {
                *a += f64::from(libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE)));
            }
        }
        acc.map(|v| libm::exp2f((v / band as f64) as f32))
    };
    let share = |c: f32| (if c.is_finite() { c.clamp(0.0, 0.5) } else { 0.0 } * n as f32) as usize;
    let white = mean_of(share(white_clip));
    let black = mean_of((n - 1).saturating_sub(share(black_clip)).saturating_sub(band - 1));
    Some((black, white))
}

/// How far (natural log) a channel of a balanced positive may sit from the mean of the three for
/// [`grey_balance`] to count the sample as grey: about 15 %.
const GREY_TOLERANCE: f32 = 0.15;

/// The balance that makes the scene's near-grey colours grey. Starts from the levels alone (no
/// balance), keeps the mid-tone samples whose positive is within [`GREY_TOLERANCE`] of grey, makes
/// their mean density grey, and repeats with that balance. A median is pulled by whatever colour
/// fills most of the frame (a teal sofa, a warm wall); the grey colours a scene almost always has
/// (white cloth, concrete, shadows) are not. `None` when fewer than 2 % of the samples look grey.
/// On the spectral model this keeps the chart's greys within 2 ΔE of grey on average where half
/// the frame is one colour, against 25 for the median (`report_grey_pixel_balance`).
pub(crate) fn grey_balance(m: &Measurement, px: &[[f32; 3]]) -> Option<[f32; 3]> {
    greys(m, px).map(|g| g.balance)
}

/// The near-grey samples [`grey_balance`] balances on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Greys {
    pub balance: [f32; 3],
    /// Their share of all the samples.
    pub share: f32,
}

/// [`grey_balance`], with the samples it rests on.
pub(crate) fn greys(m: &Measurement, px: &[[f32; 3]]) -> Option<Greys> {
    let a = m.analysis(None)?;
    let step = (px.len() / 200_000).max(1);
    let total = px.len().div_ceil(step);
    // Everything but the balance is the same in every round: the levelled positives and the
    // samples' logs are taken once.
    let levels = Converter::new(&a, &Params { tone: Tone::Linear, ..Params::default() }, Encoding::Linear, None);
    let picked: Vec<[f32; 3]> = px.iter().step_by(step).copied().collect();
    let runs: Vec<Run> =
        picked.chunks(LANES).map(|run| Run { positive: levels.positive_lanes(&channels(run)), log: log2_floored(run), len: run.len() }).collect();
    let mut balance = None;
    let mut b = [1.0; 3];
    for _ in 0..4 {
        let c = Converter::new(&a, &Params { tone: Tone::Linear, balance: b, ..Params::default() }, Encoding::Linear, None);
        let mut log_sum = [0.0f64; 3];
        let mut n = 0usize;
        for run in &runs {
            let o = c.balanced_lanes(&run.positive);
            let l = o.map(|v| lanes::logf(&lanes::map(&v, |v| v.max(1e-4))));
            for i in 0..run.len {
                let g = (l[0][i] + l[1][i] + l[2][i]) / 3.0;
                if (0.03..0.9).contains(&((o[0][i] + o[1][i] + o[2][i]) / 3.0)) && l.iter().all(|v| (v[i] - g).abs() < GREY_TOLERANCE) {
                    for (acc, v) in log_sum.iter_mut().zip(&run.log) {
                        *acc += f64::from(v[i]);
                    }
                    n += 1;
                }
            }
        }
        if n * 50 < total {
            break;
        }
        b = neutral_balance(m, log_sum.map(|v| libm::exp2f((v / n as f64) as f32)));
        balance = Some(Greys { balance: b, share: n as f32 / total as f32 });
    }
    balance
}

/// Up to [`LANES`] samples as [`greys`] reads them in every round.
struct Run {
    /// The levelled positive, before any balance.
    positive: [[f32; LANES]; 3],
    /// log2 of the scan values.
    log: [[f32; LANES]; 3],
    len: usize,
}

/// Per-channel gammas that bring each channel's `typical` positive (a median or mean scan value)
/// to the geometric mean of the three: the scene averages grey, black and white stay put.
pub(crate) fn neutral_balance(m: &Measurement, typical: [f32; 3]) -> [f32; 3] {
    let Some(a) = m.analysis(None) else { return [1.0; 3] };
    let c = Converter::new(&a, &Params { tone: Tone::Linear, ..Params::default() }, Encoding::Linear, None);
    let out = c.convert(typical).map(|v| v.clamp(1e-3, 0.999));
    let target = (libm::logf(out[0]) + libm::logf(out[1]) + libm::logf(out[2])) / 3.0;
    out.map(|v| {
        let b = target / libm::logf(v);
        if b.is_finite() { b.clamp(0.4, 2.5) } else { 1.0 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RANGE_STOPS, film};

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];

    /// A synthetic negative: a log ramp of scene exposures across the width, with a cast in the
    /// blue mid-tones the neutral balance should take out, framed by a border of film base.
    fn scan(w: usize, h: usize) -> Vec<[f32; 3]> {
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let inside = x >= w / 10 && x < w - w / 10 && y >= h / 10 && y < h - h / 10;
                let s = x as f32 / (w - 1) as f32;
                let e = libm::exp2f(s * RANGE_STOPS);
                px.push(if inside {
                    [film::transmittance(e, BASE[0]), film::transmittance(e, BASE[1]), film::transmittance(e, BASE[2]) * 0.8]
                } else {
                    BASE
                });
            }
        }
        px
    }

    #[test]
    fn measures_base_levels_and_balance_of_a_synthetic_negative() {
        let (w, h) = (300, 200);
        let px = scan(w, h);
        let m = measure(&px, w, h, &MeasureOptions { border: 0.12, ..MeasureOptions::default() }).unwrap();
        for ch in 0..3 {
            assert!(m.white[ch] < m.black[ch] && m.black[ch] <= m.base[ch] * 1.01, "{m:?}");
        }
        assert!(m.balance[2] != 1.0, "the blue cast gets a balance: {m:?}");
        // With the border in the measured area, the base is the border.
        let framed = measure(&px, w, h, &MeasureOptions { border: 0.0, ..MeasureOptions::default() }).unwrap();
        for ch in 0..3 {
            assert!((framed.base[ch] - BASE[ch]).abs() < 0.01, "{framed:?}");
        }
        let a = m.analysis(None).unwrap();
        assert!(a.white.iter().zip(a.black).all(|(w, b)| *w > b));
        // A picked base is black; the measured white point stays.
        let picked = m.analysis(Some(BASE)).unwrap();
        assert_eq!(picked.base, BASE);
        assert_eq!(picked.black, [1.0; 3]);
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        assert!(measure(&[], 0, 0, &MeasureOptions::default()).is_err());
        assert!(measure(&[[0.5; 3]; 4], 10, 10, &MeasureOptions::default()).is_err(), "short buffer");
        assert!(measure(&[[0.5; 3]; 100], 10, 10, &MeasureOptions::default()).is_err(), "flat image");
        let px = scan(40, 30);
        assert!(measure(&px, 40, 30, &MeasureOptions { border: f32::NAN, ..MeasureOptions::default() }).is_ok());
        // One sample has no range: an error too (this border leaves a 34 x 28 window, one step wide).
        assert!(measure(&px, 40, 30, &MeasureOptions { max_samples: 0, border: 0.08, ..MeasureOptions::default() }).is_err());
        let nan = vec![[f32::NAN, f32::INFINITY, -1.0]; 100];
        assert!(measure(&nan, 10, 10, &MeasureOptions::default()).is_err());
    }

    /// A frame as a camera sees it on a light table: a dark holder at the very edge, a strip of
    /// unexposed film with bright sprocket holes, and a scene that never reaches the base (no
    /// true black in it: its brightest scan value is a third of a stop of density under it).
    fn framed(w: usize, h: usize) -> Vec<[f32; 3]> {
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let edge = x.min(w - 1 - x).min(y).min(h - 1 - y);
                px.push(if edge < 3 {
                    [0.01; 3]
                } else if edge < 14 {
                    if y < 14 && (x / 10) % 3 == 0 { [0.99, 0.97, 0.95] } else { BASE }
                } else {
                    let s = (x - 14) as f32 / (w - 28) as f32;
                    let e = libm::exp2f(0.8 + s * (RANGE_STOPS - 0.8));
                    [film::transmittance(e, BASE[0]), film::transmittance(e, BASE[1]), film::transmittance(e, BASE[2])]
                });
            }
        }
        px
    }

    #[test]
    fn a_light_leak_at_the_edge_does_not_move_the_default_measurement() {
        // A frame with a strong red light leak along the left edge, 12 % of the width: on the
        // negative, dense, and densest in the red-recording layer.
        let (w, h) = (300, 200);
        let clean = framed(w, h);
        let mut leaked = clean.clone();
        for y in 0..h {
            for x in 14..36 {
                leaked[y * w + x] = [0.002, 0.05, 0.08];
            }
        }
        let o = MeasureOptions::default();
        let (a, b) = (measure(&clean, w, h, &o).unwrap(), measure(&leaked, w, h, &o).unwrap());
        for ch in 0..3 {
            for (pa, pb) in [(a.white[ch], b.white[ch]), (a.black[ch], b.black[ch]), (a.balance[ch], b.balance[ch])] {
                assert!((pa - pb).abs() <= pa.abs() * 0.02, "the leak moved the measurement: {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn the_base_comes_from_unexposed_film_in_the_border_when_there_is_some() {
        let (w, h) = (300, 200);
        let px = framed(w, h);
        let o = MeasureOptions { border: 0.1, ..MeasureOptions::default() };
        let m = measure(&px, w, h, &o).unwrap();
        assert!(m.base_from_border, "{m:?}");
        let inside = measure(&px, w, h, &MeasureOptions { base_from_border: false, ..o }).unwrap();
        assert!(!inside.base_from_border);
        for ch in 0..3 {
            assert!((m.base[ch] - BASE[ch]).abs() / BASE[ch] < 0.02, "border base {:?} vs {BASE:?}", m.base);
            // The image alone puts the base at its brightest scene value, too dense.
            assert!(inside.base[ch] < BASE[ch] * 0.9, "{inside:?}");
        }
        // No film in the strip (a scan cropped to the image): the image's own brightest values.
        let px = scan(w, h).into_iter().map(|p| if p == BASE { [0.01; 3] } else { p }).collect::<Vec<_>>();
        assert!(!measure(&px, w, h, &o).unwrap().base_from_border);
    }

    #[test]
    fn a_shared_clip_keeps_the_colour_of_a_neutral_scene_with_a_coloured_extreme() {
        // A grey ramp with a saturated blue patch denser in blue than any grey: a per-channel
        // clip takes blue's white from the patch and tints the greys yellow.
        let (w, h) = (200, 100);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let s = x as f32 / (w - 1) as f32;
                let e = if y < 10 && x > 150 { [2.0, 4.0, 200.0] } else { [libm::exp2f(s * 5.0); 3] };
                px.push([0, 1, 2].map(|ch| film::transmittance(e[ch], BASE[ch])));
            }
        }
        let o = MeasureOptions { border: 0.0, neutral: false, base_from_border: false, ..MeasureOptions::default() };
        let grey_at = |m: &Measurement| {
            let c = Converter::new(&m.analysis(None).unwrap(), &Params { tone: Tone::Linear, ..Params::default() }, Encoding::Linear, None);
            c.convert([0, 1, 2].map(|ch| film::transmittance(16.0, BASE[ch])))
        };
        let spread = |c: [f32; 3]| c.iter().cloned().fold(0.0f32, f32::max) / c.iter().cloned().fold(1.0f32, f32::min).max(1e-4);
        let per_channel = grey_at(&measure(&px, w, h, &o).unwrap());
        let shared = grey_at(&measure(&px, w, h, &MeasureOptions { clip: ClipMethod::Shared, ..o }).unwrap());
        std::eprintln!("a grey through per-channel clip {per_channel:?}, shared {shared:?}");
        assert!(spread(shared) < 1.1 && spread(per_channel) > spread(shared) * 1.2, "{per_channel:?} vs {shared:?}");
        assert_eq!(ClipMethod::parse("shared"), Some(ClipMethod::Shared));
    }

    /// [`framed`] lit unevenly: the light falls off by `falloff` from the centre to the corners,
    /// as a light table or a lens does, and the scene has a shadow almost at the base in the
    /// middle, where the light is brightest, and in a band all round just inside the border strip.
    fn falloff_frame_clean(w: usize, h: usize, falloff: f32) -> Vec<[f32; 3]> {
        let mut px = framed(w, h);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = ((x as f32 / w as f32 - 0.5) * 2.0, (y as f32 / h as f32 - 0.5) * 2.0);
                let k = 1.0 - falloff * (dx * dx + dy * dy) / 2.0;
                let edge = x.min(w - 1 - x).min(y).min(h - 1 - y);
                let p = &mut px[y * w + x];
                let centre = (x as isize - w as isize / 2).abs() < 20 && (y as isize - h as isize / 2).abs() < 20;
                if (edge >= 14 && centre) || (30..45).contains(&edge) {
                    *p = [0, 1, 2].map(|ch| film::transmittance(1.05, BASE[ch]));
                }
                *p = p.map(|v| (v * k).min(1.0));
            }
        }
        px
    }

    /// The same, drawn `scale` times larger, with uniform pixel noise of `noise` (relative, ±)
    /// such as a camera sensor adds to a thin channel. Noise only means something at a camera
    /// scan's pixel counts, where a block of rebate holds hundreds of pixels.
    fn falloff_frame(w: usize, h: usize, falloff: f32, noise: f32, scale: usize) -> Vec<[f32; 3]> {
        let small = falloff_frame_clean(w, h, falloff);
        let (sw, sh) = (w * scale, h * scale);
        let mut px = Vec::with_capacity(sw * sh);
        for y in 0..sh {
            for x in 0..sw {
                let p = small[(y / scale) * w + x / scale];
                let mut i = 0u32;
                px.push(p.map(|v| {
                    i += 1;
                    let hash = (x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663) ^ i.wrapping_mul(83_492_791);
                    let u = (hash.wrapping_mul(2_654_435_761) >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                    (v * (1.0 + noise * u)).min(1.0)
                }));
            }
        }
        px
    }

    #[test]
    fn the_rebate_is_found_under_light_that_falls_off_towards_the_edges() {
        let (w, h) = (300, 200);
        let o = MeasureOptions { border: 0.1, ..MeasureOptions::default() };
        // noise 0.15 is about the pixel spread of a camera scan's blue rebate (9%)
        for (falloff, noise, scale) in [(0.0, 0.0, 1), (0.05, 0.0, 1), (0.1, 0.0, 1), (0.0, 0.15, 6), (0.1, 0.15, 6)] {
            let px = falloff_frame(w, h, falloff, noise, scale);
            let m = measure(&px, w * scale, h * scale, &o).unwrap();
            assert!(m.base_from_border, "falloff {falloff}, noise {noise}: {m:?}");
            // the rebate as the edge's light leaves it: between the corners and the side middles
            for ch in 0..3 {
                let (lo, hi) = (BASE[ch] * (1.0 - falloff) * 0.98, BASE[ch] * (1.0 - falloff * 0.25) * 1.02);
                assert!((lo..=hi).contains(&m.base[ch]), "falloff {falloff}: base {:?}, rebate {BASE:?}", m.base);
            }
        }
    }

    #[test]
    fn a_flat_bright_area_at_the_edge_of_a_borderless_scan_is_not_taken_for_film() {
        // A scan cropped to the picture: a flat bright sky across the top, running into the strip.
        let (w, h) = (300, 200);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let s = if y < 60 { 0.9 } else { 0.2 + 0.6 * (x as f32 / w as f32) };
                let e = libm::exp2f(s * RANGE_STOPS);
                px.push([0, 1, 2].map(|ch| film::transmittance(e, BASE[ch])));
            }
        }
        let m = measure(&px, w, h, &MeasureOptions { border: 0.1, ..MeasureOptions::default() }).unwrap();
        assert!(!m.base_from_border, "{m:?}");
    }

    #[test]
    fn the_rebate_is_found_when_uneven_light_leaves_part_of_it_darker_than_the_picture() {
        // light that falls off over the top of the scan: the rebate there reads 45 % darker than
        // the thin middle of the picture; the rest of the rebate has the picture's light
        let (w, h) = (300usize, 200usize);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let light = if y < 60 { 0.55 } else { 1.0 };
                let rebate = x < 12 || x >= w - 12 || y < 12 || y >= h - 12;
                let thin = (120..180).contains(&x) && (80..120).contains(&y);
                let e = if rebate {
                    1.0
                } else if thin {
                    1.05
                } else {
                    2.0
                };
                [0, 1, 2].map(|ch| film::transmittance(e, BASE[ch]) * light)
            })
            .collect();
        let m = measure(&px, w, h, &MeasureOptions { border: 0.1, ..MeasureOptions::default() }).unwrap();
        assert!(m.base_from_border, "{m:?}");
        // the part of the rebate in the picture's light
        assert!((0..3).all(|ch| (m.base[ch] / BASE[ch] - 1.0).abs() < 0.05), "{:?} vs {:?}", m.base, BASE);
    }
}
