//! Convert Negative: switch the active photo's conversion on or off, measure the scan, choose the
//! film preset and the advanced choices, and pick the film base or a gray point from the scan. The
//! sliders are develop controls (`negative.*`, set with `develop.set`).

use lightcraft_catalog::Op;
use lightcraft_develop::{DevelopSettings, Negative};
use std::sync::Arc;

use lightcraft_pipeline::SourceInfo;
use lightcraft_pipeline::negative::film::{AutoBalance, ClipMethod, Look, Preset, Samples, Tone, WbPreset, print::Surface, roll};
use lightcraft_raster::Rgb32f;
use serde_json::{Value, json};

use super::{CommandSpec, always, bad, cmd, f64_req, has_active, has_selection, str_param};
use crate::{Result, Session, media::SourceLevel};

/// What is wrong with the film base picked for `n`, if anything, for the user to read (an English
/// key for the panel's translation).
pub fn base_warning(n: &Negative) -> Option<&'static str> {
    lightcraft_pipeline::negative::picked_too_dense(n)
        .then_some("The film base was picked on a spot darker than clear film, so the picture prints too dark. Pick the clear film border instead.")
}

/// The photo's conversion as the panel and the control channel see it.
fn state(n: &Negative, c: &str) -> Result<Value> {
    let mut v = serde_json::to_value(n).map_err(|e| bad(c, format!("the conversion could not be described: {e}")))?;
    if let Some(o) = v.as_object_mut() {
        o.insert("presetName".into(), json!(lightcraft_pipeline::negative::preset_of(n).name));
        // where the film base, which sets the conversion's white, comes from
        if let Some(m) = &n.measured {
            o.insert("measuredBase".into(), json!(if m.base_from_border { "border" } else { "image" }));
        }
        let from = if n.advanced && n.base.is_some() {
            "picked"
        } else {
            match &n.measured {
                Some(m) if m.base_from_border => "border",
                Some(_) => "image",
                None => "none",
            }
        };
        o.insert("baseFrom".into(), json!(from));
        if let Some(w) = base_warning(n) {
            o.insert("baseWarning".into(), json!(w));
        }
    }
    Ok(v)
}

/// A choice parameter: `None` when absent, `Some("")` for the preset's own, else a name `known`
/// accepts.
fn choice(p: &Value, key: &str, c: &str, known: impl Fn(&str) -> bool) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() || known(s) => Ok(Some(s.clone())),
        Some(v) => Err(bad(c, format!("unknown `{key}` {v}"))),
    }
}

/// A boolean parameter: `None` when absent, an error when present and not a boolean.
fn flag(p: &Value, key: &str, c: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(v) => Err(bad(c, format!("`{key}` must be true or false, not {v}"))),
    }
}

/// The scan the measurement and the pickers read: the preview-size source, so a picked colour and
/// the measurement it sits next to come from the same pixels.
pub(crate) const SCAN: SourceLevel = SourceLevel::Preview;

/// Scans of a roll read and measured at once: a decoder keeps only part of a machine busy, and each
/// one running holds a whole raw file in memory.
pub(crate) const AT_ONCE: usize = 4;

/// `smp` without the spare room its lists grew into, to be kept.
fn compact(mut smp: Samples) -> Samples {
    smp.inner.shrink_to_fit();
    smp.layout.shrink_to_fit();
    smp
}

/// What Match reads of one frame's scan.
#[derive(Default)]
struct Matched {
    file: Option<String>,
    picked: Option<Arc<Rgb32f>>,
    /// For a frame measured again: its samples and the scan space they are in.
    samples: Option<Result<Arc<Samples>>>,
    space: Space,
}

/// [`overall`] of photo `id` as `d` frames it, from what was kept of its scan or from the scan.
fn picked_of(s: &mut Session, id: crate::PhotoId, d: &DevelopSettings, c: &str) -> Result<Arc<Rgb32f>> {
    let (file, key) = (scan_file(s, id), picked_key(d, d.negative.border));
    if let Some(p) = file.as_deref().and_then(|f| s.media.kept_picked(id, f, &key)) {
        return Ok(p);
    }
    let (src, info) = scans(s, &[id], c)?.pop().ok_or_else(|| bad(c, "the scan could not be read"))?;
    let picked = Arc::new(overall(&src, d));
    if let Some(f) = &file {
        s.media.keep_info(id, f, &info);
        s.media.keep_picked(id, f, key, picked.clone());
    }
    Ok(picked)
}

/// The crop's box of photo `id`'s oriented scan (straightening left aside): what is measured.
fn framed(src: &lightcraft_raster::Rgb32f, d: &DevelopSettings) -> lightcraft_raster::Rgb32f {
    let o = src.oriented(d.orientation);
    let r = d.crop.geometry.rect;
    let (w, h) = (o.width as f64, o.height as f64);
    let at = |v: f64, n: f64| if v.is_finite() { (v.clamp(0.0, 1.0) * n).round() as usize } else { 0 };
    let (x0, y0, x1, y1) = (at(r.x0, w), at(r.y0, h), at(r.x1, w), at(r.y1, h));
    if x1 > x0 && y1 > y0 { o.crop(x0, y0, x1 - x0, y1 - y0) } else { o }
}

/// Whether `d` crops the scan, but keeps more than half of each side.
fn recomposes(d: &DevelopSettings) -> bool {
    let r = d.crop.geometry.rect;
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    w > 0.5 && h > 0.5 && (w < 1.0 || h < 1.0)
}

/// The scan space photo `id` converts in ([`lightcraft_develop::Negative::scan_space`]): the
/// camera's own channels for a raw file with a colour matrix. Read after its source is loaded.
fn scan_space(s: &Session, id: crate::PhotoId) -> Option<[[f64; 3]; 3]> {
    lightcraft_pipeline::negative::scan_space_of(&s.source_info(id))
}

/// A scan space ([`lightcraft_develop::Negative::scan_space`]).
type Space = Option<[[f64; 3]; 3]>;

/// The measurement samples of photo `id` inside its crop, with the options `n` stores, and the
/// scan space they are in.
fn samples(s: &mut Session, id: crate::PhotoId, n: &Negative, c: &str) -> Result<(lightcraft_pipeline::negative::film::Samples, Space)> {
    let src = s.source_now(id, SCAN).map_err(|e| bad(c, e))?;
    let space = scan_space(s, id);
    let d = s.develop_of(id).unwrap_or_default();
    Ok((samples_of(&src, &d, n, space, c)?, space))
}

fn samples_of(
    src: &lightcraft_raster::Rgb32f,
    d: &DevelopSettings,
    n: &Negative,
    space: Space,
    c: &str,
) -> Result<lightcraft_pipeline::negative::film::Samples> {
    let o = lightcraft_pipeline::negative::measure_options(n);
    let read = |img: &lightcraft_raster::Rgb32f| lightcraft_pipeline::negative::samples_in(img, &o, space);
    // Where the uncropped scan shows the film's own edge, it frames the picture already and a crop
    // is composition: measuring only what it leaves would move the colours of what stays. A crop
    // to half a side or less may pick one frame of a strip, so it is measured alone.
    if recomposes(d)
        && let Ok(whole) = read(&src.oriented(d.orientation))
        && whole.ring_base.is_some()
    {
        return Ok(whole);
    }
    let frame = framed(src, d);
    let mut smp = read(&frame).map_err(|e| bad(c, e))?;
    // The film edge sets the colour (the film base is what the conversion takes as white). A crop
    // that leaves the edge out still converts against it: the edge is looked for in the whole scan.
    if smp.ring_base.is_none() && o.base_from_border {
        let whole = src.oriented(d.orientation);
        if (whole.width, whole.height) != (frame.width, frame.height) {
            smp.ring_base = read(&whole).ok().and_then(|w| w.ring_base);
        }
    }
    Ok(smp)
}

