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
    Analysis, AutoBalance, Converter, Encoding, MeasureOptions, Measurement, Params, Preset, Samples, Sliders, Tone, ValueHistogram,
    film::MIN_TRANSMITTANCE,
    measure::{
        grey_balance, greys, histogram, lamp_room, measure_binned, measure_samples, neutral_balance, quantiles, raise_white, red_green_cast, typical,
    },
};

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

/// `f` of each of `items`, in their order, several at a time where there are threads.
pub(crate) fn each<A: Sync, B: Send>(items: &[A], f: impl Fn(usize, &A) -> B + Sync + Send) -> Vec<B> {
    let mut out: Vec<Option<B>> = items.iter().map(|_| None).collect();
    lightcraft_raster::par_rows(&mut out, 1, |i, slot| {
        if let (Some(slot), Some(a)) = (slot.first_mut(), items.get(i)) {
            *slot = Some(f(i, a));
        }
    });
    out.into_iter().flatten().collect()
}

/// The shared film base of a roll: the per-channel median of the bases found in the frames'
/// borders, or, with none, of each frame's brightest values.
fn roll_base(frames: &[Samples], o: &MeasureOptions) -> Result<[f32; 3], String> {
    let from_borders: Vec<[f32; 3]> = frames.iter().filter_map(|f| f.ring_base).collect();
    let bases = if from_borders.is_empty() {
        each(frames, |_, f| measure_samples(f, None, &MeasureOptions { neutral: false, ..*o }).map(|m| m.base))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?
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

/// Where among a roll's frames, by their brightest values, the film base is taken when no border
/// shows it: past the frames without a black, short of a stray one with bare light in it.
const BASE_AMONG: f32 = 0.75;
/// How much further apart (standard deviation, stops) the camera's exposure data may set the
/// frames' brightest values and still be the scans' own. What is thinnest differs between frames
/// by some tenths; shutter speeds of the camera the film was shot in differ by whole stops.
const LIGHT_ASTRAY: f32 = 0.3;

/// The film base as each frame scanned it, for a roll where some or all frames show none, worked out
/// from the camera's exposure data. The frames were digitised at different exposures; with those
/// taken out they are one film on one light, whose base is the median of the bases found or, with
/// none, near the thinnest tones of all its frames. `None` where every frame has a base, with too
/// few frames or bases found, a frame without exposure data, or data that set the frames far apart
/// ([`LIGHT_ASTRAY`]): they may tell of the camera the film was shot in.
fn bases_by_light(frames: &[Samples], o: &MeasureOptions) -> Option<Vec<[f32; 3]>> {
    let found = frames.iter().filter(|f| f.ring_base.is_some()).count();
    if frames.len() < USUAL_FRAMES || found == frames.len() || (1..USUAL_FRAMES).contains(&found) {
        return None;
    }
    let light = frames.iter().map(|f| f.light.filter(|l| l.is_finite())).collect::<Option<Vec<f32>>>()?;
    let brightest = |f: &Samples| quantiles(&histogram(&f.inner), 1.0 - o.base_clip.clamp(0.0, 0.5));
    let seen = each(frames, |_, f| brightest(f)).into_iter().collect::<Option<Vec<[f32; 3]>>>()?;
    let logs: Vec<[f32; 3]> = seen.iter().map(|b| b.map(|v| libm::log2f(v.max(MIN_TRANSMITTANCE)))).collect();
    let even: Vec<[f32; 3]> = logs.iter().zip(&light).map(|(b, l)| b.map(|v| v - l)).collect();
    let spread = |b: &[[f32; 3]]| {
        let level: Vec<f32> = b.iter().map(|v| (v[0] + v[1] + v[2]) / 3.0).collect();
        let mean = level.iter().sum::<f32>() / level.len() as f32;
        libm::sqrtf(level.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / level.len() as f32)
    };
    if spread(&even) > spread(&logs) + LIGHT_ASTRAY {
        return None;
    }
    let rings = frames.iter().zip(&light).filter_map(|(f, l)| Some(f.ring_base?.map(|v| libm::log2f(v.max(MIN_TRANSMITTANCE)) - l)));
    let (from, among) = if found > 0 { (rings.collect(), 0.5) } else { (even, BASE_AMONG) };
    let mut base = [0.0f32; 3];
    for (ch, b) in base.iter_mut().enumerate() {
        let mut v: Vec<f32> = from.iter().map(|e| e[ch]).collect();
        v.sort_by(f32::total_cmp);
        *b = *v.get(((v.len() - 1) as f32 * among).round() as usize)?;
    }
    let scanned = |l: f32| base.map(|b| libm::exp2f(b + l).clamp(MIN_TRANSMITTANCE, 1.0));
    Some(frames.iter().zip(&light).map(|(f, l)| f.ring_base.unwrap_or_else(|| scanned(*l))).collect())
}

/// The measurement of each frame of a roll, in the order given.
pub fn measure_roll(frames: &[Samples], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    let mut out = measured(frames, process, o)?;
    if process != Process::Frame {
        // one film is black and white or it is not: its frames vote, those that can tell
        let films = films(frames);
        let told = each(frames, |_, f| crate::measure::silver(f));
        for (m, film) in out.iter_mut().zip(&films) {
            let votes = |yes: bool| films.iter().zip(&told).filter(|(g, t)| *g == film && **t == Some(yes)).count();
            let (yes, no) = (votes(true), votes(false));
            m.silver = yes > SILVER_VOTES * no;
        }
    }
    Ok(out)
}

/// How many times more frames of a black-and-white film say so than say it is not.
const SILVER_VOTES: usize = 3;

fn measured(frames: &[Samples], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    if frames.is_empty() {
        return Err("no frames to measure".into());
    }
    if process == Process::Frame {
        return each(frames, |_, f| measure_samples(f, None, o)).into_iter().collect();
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

/// The widest spread (log2 of a ratio) of base colours one film's frames may have. Frames digitised
/// at very different camera exposures read the film's mask in a colour that drifts with the scan's
/// brightness, by less than [`FILM_SPLIT`] from frame to frame on a long roll, so the two ends of
/// the drift chain into one film although they need measuring apart (a CineStill 800T roll scanned
/// over two stops: red/green 0.26 apart). The frames of an evenly scanned roll spread 0.07 to 0.14.
const FILM_SPREAD: f32 = 0.2;

/// Splits each film whose base colours spread wider than [`FILM_SPREAD`] at the widest gap between
/// neighbouring frames that leaves at least two on each side, until none is wider or none can be
/// split. Returns the number of films.
fn split_chains(points: &[Option<[f32; 2]>], group: &mut [Option<usize>], mut count: usize) -> usize {
    let mut g = 0;
    while g < count {
        let along = |axis: usize| {
            let mut v: Vec<f32> = points.iter().zip(&*group).filter(|(_, h)| **h == Some(g)).filter_map(|(p, _)| p.map(|p| p[axis])).collect();
            v.sort_by(f32::total_cmp);
            let spread = v.last().zip(v.first()).map_or(0.0, |(a, b)| a - b);
            (spread, v)
        };
        let (rg, bg) = (along(0), along(1));
        let (axis, (spread, v)) = if rg.0 >= bg.0 { (0, rg) } else { (1, bg) };
        let gaps = v.windows(2).enumerate().filter(|(i, _)| *i >= 1 && i + 3 < v.len());
        let widest = gaps.filter_map(|(_, w)| Some((w.last()? - w.first()?, *w.last()?))).filter(|w| w.0 > 0.0).max_by(|a, b| a.0.total_cmp(&b.0));
        match widest {
            Some((_, from)) if spread > FILM_SPREAD => {
                for (p, h) in points.iter().zip(group.iter_mut()) {
                    if *h == Some(g) && p.is_some_and(|p| p[axis] >= from) {
                        *h = Some(count);
                    }
                }
                count += 1;
            }
            _ => g += 1,
        }
    }
    count
}

/// Which film each frame is on, numbered from 0 in the order the films first appear: frames
/// whose film edges have the same base colour (red and blue relative to green) are one film, so a
/// selection that holds two films (two stocks scanned into one folder) is measured as two rolls,
/// not mixed into one base and one colour. So is one film whose scans differ so much in brightness
/// that its edge changes colour ([`FILM_SPREAD`]). Frames with no film edge in view go with the
/// nearest frame that shows one. Base brightness does not count: it follows the scan's exposure, not the film.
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
    let next = split_chains(&points, &mut group, next);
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
    // a frame without an edge goes with the nearest frame that has one: a film's frames come together
    let told = group.clone();
    for (i, g) in group.iter_mut().enumerate() {
        if g.is_none() {
            *g = (0..told.len()).filter(|j| told[*j].is_some()).min_by_key(|j| j.abs_diff(i)).and_then(|j| told[j]);
        }
    }
    // renumber in order of first appearance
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
    if let Some(bases) = bases_by_light(frames, o) {
        let edged: Vec<Samples> = frames.iter().zip(bases).map(|(f, b)| Samples { ring_base: Some(b), ..f.clone() }).collect();
        let ms = measure_one_film(&edged, process, o)?;
        let found = frames.iter().any(|f| f.ring_base.is_some());
        return Ok(ms.into_iter().map(|m| Measurement { base_from_border: found, ..m }).collect());
    }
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
            layout: f.layout.clone(),
            light: f.light,
        })
        .collect();
    let back = |m: Measurement, k: &[f32; 3]| Measurement {
        base: [0, 1, 2].map(|ch| m.base[ch] / k[ch]),
        black: [0, 1, 2].map(|ch| m.black[ch] / k[ch]),
        white: [0, 1, 2].map(|ch| m.white[ch] / k[ch]),
        key: m.key.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        grade: m.grade.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        shadow: m.shadow.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        placed: m.placed.map(|v| [0, 1, 2].map(|ch| v[ch] / k[ch])),
        ..m
    };
    let in_roll = measure_scaled(&scaled, base, process, o)?;
    // the second print mixes the scan's channels before it reads them, so its ends are taken on the
    // scan as it is; a roll with fixed points keeps the paper print alone
    let ends = match process {
        Process::Adaptive => crate::second::ends(&frames.iter().map(|f| f.inner.as_slice()).collect::<Vec<_>>()),
        _ => vec![None; frames.len()],
    };
    // with fixed points the roll keeps one measurement for every frame
    let measured: Vec<Measurement> = in_roll.into_iter().zip(&gain).map(|(m, k)| back(m, k)).collect();
    // each against the film base as this frame scanned it (its own border, else the roll's brought
    // up to this scan's level), where the roll found film in a border at all
    let seen = frames.iter().any(|f| f.ring_base.is_some());
    let own = match process {
        Process::Adaptive => each(frames, |i, f| {
            let base = measured.get(i).filter(|_| seen).map(|m| match f.ring_base {
                Some(_) => m.base,
                None => crate::frame::base_as_scanned(&f.inner, m.base),
            });
            crate::frame::of(&f.inner, base)
        }),
        _ => vec![None; frames.len()],
    };
    let mut out: Vec<Measurement> = measured.into_iter().zip(ends).zip(own).map(|((m, ends), frame)| Measurement { ends, frame, ..m }).collect();
    if process == Process::Adaptive && !o.grey_line {
        hold_to_roll(frames, &mut out);
    }
    light_from_roll(frames, &mut out);
    Ok(out)
}

/// The furthest a frame's white point may lie in colour from its roll's: each channel's density
/// range over the mean of the three, against the median of the roll's frames. The light of a scene
/// moves it by less than this on every roll measured so far; a frame filled with one colour moves
/// it much further.
const MOST_APART: f32 = 0.1;
/// The furthest a frame's black points may lie in colour from its roll's: each channel's density
/// (stops) less the mean of the three, against the median of the roll's frames.
const BLACK_APART: f32 = 0.15;
/// [`GREY_ALL_OVER`] for the black points: the darkest tone of a coloured scene looks grey more easily.
const MOSTLY_GREY: (f32, f32) = (0.6, 0.3);
/// The fewest frames whose median says what is usual on a roll.
const USUAL_FRAMES: usize = 4;
/// The share of near-grey samples in a frame, and their spread in density (standard
/// deviation, log2), from which its colour is its light's: one coloured thing spans only a few tones.
const GREY_ALL_OVER: (f32, f32) = (0.3, 0.3);

/// [`MOST_APART`] and [`BLACK_APART`] for a photo converted alone or with too few others to say what
/// is usual: against what films have in common, which is known less closely.
const ALONE_APART: f32 = 0.2;
/// The usual colour of a white point: each channel's density range over the mean of the three, as
/// scans of colour negative film show it (seven rolls of five stocks, 0.74 to 0.93, 1.04 to 1.17
/// and 0.91 to 1.22).
const USUAL_WHITE: [f32; 3] = [0.82, 1.08, 1.10];
/// The usual colour of a black point against the film base: none, black is nearly clear film.
const USUAL_BLACK: [f32; 3] = [0.0; 3];

/// The channels' density ranges from `base` to `white` over their mean, and that mean.
fn white_colour(white: [f32; 3], base: [f32; 3]) -> Option<([f32; 3], f32)> {
    let d = [0, 1, 2].map(|ch| libm::log2f(base[ch].max(MIN_TRANSMITTANCE) / white[ch].max(MIN_TRANSMITTANCE)));
    let mean = (d[0] + d[1] + d[2]) / 3.0;
    (mean > 0.05).then(|| (d.map(|v| v / mean), mean))
}

/// `white` with its colour ([`white_colour`]) at most `most` from `usual`, its level kept.
fn hold_white(white: [f32; 3], base: [f32; 3], usual: [f32; 3], most: f32) -> [f32; 3] {
    let Some((own, mean)) = white_colour(white, base) else { return white };
    let near = [0, 1, 2].map(|ch| own[ch].clamp(usual[ch] - most, usual[ch] + most));
    if near == own {
        return white;
    }
    let level = 3.0 * mean / (near[0] + near[1] + near[2]);
    [0, 1, 2].map(|ch| (base[ch] * libm::exp2f(-near[ch] * level)).min(base[ch]))
}

/// Each channel's density at `black` less the mean of the three, and that mean.
fn black_colour(black: [f32; 3], base: [f32; 3]) -> ([f32; 3], f32) {
    let d = [0, 1, 2].map(|ch| libm::log2f(base[ch].max(MIN_TRANSMITTANCE) / black[ch].max(MIN_TRANSMITTANCE)));
    let mean = (d[0] + d[1] + d[2]) / 3.0;
    (d.map(|v| v - mean), mean)
}

/// `black` with its colour ([`black_colour`]) at most `most` from `usual`, its level kept.
fn hold_black(black: [f32; 3], base: [f32; 3], usual: [f32; 3], most: f32) -> [f32; 3] {
    let (own, mean) = black_colour(black, base);
    let near = [0, 1, 2].map(|ch| own[ch].clamp(usual[ch] - most, usual[ch] + most));
    if near == own { black } else { [0, 1, 2].map(|ch| (base[ch] * libm::exp2f(-(mean + near[ch]))).min(1.0)) }
}

/// Gives `m` the held white points, unless its frame is grey all over ([`GREY_ALL_OVER`]).
fn take_whites(m: &mut Measurement, white: [f32; 3], own: Option<[f32; 3]>, px: &[[f32; 3]]) {
    if white == m.white && own == m.frame.map(|fit| fit.white) {
        return;
    }
    if greys(m, px).is_some_and(|g| g.share > GREY_ALL_OVER.0 && g.spread > GREY_ALL_OVER.1) {
        return;
    }
    m.white = white;
    if let (Some(fit), Some(own)) = (m.frame.as_mut(), own) {
        fit.white = own;
    }
}

/// `m` with the black points of `held` and its greys balanced again on them; `None` when they are
/// its own, or its frame is mostly grey ([`MOSTLY_GREY`]).
fn with_blacks(m: &Measurement, held: Measurement, px: &[[f32; 3]]) -> Option<Measurement> {
    if held == *m {
        return None;
    }
    let mut near = held;
    if let Some(own) = greys(m, px) {
        if own.share > MOSTLY_GREY.0 && own.spread > MOSTLY_GREY.1 {
            return None;
        }
        if let Some(g) = greys(&near, px) {
            let again = |balance: [f32; 3]| [0, 1, 2].map(|ch| balance[ch] * g.balance[ch] / own.balance[ch]);
            (near.balance, near.balance_mean) = (again(m.balance), again(m.balance_mean));
        }
    }
    Some(near)
}

/// Keeps the white points of a frame filled with one colour near its roll's. Such a frame (a blue sky,
/// the sea, leaves, a red cloth) has no white in it: its brightest point is the colour itself, and
/// made white it takes that colour out of the picture, so the sky prints green or grey. A frame that
/// is grey from its shadows to its lights once its own light is taken out ([`GREY_ALL_OVER`]) is
/// under another light, and keeps its own. Level and balance stay the frame's own.
fn hold_to_roll(frames: &[Samples], ms: &mut [Measurement]) {
    if ms.len() < USUAL_FRAMES {
        for (m, f) in ms.iter_mut().zip(frames) {
            hold_alone(f, m);
        }
        return;
    }
    hold_blacks(frames, ms);
    let usual = |whites: Vec<([f32; 3], [f32; 3])>| {
        let all: Vec<[f32; 3]> = whites.into_iter().filter_map(|(w, b)| Some(white_colour(w, b)?.0)).collect();
        [0, 1, 2].map(|ch| median(all.iter().map(|r| r[ch]).collect()).unwrap_or(1.0))
    };
    let print = usual(ms.iter().map(|m| (m.white, m.base)).collect());
    let frame = usual(ms.iter().filter_map(|m| Some((m.frame?.white, m.base))).collect());
    for (m, f) in ms.iter_mut().zip(frames) {
        let white = hold_white(m.white, m.base, print, MOST_APART);
        let own = m.frame.map(|fit| hold_white(fit.white, m.base, frame, MOST_APART));
        take_whites(m, white, own, &f.inner);
    }
}

/// [`hold_to_roll`] for a photo converted alone, or with too few others to say what is usual on
/// their roll: its points are kept near what films have in common ([`USUAL_WHITE`],
/// [`USUAL_BLACK`]).
pub(crate) fn hold_alone(f: &Samples, m: &mut Measurement) {
    let black = |black: [f32; 3]| hold_black(black, m.base, USUAL_BLACK, ALONE_APART);
    let mut held = Measurement { black: black(m.black), ..*m };
    if let Some(fit) = held.frame.as_mut() {
        fit.black = black(fit.black);
    }
    if let Some(near) = with_blacks(m, held, &f.inner) {
        *m = near;
    }
    let white = |white: [f32; 3]| hold_white(white, m.base, USUAL_WHITE, ALONE_APART);
    let (print, own) = (white(m.white), m.frame.map(|fit| white(fit.white)));
    take_whites(m, print, own, &f.inner);
}

/// Keeps the colour of each frame's black points near its roll's. A frame without a true black (an
/// orange wall, a leaf held to the light) has a coloured tone as its darkest: made black, it takes
/// that colour out of the shadows, or tints them the opposite way. How deep the black is stays the
/// frame's own, and its greys are balanced again on the new black. A frame that is mostly grey
/// ([`MOSTLY_GREY`]) shows its light's colour in the shadows too, and keeps its own.
fn hold_blacks(frames: &[Samples], ms: &mut [Measurement]) {
    let points: [fn(&mut Measurement) -> Option<&mut [f32; 3]>; 3] =
        [|m| Some(&mut m.black), |m| m.frame.as_mut().map(|f| &mut f.black), |m| m.ends.as_mut().map(|e| &mut e[0])];
    let mut held = ms.to_vec();
    for point in points {
        let colour = |m: &mut Measurement| {
            let base = m.base;
            Some(black_colour(*point(m)?, base).0)
        };
        let all: Vec<[f32; 3]> = held.iter_mut().filter_map(colour).collect();
        let usual = [0, 1, 2].map(|ch| median(all.iter().map(|c| c[ch]).collect()).unwrap_or(0.0));
        for m in &mut held {
            let base = m.base;
            if let Some(black) = point(m) {
                *black = hold_black(*black, base, usual, BLACK_APART);
            }
        }
    }
    let new = each(ms, |i, m| with_blacks(m, *held.get(i)?, &frames.get(i)?.inner));
    for (m, near) in ms.iter_mut().zip(new) {
        if let Some(near) = near {
            *m = near;
        }
    }
}

/// How far a per-frame picture's mean brightness goes toward that of the same frame's print on
/// the roll's paper. Tuned like the print's constants ([`crate::print`]).
const PRINT_LIGHT: f32 = 0.35;
/// The most the middle of a per-frame curve is lifted or lowered (display-encoded).
const MOST_LIFT: f32 = 0.3;
/// The most samples read to compare the two brightnesses.
const LIGHT_READ: usize = 4_000;

/// Sets how light each frame's per-frame conversion ([`crate::Tone::PerFrame`]) comes out from what
/// only the roll can say. A frame alone cannot tell a night scene from a thinly exposed or thinly
/// scanned one, so it prints both at much the same brightness; the roll's paper print, which meters
/// every frame against the roll, can. The frame's levels, balance and curve stay its own; only the
/// curve's middle is lifted or lowered ([`crate::frame::Knots::lift`]).
fn light_from_roll(frames: &[Samples], ms: &mut [Measurement]) {
    let lifts = each(ms, |i, m| lift_toward_print(&frames[i].inner, m));
    for (m, lift) in ms.iter_mut().zip(lifts) {
        if let (Some(fit), Some(lift)) = (m.frame.as_mut(), lift) {
            fit.knots.lift = lift;
        }
    }
}

/// The lift with which the mean brightness of the samples `px`, converted per frame, has gone
/// [`PRINT_LIGHT`] of the way to that of the paper print of `m` with no sliders moved. `None` where
/// either conversion cannot be made.
fn lift_toward_print(px: &[[f32; 3]], m: &Measurement) -> Option<f32> {
    let fit = m.frame?;
    let step = px.len().div_ceil(LIGHT_READ).max(1);
    let px: Vec<[f32; 3]> = px.iter().step_by(step).copied().collect();
    let plain = Preset::default_preset().params(&Sliders::default());
    let auto = AutoBalance::default();
    let paper = Params {
        tone: Tone::Paper,
        temp: plain.temp + auto.temp(),
        balance: auto.balance(m.balance, m.balance_mean),
        key: m.key,
        grade: m.grade,
        shadow: m.shadow,
        placed: m.placed,
        ends: m.ends,
        ..plain
    };
    let own = Params { tone: Tone::PerFrame, balance: fit.balance, frame: Some(fit.knots), ..plain };
    let levels = Analysis::from_scan_values(fit.black, fit.black, fit.white, Encoding::Linear)?;
    let brightness = |a: &Analysis, p: &Params| {
        let c = Converter::new(a, p, Encoding::Linear, None);
        let v: Vec<f32> = px
            .iter()
            .map(|s| {
                let v = c.convert(*s);
                crate::color::srgb_encode(0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2])
            })
            .collect();
        v.iter().sum::<f32>() / v.len() as f32
    };
    let print = brightness(&m.analysis(None)?, &paper);
    let now = brightness(&levels, &own);
    let target = now + PRINT_LIGHT * (print - now);
    // the higher the middle, the lighter the picture
    let (mut low, mut high) = (-MOST_LIFT, MOST_LIFT);
    for _ in 0..12 {
        let lift = (low + high) / 2.0;
        let knots = crate::frame::Knots { lift, ..fit.knots };
        if brightness(&levels, &Params { frame: Some(knots), ..own }) < target {
            low = lift;
        } else {
            high = lift;
        }
    }
    Some((low + high) / 2.0)
}

