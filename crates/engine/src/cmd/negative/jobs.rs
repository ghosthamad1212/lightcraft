//! `develop.negativeRoll` and `develop.negativeMatch` in parts, so the app can read and measure a
//! roll on a worker thread: [`NegativeJob::prepare`] and [`Read::apply`] use the session,
//! [`NegativeJob::run`] does not. The commands run the three in one go.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lightcraft_catalog::Op;
use lightcraft_develop::{DevelopSettings, Negative, NegativeMeasurement, WhiteBalance};
use lightcraft_pipeline::SourceInfo;
use lightcraft_pipeline::negative::film::{Samples, roll};
use lightcraft_raster::Rgb32f;
use rayon::prelude::*;
use serde_json::{Value, json};

use super::{
    AT_ONCE, Choices, MATCH_LEAN, MATCHED, SCAN, Space, bad, base_warning, compact, film_detail, flag, mean_of, measure_one, overall, picked_key,
    samples_key, samples_of, solve_match, str_param,
};
use crate::PhotoId;
use crate::activity::TaskHandle;
use crate::media::SourceRef;
use crate::{Result, Session};

type Picked = Arc<Rgb32f>;

/// One frame of a job: its photo as [`NegativeJob::prepare`] found it, and what has been read of
/// its scan (first from what was kept, else by the job).
struct Frame {
    id: PhotoId,
    settings: Arc<DevelopSettings>,
    deleted: bool,
    /// [`crate::media::MediaCache::scan_file`]: under which the reads are kept.
    file: Option<String>,
    source: SourceRef,
    header: SourceInfo,
    /// [`light_of`] the scan.
    light: Option<f32>,
    /// It only tells of the film the others are on: its settings stay.
    mate: bool,
    info: Option<SourceInfo>,
    samples: Option<(String, Arc<Samples>)>,
    picked: Option<(String, Picked)>,
    /// The scan, while the job needs it.
    decoded: Option<Arc<Rgb32f>>,
    /// What the decoder reported, for the catalog's as-shot white balance.
    learned: Option<SourceInfo>,
    /// Why the scan could not be read (moved, deleted or damaged).
    unreadable: Option<String>,
}

/// How much light the camera gave a scan (log2 of its exposure, on the ISO it was read at), where
/// its shutter speed, aperture and ISO are known: [`Samples::light`].
fn light_of(meta: &lightcraft_catalog::Meta) -> Option<f32> {
    let (time, stop, iso) = (meta.shutter_seconds()?, f64::from(meta.aperture?), f64::from(meta.iso?));
    let light = (time * iso / (stop * stop)).log2();
    light.is_finite().then_some(light as f32)
}

/// A roll of film: with this many frames to convert, none are looked for beside them.
const ROLL_FRAMES: usize = 36;

/// The photos beside `id` in its folder that were converted with a roll measured as `process`, in
/// the order of their file names.
fn mates_of(s: &Session, id: PhotoId, process: &str) -> Vec<(String, PhotoId)> {
    let folder = s.catalog.photo(id).and_then(|x| lightcraft_catalog::folder_of(x));
    let mut mates: Vec<_> = s
        .catalog
        .photos()
        .filter(|x| {
            let n = &x.develop.negative;
            x.id != id && !x.deleted && n.enabled && n.measured.is_some() && n.roll == process && lightcraft_catalog::folder_of(x) == folder
        })
        .map(|x| (x.file_name.clone(), x.id))
        .collect();
    mates.sort();
    mates
}

impl Frame {
    fn new(s: &mut Session, id: PhotoId) -> Option<Self> {
        let photo = s.catalog.photo(id)?.clone();
        let file = s.media.scan_file(&photo);
        let kept = file.as_deref().and_then(|f| s.media.kept(id, f));
        let (info, samples, picked) = kept.map_or((None, None, None), |k| (Some(k.info), k.samples, k.picked));
        Some(Self {
            id,
            settings: photo.develop.clone(),
            deleted: photo.deleted,
            file,
            header: s.source_info(id),
            light: light_of(&photo.meta),
            mate: false,
            source: s.media.source_ref(&photo, SCAN),
            info,
            samples,
            picked,
            decoded: None,
            learned: None,
            unreadable: None,
        })
    }

