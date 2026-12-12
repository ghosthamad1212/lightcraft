//! The grey line: in a negative's density, the greys of one film under one light lie on a straight
//! line per channel against green, `D_red = a + b·D_green` (and blue likewise), whatever the
//! exposure. A frame's or a roll's grey-looking samples, with strongly coloured areas left out,
//! fix that line, and writing it into each channel's black and white points makes every grey
//! neutral from shadow to highlight: an offset per channel takes out a cast, the slope takes out
//! a cast that changes with tone (crossover), which no white balance can.
//!
//! Pooling the samples of a whole roll gives a better line than one frame: exposure moves a grey
//! along the line, not off it, so frames shot at different exposures add range rather than
//! confusion.
//!
//! On a roll, a frame lit by a light with a colour of its own (tungsten) leans off the roll's
//! line all over; [`lean`] tells that from a frame where a lawn or a sky fills a large area. The
//! roll takes most of such a cast out of that frame and, for a warm light, keeps some warmth, as a
//! print of a tungsten scene does. One frame alone has no line of the light to compare with, so
//! it gets no such correction.
//!
//! The thresholds are starting values, not measured ones.

use crate::{Measurement, film::MIN_TRANSMITTANCE};

/// Samples coloured more than this (in normalised density, on the plane across the grey axis)
/// are not grey.
const CHROMA_OUT: f32 = 0.08;
/// Inside a hue that covers a large area, samples coloured more than this are left out too.
const CHROMA_AREA: f32 = 0.04;
/// Weight falls with chroma at this scale.
const CHROMA_SCALE: f32 = 0.04;
/// A hue bin holding more than this share of all samples is a real coloured area (a lawn, a sky).
const AREA_SHARE: f32 = 0.03;
const HUE_BINS: usize = 36;
/// Fewer grey candidates than this, a green span under this (log2 density, about 0.25 D) or a
/// weighted residual over this (log2, about 0.05 D): too little to fit, keep the plain balance.
const MIN_CANDIDATES: usize = 300;
const MIN_SPAN: f32 = 0.83;
const MAX_RESIDUAL: f32 = 0.17;
/// Share of a warm light's cast a frame keeps when the roll takes the rest out.
pub const WARMTH_KEPT: f32 = 0.4;

/// The line fitted to a frame or a roll, written into a measurement's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// `D_c = offset_c + slope_c · D_green` (log2 density against the base); green is 0 and 1.
    pub offset: [f32; 3],
    pub slope: [f32; 3],
    /// The candidates' weighted typical transmittance, for the leftover mid-tone balance.
    pub typical: [f32; 3],
    pub candidates: usize,
}

