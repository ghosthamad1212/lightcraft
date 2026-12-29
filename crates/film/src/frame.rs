//! The per-frame automatic conversion ([`crate::Tone::PerFrame`]): every frame takes its levels, its
//! colour balance and its curve from its own densities, never from a roll; only how light it comes
//! out also draws on the roll it is converted with.
//!
//! Positions are in density (log transmittance), where a negative is close to linear in the
//! scene's stops.
//!
//! - **Ends.** Per channel, the *bulk* ends leave [`BULK`] of the frame beyond them. The *outer*
//!   ends, which become the conversion's black and white points, lie further out by the reach of
//!   the frame's thinnest and densest [`OUTER`], in the same share of every channel's range, so a
//!   lamp or a black suit stays inside the points and the extension adds no cast.
//! - **Tone.** One monotone curve (piecewise cubic, Fritsch and Carlson, "Monotone piecewise cubic
//!   interpolation", SIAM J. Numer. Anal. 17, 1980) through black, the two bulk ends, the frame's
//!   median and white. Beyond the bulk ends it flattens into a toe and a shoulder. The median is
//!   drawn part of the way to the middle, so thin and dense negatives come out usably exposed and a
//!   mostly dark scene stays darker than a mostly light one. On a roll the middle is also lifted or
//!   lowered so the picture's brightness goes part of the way to that of the roll's paper print ([`crate::roll`]).
//! - **Cast.** A mid-tone gamma per channel that makes the frame's near-grey pixels grey. The
//!   converter applies part of it, so a warm light stays warm.
//!
//! The constants are our own choices, checked on synthetic negatives.

use crate::{ValueHistogram, measure};

/// Share of the frame beyond each bulk end.
const BULK: f32 = 0.005;
/// Share of the frame beyond each outer end: dust and hot pixels, not a small lamp.
const OUTER: f32 = 0.0001;
/// The narrowest bulk range (stops of density) that is stretched to full contrast; a flatter frame
/// (fog, a wall) keeps its flatness.
const LEAST_SPAN: f32 = 2.0;
/// The least and most room kept below the dark bulk end and above the light one, as shares of the
/// bulk range.
const TOE_ROOM: [f32; 2] = [0.05, 0.6];
const SHOULDER_ROOM: [f32; 2] = [0.12, 0.8];
/// Room left past the frame's own extremes, so that they stop short of pure black and white.
const HEADROOM: f32 = 0.05;
/// Where the bulk ends land on the display-encoded output.
const TOE: f32 = 0.04;
const SHOULDER: f32 = 0.94;
/// Where a median halfway between the bulk ends lands, and how much of a frame's own offset from
/// halfway it keeps.
const MIDDLE: f32 = 0.41;
const KEEP: f32 = 0.45;
/// Pixels whose channels lie this close (positions in the range) are near grey.
const GREY: f32 = 0.12;
/// Share of the frame that must be near grey for those pixels alone to set the balance.
const ENOUGH_GREY: f32 = 0.02;
/// How much of the average cast is removed when the frame has too little grey to judge by.
const AVERAGE_STRENGTH: f32 = 0.5;
/// How far a sample's channels may differ, each against the film base, and still be film near the
/// base: unexposed film scanned brighter or darker differs from the base about alike in every
/// channel, bare light does not have the colour of the film's mask.
const LIKE_BASE: f32 = 1.6;
/// Scan values from here up are clipped, and say nothing about the colour of what was there.
const CLIPPED: f32 = 0.97;
/// The most pixels read for the median and the balance.
const READ: usize = 100_000;

/// Where the curve bends, as positions between the outer black and white points (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knots {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    /// How much lighter (darker when negative) than the frame alone says the middle point comes
    /// out, on the display-encoded output. A roll sets it ([`crate::roll`]); 0 alone.
    pub lift: f32,
}

impl Default for Knots {
    fn default() -> Self {
        Self { low: 0.05, mid: 0.48, high: 0.9, lift: 0.0 }
    }
}

/// What a frame measures of itself. Scan values in linear light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The outer ends: the positive's black and white.
    pub black: [f32; 3],
    pub white: [f32; 3],
    pub knots: Knots,
    /// Per-channel mid-tone gammas on the levelled positive (1 = none).
    pub balance: [f32; 3],
}

fn log(v: f32) -> f32 {
    libm::log2f(v.max(crate::film::MIN_TRANSMITTANCE))
}

