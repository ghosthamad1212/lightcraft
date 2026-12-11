//! Importing off the UI thread, as the desktop app's import does.
//!
//! The file work (reading, probing, hashing each file) runs on its own thread in batches through
//! the engine's [`ImportJob`]; each readied batch joins the library between frames through the
//! `library.import` command ([`Session::execute_fn`]), so a pick of a hundred raw files never
//! stops the screen. The batches end as one undo step.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use lightcraft_engine::Session;
use lightcraft_engine::import::{ImportJob, ImportOptions, Prepared};

/// An import in progress.
pub struct Import {
    batches: Receiver<Prepared>,
    cancel: Arc<AtomicBool>,
    pub total: Arc<AtomicUsize>,
    pub done: Arc<AtomicUsize>,
    opts: ImportOptions,
    now: String,
    undo0: usize,
    /// Photos added so far, and files that could not be added.
    pub added: usize,
    pub failed: usize,
    /// The first error a batch reported.
    pub error: Option<String>,
}

/// How an import step went.
pub enum Step {
    Running,
    Finished,
}

impl Import {
    /// Start importing `paths` (files the host put in the app's storage).
    pub fn start(s: &mut Session, paths: Vec<String>, ctx: &egui::Context) -> Result<Import, String> {
        let mut job = ImportJob::new(s, ImportOptions::default()).map_err(|e| e.to_string())?;
        let (opts, now) = (job.opts.clone(), job.now().to_string());
        let (total, done) = (job.total.clone(), job.done.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, batches) = channel();
        let (stop, ctx) = (cancel.clone(), ctx.clone());
        let work = move || {
            let files = job.expand(&paths);
            for chunk in files.chunks(lightcraft_engine::import::batch_size()) {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(prepared) = lightcraft_engine::guard::catch("import", || job.prepare_files(chunk.to_vec(), &stop)) else { break };
                if let Err(unsent) = tx.send(prepared) {
                    // nobody will add these: take back what a Move placed
                    unsent.0.rollback();
                    break;
                }
                ctx.request_repaint();
            }
            ctx.request_repaint();
        };
        std::thread::Builder::new().name("touch-import".into()).spawn(work).map_err(|e| e.to_string())?;
        Ok(Import { batches, cancel, total, done, opts, now, undo0: s.undo.len(), added: 0, failed: 0, error: None })
    }

    /// Add the batches readied since the last frame. `Finished` once the thread is done and every
    /// batch is in; the steps are then one undo step.
    pub fn step(&mut self, s: &mut Session) -> Step {
        loop {
            match self.batches.try_recv() {
                Ok(prepared) => self.commit(s, prepared),
                Err(TryRecvError::Empty) => return Step::Running,
                Err(TryRecvError::Disconnected) => {
                    let steps = s.undo.len().saturating_sub(self.undo0);
                    s.merge_undo(steps, &lightcraft_ui_egui::i18n::dropped_photos_added(self.added));
                    return Step::Finished;
                }
            }
        }
    }

    fn commit(&mut self, s: &mut Session, prepared: Prepared) {
        let (opts, now) = (&self.opts, self.now.as_str());
        let r = s.execute_fn("library.import", |s| {
            let report = lightcraft_engine::import::commit_prepared(s, opts, now, prepared)?;
            lightcraft_engine::cmd::library::import_batch_done(s, report, None, None)
        });
        match r {
            Ok(v) => {
                let len = |k: &str| v[k].as_array().map_or(0, Vec::len);
                self.added += len("imported") + len("restored");
                self.failed += len("failed");
            }
            Err(e) => {
                self.error.get_or_insert_with(|| e.to_string());
            }
        }
    }
}

impl Drop for Import {
    /// A dropped import (the app closing) stops its thread at the next file.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