/// [`measure_roll`] on frames already brought to one scan level, whose film edges read `base`.
fn measure_scaled(frames: &[Samples], base: [f32; 3], process: Process, o: &MeasureOptions) -> Result<Vec<Measurement>, String> {
    // Each frame measured alone against the shared base, without a balance.
    let bins = each(frames, |_, f| histogram(&f.inner));
    let own: Vec<Option<Measurement>> = each(frames, |i, f| measure_binned(f, &bins[i], Some(base), &MeasureOptions { neutral: false, ..*o }).ok());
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
        placed: None,
        ends: None,
        frame: None,
        silver: false,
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
        let per_frame: Vec<([f32; 3], [f32; 3])> = each(frames, |i, f| typical(f, &bins[i])).into_iter().flatten().collect();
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
    let out: Vec<(Measurement, f32)> = each(frames, |i, f| match &own[i] {
        Some(m) => {
            // with the grey line, the lab's partial exposure correction; otherwise each frame
            // keeps its own exposure in full
            let follow = if o.partial_exposure { follow(&roll, m) } else { [1.0; 2] };
            let black = shift(roll.black, m.black, base, slope, follow);
            let white = shift(roll.white, m.white, base, slope, follow);
            let mut out = if colour_own {
                // The points keep the frame's own channel relations, the white leaning on the
                // roll's where the frame has little grey to tell its light by.
                let own = Measurement { black: own_colour(black, m.black, base), white: own_colour(white, m.white, base), ..roll };
                let doubt = doubt(greys(&own, &f.inner).map_or(0.0, |g| g.share), POINT_GREYS);
                Measurement { white: toward_yellow_blue(own.white, white, WHITE_ROLL_BLUE * doubt, base), ..own }
            } else {
                Measurement { black, white, ..roll }
            };
            out.key = blend_key(f.key, roll.key, KEY_OWN);
            out.grade = blend_key(f.key, roll.key, GRADE_OWN);
            out.shadow = m.shadow;
            // Only a frame with a lamp in it moves: the roll's points leave lamps out, so one
            // chandelier does not darken the frames without it.
            out.white = raise_white(out.black, out.white, lamp_room(&bins[i], m));
            let mut grey_share = 0.0;
            // The light is the frame's own: a roll shot under tungsten indoors and sodium lamps
            // outside needs a different balance per frame, and one shared balance turns the
            // frames unlike the roll's middle red or green. The film's part (base, the channels'
            // slopes and points) stays shared; each frame's near-grey colours set its own
            // balance, the roll's when the frame has too few of them.
            if colour_own && let Some(g) = greys(&out, &f.inner) {
                (out.balance, out.balance_mean) = (g.balance, g.balance);
                grey_share = g.share;
            }
            (out, grey_share)
        }
        None => (roll, 0.0),
    });
    let (mut out, grey_shares): (Vec<Measurement>, Vec<f32>) = out.into_iter().unzip();
    if colour_own {
        out = place_blue(frames, &bins, &grey_shares, &out, base);
        level_red_green(frames, &mut out);
    }
    steady_scenes(frames, &mut out);
    Ok(out)
}