fn density(v: f32, base: f32) -> f32 {
    libm::log2f(base.max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE))
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Fits the grey line to the samples of `frames` (one frame, or every frame of a roll), starting
/// from the points of `m`. `None` when the samples do not fix a line (too few greys, too little
/// range, or no straight line through them).
///
/// The fit is reweighted a few times: each sample's colour is its distance from the current
/// line (in each channel's share of its density range), samples far off it or in a hue that
/// covers a large area count less or not at all, and the line is fitted again. It starts from
/// every sample with a wide tolerance, so a poor first guess (points pulled by a large coloured
/// area) does not shut the greys out.
pub fn fit(frames: &[&[[f32; 3]]], m: &Measurement) -> Option<Fit> {
    let base = m.base;
    let db = [0, 1, 2].map(|ch| density(m.black[ch], base[ch]));
    let dw = [0, 1, 2].map(|ch| density(m.white[ch], base[ch]));
    let range = [0, 1, 2].map(|ch| dw[ch] - db[ch]);
    if range.iter().any(|r| r.is_nan() || *r <= 1e-3) {
        return None;
    }
    // Density and provisional levels of every sample inside the points.
    let mut pts: Vec<([f32; 3], [f32; 3])> = Vec::new();
    for px in frames.iter().flat_map(|f| f.iter()) {
        if px.iter().any(|v| !v.is_finite()) {
            continue;
        }
        let d = [0, 1, 2].map(|ch| density(px[ch], base[ch]));
        let t = [0, 1, 2].map(|ch| (d[ch] - db[ch]) / range[ch]);
        if t.iter().all(|v| (0.0..=1.0).contains(v)) {
            pts.push((d, t));
        }
    }
    if pts.len() < MIN_CANDIDATES {
        return None;
    }

    // The line, reweighted from a wide start.
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let mut offset = [0, 1, 2].map(|ch| if ch == 1 { 0.0 } else { median(pts.iter().map(|(d, _)| d[ch] - d[1]).collect()) });
    let mut slope = [1.0f32; 3];
    let spread = (0.10 + 0.05 * (frames.len().max(1) as f32 - 1.0)).min(0.40);
    let bin = |h: f32| (((h + core::f32::consts::PI) / core::f32::consts::TAU * HUE_BINS as f32) as usize).min(HUE_BINS - 1);
    let mut cand: Vec<([f32; 3], f32)> = Vec::new();
    let mut residual = f32::MAX;
    for round in 0..6 {
        let scale = (0.32 * libm::powf(0.5, round as f32)).max(CHROMA_SCALE);
        let (out, area_out) = ((scale * 2.0).max(CHROMA_OUT), (scale).max(CHROMA_AREA));
        let off = |d: &[f32; 3]| {
            let (r, b) = ((d[0] - offset[0] - slope[0] * d[1]) / range[0], (d[2] - offset[2] - slope[2] * d[1]) / range[2]);
            (libm::hypotf(r, b), libm::atan2f(b, r))
        };
        let polar: Vec<(f32, f32)> = pts.iter().map(|(d, _)| off(d)).collect();
        let mut hist = [0usize; HUE_BINS];
        for (c, h) in &polar {
            if *c > out {
                hist[bin(*h)] += 1;
            }
        }
        let area = |b: usize| hist[b] as f32 > AREA_SHARE * pts.len() as f32;
        let large = |b: usize| area(b) || area((b + 1) % HUE_BINS) || area((b + HUE_BINS - 1) % HUE_BINS);
        cand.clear();
        for ((d, t), (c, h)) in pts.iter().zip(&polar) {
            if *c > out || (*c > area_out && large(bin(*h))) {
                continue;
            }
            // less coloured is surer; the toe and shoulder bend
            let w = libm::expf(-(c / scale) * (c / scale)) * (0.5 + 0.5 * libm::sinf(core::f32::consts::PI * t[1]));
            cand.push((*d, w));
        }
        let sw: f32 = cand.iter().map(|(_, w)| w).sum();
        if cand.len() < MIN_CANDIDATES || sw.is_nan() || sw <= 0.0 {
            return None;
        }
        let mean = |ch: usize| cand.iter().map(|(d, w)| d[ch] * w).sum::<f32>() / sw;
        let mg = mean(1);
        let var_g = cand.iter().map(|(d, w)| w * (d[1] - mg) * (d[1] - mg)).sum::<f32>();
        residual = 0.0;
        for ch in [0, 2] {
            let mc = mean(ch);
            let cov = cand.iter().map(|(d, w)| w * (d[1] - mg) * (d[ch] - mc)).sum::<f32>();
            let b = cov / var_g;
            let b = if b.is_finite() { b.clamp(1.0 - spread, 1.0 + spread) } else { 1.0 };
            let a = mc - b * mg;
            residual = residual.max(libm::sqrtf(cand.iter().map(|(d, w)| w * (d[ch] - a - b * d[1]).powi(2)).sum::<f32>() / sw));
            (offset[ch], slope[ch]) = (a, b);
        }
    }
    let (mut gmin, mut gmax) = (f32::MAX, f32::MIN);
    for (d, _) in &cand {
        gmin = gmin.min(d[1]);
        gmax = gmax.max(d[1]);
    }
    if gmax - gmin < MIN_SPAN || residual > MAX_RESIDUAL || !offset.iter().chain(&slope).all(|v| v.is_finite()) {
        return None;
    }
    let sw: f32 = cand.iter().map(|(_, w)| w).sum();
    let typical = [0, 1, 2].map(|ch| libm::exp2f(-cand.iter().map(|(d, w)| d[ch] * w).sum::<f32>() / sw) * base[ch].max(MIN_TRANSMITTANCE));
    Some(Fit { offset, slope, typical, candidates: cand.len() })
}

