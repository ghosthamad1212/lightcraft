//! One background thread that runs the engine's render jobs, newest request first.
//!
//! A phone has few cores and little memory, so pictures are rendered one at a time: the one the
//! person asked for last is the one they are looking at. Requests nobody wants any more are dropped
//! by [`Worker::forget_pending`] before they run.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use lightcraft_engine::media::{RenderJob, RenderResult};

/// What a request is for, so a frontend can tell results apart and not ask twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Want {
    pub photo: u64,
    /// The box the picture was asked to fit, in pixels.
    pub width: usize,
    pub height: usize,
    /// Which edit of the photo it shows ([`crate::edit_of`]): a picture of an older edit is stale.
    pub edit: u64,
    /// The photo as it was before any edit (the Before view).
    pub before: bool,
}

impl Want {
    /// The same picture of the photo, whatever edit it shows.
    fn same_view(&self, other: &Want) -> bool {
        self.photo == other.photo && self.width == other.width && self.height == other.height && self.before == other.before
    }
}

#[derive(Default)]
struct Queue {
    jobs: Vec<(Want, RenderJob)>,
    running: usize,
    stop: bool,
}

/// The render thread and its queue.
pub struct Worker {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    results: Receiver<(Want, RenderResult)>,
    asked: HashSet<Want>,
    /// False when the system refused the thread: [`Worker::finished`] runs the jobs itself.
    threaded: bool,
}

impl Worker {
    /// Start the thread. `ctx` is asked to repaint when a picture is ready. Without a thread (the
    /// system refused one), jobs run on the calling thread in [`Worker::finished`].
    pub fn start(ctx: egui::Context) -> Worker {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (tx, results) = channel();
        let q = Arc::clone(&queue);
        let spawned = std::thread::Builder::new().name("touch-render".into()).spawn(move || run(&q, &tx, &ctx));
        let threaded = match spawned {
            Ok(_) => true,
            Err(e) => {
                log::error!("touch: no render thread ({e}); rendering on the UI thread");
                false
            }
        };
        Worker { queue, results, asked: HashSet::new(), threaded }
    }

    /// Queue `job`, unless the same picture is already asked for.
    pub fn ask(&mut self, want: Want, job: RenderJob) {
        if !self.asked.insert(want) {
            return;
        }
        let (lock, wake) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            // a render of an earlier edit that hasn't started is no longer wanted (a slider drag asks every frame)
            let asked = &mut self.asked;
            q.jobs.retain(|(w, _)| {
                let stale = w.same_view(&want) && w.edit != want.edit;
                if stale {
                    asked.remove(w);
                }
                !stale
            });
            q.jobs.push((want, job));
            wake.notify_one();
        }
    }

    /// True when `want` was asked for and hasn't arrived yet.
    pub fn asked(&self, want: &Want) -> bool {
        self.asked.contains(want)
    }

    /// Drop every request that hasn't started.
    pub fn forget_pending(&mut self) {
        if let Ok(mut q) = self.queue.0.lock() {
            for (want, _) in q.jobs.drain(..) {
                self.asked.remove(&want);
            }
        }
    }

    /// True while a job is queued or running.
    pub fn busy(&self) -> bool {
        self.queue.0.lock().map(|q| !q.jobs.is_empty() || q.running > 0).unwrap_or(false) || !self.asked.is_empty()
    }

    /// The results that arrived since the last call.
    pub fn finished(&mut self) -> Vec<(Want, RenderResult)> {
        let mut out: Vec<_> = self.results.try_iter().collect();
        if !self.threaded {
            let jobs = self.queue.0.lock().map(|mut q| std::mem::take(&mut q.jobs)).unwrap_or_default();
            out.extend(jobs.into_iter().rev().map(|(want, job)| (want, job.run())));
        }
        for (want, _) in &out {
            self.asked.remove(want);
        }
        out
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.stop = true;
            q.jobs.clear();
        }
        wake.notify_all();
    }
}

/// The thread: take the newest job, run it outside the lock, send the result.
fn run(queue: &(Mutex<Queue>, Condvar), tx: &Sender<(Want, RenderResult)>, ctx: &egui::Context) {
    let (lock, wake) = queue;
    loop {
        let next = {
            let Ok(mut q) = lock.lock() else { return };
            while q.jobs.is_empty() && !q.stop {
                q = match wake.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
            if q.stop {
                return;
            }
            q.running += 1;
            q.jobs.pop()
        };
        let Some((want, job)) = next else { continue };
        let result = job.run();
        let sent = tx.send((want, result));
        if let Ok(mut q) = lock.lock() {
            q.running -= 1;
        }
        if sent.is_err() {
            return;
        }
        ctx.request_repaint();
    }
}