/// How little a frame's near-grey samples say about its light, 1 (none) to 0 (all of it grey), when
/// `share` of its samples are near grey; at a share of `half` the doubt is one half. What looks
/// grey in a frame with little grey is often the scene (cream walls, wood under lamps).
fn doubt(share: f32, half: f32) -> f32 {
    let r = share.max(0.0) / half;
    1.0 / (1.0 + r * r)
}

/// The share of near-grey samples at which the yellow-blue place of a frame's white point is half
/// in doubt.
const POINT_GREYS: f32 = 0.15;

/// How far, in full doubt, the yellow-blue place of a frame's white point goes from its own reading
/// to the roll's. A room lit by warm lamps has nothing blue in its brightest tones; taking its own
/// blue range in full stretches the blue layer until the lamplight is gone and the shadows turn
/// purple.
const WHITE_ROLL_BLUE: f32 = 0.6;

/// `point` with `share` of the way from its yellow-blue balance (blue density against the mean of
/// red's and green's) to that of `to`; its red-green balance and mean density stay. Never brighter
/// than the base.
fn toward_yellow_blue(point: [f32; 3], to: [f32; 3], share: f32, base: [f32; 3]) -> [f32; 3] {
    let d = [0, 1, 2].map(|ch| libm::log2f(to[ch].max(MIN_TRANSMITTANCE) / point[ch].max(MIN_TRANSMITTANCE)));
    let yb = share * ((d[0] + d[1]) / 2.0 - d[2]);
    let step = [yb / 3.0, yb / 3.0, -2.0 * yb / 3.0];
    [0, 1, 2].map(|ch| (point[ch] * libm::exp2f(step[ch])).min(base[ch]))
}

