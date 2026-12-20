//! A roll converted together: frames shot on one film, developed together and digitised with one
//! light share a film base and a colour balance, so measuring them together gives every frame the
//! same colour, where measuring each alone lets each scene's content pull its own balance (a frame
//! full of red brick goes cyan, a frame of sky goes warm).
//!
//! [`Process::Adaptive`] shares the base and the colour (each channel's points relative to the
//! others, and the mid-tone balance) and keeps each frame's own overall density range, so a frame
//! that was under- or over-exposed still fills black to white. [`Process::Fixed`] shares
//! everything, as printing a whole roll at one filtration and one exposure does: differences in
//! exposure between frames stay visible.

use crate::{
    MeasureOptions, Measurement, Samples,
    film::MIN_TRANSMITTANCE,
    measure::{grey_balance, measure_samples, neutral_balance, typical},
};

/// The mean mid-tone chroma (CIELAB, of the developed picture before any roll colour) at which a roll
/// keeps its colour as converted: a roll whose frames come out with less colour than this is given
/// less still. The film model lifts a weakly coloured roll toward a common level (each channel's
/// levels are set from the scene), while the owner's prints of the same rolls keep a roll's own
/// restraint: across six rolls the printed colour fell with the converted colour, 0.6× the
/// conversion's on the palest rolls, as converted on the most colourful.
const ROLL_CHROMA: f32 = 36.5;
/// How strongly a roll's colour follows its mean mid-tone chroma below [`ROLL_CHROMA`].
const ROLL_CHROMA_POWER: f32 = 0.55;
/// The least colour scale a roll gets.
const ROLL_COLOUR_MIN: f32 = 0.5;

/// The colour scale (1 = none) for the frames of one film converted together, from the mean
/// chroma of their converted mid-tones: below [`ROLL_CHROMA`] the roll keeps less colour, never
/// more. 1 for a value that is not a positive number.
pub fn roll_colour(mid_chroma: f32) -> f32 {
    if !(mid_chroma.is_finite() && mid_chroma > 0.0) {
        return 1.0;
    }
    libm::powf(mid_chroma / ROLL_CHROMA, ROLL_CHROMA_POWER).clamp(ROLL_COLOUR_MIN, 1.0)
}

/// How a roll's measurement reaches each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Process {
    /// Each frame measured alone.
    Frame,
    /// Shared base and colour, each frame's own density range.
    #[default]
    Adaptive,
    /// One measurement for every frame.
    Fixed,
}