    fn has_samples(&self, key: &str) -> bool {
        self.samples.as_ref().is_some_and(|(k, _)| k == key)
    }

    fn has_picked(&self, key: &str) -> bool {
        self.picked.as_ref().is_some_and(|(k, _)| k == key)
    }

    /// Whether nothing the job read or decided from this frame has changed since. Edits to other
    /// settings don't count: applying keeps them.
    fn unchanged(&self, s: &Session) -> bool {
        s.catalog.photo(self.id).is_some_and(|p| {
            let (now, then) = (&p.develop, &self.settings);
            p.deleted == self.deleted && now.negative == then.negative && now.crop == then.crop && now.orientation == then.orientation
        })
    }
}

/// How far a job has got, and whether it was stopped.
struct Steps<'a> {
    command: &'static str,
    task: Option<&'a TaskHandle>,
    done: AtomicU64,
    total: u64,
}

impl Steps<'_> {
    fn check(&self) -> Result<()> {
        if self.task.is_some_and(TaskHandle::is_cancelled) {
            return Err(bad(self.command, "cancelled"));
        }
        Ok(())
    }

    /// Reads the scans of the frames `which` names, a few at once. One that cannot be read is
    /// marked, and the others are read all the same.
    fn decode(&self, frames: &mut [Frame], which: &[usize]) -> Result<()> {
        for some in which.chunks(AT_ONCE) {
            self.check()?;
            let loaded: Vec<_> = some
                .par_iter()
                .map(|&i| {
                    let r = frames.get(i).map(|f| f.source.load_source());
                    let done = self.done.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(t) = self.task {
                        t.progress(done.min(self.total), self.total);
                    }
                    r
                })
                .collect();
            for (&i, r) in some.iter().zip(loaded) {
                let (Some(f), Some(r)) = (frames.get_mut(i), r) else { continue };
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        f.unreadable = Some(e.to_string());
                        continue;
                    }
                };
                f.info = Some(match r.info {
                    Some(_) => r.info_or(f.header.clone()),
                    None => f.header.clone(),
                });
                f.learned = r.info;
                f.decoded = Some(r.image);
            }
        }
        Ok(())
    }
}

enum Plan {
    /// Convert Roll: the frames, one of them the lead whose conversion they all take.
    Roll {
        lead: usize,
        process: roll::Process,
        choices: Box<Choices>,
        template: Box<Negative>,
        /// The film base picked on the lead frame, and the space it was read in.
        picked: Option<([f64; 3], Space)>,
        /// Only the lead is set: it is measured again, with the frames of its roll.
        again: bool,
    },
    /// Match Frames: the first frame is the reference, the others are matched to it.
    Match { template: Box<Negative> },
}

/// A Convert Roll or Match Frames that has not read its scans yet.
pub struct NegativeJob {
    command: &'static str,
    library: u64,
    frames: Vec<Frame>,
    plan: Plan,
}

/// A frame of a measured roll.
struct Measured {
    measurement: NegativeMeasurement,
    from_border: bool,
    space: Space,
    film: usize,
}

/// A matched frame: its new conversion, and whether it has the reference's look (else it takes
/// the reference's settings alone).
struct Match {
    negative: Negative,
    applied: bool,
}

enum Outcome {
    Roll {
        frames: Vec<Measured>,
        /// The frames were measured under one white balance.
        shared_wb: bool,
        /// The frames left out because their scans could not be read, and why.
        unreadable: Vec<Value>,
    },
    Match {
        /// Per frame after the reference; `None` for one left as it is.
        frames: Vec<Option<Match>>,
        report: Vec<Value>,
    },
}

/// A job whose scans are read and measured, ready to set the frames' settings.
pub struct Read {
    job: NegativeJob,
    outcome: Outcome,
}