/// How far a frame's print exposure follows its own meter reading rather than the roll's: a
/// printer meters each frame, and a lab evens a roll out only partly.
pub(crate) const KEY_OWN: f32 = 0.6;

/// How far a frame's `grade` follows its own meter reading rather than the roll's. Most of what this
/// does is in [`crate::print::Print::new`]'s dark-scene limit: a thin frame is judged a dark scene
/// partly against its own reading, so fewer of them are held down as night. The paper's contrast
/// follows the same value, which matters less.
pub(crate) const GRADE_OWN: f32 = 0.25;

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

/// A frame's key drawn part of the way toward the roll's, in density: `share` of it its own.
fn blend_key(own: Option<[f32; 3]>, roll: Option<[f32; 3]>, share: f32) -> Option<[f32; 3]> {
    match (own, roll) {
        (Some(o), Some(r)) => Some([0, 1, 2].map(|ch| {
            let l = |v: f32| libm::log2f(v.max(MIN_TRANSMITTANCE));
            libm::exp2f(share * l(o[ch]) + (1.0 - share) * l(r[ch]))
        })),
        (o, r) => o.or(r),
    }
}

/// The shares of a frame's samples, from the thinnest, at which [`place_blue`] reads how blue the
/// bulk of the picture is: its shadows and its upper mid-tones, short of the lamps.
const BULK: [f32; 2] = [0.1, 0.65];
/// How far a frame's black and white points follow each [`BULK`] reading's departure from the
/// roll's, in yellow-blue density. Tuned like the print's constants ([`crate::print`]).
const BULK_BLUE: f32 = 0.15;
/// How far those points give up their own yellow-blue departure from the roll's.
const POINT_BLUE: f32 = 0.15;
/// The furthest (stops of yellow-blue density) [`place_blue`] moves a point.
const MOST_BLUE: f32 = 0.15;
/// How far the bulk's yellow-blue place (its two readings together, stops) may lie from the roll's
/// and still count in full as the frame's light, and from where it does not count: a picture
/// further off is filled with one strong colour (a red cloth, a blue wall), which says nothing about
/// the light.
const LIGHT_APART: (f32, f32) = (1.0, 2.0);
/// The share of near-grey samples at which a frame's greys decide half of its balance after
/// [`place_blue`].
const BLUE_GREYS: f32 = 0.1;

/// The yellow-blue place of a scan value: the blue layer's density over `base` against the mean of
/// the red and green layers'. Higher prints bluer.
fn yellow_blue(p: [f32; 3], base: [f32; 3]) -> f32 {
    let d = [0, 1, 2].map(|ch| libm::log2f(base[ch].max(MIN_TRANSMITTANCE) / p[ch].max(MIN_TRANSMITTANCE)));
    d[2] - (d[0] + d[1]) / 2.0
}