impl Process {
    pub const ALL: [(Process, &'static str); 3] = [(Process::Frame, "frame"), (Process::Adaptive, "roll"), (Process::Fixed, "roll_fixed")];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, name)| *name == s).map(|(t, _)| *t)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _)| *t == self).map_or("roll", |(_, name)| name)
    }
}

/// The shared film base of a roll: the per-channel median of the bases found in the frames'
/// borders, or, with none, of each frame's brightest values.
fn roll_base(frames: &[Samples], o: &MeasureOptions) -> Result<[f32; 3], String> {
    let from_borders: Vec<[f32; 3]> = frames.iter().filter_map(|f| f.ring_base).collect();
    let bases = if from_borders.is_empty() {
        frames.iter().map(|f| measure_samples(f, None, &MeasureOptions { neutral: false, ..*o }).map(|m| m.base)).collect::<Result<Vec<_>, _>>()?
    } else {
        from_borders
    };
    let mut out = [0.0f32; 3];
    for (ch, b) in out.iter_mut().enumerate() {
        let mut v: Vec<f32> = bases.iter().map(|x| x[ch]).collect();
        v.sort_by(f32::total_cmp);
        *b = *v.get(v.len() / 2).ok_or("no frames")?;
    }
    Ok(out)
}

/// The measurement of each frame of a roll, in the order given.
pub fn measure_roll(frames: &[Samples], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    if frames.is_empty() {
        return Err("no frames to measure".into());
    }
    if process == Process::Frame {
        return frames.iter().map(|f| measure_samples(f, None, o)).collect();
    }
    let groups = films(frames);
    let count = groups.iter().copied().max().map_or(1, |g| g + 1);
    if count > 1 {
        // more than one film in the selection: each is measured as its own roll
        let mut out: Vec<Option<Measurement>> = vec![None; frames.len()];
        for g in 0..count {
            let idx: Vec<usize> = (0..frames.len()).filter(|i| groups[*i] == g).collect();
            let sub: Vec<Samples> = idx.iter().map(|i| frames[*i].clone()).collect();
            for (i, m) in idx.into_iter().zip(measure_one_film(&sub, process, o)?) {
                out[i] = Some(m);
            }
        }
        return out.into_iter().map(|m| m.ok_or_else(|| "a frame was left unmeasured".to_string())).collect();
    }
    measure_one_film(frames, process, o)
}

/// How far apart (log2 of a ratio) two film bases' colours, red and blue each relative to green,
/// may be and still be one film. Frames of one film read their base within about 1 % of each
/// other; two stocks differ by 10 % or more (the 2000-01-10 roll's films: red/green 0.92 and 1.07).
const FILM_SPLIT: f32 = 0.06;

/// Which film each frame is on, numbered from 0 in the order the films first appear: frames
/// whose film edges have the same base colour (red and blue relative to green) are one film, so a
/// selection that holds two films (two stocks scanned into one folder) is measured as two rolls,
/// not mixed into one base and one colour. Frames with no film edge in view go with the first
/// film. Base brightness does not count: it follows the scan's exposure, not the film.
pub fn films(frames: &[Samples]) -> Vec<usize> {
    let chroma = |b: [f32; 3]| {
        let l = |v: f32| libm::log2f(v.max(MIN_TRANSMITTANCE));
        [l(b[0]) - l(b[1]), l(b[2]) - l(b[1])]
    };
    let points: Vec<Option<[f32; 2]>> = frames.iter().map(|f| f.ring_base.map(chroma)).collect();
    // single linkage: a frame joins a film when it is within the split of any frame already on it
    let mut group: Vec<Option<usize>> = vec![None; frames.len()];
    let mut next = 0;
    for start in 0..frames.len() {
        if group[start].is_some() || points[start].is_none() {
            continue;
        }
        group[start] = Some(next);
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let Some(pi) = points[i] else { continue };
            for j in 0..frames.len() {
                if group[j].is_none()
                    && let Some(pj) = points[j]
                    && (pi[0] - pj[0]).abs() <= FILM_SPLIT
                    && (pi[1] - pj[1]).abs() <= FILM_SPLIT
                {
                    group[j] = Some(next);
                    stack.push(j);
                }
            }
        }
        next += 1;
    }
    // a film needs at least two frames to be told from a frame with a stray edge reading (a light
    // leak, a fogged edge): a lone frame joins the film nearest in colour
    let sizes = |group: &[Option<usize>]| (0..next).map(|g| group.iter().filter(|x| **x == Some(g)).count()).collect::<Vec<_>>();
    let size = sizes(&group);
    if size.iter().filter(|n| **n >= 2).count() <= 1 {
        return vec![0; frames.len()];
    }
    for i in 0..frames.len() {
        let (Some(g), Some(pi)) = (group[i], points[i]) else { continue };
        if size[g] >= 2 {
            continue;
        }
        let nearest = (0..frames.len())
            .filter(|j| group[*j].is_some_and(|h| size[h] >= 2))
            .filter_map(|j| points[j].map(|pj| ((pi[0] - pj[0]).abs() + (pi[1] - pj[1]).abs(), j)))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        group[i] = nearest.and_then(|(_, j)| group[j]);
    }
    // renumber in order of first appearance; frames without an edge go with the first film
    let mut order: Vec<usize> = Vec::new();
    let mut out = Vec::with_capacity(frames.len());
    for g in &group {
        out.push(match g {
            Some(g) => match order.iter().position(|x| x == g) {
                Some(k) => k,
                None => {
                    order.push(*g);
                    order.len() - 1
                }
            },
            None => 0,
        });
    }
    out
}

