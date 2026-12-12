//! What belongs to the scan rather than the film, measured once on the whole image: the film base
//! and each channel's black and white point, and a mid-tone balance that makes the scene average
//! grey. A host stores the result with the photo's settings, so every render of it (a draft, a
//! zoomed window, a full-size export) converts with the same numbers.

use crate::{Analysis, Converter, Encoding, Params, Tone, ValueHistogram, color};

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
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            border: 0.08,
            base_clip: 0.001,
            black_clip: 0.003,
            white_clip: 0.003,
            neutral: true,
            max_samples: 1_000_000,
            base_from_border: true,
            clip: ClipMethod::Channel,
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
}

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
}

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
    for y in (y0..y1).step_by(step) {
        for x in (x0..x1).step_by(step) {
            if let Some(p) = pixels.get(y * w + x) {
                inner.push(p.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }));
            }
        }
    }
    if inner.is_empty() {
        return Err("no pixels to measure".into());
    }
    let ring_base = if o.base_from_border && border > 0.0 {
        let bright = quantiles(&inner, 1.0 - o.base_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?;
        let mut ring = Vec::new();
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                if (!(x0..x1).contains(&x) || !(y0..y1).contains(&y))
                    && let Some(p) = pixels.get(y * w + x)
                {
                    ring.push(*p);
                }
            }
        }
        film_base_in(&ring, bright)
    } else {
        None
    };
    Ok(Samples { inner, ring_base })
}

/// Unexposed film among `ring` samples (the strip the border leaves out), given the image's
/// brightest values `bright`: samples brighter than nearly all of the image but short of
/// clipping (the film holder is dark, sprocket holes and gaps show the bare light), with the
/// brightest cluster (unclipped holes) dropped. `None` when there is too little of it.
fn film_base_in(ring: &[[f32; 3]], bright: [f32; 3]) -> Option<[f32; 3]> {
    let mut cand: Vec<[f32; 3]> = ring
        .iter()
        .copied()
        .filter(|p| p.iter().all(|v| v.is_finite()) && p.iter().all(|v| *v < 0.98))
        .filter(|p| p.iter().zip(bright).all(|(v, b)| *v >= 0.85 * b && *v > 1e-4))
        .collect();
    if cand.len() < 16 || cand.len() * 50 < ring.len() {
        return None;
    }
    let sum = |p: &[f32; 3]| p[0] + p[1] + p[2];
    cand.sort_by(|a, b| sum(a).total_cmp(&sum(b)));
    let reference = sum(cand.get(cand.len() * 3 / 10)?);
    cand.retain(|p| sum(p) <= reference * 1.25);
    let mut base = [0.0f32; 3];
    for (ch, b) in base.iter_mut().enumerate() {
        let mut v: Vec<f32> = cand.iter().map(|p| p[ch]).collect();
        v.sort_by(f32::total_cmp);
        *b = *v.get(v.len() / 2)?;
    }
    // Film base is brighter than (nearly) everything exposed; a strip of image is not.
    (sum(&base) > sum(&bright) * 1.03).then_some(base)
}

/// Per-channel quantile `q` of linear samples (binned on their sRGB encoding, which spreads the
/// dense end over many more bins than a linear scale would).
fn quantiles(samples: &[[f32; 3]], q: f32) -> Option<[f32; 3]> {
    let mut hist = ValueHistogram::new();
    for p in samples {
        hist.push(Encoding::Srgb.encode3(*p));
    }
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
    if s.inner.is_empty() {
        return Err("no pixels to measure".into());
    }
    let from_border = base.is_none() && s.ring_base.is_some();
    let base = match base.or(s.ring_base) {
        Some(b) => b,
        None => quantiles(&s.inner, 1.0 - o.base_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
    };
    let px = s.inner.as_slice();
    let (mut black, white) = match o.clip {
        ClipMethod::Channel => (
            quantiles(px, 1.0 - o.black_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
            quantiles(px, o.white_clip.clamp(0.0, 0.5)).ok_or("empty histogram")?,
        ),
        ClipMethod::Shared => shared_points(px, o.black_clip, o.white_clip).ok_or("empty histogram")?,
    };
    for (b, base) in black.iter_mut().zip(base) {
        *b = b.min(base);
    }
    let median = quantiles(px, 0.5).ok_or("empty histogram")?;
    let mean = log_mean(px);
    let mut m = Measurement { base, black, white, balance: [1.0; 3], balance_mean: [1.0; 3], base_from_border: from_border };
    for ch in 0..3 {
        if m.white[ch] >= m.black[ch] {
            return Err("the scan has no tonal range between black and white (a flat image, or the border leaves too little)".into());
        }
    }
    if o.neutral {
        m.balance = grey_balance(&m, px).unwrap_or_else(|| neutral_balance(&m, median));
        m.balance_mean = neutral_balance(&m, mean);
    }
    Ok(m)
}

/// The geometric mean of linear samples, per channel: their mean density.
pub(crate) fn log_mean(px: &[[f32; 3]]) -> [f32; 3] {
    let mut log_sum = [0.0f64; 3];
    for p in px {
        for (acc, v) in log_sum.iter_mut().zip(p) {
            *acc += f64::from(libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE)));
        }
    }
    log_sum.map(|v| libm::exp2f((v / px.len().max(1) as f64) as f32))
}

/// The scene medians and mean densities of `s`.
pub(crate) fn typical(s: &Samples) -> Option<([f32; 3], [f32; 3])> {
    Some((quantiles(&s.inner, 0.5)?, log_mean(&s.inner)))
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
    let a = m.analysis(None)?;
    let step = (px.len() / 200_000).max(1);
    let total = px.len().div_ceil(step);
    let mut balance = None;
    let mut b = [1.0; 3];
    for _ in 0..4 {
        let c = Converter::new(&a, &Params { tone: Tone::Linear, balance: b, ..Params::default() }, Encoding::Linear, None);
        let mut log_sum = [0.0f64; 3];
        let mut n = 0usize;
        for p in px.iter().step_by(step) {
            let o = c.convert(*p);
            if !(0.03..0.9).contains(&((o[0] + o[1] + o[2]) / 3.0)) {
                continue;
            }
            let l = o.map(|v| libm::logf(v.max(1e-4)));
            let g = (l[0] + l[1] + l[2]) / 3.0;
            if l.iter().all(|v| (v - g).abs() < GREY_TOLERANCE) {
                for (acc, v) in log_sum.iter_mut().zip(p) {
                    *acc += f64::from(libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE)));
                }
                n += 1;
            }
        }
        if n * 50 < total {
            break;
        }
        b = neutral_balance(m, log_sum.map(|v| libm::exp2f((v / n as f64) as f32)));
        balance = Some(b);
    }
    balance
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
        // One sample has no range: an error too.
        assert!(measure(&px, 40, 30, &MeasureOptions { max_samples: 0, ..MeasureOptions::default() }).is_err());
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
}