impl NegativeJob {
    /// The whole command on the calling thread.
    pub(super) fn run_now(s: &mut Session, command: &str, p: &Value) -> Result<Value> {
        let job = Self::prepare(s, command, p)?;
        let c = job.command;
        job.run(None)?.apply(s)?.ok_or_else(|| bad(c, "a frame changed while it was read"))
    }

    /// Checks the call and collects what reading needs. `command`: `develop.negativeRoll` or
    /// `develop.negativeMatch`.
    pub fn prepare(s: &mut Session, command: &str, p: &Value) -> Result<Self> {
        let library = s.library_generation();
        let (command, frames, plan) = match command {
            "develop.negativeRoll" => Self::prepare_roll(s, "develop.negativeRoll", p)?,
            "develop.negativeMatch" => Self::prepare_match(s, "develop.negativeMatch", p)?,
            other => return Err(bad(other, "not a command that reads a roll")),
        };
        Ok(Self { command, library, frames, plan })
    }

    /// The active photo with the frames it was converted with, to measure it again without losing
    /// what they tell of the film: the converted photos of its folder measured as it was.
    fn prepare_again(s: &mut Session, c: &'static str, p: &Value) -> Result<(&'static str, Vec<Frame>, Plan)> {
        let id = s.active().ok_or_else(|| bad(c, "no active photo"))?;
        let choices = Choices::read(p, c)?.with_stock(s, p, c)?;
        let mut template = s.develop_of(id).unwrap_or_default().negative.clone();
        let process = roll::Process::parse(&template.roll).filter(|_| template.enabled && template.measured.is_some());
        let process = process.ok_or_else(|| bad(c, "the active photo was not converted with a roll"))?;
        let mut mates = mates_of(s, id, &template.roll);
        mates.extend(s.catalog.photo(id).map(|x| (x.file_name.clone(), id)));
        mates.sort();
        choices.apply(&mut template);
        let lead = mates.iter().position(|(_, x)| *x == id).unwrap_or(0);
        let frames = mates.into_iter().filter_map(|(_, x)| Some(Frame { mate: x != id, ..Frame::new(s, x)? })).collect();
        Ok((c, frames, Plan::Roll { lead, process, choices: Box::new(choices), template: Box::new(template), picked: None, again: true }))
    }

    /// The frames of the roll `ids` belong to that were converted before them, the nearest by file
    /// name, as many as make up a roll of film.
    fn mates_beside(s: &Session, ids: &[PhotoId], process: &str) -> Vec<PhotoId> {
        let room = ROLL_FRAMES.saturating_sub(ids.len());
        let mut found: Vec<(usize, PhotoId)> = Vec::new();
        for id in ids.iter().filter(|_| room > 0) {
            let Some(name) = s.catalog.photo(*id).map(|x| x.file_name.clone()) else { continue };
            let mates = mates_of(s, *id, process);
            let at = mates.partition_point(|(n, _)| *n < name);
            for (i, (_, mate)) in mates.into_iter().enumerate().filter(|(_, (_, m))| !ids.contains(m)) {
                // (how many frames lie between)
                let far = if i < at { at - 1 - i } else { i - at };
                match found.iter_mut().find(|(_, m)| *m == mate) {
                    Some(f) => f.0 = f.0.min(far),
                    None => found.push((far, mate)),
                }
            }
        }
        found.sort();
        found.truncate(room);
        found.into_iter().map(|(_, m)| m).collect()
    }