/// [`measure_roll`] on frames of one film.
fn measure_one_film(frames: &[Samples], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    let base = roll_base(frames, o)?;
    // Frames digitised at different camera exposures, or under a light that drifted, read the
    // same film brighter or darker: each frame's own film edge says by how much, per channel.
    // The roll is measured with every frame scaled so its edge reads as the roll's base, and
    // each frame's points are then taken back to its own scan.
    let gain: Vec<[f32; 3]> = frames
        .iter()
        .map(|f| match f.ring_base {
            Some(r) => [0, 1, 2].map(|ch| {
                let k = base[ch] / r[ch].max(MIN_TRANSMITTANCE);
                if k.is_finite() && k > 0.0 { k } else { 1.0 }
            }),
            None => [1.0; 3],
        })
        .collect();
    let scaled: Vec<Samples> = frames
        .iter()
        .zip(&gain)
        .map(|(f, k)| Samples {
            inner: f.inner.iter().map(|p| [0, 1, 2].map(|ch| p[ch] * k[ch])).collect(),
            ring_base: f.ring_base.map(|_| base),
            key: f.key.map(|v| [0, 1, 2].map(|ch| v[ch] * k[ch])),
        })
        .collect();
    let back = |m: Measurement, k: &[f32; 3]| Measurement {
        base: [0, 1, 2].map(|ch| m.base[ch] / k[ch]),
        black: [0, 1, 2].map(|ch| m.black[ch] / k[ch]),
        white: [0, 1, 2].map(|ch| m.white[ch] / k[ch]),
        key: m.key.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        grade: m.grade.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        shadow: m.shadow.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        ..m
    };
    let in_roll = measure_scaled(&scaled, base, process, o)?;
    Ok(in_roll.into_iter().zip(&gain).map(|(m, k)| back(m, k)).collect())
}