/// The median, the mean of the middle two for an even count; `None` when empty.
fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    let mid = v.len() / 2;
    let upper = *v.get(mid)?;
    Some(if v.len() % 2 == 1 { upper } else { (upper + v.get(mid.checked_sub(1)?)?) / 2.0 })
}

/// `ms` with the yellow-blue place of each frame's black and white points moved toward what the bulk of its
/// picture says of its light. The points themselves are read at the ends of the picture, where a
/// chandelier, a lit wall or one dark cloth decides them; a frame whose shadows and mid-tones are
/// bluer or yellower than its roll's was shot in that light, whatever stands at its ends. Without
/// this a room lit by warm lamps prints with purple shadows. Everything is against the median of
/// the roll's frames, so the roll's own colour, and a frame converted alone, stay as they are.
///
/// Greys are better evidence of the light than either: a frame with plenty of them (`grey_shares`,
/// the share of its samples) is balanced on them again after the move, so they stay grey.
fn place_blue(frames: &[Samples], bins: &[ValueHistogram], grey_shares: &[f32], ms: &[Measurement], base: [f32; 3]) -> Vec<Measurement> {
    let bulk = |hist: &ValueHistogram| -> Option<f32> {
        let [low, high] = BULK.map(|share| quantiles(hist, 1.0 - share).map(|p| yellow_blue(p, base)));
        Some(low? + high?)
    };
    let bulks: Vec<Option<f32>> = bins.iter().map(bulk).collect();
    let of_roll = |v: Vec<f32>| median(v).unwrap_or(0.0);
    let roll_bulk = of_roll(bulks.iter().flatten().copied().collect());
    let roll_black = of_roll(ms.iter().map(|m| yellow_blue(m.black, base)).collect());
    let roll_white = of_roll(ms.iter().map(|m| yellow_blue(m.white, base)).collect());
    each(ms, |i, m| {
        let Some(bulk) = bulks[i] else { return *m };
        let apart = bulk - roll_bulk;
        let light = 1.0 - ((apart.abs() - LIGHT_APART.0) / (LIGHT_APART.1 - LIGHT_APART.0)).clamp(0.0, 1.0);
        let moved = |point: [f32; 3], roll: f32| {
            let by = BULK_BLUE * apart - POINT_BLUE * (yellow_blue(point, base) - roll);
            let by = by.clamp(-MOST_BLUE, MOST_BLUE) * light;
            let step = [-by / 3.0, -by / 3.0, 2.0 * by / 3.0];
            [0, 1, 2].map(|ch| (point[ch] * libm::exp2f(-step[ch])).min(base[ch]))
        };
        let (black, white) = (moved(m.black, roll_black), moved(m.white, roll_white));
        // a frame with hardly any range keeps its points
        if !(0..3).all(|ch| white[ch] < black[ch]) {
            return *m;
        }
        let mut m = Measurement { black, white, ..*m };
        if let Some(b) = grey_balance(&m, &frames[i].inner) {
            let keep = doubt(grey_shares[i], BLUE_GREYS);
            m.balance = [0, 1, 2].map(|ch| b[ch] * libm::powf(m.balance[ch] / b[ch], keep));
            m.balance_mean = m.balance;
        }
        m
    })
}

/// How far a frame's red-green departure from its roll is taken out ([`level_red_green`]). Tuned like
/// the print's constants ([`crate::print`]).
const RED_GREEN_OUT: f32 = 0.85;
/// The most (natural log of a channel's gamma against the other's) [`level_red_green`] moves a balance.
const MOST_RED_GREEN: f32 = 0.3;

/// Takes out most of what is left of each frame's green or magenta cast against its roll. The
/// light in a scene goes from yellow to blue and a print keeps some of that, but between the frames
/// of one roll the picture as a whole hardly turns green or magenta by itself: when it does, it is the
/// light (a fluorescent tube, light through leaves) or the few near-grey samples the frame was
/// balanced on. Against the median of the roll's frames, so the roll's own colour, and a frame
/// converted alone, stay as they are.
fn level_red_green(frames: &[Samples], ms: &mut [Measurement]) {
    let casts = each(ms, |i, m| red_green_cast(m, &frames[i].inner));
    let Some(roll) = median(casts.iter().flatten().copied().collect()) else { return };
    for (m, cast) in ms.iter_mut().zip(casts) {
        let Some(cast) = cast else { continue };
        let by = (RED_GREEN_OUT * (cast - roll)).clamp(-MOST_RED_GREEN, MOST_RED_GREEN);
        m.balance[0] *= libm::expf(by / 2.0);
        m.balance[1] *= libm::expf(-by / 2.0);
        m.balance_mean = m.balance;
    }
}

/// How alike (the correlation of their [`Samples::layout`]) two frames must be to begin to count as
/// the same scene, and to count fully.
const ALIKE: (f32, f32) = (0.65, 0.8);

/// Gives the frames of a roll that show the same scene one print brightness. Frames shot one after
/// the other of one scene differ in exposure (a slightly longer shutter, a hand in front of the
/// meter); placed each by its own reading's distance from the roll's, near-identical pictures print
/// up to a stop apart, most of all on a thin roll, whose frames all lie near the dark-scene limit.
/// So each frame's key becomes the mean of its scene's, and [`Measurement::placed`] says how much
/// denser or thinner than its scene the frame itself is. Both are read between the frame's black and
/// white points, which follow a frame's exposure part of the way already.
fn steady_scenes(frames: &[Samples], ms: &mut [Measurement]) {
    let l = |v: f32| libm::log2f(v.max(MIN_TRANSMITTANCE));
    let span = |m: &Measurement| [0, 1, 2].map(|c| (l(m.black[c]) - l(m.white[c])).max(1e-3));
    // where `k` lies from the black point (0) to the white point (1), mean of the channels
    let position = |m: &Measurement, k: [f32; 3]| {
        let s = span(m);
        [0, 1, 2].map(|c| (l(m.black[c]) - l(k[c])) / s[c]).iter().sum::<f32>() / 3.0
    };
    // each frame's own reading and its key
    let at: Vec<Option<(f32, f32)>> = frames.iter().zip(&*ms).map(|(f, m)| Some((position(m, f.key?), position(m, m.key?)))).collect();
    let (from, full) = ALIKE;
    for (i, (f, m)) in frames.iter().zip(ms).enumerate() {
        let (Some((own, key)), Some(k)) = (at[i], m.key) else { continue };
        let (mut n, mut owns, mut keys) = (1.0f32, own, key);
        for (j, g) in frames.iter().enumerate() {
            let Some((o, k)) = at[j].filter(|_| j != i) else { continue };
            let weight = ((likeness(&f.layout, &g.layout) - from) / (full - from)).clamp(0.0, 1.0);
            n += weight;
            owns += weight * o;
            keys += weight * k;
        }
        if n > 1.0 {
            let s = span(m);
            let moved = |k: [f32; 3], by: f32| [0, 1, 2].map(|c| k[c] * libm::exp2f(-by * s[c]));
            let scene = moved(k, keys / n - key);
            m.key = Some(scene);
            m.placed = Some(moved(scene, own - owns / n));
        }
    }
}

/// How much a cell's colour counts against its lightness in [`likeness`].
const LIKE_COLOUR: f32 = 2.0;