/// How frame `samples` leans off a roll's grey line `fit` (taken with the roll's points `m`):
/// the cast of its picture, in log2 density per channel relative to green, and how surely that
/// is the light's colour rather than the scene's (0 to 1). A frame lit by one coloured light
/// (tungsten, fluorescent) leans one way all over: its brightest parts and nearly every coloured
/// sample point the same way. A daylight frame with a lawn or a sky leans only where those are.
pub fn lean(samples: &[[f32; 3]], m: &Measurement, fit: &Fit) -> ([f32; 3], f32) {
    let range = [0, 1, 2].map(|ch| density(m.white[ch], m.base[ch]) - density(m.black[ch], m.base[ch]));
    let off: Vec<(f32, [f32; 3])> = samples
        .iter()
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .map(|p| {
            let d = [0, 1, 2].map(|ch| density(p[ch], m.base[ch]));
            let r = [0, 1, 2].map(|ch| if ch == 1 { 0.0 } else { d[ch] - fit.offset[ch] - fit.slope[ch] * d[1] });
            (d[1], r)
        })
        .collect();
    if off.len() < MIN_CANDIDATES || range.iter().any(|r| r.is_nan() || *r <= 1e-3) {
        return ([0.0; 3], 0.0);
    }
    // the brightest 5 % of the picture: the densest on the negative
    let mut order: Vec<usize> = (0..off.len()).collect();
    order.sort_by(|a, b| off[*b].0.total_cmp(&off[*a].0));
    let top = &order[..(off.len() / 20).max(1)];
    let mut cast = [0.0f32; 3];
    for i in top {
        for ch in [0, 2] {
            cast[ch] += off[*i].1[ch] / top.len() as f32;
        }
    }
    let norm = |r: [f32; 3]| (r[0] / range[0], r[2] / range[2]);
    let (cx, cy) = norm(cast);
    let len = libm::hypotf(cx, cy);
    if len.is_nan() || len <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    let mut leans: Vec<f32> = off
        .iter()
        .map(|(_, r)| norm(*r))
        .filter(|(x, y)| libm::hypotf(*x, *y) > CHROMA_AREA)
        .map(|(x, y)| (x * cx + y * cy) / (libm::hypotf(x, y) * len))
        .collect();
    leans.sort_by(f32::total_cmp);
    let uniform = leans.get(leans.len() / 5).copied().unwrap_or(-1.0);
    (cast, smoothstep(0.03, 0.08, len) * smoothstep(0.5, 0.8, uniform))
}

impl Fit {
    /// `m` with red's and blue's black and white points on the line at green's, so a grey of
    /// any density levels the same in every channel. Never brighter than the base.
    pub fn apply(&self, m: &Measurement) -> Measurement {
        let mut out = *m;
        let dg = |v: f32| density(v, m.base[1]);
        let (gb, gw) = (dg(m.black[1]), dg(m.white[1]));
        for ch in [0, 2] {
            let at = |d_g: f32| (m.base[ch] * libm::exp2f(-(self.offset[ch] + self.slope[ch] * d_g))).min(m.base[ch]);
            out.black[ch] = at(gb);
            out.white[ch] = at(gw);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Converter, Encoding, MeasureOptions, Params, RANGE_STOPS, Tone, film,
        measure::{measure_samples, sample},
        roll::{Process, measure_roll},
    };

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];
    /// Layers of unequal slope, as colour film's are: a grey's colour changes with its density.
    const GAMMA: [f32; 3] = [0.5, 0.6, 0.72];