/// [`measure_roll`] on frames already brought to one scan level, whose film edges read `base`.
fn measure_scaled(frames: &[Samples], base: [f32; 3], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    // Each frame measured alone against the shared base, without a balance.
    let own: Vec<Option<Measurement>> =
        frames.iter().map(|f| measure_samples(f, Some(base), &MeasureOptions { neutral: false, ..*o }).ok()).collect();
    let measured: Vec<&Measurement> = own.iter().flatten().collect();
    if measured.is_empty() {
        return Err("no frame of the roll has a tonal range to measure".into());
    }
    // The roll's points: per channel, the median over frames, so the extremes of one frame (a
    // saturated subject, a specular highlight) do not set them for all.
    let median_of = |pick: &dyn Fn(&Measurement) -> [f32; 3]| {
        let mut out = [0.0f32; 3];
        for (ch, v) in out.iter_mut().enumerate() {
            let mut xs: Vec<f32> = measured.iter().map(|m| pick(m)[ch]).collect();
            xs.sort_by(f32::total_cmp);
            *v = xs.get(xs.len() / 2).copied().unwrap_or(0.5);
        }
        out
    };
    let mut roll = Measurement {
        base,
        black: median_of(&|m| m.black),
        white: median_of(&|m| m.white),
        balance: [1.0; 3],
        balance_mean: [1.0; 3],
        base_from_border: frames.iter().any(|f| f.ring_base.is_some()),
        key: roll_key(frames),
        grade: None,
        shadow: None,
    };
    roll.grade = roll.key;
    if roll.white.iter().zip(roll.black).any(|(w, b)| *w >= b) {
        return Err("the roll has no tonal range between black and white".into());
    }
    let lined = if o.neutral && o.grey_line {
        let all: Vec<&[[f32; 3]]> = frames.iter().map(|f| f.inner.as_slice()).collect();
        crate::greyline::fit(&all, &roll)
    } else {
        None
    };
    if let Some(fit) = lined {
        // one grey line for the whole roll, pooled over every frame's grey samples
        roll = fit.apply(&roll);
        // then the roll's near-grey colours made grey: the bend the line leaves in the mid-tones
        let step = (frames.iter().map(|f| f.inner.len()).sum::<usize>() / 400_000).max(1);
        let pooled: Vec<[f32; 3]> = frames.iter().flat_map(|f| f.inner.iter().step_by(step).copied()).collect();
        roll.balance = grey_balance(&roll, &pooled).unwrap_or_else(|| neutral_balance(&roll, fit.typical));
        roll.balance_mean = roll.balance;
    } else if o.neutral {
        // The roll's grey: per channel, the median over frames of each frame's own median and
        // mean, so one frame filled with a single colour cannot pull the whole roll.
        let per_frame: Vec<([f32; 3], [f32; 3])> = frames.iter().filter_map(typical).collect();
        // Colour and level apart: each frame's typical value as an overall density (its mean
        // over channels) and each channel's offset from it, so frames shot at different
        // exposures do not mix into a false colour.
        let mid = |pick: fn(&([f32; 3], [f32; 3])) -> [f32; 3]| {
            let l = |v: f32| libm::log2f(v.max(MIN_TRANSMITTANCE));
            let median = |mut xs: Vec<f32>| {
                xs.sort_by(f32::total_cmp);
                xs.get(xs.len() / 2).copied().unwrap_or(0.0)
            };
            let level = |t: [f32; 3]| (l(t[0]) + l(t[1]) + l(t[2])) / 3.0;
            let lv = median(per_frame.iter().map(|t| level(pick(t))).collect());
            let mut out = [0.0f32; 3];
            for (ch, v) in out.iter_mut().enumerate() {
                let off = median(per_frame.iter().map(|t| l(pick(t)[ch]) - level(pick(t))).collect());
                *v = libm::exp2f(lv + off);
            }
            out
        };
        // The roll's near-grey colours, pooled over its frames, made grey; the median above when
        // the roll has too few of them.
        let step = (frames.iter().map(|f| f.inner.len()).sum::<usize>() / 400_000).max(1);
        let pooled: Vec<[f32; 3]> = frames.iter().flat_map(|f| f.inner.iter().step_by(step).copied()).collect();
        roll.balance = grey_balance(&roll, &pooled).unwrap_or_else(|| neutral_balance(&roll, mid(|t| t.0)));
        roll.balance_mean = neutral_balance(&roll, mid(|t| t.1));
    }
    if process == Process::Fixed {
        return Ok(vec![roll; frames.len()]);
    }
    // A frame too flat to measure alone takes the roll's points.
    let slope = slopes(&roll);
    let colour_own = o.neutral && !o.grey_line;
    Ok(own
        .iter()
        .zip(frames)
        .map(|(m, f)| match m {
            Some(m) => {
                // with the grey line, the lab's partial exposure correction; otherwise each frame
                // keeps its own exposure in full
                let follow = if o.partial_exposure { follow(&roll, m) } else { [1.0; 2] };
                let mut out = Measurement {
                    black: if colour_own {
                        own_colour(shift(roll.black, m.black, base, slope, follow), m.black, base)
                    } else {
                        shift(roll.black, m.black, base, slope, follow)
                    },
                    white: if colour_own {
                        own_colour(shift(roll.white, m.white, base, slope, follow), m.white, base)
                    } else {
                        shift(roll.white, m.white, base, slope, follow)
                    },
                    key: blend_key(f.key, roll.key),
                    shadow: m.shadow,
                    ..roll
                };
                // The light is the frame's own: a roll shot under tungsten indoors and sodium lamps
                // outside needs a different balance per frame, and one shared balance turns the
                // frames unlike the roll's middle red or green. The film's part (base, the channels'
                // slopes and points) stays shared; each frame's near-grey colours set its own
                // balance, the roll's when the frame has too few of them.
                if colour_own && let Some(b) = grey_balance(&out, &f.inner) {
                    (out.balance, out.balance_mean) = (b, b);
                }
                out
            }
            None => roll,
        })
        .collect())
}

/// How far a frame's print exposure follows its own meter reading rather than the roll's: a
/// printer meters each frame, and a lab evens a roll out only partly.
const KEY_OWN: f32 = 0.6;

/// The roll's key: per channel, the mean density of its frames' keys (on frames already brought
/// to one scan level).
fn roll_key(frames: &[Samples]) -> Option<[f32; 3]> {
    let keys: Vec<[f32; 3]> = frames.iter().filter_map(|f| f.key).collect();
    if keys.is_empty() {
        return None;
    }
    let n = keys.len() as f32;
    Some([0, 1, 2].map(|ch| libm::exp2f(keys.iter().map(|k| libm::log2f(k[ch].max(MIN_TRANSMITTANCE))).sum::<f32>() / n)))
}