/// The correlation of two layouts, -1..1, in lightness and in colour: 1 for the same picture at any
/// exposure and under any even cast; 0 when either is missing or even.
fn likeness(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    // each cell's density against the picture's mean, split into the channels' mean and the
    // channels' differences from it
    let parts = |v: &[[f32; 3]]| -> Vec<[f32; 4]> {
        let mean = [0, 1, 2].map(|ch| v.iter().map(|c| c[ch]).sum::<f32>() / v.len() as f32);
        v.iter()
            .map(|c| {
                let d = [0, 1, 2].map(|ch| c[ch] - mean[ch]);
                let m = (d[0] + d[1] + d[2]) / 3.0;
                [m, LIKE_COLOUR * (d[0] - m), LIKE_COLOUR * (d[1] - m), LIKE_COLOUR * (d[2] - m)]
            })
            .collect()
    };
    let dot = |a: &[[f32; 4]], b: &[[f32; 4]]| a.iter().flatten().zip(b.iter().flatten()).map(|(x, y)| x * y).sum::<f32>();
    let (a, b) = (parts(a), parts(b));
    let r = dot(&a, &b) / libm::sqrtf(dot(&a, &a) * dot(&b, &b));
    if r.is_finite() { r } else { 0.0 }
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
/// roll's): all the way for a frame denser than the roll (over-exposed), most of it for a
/// thinner one, and half for a low-key scene (its own green range under 40 % of the roll's), so a night
/// frame stays dark rather than being lifted to the roll's mid-grey, as a printer's automatic
/// exposure and its operator do. Tuned like the print's constants ([`crate::print`]).
fn follow(roll: &Measurement, own: &Measurement) -> [f32; 2] {
    let d = |v: f32| libm::log2f(roll.base[1].max(MIN_TRANSMITTANCE) / v.max(MIN_TRANSMITTANCE));
    let span = |m: &Measurement| d(m.white[1]) - d(m.black[1]);
    let low_key = span(own) < 0.4 * span(roll);
    // [thinner, denser]
    if low_key { [0.5, 0.5] } else { [0.9, 1.0] }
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
    fn black_and_white_film_is_told_from_colour_film() {
        let told = |f: (Vec<[f32; 3]>, usize, usize)| crate::measure::silver(&samples(&f));
        // silver: every channel darkens alike, here with the grain and noise of a fast film
        let grey = |stops: f32| {
            let (mut px, w, h) = frame([0.3; 3], 0.4, stops);
            let mut seed = 7u32;
            for v in px.iter_mut().flatten() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *v *= 1.0 + 0.1 * ((seed >> 16) as f32 / 65536.0 - 0.5);
            }
            (px, w, h)
        };
        assert_eq!(told(grey(0.0)), Some(true));
        // dyes: a coloured subject, or layers of different slopes under a picture without colour
        assert_eq!(told(frame([0.5, 0.2, 0.1], 0.4, 0.0)), Some(false));
        assert_eq!(told(frame_at([0.3; 3], 0.4, 0.0, [0.6, 0.72, 0.8])), Some(false));
        assert_eq!(told((vec![[0.5, 0.4, 0.3]; 200 * 120], 200, 120)), None, "a blank frame says nothing");

        // a roll is one film: a grey scene among colours does not change what it is, nor a stray
        // frame a black-and-white roll
        let roll = |f: &[(Vec<[f32; 3]>, usize, usize)], process| {
            let s: Vec<Samples> = f.iter().map(samples).collect();
            measure_roll(&s, process, &MeasureOptions::default()).unwrap().iter().map(|m| m.silver).collect::<Vec<_>>()
        };
        let colour = |stops: f32| frame([0.5, 0.2, 0.1], 0.4, stops);
        assert_eq!(roll(&[grey(0.0), colour(0.0), colour(0.3)], Process::Adaptive), [false; 3]);
        assert_eq!(roll(&[grey(0.0), grey(0.3), grey(0.5), grey(0.1), colour(0.0)], Process::Adaptive), [true; 5]);
        assert_eq!(roll(&[grey(0.0), colour(0.0)], Process::Frame), [true, false]);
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
    fn the_light_on_the_bulk_of_a_frame_moves_its_points_when_its_ends_do_not_show_it() {
        // one scene under three lights, with a black cloth and a white lamp that look the same in
        // all of them: read at the ends alone, the frames would be told no light apart
        let room = |blue: f32| {
            let (w, h) = (200usize, 120usize);
            let px: Vec<[f32; 3]> = (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    if x < 12 || x >= w - 12 || y < 12 || y >= h - 12 {
                        return BASE;
                    }
                    // red walls, so nothing in the room is grey
                    let g = 0.05 + 0.4 * (y as f32 / h as f32);
                    let scene = match x {
                        30..=45 => [0.02; 3],
                        155..=170 => [0.95; 3],
                        _ => [g * 1.6, g * 0.8, g * 0.8 * blue],
                    };
                    [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA))
                })
                .collect();
            samples(&(px, w, h))
        };
        let roll = measure_roll(&[room(0.8), room(1.0), room(1.25)], Process::Adaptive, &MeasureOptions::default()).unwrap();
        for point in [|m: &Measurement| m.black, |m: &Measurement| m.white] {
            let v: Vec<f32> = roll.iter().map(|m| yellow_blue(point(m), m.base)).collect();
            assert!(v[1] - v[0] > 0.02 && v[2] - v[1] > 0.02, "the bluer the light, the bluer the point: {v:?}");
        }
    }

    #[test]
    fn a_green_light_on_one_frame_is_taken_out_against_its_roll() {
        // one room without greys under four lights, all balanced alike to begin with
        let room = |green: f32| {
            let px: Vec<[f32; 3]> = (0..12_000)
                .map(|i| {
                    let g = 0.03 + 0.5 * (i % 120) as f32 / 120.0;
                    let scene = if i / 120 < 50 { [g * 1.3, g * green, g * 0.8] } else { [g * 1.1, g * 0.9 * green, g * 0.6] };
                    [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA))
                })
                .collect();
            Samples { inner: px, ..Samples::default() }
        };
        let frames = [room(0.95), room(1.0), room(1.05), room(1.3)];
        let shared = measure_samples(&frames[1], Some(BASE), &MeasureOptions::default()).unwrap();
        let casts = |ms: &[Measurement]| -> Vec<f32> { ms.iter().zip(&frames).map(|(m, f)| red_green_cast(m, &f.inner).unwrap()).collect() };
        let mut ms = [shared; 4];
        let before = casts(&ms);
        level_red_green(&frames, &mut ms);
        let after = casts(&ms);
        assert!(before[3] < before[1] - 0.05, "the last frame starts out green: {before:?}");
        assert!((after[3] - after[1]).abs() < (before[3] - before[1]).abs() / 2.0, "{before:?} then {after:?}");
        assert!(ms.iter().all(|m| m.balance[2] == shared.balance[2]), "yellow against blue is left alone");

        let mut alone = [shared];
        level_red_green(&frames[3..], &mut alone);
        assert_eq!(alone[0].balance, shared.balance, "a frame with no roll to compare with stays");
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

    /// A hall lit by small lamps: film base in its corners and lamps on the ceiling whatever the
    /// exposure, the walls and the floor `stops` over. `flip` turns the picture upside down: another
    /// scene of the same tones.
    fn hall(stops: f32, flip: bool) -> Samples {
        let (w, h) = (240usize, 160usize);
        let px: Vec<[f32; 3]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < 14 || x >= w - 14 || y < 10 || y >= h - 10 {
                    return BASE;
                }
                let v = y as f32 / h as f32;
                let v = if flip { 1.0 - v } else { v };
                let corner = x < 50 && v > 0.7;
                let lamp = v < 0.25 && x % 40 < 6 && y % 16 < 6;
                let scene = 0.02 + 0.1 * (1.0 - v) + 0.04 * ((x / 30) % 2) as f32;
                let light = if lamp {
                    400.0
                } else if corner {
                    1.0
                } else {
                    scene * libm::exp2f(stops) * 50.0
                };
                [0, 1, 2].map(|ch| film::transmittance_at(light.max(1.0), BASE[ch], crate::NEGATIVE_GAMMA))
            })
            .collect();
        sample(&px, w, h, &MeasureOptions { border: 0.1, ..MeasureOptions::default() }).unwrap()
    }

    #[test]
    fn frames_of_one_scene_print_alike_however_each_was_exposed() {
        // the same hall three times over a stop, and another scene
        let stops = [0.0, 0.5, 1.0];
        let s = [hall(stops[0], false), hall(stops[1], false), hall(stops[2], false), hall(0.5, true)];
        let print = |s: &[Samples]| -> Vec<f32> {
            let ms = measure_roll(s, Process::Adaptive, &MeasureOptions::default()).unwrap();
            assert!(ms[3].placed.is_none(), "the other scene keeps its own brightness");
            ms.iter()
                .zip(stops)
                .map(|(m, st)| {
                    let p = Params {
                        tone: Tone::Paper,
                        balance: m.balance,
                        key: m.key,
                        grade: m.grade,
                        shadow: m.shadow,
                        placed: m.placed,
                        ..Params::default()
                    };
                    let wall = [0, 1, 2].map(|ch| film::transmittance_at(0.08 * libm::exp2f(st) * 50.0, BASE[ch], crate::NEGATIVE_GAMMA));
                    libm::log2f(Converter::new(&m.analysis(None).unwrap(), &p, Encoding::Linear, None).convert(wall)[1])
                })
                .collect()
        };
        let steady = print(&s);
        // the same frames with nothing to tell that they show one scene
        let apart = print(&s.clone().map(|f| Samples { layout: Vec::new(), ..f }));
        let spread = |v: &[f32]| (v[2] - v[0]).abs();
        std::eprintln!("one wall over a stop of exposure, in print stops: {steady:?}, metered apart {apart:?}");
        assert!(spread(&steady) < 0.5 * spread(&apart), "{steady:?} {apart:?}");
    }

    #[test]
    fn a_lamp_lit_wall_with_no_grey_beside_it_stays_warm_on_a_roll() {
        // one frame holds only a wall under a warm lamp and deep shadow; the roll's other frames
        // say what grey is
        let wall = [0.6, 0.4, 0.2];
        let shot = |subject, share| {
            let mut f = frame(subject, share, 0.0);
            // a band of deep shadow across the middle of the scene
            f.0[60 * f.1..66 * f.1].fill(BASE);
            samples(&f)
        };
        let s: Vec<Samples> = std::iter::once(shot(wall, 1.1)).chain((0..7).map(|_| shot([0.0; 3], 0.0))).collect();
        let m = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap()[0];
        let p = Params { tone: Tone::Linear, range: RANGE_STOPS, balance: m.balance, ..Params::default() };
        let neg = [0, 1, 2].map(|ch| film::transmittance(wall[ch] * 50.0, BASE[ch]));
        let out = Converter::new(&m.analysis(None).unwrap(), &p, Encoding::Linear, None).convert(neg);
        // the frame's own blue range alone stretches the wall to white
        assert!(out[2] < 0.9 * out[0], "{out:?}");
    }

    #[test]
    fn a_frame_prints_on_a_grade_between_the_rolls_and_its_own() {
        // two ordinary frames and one mostly in deep shade: its key is thinner than the roll's
        let s: Vec<Samples> = [frame([0.18; 3], 0.0, 0.0), frame([0.18; 3], 0.0, 0.3), frame([0.02; 3], 0.8, 0.0)].iter().map(samples).collect();
        let roll = measure_roll(&s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let shared = roll_key(&s).unwrap();
        for c in 0..3 {
            let (own, grade) = (s[2].key.unwrap()[c], roll[2].grade.unwrap()[c]);
            assert!(shared[c] < grade && grade < own, "{} < {grade} < {own}", shared[c]);
        }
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
        // a frame whose edge was not found is on the film of the frames beside it (the frames where
        // the films meet have one of each beside them)
        for i in [0, 1, 4, 5] {
            let mut f = frames.clone();
            f[i].ring_base = None;
            assert_eq!(films(&f), vec![0, 0, 0, 1, 1, 1], "no edge on frame {i}");
        }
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
    fn a_small_lamp_holds_the_rest_of_its_own_frame_below_white_and_leaves_the_other_frames_alone() {
        let plain: Vec<Samples> = [0.0f32, 0.2, -0.2].iter().map(|st| samples(&frame([0.0; 3], 0.0, *st))).collect();
        // the first frame again, with a lamp two stops past its brightest tone on 0.1 % of it
        let mut lit = plain.clone();
        let densest = lit[0].inner.iter().fold([1.0f32; 3], |a, p| [0, 1, 2].map(|c| a[c].min(p[c])));
        for p in lit[0].inner.iter_mut().step_by(1000) {
            *p = densest.map(|v| v / 4.0);
        }
        let of = |s: &[Samples]| measure_roll(s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let (a, b) = (of(&plain), of(&lit));
        assert!((0..3).all(|c| b[0].white[c] < 0.95 * a[0].white[c]), "{:?} {:?}", a[0].white, b[0].white);
        // the channels' ranges grow together: no new cast
        let grown = |c: usize| libm::logf(b[0].black[c] / b[0].white[c]) / libm::logf(a[0].black[c] / a[0].white[c]);
        assert!((grown(0) - grown(1)).abs() < 0.02 && (grown(2) - grown(1)).abs() < 0.02);
        for i in 1..3 {
            assert!((0..3).all(|c| (b[i].white[c] / a[i].white[c] - 1.0).abs() < 0.01), "{:?} {:?}", a[i].white, b[i].white);
        }
    }

    #[test]
    fn a_photo_measured_alone_gets_the_room_for_its_lamps_a_roll_of_one_does() {
        let mut lit = samples(&frame([0.0; 3], 0.0, 0.0));
        let densest = lit.inner.iter().fold([1.0f32; 3], |a, p| [0, 1, 2].map(|c| a[c].min(p[c])));
        for p in lit.inner.iter_mut().step_by(1000) {
            *p = densest.map(|v| v / 4.0);
        }
        let of = |process| measure_roll(std::slice::from_ref(&lit), process, &MeasureOptions::default()).unwrap()[0];
        let (alone, roll) = (of(Process::Frame), of(Process::Adaptive));
        assert!((0..3).all(|c| (alone.white[c] / roll.white[c] - 1.0).abs() < 0.02), "{:?} {:?}", alone.white, roll.white);
    }

    #[test]
    fn a_frame_filled_with_blue_sky_stays_blue_on_a_roll() {
        // a sky from the horizon to its darkest blue, and a roll of ordinary frames around it
        let (mut sky, w, h) = frame([0.0; 3], 0.0, 0.0);
        for (i, p) in sky.iter_mut().enumerate().filter(|(_, p)| **p != BASE) {
            let light = 0.3 + 0.6 * (i / w) as f32 / h as f32;
            let scene = [0.25, 0.45, 1.0].map(|v| v * light);
            *p = [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA));
        }
        let mut roll: Vec<Samples> = [0.0, 0.3, -0.3, 0.2, -0.2].map(|stops| samples(&frame([0.4, 0.3, 0.2], 0.3, stops))).to_vec();
        roll.push(samples(&(sky, w, h)));
        let ms = measure_roll(&roll, Process::Adaptive, &MeasureOptions::default()).unwrap();
        // blue's density range over the mean of all three: what the white point takes out of the picture
        let blue = |white: [f32; 3], base: [f32; 3]| {
            let d = [0, 1, 2].map(|c| libm::log2f(base[c] / white[c]));
            3.0 * d[2] / (d[0] + d[1] + d[2])
        };
        let (other, sky) = (&ms[0], &ms[5]);
        assert!(blue(sky.white, sky.base) - blue(other.white, other.base) < 0.13, "{:?} {:?}", other.white, sky.white);
        let own = |m: &Measurement| blue(m.frame.unwrap().white, m.base);
        assert!(own(sky) - own(other) < 0.13, "{} {}", own(other), own(sky));
    }

    #[test]
    fn a_frame_without_a_black_keeps_the_colour_of_its_darkest_tones_on_a_roll() {
        // an orange wall with no shadow in it, and a roll of ordinary frames around it
        let (mut wall, w, h) = frame([0.0; 3], 0.0, 0.0);
        for (i, p) in wall.iter_mut().enumerate().filter(|(_, p)| **p != BASE) {
            let light = 0.3 + 0.6 * (i / w) as f32 / h as f32;
            let scene = [0.9, 0.4, 0.12].map(|v| v * light);
            *p = [0, 1, 2].map(|ch| film::transmittance_at((scene[ch] * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA));
        }
        let mut roll: Vec<Samples> = [0.0, 0.3, -0.3, 0.2, -0.2].map(|stops| samples(&frame([0.4, 0.3, 0.2], 0.3, stops))).to_vec();
        roll.push(samples(&(wall, w, h)));
        let ms = measure_roll(&roll, Process::Adaptive, &MeasureOptions::default()).unwrap();
        // red's density over blue's: what a black point takes out of the picture
        let red = |black: [f32; 3], base: [f32; 3]| libm::log2f(base[0] / black[0]) - libm::log2f(base[2] / black[2]);
        let (other, wall) = (&ms[0], &ms[5]);
        for of in [|m: &Measurement| m.black, |m: &Measurement| m.frame.unwrap().black, |m: &Measurement| m.ends.unwrap()[0]] {
            let (usual, own) = (red(of(other), other.base), red(of(wall), wall.base));
            assert!(own - usual < 0.35, "{usual} {own}");
        }
    }

    #[test]
    fn a_photo_filled_with_one_colour_keeps_it_converted_alone_or_with_one_other() {
        let filled = |colour: [f32; 3]| {
            let (mut px, w, h) = frame([0.0; 3], 0.0, 0.0);
            for (i, p) in px.iter_mut().enumerate().filter(|(_, p)| **p != BASE) {
                let light = 0.3 + 0.6 * (i / w) as f32 / h as f32;
                *p = [0, 1, 2].map(|ch| film::transmittance_at((colour[ch] * light * 50.0).max(1.0), BASE[ch], crate::NEGATIVE_GAMMA));
            }
            samples(&(px, w, h))
        };
        let o = MeasureOptions::default();
        let ordinary = samples(&frame([0.4, 0.3, 0.2], 0.3, 0.0));
        for (colour, strong) in [([0.05, 0.2, 1.0], 2), ([1.0, 0.3, 0.06], 0)] {
            let photo = filled(colour);
            // the points as the photo has them: the clip on each channel alone
            let own = measure_samples(&photo, None, &MeasureOptions { neutral: false, ..o }).unwrap();
            let pair = measure_roll(&[ordinary.clone(), photo.clone()], Process::Adaptive, &o).unwrap();
            for held in [measure_samples(&photo, None, &o).unwrap(), pair[1]] {
                let d = |m: &Measurement, v: [f32; 3]| {
                    let d = [0, 1, 2].map(|c| libm::log2f(m.base[c] / v[c]));
                    (d[strong] - (d[0] + d[1] + d[2]) / 3.0, 3.0 * d[strong] / (d[0] + d[1] + d[2]))
                };
                // the strong colour is taken out by less at both ends
                assert!(d(&held, held.black).0 < 0.5 * d(&own, own.black).0, "{colour:?}: {:?} {:?}", held.black, own.black);
                assert!(d(&held, held.white).1 < d(&own, own.white).1 - 0.05, "{colour:?}: {:?} {:?}", held.white, own.white);
            }
        }
        // cropped to the picture: a wire against the sky is all there is to read the film base from
        let mut bare = Samples { ring_base: None, ..filled([0.05, 0.2, 1.0]) };
        bare.inner.iter_mut().step_by(100).for_each(|p| *p = BASE);
        let blue = |o: &MeasureOptions| {
            let m = measure_samples(&bare, None, o).unwrap();
            let d = [0, 1, 2].map(|c| libm::log2f(m.base[c] / m.white[c]));
            3.0 * d[2] / (d[0] + d[1] + d[2])
        };
        let (held, own) = (blue(&o), blue(&MeasureOptions { neutral: false, ..o }));
        assert!(held < own - 0.05, "{held} {own}");
    }

    #[test]
    fn a_roll_cropped_to_the_picture_converts_much_as_it_does_with_its_film_edge_in_view() {
        // a roll digitised at different camera exposures; half its frames have no black in them
        let scan = [1.0f32, 0.5, 1.4, 0.6, 1.2, 0.7];
        let edged: Vec<Samples> = scan
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let (mut px, w, h) = frame([0.4, 0.3, 0.2], 0.3, 0.0);
                if i % 2 == 1 {
                    let wall = [0, 1, 2].map(|ch| film::transmittance_at(0.2 * 50.0, BASE[ch], crate::NEGATIVE_GAMMA));
                    px.iter_mut().filter(|p| **p != BASE).for_each(|p| *p = [0, 1, 2].map(|ch| p[ch].min(wall[ch])));
                }
                if i % 2 == 0 {
                    // a deep shadow: hardly exposed film
                    px.iter_mut().step_by(7).for_each(|p| *p = BASE);
                }
                samples(&(px.into_iter().map(|p| p.map(|v| v * k)).collect(), w, h))
            })
            .collect();
        let of = |s: &[Samples]| measure_roll(s, Process::Adaptive, &MeasureOptions::default()).unwrap();
        let bare = |light: &dyn Fn(usize) -> Option<f32>| -> Vec<Samples> {
            edged.iter().enumerate().map(|(i, f)| Samples { ring_base: None, light: light(i), ..f.clone() }).collect()
        };
        // how far the film base is off (stops), at worst
        let want = of(&edged);
        let off = |got: &[Measurement]| {
            let one = |(a, b): (&Measurement, &Measurement)| (0..3).map(|c| libm::log2f(a.base[c] / b.base[c]).abs()).fold(0.0f32, f32::max);
            want.iter().zip(got).map(one).fold(0.0f32, f32::max)
        };
        let told = of(&bare(&|i| Some(libm::log2f(scan[i]) - 9.0)));
        let untold = of(&bare(&|_| None));
        assert!(off(&told) < 0.1 && off(&told) < 0.3 * off(&untold), "{} {}", off(&told), off(&untold));
        assert!(told.iter().all(|m| !m.base_from_border), "no border was found");
        // an edge found on four frames says the most about the other two
        let some: Vec<Samples> = bare(&|i| Some(libm::log2f(scan[i])))
            .into_iter()
            .zip(&edged)
            .enumerate()
            .map(|(i, (f, e))| if i == 1 || i == 4 { f } else { Samples { ring_base: e.ring_base, ..f } })
            .collect();
        assert!(off(&of(&some)) < 0.05, "{}", off(&of(&some)));
        // exposure data that do not belong to the scans (the film camera's own, typed in) are not used
        let wrong = of(&bare(&|i| Some([0.0, 3.0, -4.0, 5.0, -2.0, 1.0][i])));
        assert_eq!(wrong, untold);
    }

    #[test]
    fn a_film_whose_edge_colour_drifts_with_the_scan_level_is_not_chained_into_one() {
        // a long roll scanned dark and then bright, with a few frames in between: neighbours are
        // close in edge colour, the two ends are not
        let at =
            |rg: f32| Samples { inner: vec![[0.2; 3]; 4], ring_base: Some([0.35 * libm::exp2f(rg), 0.35, 0.2]), key: None, ..Samples::default() };
        let frames: Vec<Samples> = [0.68, 0.65, 0.66, 0.62, 0.57, 0.53, 0.51, 0.48, 0.46, 0.42].map(at).to_vec();
        let g = films(&frames);
        assert_ne!(g[0], g[9], "{g:?}");
        assert!(g[..3].iter().all(|x| *x == g[0]) && g[6..].iter().all(|x| *x == g[9]), "{g:?}");
        // an evenly scanned roll stays whole
        let even: Vec<Samples> = [0.89, 0.86, 0.92, 0.90, 0.88, 0.93].map(at).to_vec();
        assert!(films(&even).iter().all(|x| *x == 0));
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
