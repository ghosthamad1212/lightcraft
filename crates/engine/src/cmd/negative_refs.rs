//! Set a roll's print sliders from reference pictures: a few finished pictures of frames on the
//! roll (a lab's scans, prints, an earlier edit) say how light, contrasty and colourful the roll
//! should print, and Exposure, Contrast, Saturation, Temp and Tint are moved until the converted
//! frames come as close to them as those five sliders can: each frame shown in a reference to its own
//! picture, the other frames, more carefully, by what all the references share. Nothing else is kept
//! from a reference.
//!
//! Each reference is found among the frames by its shapes alone (edges, at any crop down to about
//! 60 % of the frame, in any of the four orientations), so its colours never decide which frame it is.

use std::path::Path;
use std::sync::Arc;

use lightcraft_catalog::Op;
use lightcraft_develop::{DevelopSettings, controls};
use lightcraft_geom::Orientation;
use lightcraft_pipeline::negative::film::spectral::{de2000, lab_of_srgb};
use lightcraft_pipeline::{RenderRequest, SourceInfo};
use lightcraft_raster::{Image, Rgb32f, Rgba8, resample};
use rayon::prelude::*;
use serde_json::{Value, json};

use super::negative::STOCK_SLIDERS;
use super::{CommandSpec, bad, cmd, has_selection};
use crate::{PhotoId, Result, Session, media::SourceLevel};

const COMMAND: &str = "develop.negativeReferences";
const LABEL: &str = "Set Sliders from References";

/// The most references read in one call.
const MOST: usize = 10;
/// Most bytes of a reference file.
const MAX_BYTES: u64 = 512 << 20;
/// Long edge a frame and its reference are compared at: enough to line them up and to average the
/// grain away, little enough to convert a frame many times over.
const EDGE: usize = 240;
/// Long edge a reference is first looked for at, over the whole roll.
const COARSE: usize = 96;
/// The smallest part of a frame's width a reference may show.
const SMALLEST: f64 = 0.6;
/// How alike (correlation of the edges, 1 at best) a reference and a frame must be to be the same
/// picture.
const ALIKE: f64 = 0.5;

/// The sliders: how far each usually is from 0 on a roll that was set by hand, and the nudge its
/// effect is measured with. In [`STOCK_SLIDERS`]' order.
const REACH: [(f64, f64); 5] = [(0.25, 0.1), (10.0, 4.0), (12.0, 4.0), (8.0, 3.0), (8.0, 3.0)];
/// How strongly the sliders are held to 0, against one reference's mean difference: two or three
/// frames show a roll's print only roughly, since each was also printed for itself.
const HOLD: f64 = 1.0;
/// The same for the frames without a reference when there is only one: what is its frame's own and
/// what the roll's cannot be told apart then, and held as loosely as with several it takes the
/// other frames further from their prints than no reference does.
const HOLD_ONE: f64 = 3.0;
/// How much of the shared Temp and Tint the frames without a reference take: part of it is each
/// referenced frame's own light.
const SHARED_COLOUR: f64 = 0.5;

/// How much of a slider the frames without a reference take, 0 to 1, when the references by
/// themselves ask for `own`: brightness and contrast are mostly set frame by frame, so they are the
/// roll's only as far as the references agree on them and go beyond what one frame usually takes
/// (`usual`). One reference has nothing to agree with and is doubted by the usual amount.
fn agreed(own: &[f64], usual: f64) -> f64 {
    let n = own.len() as f64;
    let mean = own.iter().sum::<f64>() / n;
    let apart = if own.len() > 1 { own.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0) } else { usual * usual };
    mean * mean / (mean * mean + usual * usual + apart)
}

/// A picture's edges: the size of the brightness gradient at each pixel.
type Edges = Image<f32>;
/// A picture's sRGB values, as they are encoded.
type Encoded = Image<[f32; 3]>;

fn encoded(img: &Rgba8) -> Encoded {
    Encoded { width: img.width, height: img.height, data: img.data.iter().map(|p| [p[0], p[1], p[2]].map(|v| v as f32 / 255.0)).collect() }
}

fn scaled(img: &Encoded, w: usize, h: usize) -> Encoded {
    let filter = if w < img.width { resample::Filter::Box } else { resample::Filter::Bilinear };
    resample::resize(img, w.max(1), h.max(1), filter)
}