/// A frame's key drawn part of the way ([`KEY_OWN`]) toward the roll's, in density.
fn blend_key(own: Option<[f32; 3]>, roll: Option<[f32; 3]>) -> Option<[f32; 3]> {
    match (own, roll) {
        (Some(o), Some(r)) => Some([0, 1, 2].map(|ch| {
            let l = |v: f32| libm::log2f(v.max(MIN_TRANSMITTANCE));
            libm::exp2f(KEY_OWN * l(o[ch]) + (1.0 - KEY_OWN) * l(r[ch]))
        })),
        (o, r) => o.or(r),
    }
}

/// A roll point `shared` (at the level the roll gives the frame) with the frame's own point's
/// channel relations: each channel's density offset from the three channels' mean is the frame's
/// own, the mean stays. The film's base stays the roll's; the light the frame was shot under
/// (tungsten indoors, sodium lamps outside) is the frame's. Never brighter than the base.
fn own_colour(shared: [f32; 3], own: [f32; 3], base: [f32; 3]) -> [f32; 3] {
    let d = |v: f32, ch: usize| libm::log2f(base[ch].max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE));
    let mean = |p: [f32; 3]| (d(p[0], 0) + d(p[1], 1) + d(p[2], 2)) / 3.0;
    let (ms, mo) = (mean(shared), mean(own));
    [0, 1, 2].map(|ch| {
        let dens = ms + (d(own[ch], ch) - mo);
        (base[ch] * libm::exp2f(-dens)).min(base[ch])
    })
}

/// Each channel's density slope relative to green on the roll: its density range between the
/// roll's black and white over green's. Frames of one roll differ in exposure, and an exposure
/// change moves every channel's density by its own slope, not by the same amount.
fn slopes(roll: &Measurement) -> [f32; 3] {
    let d = |v: f32, ch: usize| libm::log2f(roll.base[ch].max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE));
    let range = [0, 1, 2].map(|ch| d(roll.white[ch], ch) - d(roll.black[ch], ch));
    let g = range[1];
    range.map(|r| {
        let s = r / g;
        if s.is_finite() && s > 0.0 { s.clamp(0.25, 4.0) } else { 1.0 }
    })
}

/// How far a frame's points follow its own exposure away from the roll's (the rest stays at the
/// roll's): most of the way for a frame denser than the roll (over-exposed), less for a thinner
/// one, and half for a low-key scene (its own green range under 40 % of the roll's), so a night
/// frame stays dark rather than being lifted to the roll's mid-grey, as a printer's automatic
/// exposure and its operator do. Starting values, not measured ones.
fn follow(roll: &Measurement, own: &Measurement) -> [f32; 2] {
    let d = |v: f32| libm::log2f(roll.base[1].max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE));
    let span = |m: &Measurement| d(m.white[1]) - d(m.black[1]);
    let low_key = span(own) < 0.4 * span(roll);
    // [thinner, denser]
    if low_key { [0.5, 0.5] } else { [0.7, 0.85] }
}