/// The preview-size scan of each of `ids` with its decoder's facts, a few decoded at once.
fn scans(s: &mut Session, ids: &[crate::PhotoId], c: &str) -> Result<Vec<(Arc<Rgb32f>, SourceInfo)>> {
    let mut out = Vec::with_capacity(ids.len());
    for some in ids.chunks(AT_ONCE) {
        for (_, loaded) in s.sources_now(some, SCAN) {
            out.push(loaded.map_err(|e| bad(c, e))?);
        }
    }
    Ok(out)
}

/// [`crate::media::MediaCache::scan_file`] of photo `id`.
fn scan_file(s: &mut Session, id: crate::PhotoId) -> Option<String> {
    let photo = s.catalog.photo(id)?.clone();
    s.media.scan_file(&photo)
}

/// What of the settings the samples of a scan are read with ([`samples_of`]).
fn samples_key(d: &DevelopSettings, n: &Negative, space: Space) -> String {
    format!("{:?}|{:?}|{:?}|{space:?}", d.crop, d.orientation, lightcraft_pipeline::negative::measure_options(n))
}

/// What of the settings [`overall`] reads.
fn picked_key(d: &DevelopSettings, border: f64) -> String {
    format!("{:?}|{:?}|{}", d.crop, d.orientation, border.to_bits())
}

/// `partial` (another photo's settings: a paste, a sync) on `d`. A frame that is measured already
/// keeps its own measurement when both were measured with the same options: the film base and
/// levels say how this scan was exposed, and another frame's would print it lighter or darker.
/// Picked colours that come along are read in the frame's own scan space.
pub(crate) fn pasted(d: &DevelopSettings, partial: &Value) -> DevelopSettings {
    keeping_measurement(d, lightcraft_develop::apply_partial(d, partial, 1.0))
}

/// `out`, another photo's settings applied to `d`, with `d`'s own measurement ([`pasted`]).
pub(crate) fn keeping_measurement(d: &DevelopSettings, mut out: DevelopSettings) -> DevelopSettings {
    use lightcraft_pipeline::negative::{measure_options, recoloured};
    let (own, n) = (&d.negative, &mut out.negative);
    if own.measured.is_none() || n.measured.is_none() || n.measured == own.measured || measure_options(own) != measure_options(n) {
        return out;
    }
    if n.scan_space != own.scan_space {
        for c in [&mut n.base, &mut n.gray, &mut n.gray2] {
            *c = c.map(|c| recoloured(c, n.scan_space, own.scan_space));
        }
    }
    n.measured = own.measured;
    n.scan_space = own.scan_space;
    n.roll.clone_from(&own.roll);
    out
}

/// A scan's first conversion: the detail defaults a raw file starts with are meant for a digital
/// capture. On a negative the film's grain is the texture, so it gets less sharpening and less colour
/// noise reduction (which smooths the grain's colour away). CineStill 800 stock is grainier, so it is
/// sharpened less and keeps a little colour smoothing. Settings the user changed stay. Whether it
/// changed anything.
fn film_detail(d: &mut DevelopSettings, n: &Negative) -> bool {
    let (sharpen, colour) = if lightcraft_pipeline::negative::preset_of(n).name == "CineStill 800" { (15.0, 10.0) } else { (30.0, 0.0) };
    let raw = DevelopSettings::for_raw(0.0, 0.0).detail;
    let t = &mut d.detail;
    let mut changed = false;
    let sharpening_untouched = t.sharpen_amount == raw.sharpen_amount
        && t.sharpen_radius == raw.sharpen_radius
        && t.sharpen_detail == raw.sharpen_detail
        && t.sharpen_masking == raw.sharpen_masking;
    if sharpening_untouched && t.sharpen_amount > 0.0 {
        t.sharpen_amount = sharpen;
        changed = true;
    }
    let colour_untouched = t.nr_color == raw.nr_color && t.nr_color_detail == raw.nr_color_detail && t.nr_color_smoothness == raw.nr_color_smoothness;
    if colour_untouched && t.nr_color > 0.0 {
        t.nr_color = colour;
        changed = true;
    }
    changed
}

/// Measures one scan alone with the options `n` stores.
fn measure_one(samples: &lightcraft_pipeline::negative::film::Samples, n: &Negative, c: &str) -> Result<lightcraft_develop::NegativeMeasurement> {
    let o = lightcraft_pipeline::negative::measure_options(n);
    let m = lightcraft_pipeline::negative::film::measure::measure_samples(samples, None, &o).map_err(|e| bad(c, e))?;
    Ok(lightcraft_pipeline::negative::stored(&m))
}

/// The pixels of photo `src` inside the crop and border buffer `d` leaves, thinned to about
/// 250 000: what [`mean_of`] reads. Each pixel converts on its own, so only these need converting.
fn overall(src: &lightcraft_raster::Rgb32f, d: &DevelopSettings) -> lightcraft_raster::Rgb32f {
    let img = framed(src, d);
    let (w, h) = (img.width, img.height);
    let b = (d.negative.border / 100.0).clamp(0.0, 0.45);
    let (bx, by) = ((w as f64 * b) as usize, (h as f64 * b) as usize);
    let step = ((w * h) / 250_000).max(1).isqrt().max(1);
    let mut picked = lightcraft_raster::Rgb32f::new(0, 0);
    for y in (by..h.saturating_sub(by)).step_by(step) {
        picked.data.extend((bx..w.saturating_sub(bx)).step_by(step).filter_map(|x| img.data.get(y * w + x)));
        picked.height += 1;
    }
    picked.width = picked.data.len() / picked.height.max(1);
    picked.data.shrink_to_fit();
    picked
}

/// The geometric mean of each channel of `picked` ([`overall`]) converted with `d`: what a frame
/// looks like overall, for matching another to it.
fn mean_of(picked: &lightcraft_raster::Rgb32f, d: &DevelopSettings) -> Option<[f64; 3]> {
    let mut img = picked.clone();
    lightcraft_pipeline::negative::apply(&mut img, d);
    let (n, mut sum) = (img.data.len() as f64, [0f64; 3]);
    for p in &img.data {
        for ch in 0..3 {
            sum[ch] += (p[ch] as f64).max(1e-4).ln();
        }
    }
    (n > 0.0).then(|| sum.map(|v| (v / n).exp()))
}

/// [`mean_of`] photo `src` as `d` converts it.
#[cfg(test)]
pub(crate) fn converted_mean(src: &lightcraft_raster::Rgb32f, d: &DevelopSettings) -> Option<[f64; 3]> {
    mean_of(&overall(src, d), d)
}

/// A frame within this many stops of the reference in every channel counts as matched.
const MATCHED: f64 = 0.05;
/// The furthest Match moves Temp and Tint from the active frame's. Frames of one scene need less;
/// a frame that needs more shows other things, and making its average colour equal tints it.
const MATCH_LEAN: f64 = 15.0;