/// `img` with its long edge `edge` pixels long.
fn sized(img: &Encoded, edge: usize) -> Encoded {
    let k = edge as f64 / img.width.max(img.height).max(1) as f64;
    scaled(img, (img.width as f64 * k).round() as usize, (img.height as f64 * k).round() as usize)
}

/// `img` averaged over 3 × 3 pixels.
fn softened(img: &Encoded) -> Encoded {
    let mut out = img.clone();
    for y in 0..img.height {
        for x in 0..img.width {
            let mut sum = [0.0; 3];
            for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                let p = img.get_clamped(x as isize + dx, y as isize + dy);
                for ch in 0..3 {
                    sum[ch] += p[ch] / 9.0;
                }
            }
            out.data[y * img.width + x] = sum;
        }
    }
    out
}

fn edges(img: &Encoded) -> Edges {
    let soft = softened(img);
    let grey = |x: isize, y: isize| {
        let p = soft.get_clamped(x, y);
        0.3 * p[0] + 0.59 * p[1] + 0.11 * p[2]
    };
    let mut out = Edges::new(img.width, img.height);
    for y in 0..img.height as isize {
        for x in 0..img.width as isize {
            out.data[y as usize * img.width + x as usize] = (grey(x + 1, y) - grey(x - 1, y)).hypot(grey(x, y + 1) - grey(x, y - 1));
        }
    }
    out
}

/// Where a reference lies in a frame: turned by `turn`, `scale` of the frame's width, its corner
/// at `at` (a part of the frame's width and height).
#[derive(Clone, Copy, Debug)]
struct Place {
    turn: Orientation,
    scale: f64,
    at: [f64; 2],
    /// Correlation of the edges.
    alike: f64,
}

/// How alike `part` is to `whole` with its corner at `(x0, y0)`: the correlation of the two.
fn correlation(whole: &Edges, part: &Edges, x0: usize, y0: usize) -> f64 {
    let (mut a, mut b, mut aa, mut bb, mut ab) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for y in 0..part.height {
        let at = (y + y0) * whole.width + x0;
        for (p, q) in part.data[y * part.width..][..part.width].iter().zip(&whole.data[at..][..part.width]) {
            a += p;
            b += q;
            aa += p * p;
            bb += q * q;
            ab += p * q;
        }
    }
    let n = part.data.len().max(1) as f32;
    let spread = (aa - a * a / n) * (bb - b * b / n);
    if spread > 1e-12 { ((ab - a * b / n) / spread.sqrt()) as f64 } else { 0.0 }
}

/// The best place of `reference` (already turned) in a frame whose edges are `whole`, over the
/// `scales`, near `near` (a place found before) or anywhere.
fn search(whole: &Edges, reference: &Encoded, turn: Orientation, scales: impl Iterator<Item = f64>, near: Option<[f64; 2]>) -> Option<Place> {
    let mut best: Option<Place> = None;
    for scale in scales {
        let w = (whole.width as f64 * scale).round() as usize;
        let h = (reference.height as f64 * w as f64 / reference.width.max(1) as f64).round() as usize;
        if w < 8 || h < 8 || w > whole.width || h > whole.height {
            continue;
        }
        let part = edges(&scaled(reference, w, h));
        let range = |near: Option<f64>, whole: usize, part: usize| {
            let end = whole - part;
            near.map_or((0, end), |at| {
                let at = (at * whole as f64).round() as usize;
                (at.saturating_sub(4).min(end), (at + 4).min(end))
            })
        };
        let (xs, ys) = (range(near.map(|n| n[0]), whole.width, w), range(near.map(|n| n[1]), whole.height, h));
        for y in ys.0..=ys.1 {
            for x in xs.0..=xs.1 {
                let alike = correlation(whole, &part, x, y);
                if best.is_none_or(|b| alike > b.alike) {
                    best = Some(Place { turn, scale, at: [x as f64 / whole.width as f64, y as f64 / whole.height as f64], alike });
                }
            }
        }
    }
    best
}

/// A reference, turned each way it may lie in a frame, at the sizes it is looked for at.
struct Reference {
    path: String,
    turned: Vec<(Orientation, Encoded, Encoded)>,
}

