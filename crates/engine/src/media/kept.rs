//! What negative conversion read from a scan, kept after the decoded source itself has gone.
//!
//! A preview-size source is about 50 MB and a roll is 36 of them, so the source cache holds only a
//! few: converting a roll again, or matching its frames, decoded every raw file a second time.
//! Those need only the measurement samples (a few MB a frame) and the thinned pixels Match
//! compares, which are kept here, each under the settings it was read with and the file it was read
//! from. A changed file, camera profile or hot pixel setting reads the scan again.

use std::sync::Arc;

use lightcraft_catalog::Photo;
use lightcraft_pipeline::negative::film::Samples;

use super::{HashMap, MediaCache, PhotoId, Rgb32f, SourceInfo, SourceLevel, SourceRef};

#[derive(Default)]
pub(crate) struct KeptScans {
    by_photo: HashMap<PhotoId, Scan>,
    tick: u64,
}

struct Scan {
    file: String,
    info: SourceInfo,
    samples: Option<(String, Arc<Samples>)>,
    picked: Option<(String, Arc<Rgb32f>)>,
    used: u64,
}

impl Scan {
    fn bytes(&self) -> usize {
        let samples = self.samples.as_ref().map_or(0, |(_, s)| (s.inner.capacity() + s.layout.capacity()) * 12);
        let picked = self.picked.as_ref().map_or(0, |(_, p)| p.data.capacity() * 12);
        samples + picked
    }
}

impl KeptScans {
    pub(crate) fn remove(&mut self, id: PhotoId) {
        self.by_photo.remove(&id);
    }

    pub(crate) fn clear(&mut self) {
        self.by_photo.clear();
    }

    pub(crate) fn bytes(&self) -> usize {
        self.by_photo.values().map(Scan::bytes).sum()
    }

    fn scan(&mut self, id: PhotoId, file: &str) -> Option<&mut Scan> {
        self.tick += 1;
        let tick = self.tick;
        let s = self.by_photo.get_mut(&id).filter(|s| s.file == file)?;
        s.used = tick;
        Some(s)
    }

    /// Drop the least recently used scans until the rest fit `budget` bytes.
    pub(crate) fn trim(&mut self, budget: usize) {
        let mut held = self.bytes();
        while held > budget {
            let Some(oldest) = self.by_photo.iter().min_by_key(|(_, s)| s.used).map(|(id, _)| *id) else { break };
            held = held.saturating_sub(self.by_photo.remove(&oldest).map_or(0, |s| s.bytes()));
        }
    }
}

impl MediaCache {
    /// What identifies the preview-size pixels of photo `p`: its file as it is on disk and how it
    /// is decoded. `None` when that cannot be said (no file, offline original): nothing is kept.
    pub(crate) fn scan_file(&mut self, p: &Photo) -> Option<String> {
        let SourceRef::File { path, max_edge, camera_profile, outliers, denoise, .. } = self.source_ref_uncached(p, SourceLevel::Preview) else {
            return None;
        };
        let meta = std::fs::metadata(&path).ok()?;
        let modified = meta.modified().ok()?;
        let profile = camera_profile.map(|(id, _)| id);
        let denoise = denoise.map(|(spec, _)| spec.key);
        Some(format!("{path}|{}|{modified:?}|{max_edge}|{profile:?}|{outliers}|{denoise:?}", meta.len()))
    }

    pub(crate) fn kept_info(&mut self, id: PhotoId, file: &str) -> Option<SourceInfo> {
        self.kept.scan(id, file).map(|s| s.info.clone())
    }

    pub(crate) fn kept_samples(&mut self, id: PhotoId, file: &str, key: &str) -> Option<Arc<Samples>> {
        self.kept.scan(id, file)?.samples.as_ref().filter(|(k, _)| k == key).map(|(_, s)| s.clone())
    }

    pub(crate) fn kept_picked(&mut self, id: PhotoId, file: &str, key: &str) -> Option<Arc<Rgb32f>> {
        self.kept.scan(id, file)?.picked.as_ref().filter(|(k, _)| k == key).map(|(_, p)| p.clone())
    }

    /// Note what photo `id`'s decoder said of its colour, before keeping what was read from it.
    pub(crate) fn keep_info(&mut self, id: PhotoId, file: &str, info: &SourceInfo) {
        // only what a negative's scan space is made of: the rest may hold large tables
        let info = SourceInfo { raw: info.raw, develop_matrix: info.develop_matrix, develop_wb: info.develop_wb, ..SourceInfo::default() };
        if self.kept.scan(id, file).is_none() {
            let used = self.kept.tick;
            self.kept.by_photo.insert(id, Scan { file: file.to_string(), info, samples: None, picked: None, used });
        }
    }

    pub(crate) fn keep_samples(&mut self, id: PhotoId, file: &str, key: String, samples: Arc<Samples>) {
        if let Some(s) = self.kept.scan(id, file) {
            s.samples = Some((key, samples));
            self.trim_kept();
        }
    }

    pub(crate) fn keep_picked(&mut self, id: PhotoId, file: &str, key: String, picked: Arc<Rgb32f>) {
        if let Some(s) = self.kept.scan(id, file) {
            s.picked = Some((key, picked));
            self.trim_kept();
        }
    }

    /// Kept scans take at most half of the cache share (a roll of 36 is about 290 MB), and the
    /// other caches give way to them.
    fn trim_kept(&mut self) {
        self.kept.trim(self.budget / 2);
        self.enforce_budget();
    }
}