/// Fits the frame whose samples are `px` (linear scan values), binned in `hist`; `stops` is the
/// range the converter renders between its points ([`crate::Params::range`]). `None` for a frame
/// with nothing to measure. `base` is the unexposed film seen in the scan's border: nothing in the
/// picture is thinner than it, so samples that are (bare light through the sprocket holes, a gap
/// beside the film) do not set the black end.
pub(crate) fn fit(px: &[[f32; 3]], hist: &ValueHistogram, stops: f32, base: Option<[f32; 3]>) -> Option<Fit> {
    let film = |q: [f32; 3]| base.map_or(q, |b| [0, 1, 2].map(|c| q[c].min(b[c])));
    let dark = film(measure::quantiles(hist, 1.0 - BULK)?);
    let light = measure::quantiles(hist, BULK)?;
    let darkest = film(measure::quantiles(hist, 1.0 - OUTER)?);
    let lightest = measure::quantiles(hist, OUTER)?;
    let mut from = dark.map(log);
    let mut span = [0, 1, 2].map(|c| (from[c] - log(light[c])).max(0.0));
    let mean = (span[0] + span[1] + span[2]) / 3.0;
    if !mean.is_finite() {
        return None;
    }
    let widen = (LEAST_SPAN - mean).max(0.0);
    for c in 0..3 {
        // (towards the dark end only as far as the film base: the rest goes past the light end)
        let room = base.map_or(f32::INFINITY, |b| (log(b[c]) - from[c]).max(0.0));
        from[c] += (widen / 2.0).min(room);
        span[c] += widen;
        // a channel flatter than the others by far (no picture in it) still needs a range
        span[c] = span[c].max(0.25);
    }
    let reach = |past: [f32; 3], [least, most]: [f32; 2]| {
        let share = (0..3).map(|c| past[c] / span[c]).sum::<f32>() / 3.0;
        if share.is_finite() { (share + HEADROOM).clamp(least, most) } else { least }
    };
    let under = reach([0, 1, 2].map(|c| log(darkest[c]) - from[c]), TOE_ROOM);
    let over = reach([0, 1, 2].map(|c| from[c] - span[c] - log(lightest[c])), SHOULDER_ROOM);
    let whole = 1.0 + under + over;

    let step = px.len().div_ceil(READ).max(1);
    // positions between the bulk ends
    let read: Vec<[f32; 3]> = px.iter().step_by(step).map(|p| [0, 1, 2].map(|c| (from[c] - log(p[c])) / span[c])).collect();
    let mut grey: Vec<f32> = read.iter().map(|t| ((t[0] + t[1] + t[2]) / 3.0).clamp(0.0, 1.0)).collect();
    if grey.is_empty() {
        return None;
    }
    grey.sort_by(f32::total_cmp);
    let median = grey.get(grey.len() / 2).copied()?;
    let knots = Knots { low: under / whole, mid: (under + median.clamp(0.15, 0.85)) / whole, high: (under + 1.0) / whole, lift: 0.0 };

    // the balance: the gamma that takes each channel's geometric mean to the common one, on the
    // levelled positive the converter will see
    let levelled = |t: f32| {
        let u = ((under + t) / whole).clamp(0.0, 1.0);
        (libm::exp2f(u * stops) - 1.0) / (libm::exp2f(stops) - 1.0)
    };
    let means = |near_only: bool| {
        let mut sum = [0.0f64; 3];
        let mut n = 0usize;
        for t in &read {
            let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            if lo < 0.05 || hi > 0.95 || (near_only && hi - lo > GREY) {
                continue;
            }
            for c in 0..3 {
                sum[c] += f64::from(libm::logf(levelled(t[c]).max(1e-4)));
            }
            n += 1;
        }
        (sum.map(|s| (s / n.max(1) as f64) as f32), n)
    };
    let (mut mean, n) = means(true);
    let mut strength = 1.0;
    if (n as f32) < ENOUGH_GREY * read.len() as f32 {
        mean = means(false).0;
        strength = AVERAGE_STRENGTH;
    }
    let all = (mean[0] + mean[1] + mean[2]) / 3.0;
    let balance = mean.map(|m| {
        let g = all / m;
        if g.is_finite() && g > 0.0 { libm::powf(g.clamp(0.6, 1.6), strength) } else { 1.0 }
    });

    let end = |share: f32, c: usize| libm::exp2f(from[c] + share * span[c]).clamp(crate::film::MIN_TRANSMITTANCE, 1.0);
    let black = [0, 1, 2].map(|c| end(under, c));
    let white = [0, 1, 2].map(|c| libm::exp2f(from[c] - (1.0 + over) * span[c]).max(crate::film::MIN_TRANSMITTANCE));
    ((0..3).all(|c| black[c] > white[c])).then_some(Fit { black, white, knots, balance })
}