impl Reference {
    fn read(path: &str) -> std::result::Result<Self, String> {
        let bytes = crate::read_file::read_regular(path, MAX_BYTES).map_err(|e| format!("can't read the picture: {e}"))?;
        let edge = 2 * EDGE as u32;
        let d = lightcraft_codecs::decode(&bytes, lightcraft_codecs::DecodeOptions::fit(edge, edge))
            .map_err(|e| format!("can't decode the picture: {e}"))?;
        Ok(Self::new(path, &d.to_srgb8().into_oriented(Orientation::from_exif(d.orientation))))
    }

    fn new(path: &str, img: &Rgba8) -> Self {
        let turns = [Orientation::default(), Orientation::from_exif(3), Orientation::from_exif(6), Orientation::from_exif(8)];
        let img = encoded(img);
        let turned = turns
            .into_iter()
            .map(|t| {
                let img = img.oriented(t);
                (t, sized(&img, COARSE), sized(&img, EDGE))
            })
            .collect();
        Self { path: path.to_string(), turned }
    }

    /// Where this reference lies in the frame `f`.
    fn place(&self, f: &Frame) -> Option<Place> {
        let steps = |from: f64, to: f64, step: f64| (0..=((to - from) / step).round() as usize).map(move |i| from + i as f64 * step);
        let wide = f.positive.width >= f.positive.height;
        self.turned
            .iter()
            .filter(|(_, small, _)| small.width == small.height || (small.width > small.height) == wide)
            .filter_map(|(turn, small, large)| {
                let rough = search(&f.coarse, small, *turn, steps(SMALLEST, 1.0, 0.02), None)?;
                search(&f.edges, large, *turn, steps((rough.scale - 0.02).max(SMALLEST), (rough.scale + 0.02).min(1.0), 0.005), Some(rough.at))
            })
            .max_by(|a, b| a.alike.total_cmp(&b.alike))
    }
}

/// A converted frame of the roll.
struct Frame {
    id: PhotoId,
    stem: String,
    src: Arc<Rgb32f>,
    info: SourceInfo,
    d: Arc<DevelopSettings>,
    /// The frame as it prints now.
    positive: Encoded,
    edges: Edges,
    coarse: Edges,
}

fn printed(src: &Arc<Rgb32f>, info: &SourceInfo, d: &DevelopSettings) -> Encoded {
    encoded(&lightcraft_pipeline::render(src, info, d, &RenderRequest::fit(EDGE, EDGE)).image)
}

/// A reference and the frame it shows, with the colours they are compared at.
struct Pair<'a> {
    frame: &'a Frame,
    /// The reference's colours (CIE L*a*b*) at [`Self::points`].
    want: Vec<[f64; 3]>,
    /// Pixels of the frame's print.
    points: Vec<usize>,
}

fn lab_at(img: &Encoded, i: usize) -> [f64; 3] {
    lab_of_srgb(img.data[i].map(|v| lightcraft_color::transfer::srgb_to_linear(v) as f64))
}

impl<'a> Pair<'a> {
    fn new(frame: &'a Frame, reference: &Reference, place: Place) -> Option<Self> {
        let (_, _, large) = reference.turned.iter().find(|(t, ..)| *t == place.turn)?;
        let (fw, fh) = (frame.positive.width, frame.positive.height);
        let w = (fw as f64 * place.scale).round() as usize;
        let part = softened(&scaled(large, w, (large.height as f64 * w as f64 / large.width.max(1) as f64).round() as usize));
        let (x0, y0) = ((place.at[0] * fw as f64).round() as usize, (place.at[1] * fh as f64).round() as usize);
        let (mut want, mut points) = (Vec::new(), Vec::new());
        // (its edges are left out: a picture's rim is where a crop is a pixel off, or a border begins)
        let (mx, my) = (part.width / 25 + 1, part.height / 25 + 1);
        for y in (my..part.height.saturating_sub(my)).step_by(3) {
            for x in (mx..part.width.saturating_sub(mx)).step_by(3) {
                if x + x0 < fw && y + y0 < fh {
                    want.push(lab_at(&part, y * part.width + x));
                    points.push((y + y0) * fw + x + x0);
                }
            }
        }
        (!points.is_empty()).then_some(Self { frame, want, points })
    }

    /// The frame's colours at [`Self::points`] with the sliders at `x`.
    fn prints(&self, x: [f64; 5]) -> Vec<[f64; 3]> {
        let img = softened(&printed(&self.frame.src, &self.frame.info, &with(&self.frame.d, x)));
        self.points.iter().map(|i| lab_at(&img, *i)).collect()
    }