    fn prepare_roll(s: &mut Session, c: &'static str, p: &Value) -> Result<(&'static str, Vec<Frame>, Plan)> {
        if flag(p, "again", c)?.unwrap_or(false) {
            return Self::prepare_again(s, c, p);
        }
        let process = match str_param(p, "process") {
            Some(name) => roll::Process::parse(name).ok_or_else(|| bad(c, format!("unknown roll process `{name}` (roll, roll_fixed or frame)")))?,
            None if p.get("process").is_some_and(|v| !v.is_null()) => return Err(bad(c, "`process` must be a name")),
            None => roll::Process::default(),
        };
        let choices = Choices::read(p, c)?.with_stock(s, p, c)?;
        let ids = s.targets(p).map_err(|e| bad(c, e.to_string()))?;
        let Some(&first) = ids.first() else { return Err(bad(c, "no photos to convert")) };
        // The template: the active photo's conversion if it is one of the frames, else the first's.
        let lead_id = s.active().filter(|a| ids.contains(a)).unwrap_or(first);
        let lead = ids.iter().position(|id| *id == lead_id).unwrap_or(0);
        let mut template = s.develop_of(lead_id).unwrap_or_default().negative.clone();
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
        let mut frames = ids.iter().map(|id| Frame::new(s, *id).ok_or_else(|| bad(c, "no such photo"))).collect::<Result<Vec<_>>>()?;
        let mut lead = lead;
        if process != roll::Process::Frame && flag(p, "withRoll", c)?.unwrap_or(true) {
            let mates = Self::mates_beside(s, &ids, process.name());
            if !mates.is_empty() {
                frames.extend(mates.into_iter().filter_map(|x| Some(Frame { mate: true, ..Frame::new(s, x)? })));
                // in the order they lie in the folder: a film's frames come together
                frames.sort_by_cached_key(|f| (s.catalog.photo(f.id).map(|x| x.file_name.clone()), f.id));
                lead = frames.iter().position(|f| f.id == lead_id).unwrap_or(0);
            }
        }
        Ok((c, frames, Plan::Roll { lead, process, choices: Box::new(choices), template: Box::new(template), picked, again: false }))
    }

    fn prepare_match(s: &mut Session, c: &'static str, p: &Value) -> Result<(&'static str, Vec<Frame>, Plan)> {
        let reference = s.active().ok_or_else(|| bad(c, "no active photo"))?;
        let rd = s.develop_of(reference).unwrap_or_default();
        if !lightcraft_pipeline::negative::enabled(&rd) {
            return Err(bad(c, "the active photo is not a converted negative"));
        }
        let ids: Vec<PhotoId> = s.targets(p).map_err(|e| bad(c, e.to_string()))?.into_iter().filter(|x| *x != reference).collect();
        if ids.is_empty() {
            return Err(bad(c, "select the frames to match besides the active one"));
        }
        let template = Negative { base: None, gray: None, gray2: None, measured: None, roll: String::new(), ..rd.negative.clone() };
        let mut frames = vec![Frame::new(s, reference).ok_or_else(|| bad(c, "no such photo"))?];
        // (the frames without an edit are left out before their scans are read)
        frames.extend(ids.into_iter().filter_map(|id| Frame::new(s, id)));
        Ok((c, frames, Plan::Match { template: Box::new(template) }))
    }

    /// Whether converted frames of its roll would help measure `id`, a scan not converted before.
    pub fn joins_a_roll(s: &Session, id: PhotoId) -> bool {
        s.develop_of(id).is_some_and(|d| !d.negative.enabled && d.negative.measured.is_none())
            && !mates_of(s, id, roll::Process::default().name()).is_empty()
    }

    /// The photos whose settings the job sets.
    pub fn targets(&self) -> Vec<PhotoId> {
        let skip = usize::from(matches!(self.plan, Plan::Match { .. }));
        self.frames.iter().skip(skip).filter(|f| !f.mate).map(|f| f.id).collect()
    }