/// The roll's points `shared` moved to frame `own`'s exposure: one offset for the frame, in
/// green's density units, scaled onto each channel by its slope, so the roll's channel
/// relations (its colour) stay; it goes `follow` of the way ([thinner, denser] than the roll).
/// Never brighter than the base.
fn shift(shared: [f32; 3], own: [f32; 3], base: [f32; 3], slope: [f32; 3], follow: [f32; 2]) -> [f32; 3] {
    let d = |v: f32, ch: usize| libm::log2f(base[ch].max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE));
    let offset = (0..3).map(|ch| (d(own[ch], ch) - d(shared[ch], ch)) / slope[ch]).sum::<f32>() / 3.0;
    let offset = offset * if offset < 0.0 { follow[0] } else { follow[1] };
    let mut out = [0.0; 3];
    for ch in 0..3 {
        out[ch] = (shared[ch] * libm::exp2f(-offset * slope[ch])).min(base[ch]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Converter, Encoding, Params, RANGE_STOPS, Tone, film, measure::sample};

    /// A pale roll keeps less colour than a colourful one, never more than converted, and a
    /// measurement that is not a number changes nothing.
    #[test]
    fn a_pale_roll_keeps_less_colour_and_none_is_added() {
        let pale = roll_colour(12.0);
        let colourful = roll_colour(30.0);
        assert!(pale < colourful, "{pale} {colourful}");
        assert!(colourful <= 1.0 && roll_colour(80.0) <= 1.0);
        assert!(pale > 0.0);
        assert_eq!(roll_colour(f32::NAN), 1.0);
        assert_eq!(roll_colour(0.0), 1.0);
    }

    const BASE: [f32; 3] = [0.6, 0.35, 0.15];

    /// A frame: a border of film base around a scene. `subject` fills the left `share` of the
    /// scene with one colour (scene-linear RGB); a grey ramp fills the rest. `stops` shifts the
    /// whole frame's exposure.
    fn frame(subject: [f32; 3], share: f32, stops: f32) -> (Vec<[f32; 3]>, usize, usize) {
        frame_at(subject, share, stops, [crate::NEGATIVE_GAMMA; 3])
    }

    /// [`frame`] of a film whose layers have the density slopes `gamma`.
    fn frame_at(subject: [f32; 3], share: f32, stops: f32, gamma: [f32; 3]) -> (Vec<[f32; 3]>, usize, usize) {
        let (w, h) = (200usize, 120usize);
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let inside = x >= 12 && x < w - 12 && y >= 12 && y < h - 12;
                let u = (x - 12.min(x)) as f32 / (w - 24) as f32;
                let scene = if u < share {
                    subject
                } else {
                    let g = 0.02 + 0.9 * (y as f32 / h as f32);
                    [g; 3]
                };
                px.push(if inside {
                    [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * libm::exp2f(stops) * 50.0).max(1.0), BASE[ch], gamma[ch]))
                } else {
                    BASE
                });
            }
        }
        (px, w, h)
    }

    fn samples(f: &(Vec<[f32; 3]>, usize, usize)) -> Samples {
        sample(&f.0, f.1, f.2, &MeasureOptions { border: 0.1, ..MeasureOptions::default() }).unwrap()
    }

    /// The positive of a scene-grey `g` in a frame shot `stops` over, through `m`.
    fn grey_out(m: &Measurement, g: f32, stops: f32) -> [f32; 3] {
        grey_out_at(m, g, stops, [crate::NEGATIVE_GAMMA; 3])
    }

    fn grey_out_at(m: &Measurement, g: f32, stops: f32, gamma: [f32; 3]) -> [f32; 3] {
        let a = m.analysis(None).unwrap();
        let p = Params { tone: Tone::Linear, range: RANGE_STOPS, balance: m.balance, ..Params::default() };
        let neg = [0, 1, 2].map(|ch| film::transmittance_at((g * libm::exp2f(stops) * 50.0).max(1.0), BASE[ch], gamma[ch]));
        Converter::new(&a, &p, Encoding::Linear, None).convert(neg)
    }

    fn cast(c: [f32; 3]) -> f32 {
        let l = c.map(|v| libm::log2f(v.max(1e-4)));
        (l[0] - l[1]).abs().max((l[1] - l[2]).abs()).max((l[0] - l[2]).abs())
    }

    #[test]
    fn a_roll_keeps_grey_grey_on_a_frame_one_colour_dominates() {
        let frames = [frame([0.6, 0.1, 0.05], 0.7, 0.0), frame([0.0; 3], 0.0, 0.0), frame([0.0; 3], 0.0, 0.5), frame([0.05, 0.3, 0.5], 0.3, -0.5)];
        let s: Vec<Samples> = frames.iter().map(samples).collect();
        assert!(s.iter().all(|f| f.ring_base.is_some()), "the border is found on every frame");
        let alone = measure_roll(&s, Process::Frame, &MeasureOptions::default()).unwrap();
        let roll = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let (a, r) = (grey_out(&alone[0], 0.3, 0.0), grey_out(&roll[0], 0.3, 0.0));
        std::eprintln!("grey on the red frame: alone {a:?} (cast {}), roll {r:?} (cast {})", cast(a), cast(r));
        // The red frame alone used to go cyan (a cast of 6.7 stops, the roll 0.46); balancing on the
        // scene's near-grey colours keeps both grey.
        assert!(cast(a) < 0.1 && cast(r) < 0.1, "grey stays grey: alone {} stops, roll {} stops", cast(a), cast(r));
        assert!(roll.iter().all(|m| m.base == roll[0].base), "one film base for the roll");
    }

    #[test]
    fn a_frame_under_another_light_keeps_its_own_balance_on_a_roll() {
        // three frames in daylight and one under tungsten (red strong, blue weak), on one film
        let light = |l: [f32; 3]| {
            let (w, h) = (200usize, 120usize);
            let px: Vec<[f32; 3]> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    if x >= 12 && x < w - 12 && y >= 12 && y < h - 12 {
                        let g = 0.02 + 0.9 * (y as f32 / h as f32);
                        [0, 1, 2].map(|ch| film::transmittance_at((g * l[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA))
                    } else {
                        BASE
                    }
                })
                .collect();
            samples(&(px, w, h))
        };
        let tungsten = [1.0, 0.6, 0.3];
        let s = [light([1.0; 3]), light([1.0; 3]), light([1.0; 3]), light(tungsten)];
        let roll = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let alone = measure_roll(&s, Process::Frame, &MeasureOptions::default()).unwrap();
        let grey = |m: &Measurement, g: f32| {
            let a = m.analysis(None).unwrap();
            let p = Params { tone: Tone::Linear, range: RANGE_STOPS, balance: m.balance, ..Params::default() };
            let neg = [0, 1, 2].map(|ch| film::transmittance_at((g * tungsten[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA));
            Converter::new(&a, &p, Encoding::Linear, None).convert(neg)
        };
        for g in [0.1, 0.3, 0.6] {
            let (r, a) = (cast(grey(&roll[3], g)), cast(grey(&alone[3], g)));
            std::eprintln!("tungsten frame, grey {g}: cast on the roll {r:.3} stops, alone {a:.3}");
            // the roll's daylight balance used to turn it orange (about a stop and a half)
            assert!(r < 0.2 && r <= a + 0.05, "grey {g}: roll {r}, alone {a}");
        }
        assert!(roll.iter().all(|m| m.base == roll[0].base), "one film base for the roll");
    }

    #[test]
    fn adaptive_follows_each_frames_exposure_and_fixed_keeps_it() {
        let frames = [frame([0.0; 3], 0.0, -1.0), frame([0.0; 3], 0.0, 0.0), frame([0.0; 3], 0.0, 1.0)];
        let s: Vec<Samples> = frames.iter().map(samples).collect();
        let adaptive = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let fixed = measure_roll(&s, Process::Fixed, &MeasureOptions::default()).unwrap();
        let spread = |ms: &[Measurement]| {
            let v: Vec<f32> = ms.iter().zip([-1.0, 0.0, 1.0]).map(|(m, st)| grey_out(m, 0.3, st)[1]).collect();
            (v[2] - v[0], v)
        };
        let (sa, va) = spread(&adaptive);
        let (sf, vf) = spread(&fixed);
        std::eprintln!("one grey across a bracket: adaptive {va:?}, fixed {vf:?}");
        assert!(vf[0] < vf[1] && vf[1] < vf[2], "fixed keeps the bracket in order: {vf:?}");
        assert!(sa.abs() < sf * 0.5, "adaptive evens out exposure: {sa} vs {sf}");
        assert!(fixed.windows(2).all(|w| w[0] == w[1]));
        assert!(measure_roll(&[], Process::Adaptive, &MeasureOptions::default()).is_err());
        assert_eq!(Process::parse("roll"), Some(Process::Adaptive));
    }

    #[test]
    fn two_films_in_one_selection_are_measured_as_two_rolls() {
        // three frames on one film and three on another whose orange mask is redder: one roll of
        // all six would give the second film the first's base, and every frame of it a cast
        let film_b = |(px, w, h): (Vec<[f32; 3]>, usize, usize)| (px.into_iter().map(|p| [p[0] * 1.15, p[1], p[2] * 0.97]).collect(), w, h);
        let frames: Vec<Samples> = [-0.5f32, 0.0, 0.5, -0.5, 0.0, 0.5]
            .iter()
            .enumerate()
            .map(|(i, st)| {
                let f = frame([0.0; 3], 0.0, *st);
                samples(&if i < 3 { f } else { film_b(f) })
            })
            .collect();
        assert_eq!(films(&frames), vec![0, 0, 0, 1, 1, 1]);
        let ms = measure_roll(&frames, Process::Adaptive, &MeasureOptions::default()).unwrap();
        for (f, m) in frames.iter().zip(&ms) {
            let own = f.ring_base.unwrap();
            let ratio = |b: [f32; 3]| b[0] / b[1];
            assert!((ratio(m.base) / ratio(own) - 1.0).abs() < 0.02, "{:?} vs its own edge {own:?}", m.base);
        }
        // one film scanned at different exposures stays one film
        let one: Vec<Samples> = [0.6f32, 1.0, 1.4]
            .iter()
            .map(|k| {
                let (px, w, h) = frame([0.0; 3], 0.0, 0.0);
                samples(&(px.into_iter().map(|p| p.map(|v| v * k)).collect(), w, h))
            })
            .collect();
        assert_eq!(films(&one), vec![0, 0, 0]);
    }

    #[test]
    fn frames_digitised_at_different_camera_exposures_convert_as_if_scanned_alike() {
        // a bracket on film, each frame digitised at its own camera exposure (the whole scan,
        // film edge too, brighter or darker, the edge kept below clipping): the scan level is
        // not the film's, and must not show in the positive
        let stops = [-1.0, 0.0, 1.0, 0.5];
        let scan = [0.5f32, 1.0, 1.5, 0.7];
        let plain: Vec<Samples> = stops.iter().map(|st| samples(&frame([0.0; 3], 0.0, *st))).collect();
        let scanned: Vec<Samples> = stops
            .iter()
            .zip(scan)
            .map(|(st, k)| {
                let (px, w, h) = frame([0.0; 3], 0.0, *st);
                samples(&(px.into_iter().map(|p| p.map(|v| v * k)).collect(), w, h))
            })
            .collect();
        for process in [Process::Adaptive, Process::Fixed] {
            let want = measure_roll(&plain, process, &MeasureOptions::default()).unwrap();
            let got = measure_roll(&scanned, process, &MeasureOptions::default()).unwrap();
            for (i, st) in stops.iter().enumerate() {
                for g in [0.1, 0.3, 0.6] {
                    let a = grey_out(&want[i], g, *st);
                    let neg =
                        [0, 1, 2].map(|ch| film::transmittance_at((g * libm::exp2f(*st) * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA) * scan[i]);
                    let an = got[i].analysis(None).unwrap();
                    let p = Params { tone: Tone::Linear, range: RANGE_STOPS, balance: got[i].balance, ..Params::default() };
                    let b = Converter::new(&an, &p, Encoding::Linear, None).convert(neg);
                    let off = (0..3).map(|ch| libm::log2f(b[ch].max(1e-4) / a[ch].max(1e-4)).abs()).fold(0.0f32, f32::max);
                    assert!(off < 0.05, "{process:?}, frame at {st} stops scanned x{}, grey {g}: {b:?} vs {a:?}", scan[i]);
                }
            }
        }
    }

    #[test]
    fn a_bracket_on_film_with_unequal_layer_slopes_stays_grey_under_one_roll_colour() {
        // Blue runs twice as steep as red, as a scan of colour film does: an exposure change moves
        // each channel's density by its own slope, and the roll's frames must follow that.
        let gamma = [0.42, 0.6, 0.84];
        let stops = [-1.0, -0.5, 0.0, 0.5, 1.0];
        let frames: Vec<_> = stops.iter().map(|st| frame_at([0.0; 3], 0.0, *st, gamma)).collect();
        let s: Vec<Samples> = frames.iter().map(samples).collect();
        let roll = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        for (m, st) in roll.iter().zip(stops) {
            for g in [0.1, 0.3, 0.6] {
                let out = grey_out_at(m, g, st, gamma);
                assert!(cast(out) < 0.2, "frame at {st} stops, grey {g}: {out:?} (cast {} stops)", cast(out));
            }
        }
    }
}