    /// The mean colour difference (CIEDE2000) of `now` ([`Self::prints`]) to the reference.
    fn difference(&self, now: &[[f64; 3]]) -> f64 {
        now.iter().zip(&self.want).map(|(a, b)| de2000(*a, *b)).sum::<f64>() / self.want.len().max(1) as f64
    }
}

/// `d` with the five sliders at `x`.
fn with(d: &DevelopSettings, x: [f64; 5]) -> DevelopSettings {
    let mut d = d.clone();
    for ((_, id), v) in STOCK_SLIDERS.iter().zip(x) {
        controls::set(&mut d, id, v);
    }
    d
}

/// The difference of two L*a*b* colours along lightness, chroma and hue, each weighed about as
/// CIEDE2000 does: its length is close to that difference, and it has a direction to follow.
fn apart(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let l = (a[0] + b[0]) / 2.0 - 50.0;
    let (ma, mb) = (a[1] + b[1], a[2] + b[2]);
    let n = ma.hypot(mb).max(1e-6);
    let (da, db) = (a[1] - b[1], a[2] - b[2]);
    let chroma = (a[1].hypot(a[2]) + b[1].hypot(b[2])) / 2.0;
    [
        (a[0] - b[0]) / (1.0 + 0.015 * l * l / (20.0 + l * l).sqrt()),
        (da * ma + db * mb) / n / (1.0 + 0.045 * chroma),
        (db * ma - da * mb) / n / (1.0 + 0.015 * chroma),
    ]
}

/// What the fit makes small: the pairs' mean differences added up, and the pull to 0.
fn cost(pairs: &[Pair], prints: &[Vec<[f64; 3]>], x: [f64; 5], hold: f64) -> f64 {
    let pull: f64 = x.iter().zip(REACH).map(|(v, (reach, _))| (v / reach) * (v / reach)).sum();
    pairs.iter().zip(prints).map(|(p, now)| p.difference(now)).sum::<f64>() + hold * pull
}

/// The sliders that bring the frames closest to their references (Gauss-Newton on the frames' own
/// prints, so whatever tone and paper they convert with is what is fitted), held to 0 by `hold` and
/// rounded as the sliders show them.
fn solve(pairs: &[Pair], hold: f64) -> [f64; 5] {
    let ends = STOCK_SLIDERS.map(|(_, id)| controls::find(id).map_or((0.0, 0.0), |c| (c.min, c.max)));
    let at = |x: [f64; 5]| -> Vec<Vec<[f64; 3]>> { pairs.par_iter().map(|p| p.prints(x)).collect() };
    let mut x = [0.0; 5];
    let mut now = at(x);
    let mut best = cost(pairs, &now, x, hold);
    for _ in 0..5 {
        let nudged: Vec<Vec<Vec<[f64; 3]>>> = (0..5)
            .into_par_iter()
            .map(|i| {
                let mut there = x;
                there[i] += REACH[i].1;
                at(there)
            })
            .collect();
        let (mut m, mut v) = ([[0.0; 5]; 5], [0.0; 5]);
        for i in 0..5 {
            let k = 2.0 * hold / (REACH[i].0 * REACH[i].0);
            m[i][i] = k;
            v[i] = -k * x[i];
        }
        for (n, pair) in pairs.iter().enumerate() {
            for (j, want) in pair.want.iter().enumerate() {
                let off = apart(now[n][j], *want);
                // (each point counts by its difference, not the square of it, so a few that no
                // slider can mend do not steer the rest)
                let weight = 1.0 / (off.iter().map(|v| v * v).sum::<f64>().sqrt().max(1.5) * pair.want.len() as f64);
                let slope: [[f64; 3]; 5] = std::array::from_fn(|i| {
                    let moved = apart(nudged[i][n][j], *want);
                    std::array::from_fn(|c| (moved[c] - off[c]) / REACH[i].1)
                });
                for a in 0..5 {
                    for b in 0..5 {
                        m[a][b] += weight * (0..3).map(|c| slope[a][c] * slope[b][c]).sum::<f64>();
                    }
                    v[a] -= weight * (0..3).map(|c| slope[a][c] * off[c]).sum::<f64>();
                }
            }
        }
        let Some(step) = solve_spd(m, v) else { break };
        // the whole step, or a part of it when that overshoots
        let better = [1.0, 0.5, 0.25].into_iter().find_map(|part| {
            let to: [f64; 5] = std::array::from_fn(|i| (x[i] + part * step[i]).clamp(ends[i].0, ends[i].1));
            let prints = at(to);
            let c = cost(pairs, &prints, to, hold);
            (c < best).then_some((to, prints, c))
        });
        let Some((to, prints, c)) = better else { break };
        let gained = best - c;
        (x, now, best) = (to, prints, c);
        if gained < 0.01 * pairs.len() as f64 {
            break;
        }
    }
    std::array::from_fn(|i| if i == 0 { (x[i] * 100.0).round() / 100.0 } else { x[i].round() })
}