/// Exposure, Temp and Tint moved until `picked` ([`overall`]) converted with `d` has the overall
/// colour `want`: the settings that come closest, and the largest channel's remaining difference
/// in stops. How the picture answers each slider is measured on the frame, since the tone (a
/// paper print above all) makes the answer steeper than the slider's own gain. `None` when there
/// is nothing to measure.
fn solve_match(picked: &lightcraft_raster::Rgb32f, d: &DevelopSettings, want: [f64; 3]) -> Option<(DevelopSettings, f64)> {
    let start = [d.negative.exposure, d.negative.temp, d.negative.tint];
    let with = |x: [f64; 3]| {
        let mut d = d.clone();
        (d.negative.exposure, d.negative.temp, d.negative.tint) = (x[0], x[1], x[2]);
        d
    };
    // each channel's difference in stops
    let off = |x: [f64; 3]| mean_of(picked, &with(x)).map(|now| [0, 1, 2].map(|ch| (now[ch] / want[ch].max(1e-6)).log2()));
    let size = |e: [f64; 3]| e.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let mono = lightcraft_pipeline::negative::params(&d.negative).0.monochrome;
    const NUDGE: [f64; 3] = [0.1, 2.0, 2.0];
    const ENDS: [f64; 3] = [5.0, 50.0, 50.0];
    let (mut x, mut e) = (start, off(start)?);
    for _ in 0..8 {
        if size(e) < MATCHED / 4.0 {
            break;
        }
        let mut slopes = [[0.0; 3]; 3];
        for (i, nudge) in NUDGE.into_iter().enumerate() {
            // away from the slider's end, so the nudge is a real one
            let nudge = if x[i] > 0.0 { -nudge } else { nudge };
            let mut there = x;
            there[i] += nudge;
            let moved = off(there)?;
            for ch in 0..3 {
                slopes[ch][i] = (moved[ch] - e[ch]) / nudge;
            }
        }
        let step = if mono {
            // Temp and Tint cannot colour a monochrome positive: Exposure alone, by least squares
            let (over, under) = (0..3).fold((0.0, 0.0), |(o, u), ch| (o - e[ch] * slopes[ch][0], u + slopes[ch][0] * slopes[ch][0]));
            (under > 1e-12).then(|| [over / under, 0.0, 0.0])
        } else {
            solve3(slopes, e.map(|v| -v))
        };
        let Some(step) = step else { break };
        // the whole step, or a part of it when that overshoots
        let better = [1.0, 0.5, 0.25, 0.125].into_iter().find_map(|part| {
            let to = [0, 1, 2].map(|i| (x[i] + part * step[i]).clamp(-ENDS[i], ENDS[i]));
            off(to).filter(|after| size(*after) < size(e)).map(|after| (to, after))
        });
        let Some(next) = better else { break };
        (x, e) = next;
    }
    Some((with(x), size(e)))
}

/// The solution of the 3 × 3 system `m · x = v` (Cramer's rule); `None` when it has no single one.
fn solve3(m: [[f64; 3]; 3], v: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let whole = det(m);
    let x = [0, 1, 2].map(|i| {
        let mut with = m;
        for (row, v) in with.iter_mut().zip(v) {
            row[i] = v;
        }
        det(with) / whole
    });
    (whole.abs() > 1e-12 && x.iter().all(|v| v.is_finite())).then_some(x)
}

/// `develop.negativeMeasureBlur` in parts, so the app can read and measure the full-size scan on a
/// worker thread: [`Self::prepare`] and [`Self::apply`] use the session, the rest does not.
pub struct BlurMeasure {
    id: crate::PhotoId,
    amount: Option<f64>,
    settings: std::sync::Arc<DevelopSettings>,
    /// The original scan's longer side (0: not known).
    native: usize,
    /// The full-size scan, not read yet.
    pub source: crate::media::SourceRef,
}

impl BlurMeasure {
    const COMMAND: &str = "develop.negativeMeasureBlur";

    pub fn prepare(s: &mut Session, p: &Value) -> Result<Self> {
        let c = Self::COMMAND;
        let id = s.active().ok_or_else(|| bad(c, "no active photo"))?;
        let photo = s.catalog.photo(id).ok_or_else(|| bad(c, "no such photo"))?.clone();
        Ok(Self {
            id,
            amount: number(p, "amount", 0.0, 100.0, c)?,
            settings: s.develop_of(id).unwrap_or_default(),
            native: photo.width.max(photo.height) as usize,
            source: s.media.source_ref(&photo, SourceLevel::Full),
        })
    }

    /// The blur of the scan `src`, in pixels of the original.
    pub fn radius(&self, src: &lightcraft_raster::Rgb32f) -> Result<f64> {
        // the source may be smaller than the original (a reduced raw): measure in its pixels, store in the original's
        let per_px = if self.native > 0 { self.native as f64 / src.width.max(src.height).max(1) as f64 } else { 1.0 };
        let radius = lightcraft_pipeline::deblur::estimate(&framed(src, &self.settings))
            .ok_or_else(|| bad(Self::COMMAND, "the scan has too few sharp edges to measure its blur; set Deblur Radius by hand"))?;
        Ok((radius as f64 * per_px).clamp(0.3, 3.0))
    }

    /// Sets the measured photo's Deblur Radius, over whatever else was edited meanwhile.
    pub fn apply(&self, s: &mut Session, radius: f64) -> Result<Value> {
        let mut d = (*s.develop_of(self.id).ok_or_else(|| bad(Self::COMMAND, "no such photo"))?).clone();
        let n = &mut d.negative;
        n.deblur_radius = (radius * 100.0).round() / 100.0;
        n.deblur = self.amount.unwrap_or(if n.deblur > 0.0 { n.deblur } else { 100.0 });
        let out = json!({"radius": n.deblur_radius, "amount": n.deblur});
        s.set_develop(self.id, d, "Measure Scan Blur")?;
        Ok(out)
    }
}

/// A number parameter inside `lo..=hi`: `None` when absent.
fn number(p: &Value, key: &str, lo: f64, hi: f64, c: &str) -> Result<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (lo..=hi).contains(&x) => Ok(Some(x)),
            _ => Err(bad(c, format!("`{key}` must be a number from {lo} to {hi}"))),
        },
    }
}

/// The group film stocks are saved in: user presets that store only the conversion's print
/// sliders ([`STOCK_SLIDERS`]) and colour curves ([`stock_curves`]), one per name, for `stock` on Convert Negative and Convert Roll.
pub const FILM_STOCKS: &str = "Film Stocks";

/// The print sliders a film stock stores: the `develop.negative` parameter and the control.
pub const STOCK_SLIDERS: [(&str, &str); 5] = [
    ("exposure", "negative.exposure"),
    ("contrast", "negative.contrast"),
    ("saturation", "negative.saturation"),
    ("temp", "negative.temp"),
    ("tint", "negative.tint"),
];

/// A film stock's stored values of [`STOCK_SLIDERS`], in that order, each kept in its slider's
/// range (a preset file may hold anything); `None` for one it does not store.
fn stock_values(p: &lightcraft_develop::Preset) -> [Option<f64>; 5] {
    STOCK_SLIDERS.map(|(_, id)| {
        let (section, field) = id.split_once('.')?;
        let v = p.settings.get(section)?.get(field)?.as_f64()?;
        lightcraft_develop::controls::find(id).map(|spec| spec.clamp(v))
    })
}

/// The red, green and blue point curves a film stock stores beside its sliders, as a partial of the
/// settings: what a film does unevenly from shadow to highlight (a print pink in the whites and green
/// in the blacks), which no one Temp and Tint takes out. The master curve is the picture's own.
fn stock_curves(curve: &lightcraft_develop::ToneCurve) -> Value {
    json!({"red": curve.red, "green": curve.green, "blue": curve.blue})
}

/// The stored [`stock_curves`]; `None` for a stock saved without them.
fn stored_curves(p: &lightcraft_develop::Preset) -> Option<Value> {
    p.settings.get("curve").filter(|c| c.is_object()).map(|c| {
        let one = |k: &str| c.get(k).filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([]));
        json!({"red": one("red"), "green": one("green"), "blue": one("blue")})
    })
}