    /// A framed negative: unexposed film round a scene lit by `light` (per-channel gains), shot
    /// `stops` over. The left `share` of the scene is `subject`; the rest is a grey ramp.
    fn frame(subject: [f32; 3], share: f32, stops: f32, light: [f32; 3]) -> crate::Samples {
        let (w, h) = (240usize, 160usize);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let inside = x >= 16 && x < w - 16 && y >= 16 && y < h - 16;
                let u = (x - 16.min(x)) as f32 / (w - 32) as f32;
                let scene = if u < share { subject } else { [0.02 + 0.9 * (y as f32 / h as f32); 3] };
                px.push(if inside {
                    [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * light[ch] * libm::exp2f(stops) * 50.0).max(1.0), BASE[ch], GAMMA[ch]))
                } else {
                    BASE
                });
            }
        }
        sample(&px, w, h, &MeasureOptions { border: 0.1, ..MeasureOptions::default() }).unwrap()
    }

    /// The positive of scene grey `g` lit by `light`, shot `stops` over, through `m`.
    fn grey(m: &Measurement, g: f32, stops: f32, light: [f32; 3]) -> [f32; 3] {
        let a = m.analysis(None).unwrap();
        let p = Params { tone: Tone::Linear, range: RANGE_STOPS, balance: m.balance, ..Params::default() };
        let neg = [0, 1, 2].map(|ch| film::transmittance_at((g * light[ch] * libm::exp2f(stops) * 50.0).max(1.0), BASE[ch], GAMMA[ch]));
        Converter::new(&a, &p, Encoding::Linear, None).convert(neg)
    }

    /// The largest gap in stops between two channels.
    fn cast(c: [f32; 3]) -> f32 {
        let l = c.map(|v| libm::log2f(v.max(1e-4)));
        (l[0] - l[1]).abs().max((l[1] - l[2]).abs()).max((l[0] - l[2]).abs())
    }

    fn worst(m: &Measurement, stops: f32, light: [f32; 3]) -> f32 {
        [0.05, 0.15, 0.4, 0.8].iter().map(|g| cast(grey(m, *g, stops, light))).fold(0.0, f32::max)
    }

    const WHITE: [f32; 3] = [1.0; 3];

    #[test]
    fn the_grey_line_keeps_greys_grey_where_a_lawn_and_unequal_layers_fool_the_plain_balance() {
        let s = frame([0.08, 0.3, 0.04], 0.45, 0.0, WHITE);
        let plain = measure_samples(&s, None, &MeasureOptions::default()).unwrap();
        let lined = measure_samples(&s, None, &MeasureOptions { grey_line: true, ..MeasureOptions::default() }).unwrap();
        let (p, l) = (worst(&plain, 0.0, WHITE), worst(&lined, 0.0, WHITE));
        std::eprintln!("worst grey cast: near-grey balance alone {p:.3} stops, with the grey line {l:.3}");
        // one frame may bend the line only a little (the layers here differ by a fifth), so some
        // cast is left at the ends; a roll may bend it further (next test)
        assert!(l < p * 0.4, "{p} vs {l}");
    }

    #[test]
    fn a_roll_pools_its_greys_into_one_line() {
        let frames = [frame([0.08, 0.3, 0.04], 0.6, -1.0, WHITE), frame([0.5, 0.12, 0.06], 0.5, 0.0, WHITE), frame([0.0; 3], 0.0, 1.0, WHITE)];
        let o = MeasureOptions { grey_line: true, ..MeasureOptions::default() };
        let plain = measure_roll(&frames, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let lined = measure_roll(&frames, Process::Adaptive, &o).unwrap();
        for (i, st) in [-1.0, 0.0, 1.0].iter().enumerate() {
            let (p, l) = (worst(&plain[i], *st, WHITE), worst(&lined[i], *st, WHITE));
            std::eprintln!("frame {i}: worst grey cast, roll median {p:.3} stops, roll grey line {l:.3}");
            assert!(l < 0.2 && l <= p, "frame {i}: {p} vs {l}");
        }
    }

    #[test]
    fn on_a_roll_a_tungsten_frame_keeps_some_warmth_and_a_lawn_frame_stays_neutral() {
        let tungsten = [1.7, 1.0, 0.55];
        let frames = [
            frame([0.0; 3], 0.0, 0.0, WHITE),
            frame([0.0; 3], 0.0, 0.5, WHITE),
            frame([0.08, 0.3, 0.04], 0.45, 0.0, WHITE),
            frame([0.0; 3], 0.0, 0.0, tungsten),
            frame([0.0; 3], 0.0, -0.5, WHITE),
        ];
        let o = MeasureOptions { light_correction: true, ..MeasureOptions::default() };
        let roll = measure_roll(&frames, Process::Adaptive, &o).unwrap();
        let warm = |c: [f32; 3]| libm::log2f(c[0] / c[2]);
        // printed at the roll's one filtration, the frame keeps the light's whole cast
        let fixed = measure_roll(&frames, Process::Fixed, &o).unwrap();
        let (lit, full) = (grey(&roll[3], 0.3, 0.0, tungsten), grey(&fixed[3], 0.3, 0.0, tungsten));
        std::eprintln!("tungsten frame grey {lit:?}: {:.2} stops warm; at the roll's filtration {:.2}", warm(lit), warm(full));
        assert!(warm(lit) > 0.1 && warm(lit) < warm(full) * 0.6, "some warmth kept, most taken out: {lit:?} vs {full:?}");
        let lawn = grey(&roll[2], 0.3, 0.0, WHITE);
        assert!(cast(lawn) < 0.1, "the lawn frame's greys stay grey: {lawn:?}");
    }

    #[test]
    fn on_a_roll_a_frame_two_stops_under_stays_darker_than_the_others() {
        let frames = [
            frame([0.0; 3], 0.0, 0.0, WHITE),
            frame([0.0; 3], 0.0, 0.3, WHITE),
            frame([0.0; 3], 0.0, -0.3, WHITE),
            frame([0.0; 3], 0.0, -2.0, WHITE),
        ];
        let partial = measure_roll(&frames, Process::Adaptive, &MeasureOptions { partial_exposure: true, ..MeasureOptions::default() }).unwrap();
        let plain = measure_roll(&frames, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let fixed = measure_roll(&frames, Process::Fixed, &MeasureOptions::default()).unwrap();
        // the same scene grey on the normal frame and on the one two stops under
        let level = |ms: &[Measurement], i: usize, st: f32| libm::log2f(grey(&ms[i], 0.4, st, WHITE)[1].max(1e-4));
        let gap = |ms: &[Measurement]| level(ms, 0, 0.0) - level(ms, 3, -2.0);
        let (l, p, f) = (gap(&partial), gap(&plain), gap(&fixed));
        std::eprintln!(
            "a grey two stops under, darker than on the normal frame by: partial follow {l:.2} stops, plain roll {p:.2}, one filtration {f:.2}"
        );
        assert!(l > p + 0.3 && l < f, "the under frame stays darker, but is still lifted: {l} vs {p} and {f}");
    }
}