    /// Reads and measures the scans, reporting each one read to `task` and stopping when it is
    /// cancelled.
    pub fn run(mut self, task: Option<&TaskHandle>) -> Result<Read> {
        let steps = Steps { command: self.command, task, done: AtomicU64::new(0), total: self.frames.len() as u64 };
        if let Some(t) = task {
            t.progress(0, steps.total);
        }
        let outcome = match &mut self.plan {
            Plan::Roll { lead, process, template, again, .. } => {
                let lead_id = self.frames.get(*lead).map(|f| f.id);
                let outcome = read_roll(&steps, &mut self.frames, *process, template)?;
                if let Outcome::Roll { unreadable, .. } = &outcome
                    && *again
                    && let Some(u) = unreadable.iter().find(|u| u["id"].as_u64() == lead_id.map(|id| id.0))
                {
                    return Err(bad(self.command, u["error"].as_str().unwrap_or("the scan could not be read")));
                }
                // (frames left out moved the others up)
                let first = self.frames.iter().position(|f| !f.mate).unwrap_or(0);
                *lead = self.frames.iter().position(|f| Some(f.id) == lead_id).unwrap_or(first);
                outcome
            }
            Plan::Match { template } => read_match(&steps, &mut self.frames, template)?,
        };
        steps.check()?;
        Ok(Read { job: self, outcome })
    }
}

/// Takes the frames that could not be read out of `frames` and into `out`; an error when none is
/// left.
fn leave_out_unreadable(c: &str, frames: &mut Vec<Frame>, out: &mut Vec<Value>) -> Result<()> {
    let mut why = None;
    frames.retain(|f| {
        let Some(e) = &f.unreadable else { return true };
        // (a frame that would only have helped is not one the user asked for)
        if !f.mate {
            out.push(json!({"id": f.id.0, "error": e}));
            why = Some(e.clone());
        }
        false
    });
    match why {
        Some(e) if frames.iter().all(|f| f.mate) => Err(bad(c, e)),
        _ => Ok(()),
    }
}

fn read_roll(steps: &Steps, frames: &mut Vec<Frame>, process: roll::Process, template: &Negative) -> Result<Outcome> {
    let c = steps.command;
    // The frames are measured in the camera's channels under one white balance, the roll's:
    // the camera's automatic balance moves from frame to frame, the film's base does not.
    // A scan read before is not decoded again for what was kept of it. A scan that turns out
    // unreadable leaves the roll, and what the others share is worked out again without it.
    let mut unreadable = Vec::new();
    let (wb, spaces, keys, unsampled) = loop {
        let unread: Vec<usize> = (0..frames.len()).filter(|&i| frames.get(i).is_some_and(|f| f.info.is_none())).collect();
        steps.decode(frames, &unread)?;
        leave_out_unreadable(c, frames, &mut unreadable)?;
        let infos: Vec<SourceInfo> = frames.iter().map(|f| f.info.clone().unwrap_or_default()).collect();
        let wb = lightcraft_pipeline::negative::roll_wb(&infos);
        let spaces: Vec<Space> = infos
            .iter()
            .map(|info| match wb {
                Some(wb) => lightcraft_pipeline::negative::scan_space_balanced(info, wb),
                None => lightcraft_pipeline::negative::scan_space_of(info),
            })
            .collect();
        let keys: Vec<String> = frames.iter().zip(&spaces).map(|(f, space)| samples_key(&f.settings, template, *space)).collect();
        let unsampled: Vec<usize> = frames.iter().zip(&keys).enumerate().filter(|(_, (f, key))| !f.has_samples(key)).map(|(i, _)| i).collect();
        let missing: Vec<usize> = unsampled.iter().copied().filter(|&i| frames.get(i).is_some_and(|f| f.decoded.is_none())).collect();
        steps.decode(frames, &missing)?;
        if frames.iter().all(|f| f.unreadable.is_none()) {
            break (wb, spaces, keys, unsampled);
        }
        leave_out_unreadable(c, frames, &mut unreadable)?;
    };
    for some in unsampled.chunks(AT_ONCE) {
        steps.check()?;
        let read: Vec<Result<_>> = some
            .par_iter()
            .filter_map(|&i| {
                let f = frames.get(i)?;
                Some((i, f, f.decoded.as_ref()?, spaces.get(i)?))
            })
            .map(|(i, f, src, space)| Ok((i, Arc::new(compact(samples_of(src, &f.settings, template, *space, c)?)))))
            .collect();
        for r in read {
            let (i, smp) = r?;
            if let (Some(f), Some(key)) = (frames.get_mut(i), keys.get(i)) {
                f.samples = Some((key.clone(), smp));
            }
        }
    }
    // what Match compares, while the scans are here
    frames.par_iter_mut().for_each(|f| {
        if let Some(src) = f.decoded.take() {
            let mut d = (*f.settings).clone();
            d.negative.border = template.border;
            f.picked = Some((picked_key(&d, template.border), Arc::new(overall(&src, &d))));
        }
    });
    let samples: Vec<Samples> = frames.iter().filter_map(|f| f.samples.as_ref().map(|(_, s)| Samples { light: f.light, ..(**s).clone() })).collect();
    if samples.len() != frames.len() {
        return Err(bad(c, "a frame could not be read"));
    }
    let o = lightcraft_pipeline::negative::measure_options(template);
    let measured = roll::measure_roll(&samples, process, &o).map_err(|e| bad(c, e))?;
    let films = roll::films(&samples);
    let frames = measured
        .iter()
        .zip(spaces)
        .zip(films)
        .map(|((m, space), film)| Measured { measurement: lightcraft_pipeline::negative::stored(m), from_border: m.base_from_border, space, film })
        .collect();
    Ok(Outcome::Roll { frames, shared_wb: wb.is_some(), unreadable })
}