/// The saved film stock of this id or name, the id first: a name may be shared.
fn find_stock<'a>(s: &'a Session, name: &str, c: &str) -> Result<&'a lightcraft_develop::Preset> {
    let stocks = || s.presets.iter().filter(|q| q.group == FILM_STOCKS);
    stocks()
        .find(|q| q.id == name)
        .or_else(|| stocks().find(|q| q.name == name))
        .ok_or_else(|| bad(c, format!("unknown film stock `{name}` (negative.stocks lists the saved ones)")))
}

/// Whether a photo with the settings `d` has the film stock `p`: every slider and colour curve the
/// stock stores.
pub fn has_stock(d: &DevelopSettings, p: &lightcraft_develop::Preset) -> bool {
    let sliders = STOCK_SLIDERS
        .iter()
        .zip(stock_values(p))
        .all(|((_, id), stored)| stored.is_none_or(|s| lightcraft_develop::controls::get(d, id).is_some_and(|v| (s - v).abs() < 1e-6)));
    sliders
        && stored_curves(p).is_none_or(|c| {
            let Ok(stored) = serde_json::from_value::<lightcraft_develop::ToneCurve>(c) else { return false };
            (&stored.red, &stored.green, &stored.blue) == (&d.curve.red, &d.curve.green, &d.curve.blue)
        })
}

/// A film stock as `negative.stocks` and `negative.saveStock` describe it.
fn stock_json(p: &lightcraft_develop::Preset) -> Value {
    let values: serde_json::Map<String, Value> =
        STOCK_SLIDERS.iter().zip(stock_values(p)).filter_map(|((key, _), v)| Some((key.to_string(), json!(v?)))).collect();
    let mut out = json!({"id": p.id, "name": p.name, "values": values});
    if let Some(curves) = stored_curves(p) {
        out["curves"] = curves;
    }
    out
}

/// The measurement and conversion choices a call names, checked before anything changes.
#[derive(Default)]
struct Choices {
    preset: Option<&'static str>,
    tone: Option<String>,
    look: Option<String>,
    paper: Option<String>,
    wb: Option<String>,
    auto_balance: Option<String>,
    clip_method: Option<String>,
    /// `Some(None)`: back to the preset's.
    presat: Option<Option<f64>>,
    border: Option<f64>,
    white_clip: Option<f64>,
    black_clip: Option<f64>,
    base_from_border: Option<bool>,
    advanced: Option<bool>,
    /// The Exposure and Saturation sliders: on a roll, one print exposure and one colourfulness for
    /// every frame, the way a lab prints a roll a little lighter or richer as the photographer asks.
    exposure: Option<f64>,
    saturation: Option<f64>,
    contrast: Option<f64>,
    temp: Option<f64>,
    tint: Option<f64>,
    /// A film stock's colour curves ([`stock_curves`]).
    curves: Option<Value>,
}