/// The solution of `m · x = v` for a symmetric positive definite `m` (elimination needs no pivots).
fn solve_spd(mut m: [[f64; 5]; 5], mut v: [f64; 5]) -> Option<[f64; 5]> {
    for i in 0..5 {
        let row = m[i];
        if !(row[i].is_finite() && row[i] > 1e-12) {
            return None;
        }
        for k in i + 1..5 {
            let f = m[k][i] / row[i];
            for (a, b) in m[k].iter_mut().zip(row) {
                *a -= f * b;
            }
            v[k] -= f * v[i];
        }
    }
    for i in (0..5).rev() {
        let known: f64 = (i + 1..5).map(|j| m[i][j] * v[j]).sum();
        v[i] = (v[i] - known) / m[i][i];
    }
    v.iter().all(|v| v.is_finite()).then_some(v)
}

/// The converted frames among `ids`, printed small.
fn frames(s: &mut Session, ids: &[PhotoId]) -> Result<Vec<Frame>> {
    let mut out = Vec::with_capacity(ids.len());
    for some in ids.chunks(super::negative::AT_ONCE) {
        let mut read = Vec::new();
        for (id, loaded) in s.sources_now(some, SourceLevel::Thumb) {
            let (src, info) = loaded.map_err(|e| bad(COMMAND, e))?;
            let stem = s.catalog.photo(id).map(|p| p.file_name.clone()).unwrap_or_default();
            let stem = Path::new(&stem).file_stem().map(|v| v.to_string_lossy().to_lowercase()).unwrap_or_default();
            read.push((id, stem, src, info, s.develop_of(id).unwrap_or_default()));
        }
        out.par_extend(read.into_par_iter().map(|(id, stem, src, info, d)| {
            let positive = printed(&src, &info, &d);
            let (edges, coarse) = (edges(&positive), edges(&sized(&positive, COARSE)));
            Frame { id, stem, src, info, d, positive, edges, coarse }
        }));
    }
    Ok(out)
}