fn read_match(steps: &Steps, frames: &mut [Frame], template: &Negative) -> Result<Outcome> {
    let c = steps.command;
    let Some((reference, frames)) = frames.split_first_mut() else { return Err(bad(c, "no active photo")) };
    let rd = reference.settings.clone();
    if !reference.has_picked(&picked_key(&rd, rd.negative.border)) {
        steps.decode(std::slice::from_mut(reference), &[0])?;
        if let Some(e) = &reference.unreadable {
            return Err(bad(c, e.clone()));
        }
        if let Some(src) = reference.decoded.take() {
            reference.picked = Some((picked_key(&rd, rd.negative.border), Arc::new(overall(&src, &rd))));
        }
    }
    let want = reference.picked.as_ref().and_then(|(_, p)| mean_of(p, &rd));
    let want = want.ok_or_else(|| bad(c, "the active photo has nothing to measure inside its border"))?;
    // Frames converted with their roll share its film base and colour: measuring one
    // again on its own would lose that, and move it away from the active frame.
    let rolled = |d: &DevelopSettings| {
        d.negative.measured.is_some()
            && lightcraft_pipeline::negative::enabled(d)
            && !rd.negative.roll.is_empty()
            && d.negative.roll == rd.negative.roll
            && lightcraft_pipeline::negative::measure_options(&d.negative) == lightcraft_pipeline::negative::measure_options(template)
    };
    // a frame measured again takes its own scan space, as converting it alone would
    let space_of = |f: &Frame| f.info.as_ref().and_then(lightcraft_pipeline::negative::scan_space_of);
    let mut unread: Vec<Option<String>> = vec![None; frames.len()];
    for (some, errors) in frames.chunks_mut(AT_ONCE).zip(unread.chunks_mut(AT_ONCE)) {
        // what was kept of each scan; a frame short of anything is decoded
        let short: Vec<usize> = some
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                let d = &f.settings;
                !f.has_picked(&picked_key(d, template.border)) || (!rolled(d) && !f.has_samples(&samples_key(d, template, space_of(f))))
            })
            .map(|(i, _)| i)
            .collect();
        steps.decode(some, &short)?;
        for (f, error) in some.iter_mut().zip(errors) {
            let Some(src) = f.decoded.take() else { continue };
            let mut at = (*f.settings).clone();
            at.negative.border = template.border;
            f.picked = Some((picked_key(&f.settings, template.border), Arc::new(overall(&src, &at))));
            if !rolled(&f.settings) {
                let space = space_of(f);
                match samples_of(&src, &f.settings, template, space, c) {
                    Ok(smp) => f.samples = Some((samples_key(&f.settings, template, space), Arc::new(compact(smp)))),
                    Err(e) => *error = Some(e.to_string()),
                }
            }
        }
    }
    // each frame is solved on its own: all of them at once
    let solved: Vec<_> = frames
        .par_iter()
        .zip(unread)
        .map(|(f, unread)| {
            if let Some(e) = &f.unreadable {
                return Err(e.clone());
            }
            let mut d = (*f.settings).clone();
            let measured = match d.negative.measured.filter(|_| rolled(&d)) {
                Some(m) => Ok((m, d.negative.scan_space, d.negative.roll.clone())),
                None => {
                    let space = space_of(f);
                    match (unread, f.samples.as_ref().filter(|(k, _)| *k == samples_key(&f.settings, template, space))) {
                        (Some(e), _) => Err(e),
                        (None, Some((_, x))) => measure_one(x, template, c).map(|m| (m, space, String::new())).map_err(|e| e.to_string()),
                        (None, None) => Err(bad(c, "the scan could not be read").to_string()),
                    }
                }
            };
            // a frame that cannot be measured (blank, flat) is left as it is and said so
            let (m, scan_space, roll) = measured?;
            // (a film edge picked for the roll belongs to its measurement)
            let base = d.negative.base.filter(|_| rolled(&d));
            d.negative = Negative { base, measured: Some(m), scan_space, roll, ..template.clone() };
            let matched = f.picked.as_ref().and_then(|(_, picked)| solve_match(picked, &d, want));
            matched.map(|m| (m, d)).ok_or_else(|| "nothing to measure inside its border".to_string())
        })
        .collect();
    let mut report = Vec::with_capacity(frames.len());
    let frames = frames
        .iter()
        .zip(solved)
        .map(|(f, outcome)| {
            let id = f.id.0;
            let ((matched, error), d) = match outcome {
                Ok(o) => o,
                Err(e) => {
                    let mut skipped = json!({"id": id, "skipped": e});
                    if f.unreadable.is_some() {
                        skipped["unreadable"] = json!(true);
                    }
                    report.push(skipped);
                    return None;
                }
            };
            let n = &matched.negative;
            let near = (n.temp - template.temp).abs() <= MATCH_LEAN && (n.tint - template.tint).abs() <= MATCH_LEAN;
            let applied = error < MATCHED && near;
            report.push(json!({"id": id, "exposure": n.exposure, "temp": n.temp, "tint": n.tint, "error": error, "applied": applied}));
            Some(Match { negative: if applied { matched.negative } else { d.negative }, applied })
        })
        .collect();
    Ok(Outcome::Match { frames, report })
}