/// `base`, the film base read on other scans, brought up to the level of this scan's samples
/// `px` where they show film thinner than it: a frame with no border in view may have been scanned
/// brighter than the rest of its roll, and against the roll's base its shadows would all be black.
/// Never darker than `base`. Clipped samples and those unlike the base in colour (bare light
/// through the sprocket holes) do not count; on a film with no mask colour, unclipped bare light
/// does, and lifts the blacks of that frame.
pub(crate) fn base_as_scanned(px: &[[f32; 3]], base: [f32; 3]) -> [f32; 3] {
    let step = px.len().div_ceil(READ).max(1);
    let mut levels: Vec<f32> = px
        .iter()
        .step_by(step)
        .filter(|p| p.iter().all(|v| *v < CLIPPED))
        .filter_map(|p| {
            let r = [0, 1, 2].map(|c| p[c] / base[c].max(crate::film::MIN_TRANSMITTANCE));
            let (lo, hi) = (r[0].min(r[1]).min(r[2]), r[0].max(r[1]).max(r[2]));
            (hi < lo * LIKE_BASE).then_some(hi)
        })
        .collect();
    levels.sort_by(|a, b| b.total_cmp(a));
    // the same share of the frame as the dark bulk end leaves beyond it
    let beyond = (px.len().div_ceil(step) as f32 * BULK) as usize;
    let gain = levels.get(beyond).copied().unwrap_or(1.0).max(1.0);
    base.map(|b| (b * gain).min(1.0))
}

/// [`fit`] of a frame's samples alone, whatever else is measured with it.
pub(crate) fn of(px: &[[f32; 3]], base: Option<[f32; 3]>) -> Option<Fit> {
    fit(px, &measure::histogram(px), crate::DISPLAY_STOPS, base)
}

/// The frame's tone curve: a position between the points to a display-encoded value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    x: [f32; 5],
    y: [f32; 5],
    slope: [f32; 5],
}

impl Curve {
    pub fn new(knots: Knots) -> Self {
        let finite = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let d = Knots::default();
        let low = finite(knots.low, d.low).clamp(0.01, 0.45);
        let high = finite(knots.high, d.high).clamp(low + 0.2, 0.98);
        let inner = (high - low) * 0.1;
        let mid = finite(knots.mid, d.mid).clamp(low + inner, high - inner);
        let offset = (mid - low) / (high - low) - 0.5;
        let x = [0.0, low, mid, high, 1.0];
        let lift = finite(knots.lift, 0.0).clamp(-0.5, 0.5);
        // (the lift stops short of the toe and the shoulder, so the curve stays monotone)
        let y = [0.0, TOE, (MIDDLE + KEEP * offset + lift).clamp(TOE + 0.04, SHOULDER - 0.04), SHOULDER, 1.0];
        let secant: [f32; 4] = std::array::from_fn(|i| (y[i + 1] - y[i]) / (x[i + 1] - x[i]));
        // the harmonic mean of the neighbouring secants keeps every piece monotone
        let joint = |i: usize| 2.0 / (1.0 / secant[i] + 1.0 / secant[i + 1]);
        let slope = [secant[0], joint(0), joint(1), joint(2), secant[3]];
        Self { x, y, slope }
    }

    /// The curve's points for the GPU ([`crate::shader`]).
    pub(crate) fn shader_words(&self, w: &mut crate::shader::Words) {
        w.put("FR_X", &self.x);
        w.put("FR_Y", &self.y);
        w.put("FR_SLOPE", &self.slope);
    }

    pub fn apply(&self, u: f32) -> f32 {
        let u = if u.is_finite() { u.clamp(0.0, 1.0) } else { 0.0 };
        let i = self.x[1..4].iter().filter(|x| u > **x).count();
        let h = self.x[i + 1] - self.x[i];
        let t = (u - self.x[i]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * self.y[i]
            + (t3 - 2.0 * t2 + t) * h * self.slope[i]
            + (-2.0 * t3 + 3.0 * t2) * self.y[i + 1]
            + (t3 - t2) * h * self.slope[i + 1];
        y.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_black_point_stays_at_the_film_base() {
        let base = [0.3, 0.18, 0.12];
        // a picture of 1.2 stops just denser than the base (narrower than the frame's least range)
        let picture: Vec<[f32; 3]> = (0..20_000).map(|i| base.map(|b| b * libm::exp2f(-0.1 - 1.2 * i as f32 / 20_000.0))).collect();
        // the same with bare light in a fiftieth of it
        let mut holes = picture.clone();
        holes.extend(std::iter::repeat_n([0.9; 3], 400));
        for px in [&picture, &holes] {
            let fit = of(px, Some(base)).expect("fits");
            for (black, base) in fit.black.into_iter().zip(base) {
                assert!(black < base * 1.2, "black {black} at a film base of {base}");
            }
        }
    }
}