/// The frame `r` shows. One whose file name is part of the reference's is tried first
/// (`DSC_0012 print.jpg` for `DSC_0012.NEF`); the picture still has to be the same.
fn find<'a>(frames: &'a [Frame], r: &Reference) -> Option<(&'a Frame, Place)> {
    let name = Path::new(&r.path).file_stem().map(|v| v.to_string_lossy().to_lowercase()).unwrap_or_default();
    let best = |of: Vec<&'a Frame>| {
        let places: Vec<_> = of.into_par_iter().filter_map(|f| Some((f, r.place(f)?))).collect();
        places.into_iter().max_by(|a, b| a.1.alike.total_cmp(&b.1.alike)).filter(|(_, p)| p.alike >= ALIKE)
    };
    best(frames.iter().filter(|f| !f.stem.is_empty() && name.contains(&f.stem)).collect()).or_else(|| best(frames.iter().collect()))
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let c = COMMAND;
    let paths: Vec<&str> = p
        .get("paths")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().map(Value::as_str).collect())
        .ok_or_else(|| bad(c, "`paths` must be a list of picture files"))?;
    if paths.is_empty() || paths.len() > MOST {
        return Err(bad(c, format!("give 1 to {MOST} reference pictures")));
    }
    let ids: Vec<PhotoId> = s
        .targets(p)
        .map_err(|e| bad(c, e.to_string()))?
        .into_iter()
        .filter(|id| s.develop_of(*id).is_some_and(|d| lightcraft_pipeline::negative::enabled(&d)))
        .collect();
    if ids.is_empty() {
        return Err(bad(c, "convert the roll first: none of the photos is a converted negative"));
    }
    let frames = frames(s, &ids)?;
    let (mut pairs, mut report) = (Vec::new(), Vec::new());
    for path in paths {
        let found = Reference::read(path).and_then(|r| {
            let (frame, place) = find(&frames, &r).ok_or("it shows none of the frames")?;
            if pairs.iter().any(|(_, q): &(usize, Pair)| q.frame.id == frame.id) {
                return Err("another reference shows the same frame".to_string());
            }
            let pair = Pair::new(frame, &r, place).ok_or("too little of the frame to compare")?;
            Ok((pair, place.alike))
        });
        match found {
            Ok((pair, alike)) => {
                report.push(json!({"path": path, "id": pair.frame.id.0, "match": alike}));
                pairs.push((report.len() - 1, pair));
            }
            Err(e) => report.push(json!({"path": path, "skipped": e})),
        }
    }
    if pairs.is_empty() {
        let why = report.iter().filter_map(|r| Some(format!("{}: {}", r["path"].as_str()?, r["skipped"].as_str()?))).collect::<Vec<_>>();
        return Err(bad(c, format!("no reference could be used ({})", why.join("; "))));
    }
    let (at, pairs): (Vec<usize>, Vec<Pair>) = pairs.into_iter().unzip();
    // what each reference asks for by itself
    let own: Vec<[f64; 5]> = pairs.iter().map(|pair| solve(std::slice::from_ref(pair), HOLD)).collect();
    // what they pass on to the frames without one
    let shared = solve(&pairs, if pairs.len() == 1 { HOLD_ONE } else { HOLD });
    let x: [f64; 5] = std::array::from_fn(|i| {
        let agreed = || agreed(&own.iter().map(|v| v[i]).collect::<Vec<_>>(), REACH[i].0);
        match i {
            0 => (shared[0] * agreed() * 100.0).round() / 100.0,
            1 => (shared[1] * agreed()).round(),
            2 => shared[2],
            _ => (shared[i] * SHARED_COLOUR).round(),
        }
    });
    let named =
        |x: [f64; 5]| -> serde_json::Map<String, Value> { STOCK_SLIDERS.iter().zip(x).map(|((name, _), v)| (name.to_string(), json!(v))).collect() };
    // (a frame with a picture of its own is printed like that picture, not like the average of all)
    let mut shown = Vec::with_capacity(pairs.len());
    let before = |d: &DevelopSettings| STOCK_SLIDERS.map(|(_, id)| controls::get(d, id).unwrap_or(0.0));
    for ((i, pair), to) in at.into_iter().zip(&pairs).zip(own) {
        report[i]["before"] = json!(pair.difference(&pair.prints(before(&pair.frame.d))));
        report[i]["after"] = json!(pair.difference(&pair.prints(to)));
        report[i]["values"] = Value::Object(named(to));
        shown.push((pair.frame.id, to));
    }
    let ops: Vec<Op> = frames
        .iter()
        .filter_map(|f| {
            let to = shown.iter().find(|(id, _)| *id == f.id).map_or(x, |(_, to)| *to);
            s.develop_op(f.id, with(&f.d, to), LABEL)
        })
        .collect();
    let changed = ops.len();
    if changed > 0 {
        s.commit(LABEL, Op::Batch { ops })?;
    }
    Ok(json!({"changed": changed, "values": named(x), "references": report}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "develop.negativeReferences",
        "Set Sliders from References",
        [],
        None,
        "{paths: 1..10 picture files (finished pictures of frames on the roll, such as a lab's scans; two or three are a good number), ids?: photo ids (default the selection)} — set a converted roll's Exposure, Contrast, Saturation, Temp and Tint from reference pictures: each reference is found among the converted negatives of `ids` by its shapes (it may be cropped or turned), and set to what brings it closest to its own reference; every other frame gets what the references share: of the five values that bring all the referenced frames closest, Saturation, half of Temp and Tint, and Exposure and Contrast as far as the references agree on them, held toward 0 since a few frames show a roll only roughly; what the sliders were set to before does not count; nothing but the sliders changes; one undo step → {changed, values: {exposure, contrast, saturation, temp, tint}, references: [{path, id, match, values, before, after} or {path, skipped}]} (`values` on top: the other frames' sliders, in a reference: that frame's own; `match`: how alike the shapes are, 1 at best; `before`, `after`: the mean CIEDE2000 colour difference to the reference; `skipped`: why a reference was left out); an error, and no change, when no reference shows one of the frames",
        has_selection,
        run
    )]
}