impl Choices {
    fn read(p: &Value, c: &str) -> Result<Self> {
        let preset = match str_param(p, "preset") {
            Some(name) => Some(Preset::parse(name).ok_or_else(|| bad(c, format!("unknown film preset `{name}`")))?.name),
            None if p.get("preset").is_some_and(|v| !v.is_null()) => return Err(bad(c, "`preset` must be a name")),
            None => None,
        };
        let presat = match p.get("presat") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(_) => Some(number(p, "presat", 1.0, 5.0, c)?),
        };
        Ok(Self {
            preset,
            tone: choice(p, "tone", c, |n| Tone::parse(n).is_some())?,
            look: choice(p, "look", c, |n| Look::parse(n).is_some())?,
            paper: choice(p, "paper", c, |n| Surface::parse(n).is_some())?,
            wb: choice(p, "wb", c, |n| WbPreset::parse(n).is_some())?,
            auto_balance: choice(p, "autoBalance", c, |n| AutoBalance::parse(n).is_some())?,
            clip_method: choice(p, "clipMethod", c, |n| ClipMethod::parse(n).is_some())?,
            presat,
            border: number(p, "border", 0.0, 45.0, c)?,
            white_clip: number(p, "whiteClip", 0.0, 5.0, c)?,
            black_clip: number(p, "blackClip", 0.0, 5.0, c)?,
            base_from_border: flag(p, "baseFromBorder", c)?,
            advanced: flag(p, "advanced", c)?,
            exposure: number(p, "exposure", -5.0, 5.0, c)?,
            saturation: number(p, "saturation", -50.0, 50.0, c)?,
            contrast: number(p, "contrast", -50.0, 50.0, c)?,
            temp: number(p, "temp", -50.0, 50.0, c)?,
            tint: number(p, "tint", -50.0, 50.0, c)?,
            curves: None,
        })
    }

    /// With `stock` (a film stock's id or name, the id first: a name may be shared): its stored print
    /// sliders, for each slider the call does not set itself, and its colour curves. An unknown name
    /// is an error.
    fn with_stock(mut self, s: &Session, p: &Value, c: &str) -> Result<Self> {
        let name = match p.get("stock") {
            None | Some(Value::Null) => return Ok(self),
            Some(Value::String(n)) if !n.trim().is_empty() => n.trim(),
            Some(_) => return Err(bad(c, "`stock` must be a film stock's name")),
        };
        let stock = find_stock(s, name, c)?;
        let [exposure, contrast, saturation, temp, tint] = stock_values(stock);
        self.exposure = self.exposure.or(exposure);
        self.contrast = self.contrast.or(contrast);
        self.saturation = self.saturation.or(saturation);
        self.temp = self.temp.or(temp);
        self.tint = self.tint.or(tint);
        self.curves = stored_curves(stock);
        Ok(self)
    }

    /// Whether these change what the measurement reads, so it is taken again.
    fn remeasures(&self, n: &Negative) -> bool {
        // a measurement from before the per-frame tone lacks the frame's own numbers
        let unfitted = self.tone.as_deref() == Some("per_frame") && n.measured.is_some_and(|m| m.frame.is_none()) && n.roll != "roll_fixed";
        unfitted
            || self.clip_method.as_ref().is_some_and(|v| *v != n.clip_method)
            || self.border.is_some_and(|v| v != n.border)
            || self.white_clip.is_some_and(|v| v != n.white_clip)
            || self.black_clip.is_some_and(|v| v != n.black_clip)
            || self.base_from_border.is_some_and(|v| v != n.base_from_border)
            || self.auto_balance.as_ref().is_some_and(|v| {
                // the grey line is fitted when measuring, the other balances are chosen after
                let line = |name: &str| AutoBalance::parse(name) == Some(AutoBalance::GreyLine);
                line(v) != line(&n.auto_balance)
            })
    }

    /// The stock's colour curves on a converted frame. A stock saved without curves leaves them.
    fn apply_curves(&self, d: &mut DevelopSettings, c: &str) -> Result<()> {
        if let Some(curves) = &self.curves {
            *d = d.merged(&json!({"curve": curves})).map_err(|e| bad(c, format!("the film stock's curves cannot be read: {e}")))?;
        }
        Ok(())
    }

    fn apply(&self, n: &mut Negative) {
        if let Some(a) = self.advanced {
            n.advanced = a;
        }
        if let Some(name) = self.preset {
            n.preset = name.to_string();
        }
        let set = |field: &mut String, v: &Option<String>| {
            if let Some(v) = v {
                field.clone_from(v);
            }
        };
        set(&mut n.tone, &self.tone);
        set(&mut n.look, &self.look);
        set(&mut n.paper, &self.paper);
        set(&mut n.wb, &self.wb);
        set(&mut n.auto_balance, &self.auto_balance);
        set(&mut n.clip_method, &self.clip_method);
        if let Some(v) = self.presat {
            n.presat = v;
        }
        for (field, v) in [
            (&mut n.border, self.border),
            (&mut n.white_clip, self.white_clip),
            (&mut n.black_clip, self.black_clip),
            (&mut n.exposure, self.exposure),
            (&mut n.saturation, self.saturation),
            (&mut n.contrast, self.contrast),
            (&mut n.temp, self.temp),
            (&mut n.tint, self.tint),
        ] {
            if let Some(v) = v {
                *field = v;
            }
        }
        if let Some(b) = self.base_from_border {
            n.base_from_border = b;
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "develop.negative",
            "Convert Negative",
            [],
            None,
            "{on?: bool (default true; false changes the other choices and leaves the conversion off), measure?: bool (measure the scan again, also while off), clearBase?: bool, clearGray?: bool (both gray points), advanced?: bool, preset?: film preset name, tone?, look?: names (\"\" = the preset's; tone `per_frame` takes levels, balance, brightness and curve from each frame alone), paper?: glossy|lustre (the paper the `paper` tone prints on: lustre has softer blacks; \"\" = glossy), wb?: name (\"\" = As Shot: presets set none), presat?: 1..5 (null = the preset's), autoBalance?: neutral|warm|cool|average|blend|grey_line|off (grey_line fits a straight grey line in density over the frame, or the roll, and measures again), border?: 0..45 (% of each edge the measurement leaves out, default 15), whiteClip?, blackClip?: 0..5 (% of samples clipped, default 0.3 and 1), clipMethod?: channel|shared (shared keeps the colour balance), baseFromBorder?: bool (take the film base from unexposed film in the border strip when there is some; default true), exposure?: -5..5 (stops: the Exposure slider; on a roll, how light every frame prints), saturation?: -50..50 (the Saturation slider; on a roll, how colourful every frame prints), contrast?, temp?, tint?: -50..50 (the Contrast, Temp and Tint sliders; on a roll, every frame's), stock?: a film stock's name or id (negative.stocks: its saved Exposure, Contrast, Saturation, Temp and Tint and its red, green and blue curves; a slider given in the same call wins; unknown: an error)} — the photo is a film negative, converted to a positive; switching it on measures the scan, and so does changing what the measurement reads (border, clips, clip method) → the conversion; `measuredBase` says where the film base came from (border or image); a scan's first conversion lowers the sharpening and colour noise reduction a raw file starts with so the film's grain shows, saying so in `sharpening`",
            has_active,
            |s, p| {
                let c = "develop.negative";
                let id = s.active().ok_or_else(|| bad(c, "no active photo"))?;
                let choices = Choices::read(p, c)?.with_stock(s, p, c)?;
                let current = s.develop_of(id).unwrap_or_default().negative.clone();
                let on = flag(p, "on", c)?.unwrap_or(true);
                let remeasure = flag(p, "measure", c)?.unwrap_or(false);
                let clear_base = flag(p, "clearBase", c)?.unwrap_or(false);
                let clear_gray = flag(p, "clearGray", c)?.unwrap_or(false);
                // Measured when the conversion goes on without a measurement, when what the
                // measurement reads changes, or on request: with the choices this call makes.
                let mut next = current.clone();
                choices.apply(&mut next);
                let measuring = remeasure || (on && current.measured.is_none()) || (current.measured.is_some() && choices.remeasures(&current));
                let measured = if measuring {
                    let (smp, space) = samples(s, id, &next, c)?;
                    Some((measure_one(&smp, &next, c)?, space))
                } else {
                    None
                };
                // (picking the film border measures too, so a measurement alone is not a conversion)
                let first = on && !current.enabled;
                let mut out = Value::Null;
                super::develop::edit(s, c, "Convert Negative", |d: &mut DevelopSettings| {
                    let grain = first && film_detail(d, &next);
                    if on {
                        choices.apply_curves(d, c)?;
                    }
                    let n = &mut d.negative;
                    n.enabled = on;
                    choices.apply(n);
                    if clear_base {
                        n.base = None;
                    }
                    if clear_gray {
                        n.gray = None;
                        n.gray2 = None;
                    }
                    if let Some((m, space)) = measured {
                        if n.scan_space != space {
                            // picked colours were read in the old space
                            n.base = None;
                            n.gray = None;
                            n.gray2 = None;
                        }
                        n.measured = Some(m);
                        n.scan_space = space;
                        // a frame measured alone is no longer part of a roll's measurement
                        n.roll.clear();
                    }
                    out = state(n, c)?;
                    if measuring {
                        out["border"] = json!(n.border);
                    }
                    if grain {
                        out["sharpening"] = json!("set for film grain");
                    }
                    Ok(())
                })?;
                Ok(out)
            }
        ),
        cmd!(
            "develop.negativeMeasureBlur",
            "Measure Scan Blur",
            [],
            None,
            "{amount?: 0..100 (also sets Scan Deblur; default: leaves it, or 100 when it is off)} — measures the optical blur of the active photo's scan on its sharpest edges, at full size inside its crop, and sets Deblur Radius to it (pixels of the original scan) → {radius, amount}; an error when the scan has too few sharp edges to measure",
            has_active,
            |s, p| {
                let c = "develop.negativeMeasureBlur";
                let job = BlurMeasure::prepare(s, p)?;
                let src = s.source_now(job.id, SourceLevel::Full).map_err(|e| bad(c, e))?;
                let radius = job.radius(&src)?;
                job.apply(s, radius)
            }
        ),
        cmd!(
            "develop.negativeRoll",
            "Convert Roll",
            [],
            None,
            "{ids?: photo ids (default the selection), process?: roll|roll_fixed|frame (default roll: one film base and colour for the roll, each frame's own density range; roll_fixed: one measurement for every frame; frame: each alone; frames whose film bases differ in colour are measured as separate films), advanced?: bool, preset?: film preset name, tone?, look?: names (\"\" = the preset's; tone `per_frame` takes levels, balance, brightness and curve from each frame alone), paper?: glossy|lustre (the paper the `paper` tone prints on: lustre has softer blacks; \"\" = glossy), wb?: name (\"\" = As Shot: presets set none), presat?: 1..5 (null = the preset's), autoBalance?: neutral|warm|cool|average|blend|grey_line|off (grey_line fits a straight grey line in density over the frame, or the roll, and measures again), border?: 0..45 (% of each edge the measurement leaves out, default 15), whiteClip?, blackClip?: 0..5 (% of samples clipped, default 0.3 and 1), clipMethod?: channel|shared (shared keeps the colour balance), baseFromBorder?: bool (take the film base from unexposed film in the border strip when there is some; default true), exposure?: -5..5 (stops: the Exposure slider; on a roll, how light every frame prints), saturation?: -50..50 (the Saturation slider; on a roll, how colourful every frame prints), contrast?, temp?, tint?: -50..50 (the Contrast, Temp and Tint sliders; on a roll, every frame's), stock?: a film stock's name or id (negative.stocks: its saved Exposure, Contrast, Saturation, Temp and Tint and its red, green and blue curves; a slider given in the same call wins; unknown: an error)} — convert the frames of one roll together: the active photo's conversion settings (with these choices) go to every frame, measured as `process` says, in one undo step → {changed, process, frames: [{id, measuredBase, baseFrom, film}], baseWarning?} (baseWarning: the picked film base is not clear film, see develop.negativePick; baseFrom: picked, border or image: a film base picked on the active photo goes to every frame of its film; film: which film of the selection the frame is on, from 0)",
            has_selection,
            |s, p| {
                let c = "develop.negativeRoll";
                let process = match str_param(p, "process") {
                    Some(name) => {
                        roll::Process::parse(name).ok_or_else(|| bad(c, format!("unknown roll process `{name}` (roll, roll_fixed or frame)")))?
                    }
                    None if p.get("process").is_some_and(|v| !v.is_null()) => return Err(bad(c, "`process` must be a name")),
                    None => roll::Process::default(),
                };
                let choices = Choices::read(p, c)?.with_stock(s, p, c)?;
                let ids = s.targets(p).map_err(|e| bad(c, e.to_string()))?;
                if ids.is_empty() {
                    return Err(bad(c, "no photos to convert"));
                }
                // The template: the active photo's conversion if it is one of the frames, else the first's.
                let lead = s.active().filter(|a| ids.contains(a)).unwrap_or(ids[0]);
                let mut template = s.develop_of(lead).unwrap_or_default().negative.clone();
                choices.apply(&mut template);
                template.enabled = true;
                // A film edge picked on the lead frame is the roll's white, as the film and the light
                // are the same: it goes to every frame on the lead's film read as the lead is. Gray
                // points belong to one frame's scene.
                let picked = if template.advanced { template.base.map(|b| (b, template.scan_space)) } else { None };
                template.base = None;
                template.gray = None;
                // the second gray point only means something beside the first
                template.gray2 = None;
                // The frames are measured in the camera's channels under one white balance, the roll's:
                // the camera's automatic balance moves from frame to frame, the film's base does not.
                // A scan read before is not decoded again for what was kept of it.
                let files: Vec<Option<String>> = ids.iter().map(|id| scan_file(s, *id)).collect();
                let mut infos: Vec<Option<SourceInfo>> =
                    ids.iter().zip(&files).map(|(id, f)| f.as_deref().and_then(|f| s.media.kept_info(*id, f))).collect();
                let mut sources: Vec<Option<Arc<Rgb32f>>> = vec![None; ids.len()];
                let unread: Vec<usize> = (0..ids.len()).filter(|i| infos[*i].is_none()).collect();
                let unread_ids: Vec<crate::PhotoId> = unread.iter().map(|i| ids[*i]).collect();
                for (i, (src, info)) in unread.into_iter().zip(scans(s, &unread_ids, c)?) {
                    if let Some(f) = &files[i] {
                        s.media.keep_info(ids[i], f, &info);
                    }
                    sources[i] = Some(src);
                    infos[i] = Some(info);
                }
                let infos: Vec<SourceInfo> = infos.into_iter().map(Option::unwrap_or_default).collect();
                let wb = lightcraft_pipeline::negative::roll_wb(&infos);
                let spaces: Vec<Space> = infos
                    .iter()
                    .map(|info| match wb {
                        Some(wb) => lightcraft_pipeline::negative::scan_space_balanced(info, wb),
                        None => lightcraft_pipeline::negative::scan_space_of(info),
                    })
                    .collect();
                let edits: Vec<_> = ids.iter().map(|id| s.develop_of(*id).unwrap_or_default()).collect();
                let keys: Vec<String> = edits.iter().zip(&spaces).map(|(d, space)| samples_key(d, &template, *space)).collect();
                let mut frames: Vec<Option<Arc<Samples>>> =
                    (0..ids.len()).map(|i| files[i].as_deref().and_then(|f| s.media.kept_samples(ids[i], f, &keys[i]))).collect();
                let missing: Vec<usize> = (0..ids.len()).filter(|i| frames[*i].is_none() && sources[*i].is_none()).collect();
                let missing_ids: Vec<crate::PhotoId> = missing.iter().map(|i| ids[*i]).collect();
                for (i, (src, _)) in missing.into_iter().zip(scans(s, &missing_ids, c)?) {
                    sources[i] = Some(src);
                }
                let unsampled: Vec<usize> = (0..ids.len()).filter(|i| frames[*i].is_none()).collect();
                for some in unsampled.chunks(AT_ONCE) {
                    use rayon::prelude::*;
                    let read: Vec<Result<_>> = some
                        .par_iter()
                        .filter_map(|&i| Some((i, sources[i].as_ref()?)))
                        .map(|(i, src)| Ok((i, Arc::new(compact(samples_of(src, &edits[i], &template, spaces[i], c)?)))))
                        .collect();
                    for r in read {
                        let (i, smp) = r?;
                        if let Some(f) = &files[i] {
                            s.media.keep_samples(ids[i], f, keys[i].clone(), smp.clone());
                        }
                        frames[i] = Some(smp);
                    }
                }
                // what Match compares, while the scans are here
                let compared: Vec<(usize, DevelopSettings, Arc<Rgb32f>)> = {
                    use rayon::prelude::*;
                    (0..ids.len())
                        .into_par_iter()
                        .filter_map(|i| {
                            let src = sources[i].as_ref()?;
                            let mut d = (*edits[i]).clone();
                            d.negative.border = template.border;
                            let picked = Arc::new(overall(src, &d));
                            Some((i, d, picked))
                        })
                        .collect()
                };
                for (i, d, picked) in compared {
                    if let Some(f) = &files[i] {
                        s.media.keep_picked(ids[i], f, picked_key(&d, template.border), picked);
                    }
                }
                drop(sources);
                let frames: Vec<Samples> = frames.into_iter().flatten().map(Arc::unwrap_or_clone).collect();
                if frames.len() != ids.len() {
                    return Err(bad(c, "a frame could not be read"));
                }
                let o = lightcraft_pipeline::negative::measure_options(&template);
                let measured = roll::measure_roll(&frames, process, &o).map_err(|e| bad(c, e))?;
                let label = "Convert Roll";
                // the picked film edge, as it reads in the space the roll was measured in: under a shared
                // white balance that is one colour on every raw frame
                let lead_at = ids.iter().position(|id| *id == lead).unwrap_or(0);
                let picked = picked.map(|(b, at)| lightcraft_pipeline::negative::recoloured(b, at, spaces[lead_at]));
                let mut report = Vec::with_capacity(ids.len());
                let films = roll::films(&frames);
                choices.apply_curves(&mut DevelopSettings::default(), c)?;
                let lead_film = films[lead_at];
                let mut sharpened = 0usize;
                let ops: Vec<Op> = ids
                    .iter()
                    .zip(measured.iter().zip(&spaces).zip(&films))
                    .filter_map(|(id, ((m, space), film))| {
                        let mut d = (*s.develop_of(*id)?).clone();
                        if !d.negative.enabled && film_detail(&mut d, &template) {
                            sharpened += 1;
                        }
                        choices.apply_curves(&mut d, c).ok()?;
                        d.negative = Negative {
                            measured: Some(lightcraft_pipeline::negative::stored(m)),
                            scan_space: *space,
                            roll: if process == roll::Process::Frame { String::new() } else { process.name().to_string() },
                            ..template.clone()
                        };
                        let from = match picked {
                            Some(b) if *film == lead_film && (*space == spaces[lead_at] || (wb.is_some() && space.is_some())) => {
                                d.negative.base = Some(b);
                                "picked"
                            }
                            _ if m.base_from_border => "border",
                            _ => "image",
                        };
                        report.push(
                            json!({"id": id.0, "measuredBase": if m.base_from_border { "border" } else { "image" }, "baseFrom": from, "film": film}),
                        );
                        s.develop_op(*id, d, label)
                    })
                    .collect();
                let n = ops.len();
                s.commit(label, Op::Batch { ops })?;
                let mut out = json!({"changed": n, "process": process.name(), "frames": report});
                if sharpened > 0 {
                    out["sharpening"] = json!("set for film grain");
                }
                if let Some(w) = s.develop_of(lead).and_then(|d| base_warning(&d.negative)) {
                    out["baseWarning"] = json!(w);
                }
                Ok(out)
            }
        ),
        cmd!(
            "negative.saveStock",
            "Save Film Stock",
            [],
            None,
            "{name (up to 100 characters)} → {id, name, values: {exposure, contrast, saturation, temp, tint}, curves: {red, green, blue}} — save the active photo's conversion print sliders (Exposure, Contrast, Saturation, Temp, Tint) and its red, green and blue point curves as a film stock: a user preset in group Film Stocks that stores only those, for `stock` on develop.negative and develop.negativeRoll. Saving a name again replaces that stock's values. The active photo must be a converted negative",
            has_active,
            |s, p| {
                let c = "negative.saveStock";
                let name = super::develop::preset_name(p, c)?;
                let id = s.active().ok_or_else(|| bad(c, "no active photo"))?;
                let d = s.develop_of(id).unwrap_or_default();
                if !lightcraft_pipeline::negative::enabled(&d) {
                    return Err(bad(c, "the active photo is not a converted negative"));
                }
                let recipe: Vec<(String, f64)> =
                    STOCK_SLIDERS.iter().filter_map(|(_, cid)| Some((cid.to_string(), lightcraft_develop::controls::get(&d, cid)?))).collect();
                // only the named sliders are stored, as a saved import recipe is, and the colour curves
                let mut settings = super::develop::recipe_partial(&recipe).ok_or_else(|| bad(c, "the sliders could not be stored"))?;
                settings["curve"] = stock_curves(&d.curve);
                let same = s.presets.iter().position(|q| !q.builtin && q.group == FILM_STOCKS && q.name == name);
                let stock = match same {
                    Some(i) => {
                        let q = &mut s.presets[i];
                        q.settings = settings;
                        q.clone()
                    }
                    None => {
                        let new = lightcraft_develop::Preset {
                            id: String::new(),
                            name,
                            group: FILM_STOCKS.into(),
                            settings,
                            favorite: false,
                            builtin: false,
                        };
                        let pid = s.add_presets(vec![new]).into_iter().next().ok_or_else(|| bad(c, "the film stock could not be saved"))?;
                        s.presets.iter().find(|q| q.id == pid).cloned().ok_or_else(|| bad(c, "the film stock could not be saved"))?
                    }
                };
                Ok(stock_json(&stock))
            }
        ),
        cmd!(
            "negative.clearStock",
            "Take Off Film Stock",
            [],
            None,
            "{stock: a film stock's name or id, ids?: photo ids (default the selection)} → {changed} — take the film stock off again, in one undo step: Exposure, Contrast, Saturation, Temp and Tint go back to 0 and, when the stock stores them, the red, green and blue curves to none",
            has_selection,
            |s, p| {
                let c = "negative.clearStock";
                let name = p.get("stock").and_then(Value::as_str).ok_or_else(|| bad(c, "stock must be a film stock's name"))?;
                let curves = stored_curves(find_stock(s, name, c)?).is_some();
                let ids = s.targets(p)?;
                let ops: Vec<Op> = ids
                    .iter()
                    .filter_map(|id| {
                        let mut d = (*s.develop_of(*id)?).clone();
                        for (_, control) in STOCK_SLIDERS {
                            lightcraft_develop::controls::set(&mut d, control, 0.0);
                        }
                        if curves {
                            for curve in [&mut d.curve.red, &mut d.curve.green, &mut d.curve.blue] {
                                curve.clear();
                            }
                        }
                        s.develop_op(*id, d, "Take Off Film Stock")
                    })
                    .collect();
                let changed = ops.len();
                s.commit("Take Off Film Stock", Op::Batch { ops })?;
                Ok(json!({"changed": changed}))
            }
        ),
        cmd!(
            read "negative.stocks",
            "List Film Stocks",
            [],
            None,
            "{} → [{id, name, values: {exposure, contrast, saturation, temp, tint}, curves?: {red, green, blue}}] — the saved film stocks (user presets in group Film Stocks, made with negative.saveStock), for `stock` on develop.negative and develop.negativeRoll",
            always,
            |s, _| Ok(Value::Array(s.presets.iter().filter(|q| q.group == FILM_STOCKS).map(stock_json).collect()))
        ),
        cmd!(
            "develop.negativeMatch",
            "Match Frames",
            [],
            None,
            "{ids?: photo ids (default the selection)} — make the selected frames look like the active one: each takes the active photo's conversion settings and keeps its roll measurement (a frame not converted with its roll is measured on its own), then it takes the active photo's white balance and its Exposure, Temp and Tint are set so its converted picture (inside the border buffer) has the active one's overall brightness and colour; one undo step → {changed, frames: [{id, exposure, temp, tint, error, applied} or {id, skipped}]} (`error`: the largest channel's remaining difference in stops; `applied`: false for a frame that cannot be matched, or only by a strong colour change, as another scene needs: it takes the active photo's settings alone, and `exposure`, `temp` and `tint` say what the match would have needed; a frame that cannot be measured is left as it is, with the reason)",
            has_selection,
            |s, p| {
                let c = "develop.negativeMatch";
                let reference = s.active().ok_or_else(|| bad(c, "no active photo"))?;
                let rd = s.develop_of(reference).unwrap_or_default();
                if !lightcraft_pipeline::negative::enabled(&rd) {
                    return Err(bad(c, "the active photo is not a converted negative"));
                }
                let reference_picked = picked_of(s, reference, &rd, c)?;
                let want = mean_of(&reference_picked, &rd).ok_or_else(|| bad(c, "the active photo has nothing to measure inside its border"))?;
                let ids: Vec<crate::PhotoId> = s.targets(p).map_err(|e| bad(c, e.to_string()))?.into_iter().filter(|x| *x != reference).collect();
                if ids.is_empty() {
                    return Err(bad(c, "select the frames to match besides the active one"));
                }
                let template = Negative { base: None, gray: None, gray2: None, measured: None, roll: String::new(), ..rd.negative.clone() };
                let label = "Match Frames";
                let (mut ops, mut report) = (Vec::new(), Vec::new());
                // (the frames without an edit are left out before their scans are read)
                let frames: Vec<(crate::PhotoId, DevelopSettings)> =
                    ids.into_iter().filter_map(|id| Some((id, (*s.develop_of(id)?).clone()))).collect();
                // Frames converted with their roll share its film base and colour: measuring one
                // again on its own would lose that, and move it away from the active frame.
                let rolled = |d: &DevelopSettings| {
                    d.negative.measured.is_some()
                        && lightcraft_pipeline::negative::enabled(d)
                        && !rd.negative.roll.is_empty()
                        && d.negative.roll == rd.negative.roll
                        && lightcraft_pipeline::negative::measure_options(&d.negative) == lightcraft_pipeline::negative::measure_options(&template)
                };
                let mut read = Vec::with_capacity(frames.len());
                for some in frames.chunks(AT_ONCE) {
                    // what was kept of each scan; a frame short of anything is decoded
                    let mut chunk: Vec<Matched> = some
                        .iter()
                        .map(|(id, d)| {
                            let file = scan_file(s, *id);
                            let mut out = Matched { file, ..Default::default() };
                            let Some(f) = out.file.as_deref() else { return out };
                            out.picked = s.media.kept_picked(*id, f, &picked_key(d, template.border));
                            if !rolled(d) {
                                // a new measurement takes the frame's own scan space, as converting it alone would
                                out.space = s.media.kept_info(*id, f).and_then(|i| lightcraft_pipeline::negative::scan_space_of(&i));
                                let key = samples_key(d, &template, out.space);
                                out.samples = s.media.kept_samples(*id, f, &key).map(Ok);
                            }
                            out
                        })
                        .collect();
                    let short: Vec<usize> =
                        (0..some.len()).filter(|&i| chunk[i].picked.is_none() || (!rolled(&some[i].1) && chunk[i].samples.is_none())).collect();
                    let short_ids: Vec<crate::PhotoId> = short.iter().map(|&i| some[i].0).collect();
                    for (i, (src, info)) in short.into_iter().zip(scans(s, &short_ids, c)?) {
                        let (id, d) = &some[i];
                        let out = &mut chunk[i];
                        let mut at = d.clone();
                        at.negative.border = template.border;
                        let picked = Arc::new(overall(&src, &at));
                        let file = out.file.clone();
                        if let Some(f) = &file {
                            s.media.keep_info(*id, f, &info);
                            s.media.keep_picked(*id, f, picked_key(d, template.border), picked.clone());
                        }
                        out.picked = Some(picked);
                        if !rolled(d) {
                            out.space = lightcraft_pipeline::negative::scan_space_of(&info);
                            let smp = samples_of(&src, d, &template, out.space, c).map(|x| Arc::new(compact(x)));
                            if let (Some(f), Ok(smp)) = (&file, &smp) {
                                s.media.keep_samples(*id, f, samples_key(d, &template, out.space), smp.clone());
                            }
                            out.samples = Some(smp);
                        }
                    }
                    read.extend(chunk);
                }
                // each frame is solved on its own: all of them at once
                use rayon::prelude::*;
                let solved: Vec<_> = frames
                    .into_par_iter()
                    .zip(read)
                    .map(|((id, mut d), read)| {
                        let measured = match d.negative.measured.filter(|_| rolled(&d)) {
                            Some(m) => Ok((m, d.negative.scan_space, d.negative.roll.clone())),
                            None => match read.samples {
                                Some(x) => x.and_then(|x| measure_one(&x, &template, c)).map(|m| (m, read.space, String::new())),
                                None => Err(bad(c, "the scan could not be read")),
                            },
                        };
                        // a frame that cannot be measured (blank, flat) is left as it is and said so
                        let (m, scan_space, roll) = match measured {
                            Ok(m) => m,
                            Err(e) => return (id, Err(e.to_string())),
                        };
                        // (a film edge picked for the roll belongs to its measurement)
                        let base = d.negative.base.filter(|_| rolled(&d));
                        d.negative = Negative { base, measured: Some(m), scan_space, roll, ..template.clone() };
                        let matched = read.picked.and_then(|picked| solve_match(&picked, &d, want));
                        (id, matched.map(|m| (m, d)).ok_or_else(|| "nothing to measure inside its border".to_string()))
                    })
                    .collect();
                for (id, outcome) in solved {
                    let ((matched, error), d) = match outcome {
                        Ok(o) => o,
                        Err(e) => {
                            report.push(json!({"id": id.0, "skipped": e}));
                            continue;
                        }
                    };
                    let (n, from) = (&matched.negative, &template);
                    let near = (n.temp - from.temp).abs() <= MATCH_LEAN && (n.tint - from.tint).abs() <= MATCH_LEAN;
                    let applied = error < MATCHED && near;
                    report.push(json!({"id": id.0, "exposure": n.exposure, "temp": n.temp, "tint": n.tint, "error": error, "applied": applied}));
                    // (the white balance applies after the conversion: the same one on both keeps them matched)
                    ops.extend(s.develop_op(id, if applied { DevelopSettings { wb: rd.wb, ..matched } } else { d }, label));
                }
                let n = ops.len();
                if n > 0 {
                    s.commit(label, Op::Batch { ops })?;
                }
                Ok(json!({"changed": n, "frames": report}))
            }
        ),
        cmd!(
            "develop.negativePick",
            "Film Base Selector",
            [],
            None,
            "{x, y: normalized image point (outside 0..1 is the nearest edge), target?: base|gray|gray2 (default base)} — the colour of the scan there is the film base (the unexposed border: it sets the white the conversion takes, and can be picked before converting, since picking it does not switch the conversion on), a gray point, or a second gray point of a different tone (with both grays, the balance makes a light and a dark neutral grey, solving each channel's slope; a gray pick switches the conversion on); every pick switches to Advanced, where picks apply → the conversion, with `baseFrom`: picked|border|image, and `baseWarning` (text) when the picked film base is denser than the picture's thinnest part, so not clear film: the picture prints too dark until it is picked again or cleared (develop.negative {clearBase: true})",
            has_active,
            |s, p| {
                let c = "develop.negativePick";
                let (x, y) = (f64_req(p, "x", c)?, f64_req(p, "y", c)?);
                if !(x.is_finite() && y.is_finite()) {
                    return Err(bad(c, "`x` and `y` must be numbers"));
                }
                // 0: base, 1: gray, 2: the second gray of a neutral pair
                let target = match p.get("target") {
                    None | Some(Value::Null) => 0,
                    Some(Value::String(t)) if t == "base" => 0,
                    Some(Value::String(t)) if t == "gray" => 1,
                    Some(Value::String(t)) if t == "gray2" => 2,
                    Some(t) => return Err(bad(c, format!("unknown target {t} (base, gray or gray2)"))),
                };
                let gray = target > 0;
                let id = s.active().ok_or_else(|| bad(c, "no active photo"))?;
                // the scan the measurement reads, read once for both
                let src = s.source_now(id, SCAN).map_err(|e| bad(c, e))?;
                let d = s.develop_of(id).unwrap_or_default();
                // A small neighbourhood of the oriented scan (the negative, before any conversion),
                // about a 100th of its long edge across.
                let o = src.oriented(d.orientation);
                if o.width == 0 || o.height == 0 {
                    return Err(bad(c, "the photo has no pixels"));
                }
                let (cx, cy) = ((x.clamp(0.0, 1.0) * o.width as f64) as isize, (y.clamp(0.0, 1.0) * o.height as f64) as isize);
                let r = (o.width.max(o.height) / 200).clamp(2, 32) as isize;
                let n = ((2 * r + 1) * (2 * r + 1)) as f32;
                let mut acc = [0.0f32; 3];
                for dy in -r..=r {
                    for dx in -r..=r {
                        let px = o.get_clamped(cx + dx, cy + dy);
                        for i in 0..3 {
                            acc[i] += px[i] / n;
                        }
                    }
                }
                // A measured conversion keeps the space it was measured in; a new one takes the source's.
                let space = if d.negative.measured.is_some() { d.negative.scan_space } else { scan_space(s, id) };
                let colour = lightcraft_pipeline::negative::scan_colour_in(acc, space);
                let measured = if d.negative.measured.is_none() {
                    let smp = samples_of(&src, &d, &d.negative, space, c)?;
                    Some(measure_one(&smp, &d.negative, c)?)
                } else {
                    None
                };
                let mut out = Value::Null;
                super::develop::edit(s, c, ["Film Base", "Gray Point", "Second Gray Point"][target], |d: &mut DevelopSettings| {
                    let n = &mut d.negative;
                    // Picking the film edge sets the white the conversion will use, so it can come
                    // first, as on a light table: it does not switch the conversion on. A gray point
                    // is read through the conversion, so picking one does.
                    if gray {
                        n.enabled = true;
                    }
                    n.advanced = true;
                    if measured.is_some() {
                        n.measured = measured;
                        n.scan_space = space;
                    }
                    if target == 2 {
                        n.gray2 = Some(colour);
                    } else if gray {
                        n.gray = Some(colour);
                    } else {
                        n.base = Some(colour);
                    }
                    out = state(n, c)?;
                    Ok(())
                })?;
                Ok(out)
            }
        ),
    ]
}