impl Read {
    /// Keeps what was read, then sets the frames' settings in one undo step, over whatever else
    /// was edited meanwhile. `None`, with nothing set, when another library is open, a frame is
    /// gone or deleted, or its conversion or framing changed since [`NegativeJob::prepare`].
    pub fn apply(self, s: &mut Session) -> Result<Option<Value>> {
        let Read { job, outcome } = self;
        if s.library_generation() != job.library {
            return Ok(None);
        }
        for f in &job.frames {
            if let Some(info) = &f.learned {
                s.learn_as_shot_wb(f.id, info);
            }
            let (Some(file), Some(info)) = (&f.file, &f.info) else { continue };
            s.media.keep_info(f.id, file, info);
            if let Some((key, samples)) = &f.samples {
                s.media.keep_samples(f.id, file, key.clone(), samples.clone());
            }
            if let Some((key, picked)) = &f.picked {
                s.media.keep_picked(f.id, file, key.clone(), picked.clone());
            }
        }
        let targets = job.targets();
        if !job.frames.iter().filter(|f| targets.contains(&f.id) || matches!(job.plan, Plan::Match { .. })).all(|f| f.unchanged(s)) {
            return Ok(None);
        }
        let c = job.command;
        match (job.plan, outcome) {
            (Plan::Roll { lead, process, choices, template, picked, again }, Outcome::Roll { frames, shared_wb, unreadable }) => {
                let label = if again { "Measure Again" } else { "Convert Roll" };
                // the picked film edge, as it reads in the space the roll was measured in: under a shared
                // white balance that is one colour on every raw frame
                let lead_space = frames.get(lead).and_then(|m| m.space);
                let lead_film = frames.get(lead).map_or(0, |m| m.film);
                let picked = picked.map(|(b, at)| lightcraft_pipeline::negative::recoloured(b, at, lead_space));
                choices.apply_curves(&mut DevelopSettings::default(), c)?;
                let mut report = Vec::with_capacity(job.frames.len());
                let mut sharpened = 0usize;
                let ops: Vec<Op> = job
                    .frames
                    .iter()
                    .zip(&frames)
                    .filter(|(f, _)| targets.contains(&f.id))
                    .filter_map(|(f, m)| {
                        let mut d = (*s.develop_of(f.id)?).clone();
                        if !d.negative.enabled && film_detail(&mut d, &template) {
                            sharpened += 1;
                        }
                        choices.apply_curves(&mut d, c).ok()?;
                        d.negative = Negative {
                            measured: Some(m.measurement),
                            scan_space: m.space,
                            roll: if process == roll::Process::Frame { String::new() } else { process.name().to_string() },
                            ..(*template).clone()
                        };
                        if again && d.negative.scan_space != template.scan_space {
                            // picked colours were read in the old space
                            d.negative.base = None;
                            d.negative.gray = None;
                            d.negative.gray2 = None;
                        }
                        let from = match picked {
                            Some(b) if m.film == lead_film && (m.space == lead_space || (shared_wb && m.space.is_some())) => {
                                d.negative.base = Some(b);
                                "picked"
                            }
                            _ if d.negative.base.is_some() => "picked",
                            _ if m.from_border => "border",
                            _ => "image",
                        };
                        let measured = if m.from_border { "border" } else { "image" };
                        report.push(json!({"id": f.id.0, "measuredBase": measured, "baseFrom": from, "film": m.film}));
                        s.develop_op(f.id, d, label)
                    })
                    .collect();
                let n = ops.len();
                s.commit(label, Op::Batch { ops })?;
                let mut out = json!({"changed": n, "process": process.name(), "frames": report});
                let mates = job.frames.iter().filter(|f| f.mate).count();
                if again {
                    out["again"] = json!(job.frames.len());
                } else if mates > 0 {
                    out["with"] = json!(mates);
                }
                if !unreadable.is_empty() {
                    out["unreadable"] = json!(unreadable);
                }
                if sharpened > 0 {
                    out["sharpening"] = json!("set for film grain");
                }
                if let Some(w) = job.frames.get(lead).and_then(|f| s.develop_of(f.id)).and_then(|d| base_warning(&d.negative)) {
                    out["baseWarning"] = json!(w);
                }
                Ok(Some(out))
            }
            (Plan::Match { .. }, Outcome::Match { frames, report }) => {
                let label = "Match Frames";
                // (the white balance applies after the conversion: the same one on both keeps them matched)
                let Some(wb) = job.frames.first().map(|f| f.settings.wb) else { return Ok(None) };
                if job.frames.first().and_then(|f| s.develop_of(f.id)).is_none_or(|d| d.wb != wb) {
                    return Ok(None);
                }
                let ops = matched_ops(s, job.frames.iter().skip(1).zip(frames), wb, label);
                let n = ops.len();
                if n > 0 {
                    s.commit(label, Op::Batch { ops })?;
                }
                Ok(Some(json!({"changed": n, "frames": report})))
            }
            _ => Err(bad(c, "the job and its reading don't belong together")),
        }
    }
}

fn matched_ops<'a>(s: &Session, frames: impl Iterator<Item = (&'a Frame, Option<Match>)>, wb: WhiteBalance, label: &str) -> Vec<Op> {
    frames
        .filter_map(|(f, m)| {
            let m = m?;
            let mut d = (*s.develop_of(f.id)?).clone();
            d.negative = m.negative;
            if m.applied {
                d.wb = wb;
            }
            s.develop_op(f.id, d, label)
        })
        .collect()
}
