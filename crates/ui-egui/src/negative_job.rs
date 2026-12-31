//! Convert Roll and Match Frames read and measure their scans off the UI thread, then set the
//! frames' settings in one undo step. Scripts and the CLI run the engine's inline commands.
use crate::LightcraftApp;
use crate::control::{self, Outcome};
use lightcraft_catalog::PhotoId;
use lightcraft_engine::cmd::NegativeJob;
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak, atomic::AtomicBool, atomic::Ordering};

pub(crate) const ROLL: &str = "develop.negativeRoll";
pub(crate) const MATCH: &str = "develop.negativeMatch";

/// The frames of each job still running, with its cancel flag (gone once the job is) and the
/// library its photo ids belong to.
#[derive(Default)]
pub(crate) struct Running(Vec<(Weak<AtomicBool>, u64, Vec<PhotoId>)>);

impl Running {
    /// Whether a job still running is about to set any of `photos` of `library`.
    pub(crate) fn holds(&self, library: u64, photos: &[PhotoId]) -> bool {
        self.0.iter().any(|(flag, of, ids)| {
            *of == library && flag.upgrade().is_some_and(|f| !f.load(Ordering::Relaxed)) && ids.iter().any(|id| photos.contains(id))
        })
    }
}

/// How a job ended: the command's answer or why it failed; `None` when it was stopped.
pub(crate) type End = Option<Result<Value, String>>;

/// Starts `command` ([`ROLL`] or [`MATCH`]) with its activity row → the number of frames it sets.
/// `then` runs when it ends.
pub(crate) fn start(
    app: &mut LightcraftApp,
    command: &'static str,
    params: &Value,
    then: impl FnOnce(&mut LightcraftApp, &egui::Context, End) + Send + 'static,
) -> Result<usize, String> {
    let job = NegativeJob::prepare(&mut app.session, command, params).map_err(|e| e.to_string())?;
    let targets = job.targets();
    // a stopped job sets nothing, so its frames are free at once
    app.negative_jobs.0.retain(|(flag, ..)| flag.upgrade().is_some_and(|f| !f.load(Ordering::Relaxed)));
    // (another library numbers its photos the same way: a job left from it holds none of these)
    let library = app.session.library_generation();
    if app.negative_jobs.0.iter().any(|(_, of, ids)| *of == library && ids.iter().any(|id| targets.contains(id))) {
        return Err(crate::i18n::tr("These frames are already being converted or matched").to_string());
    }
    let (label, kind, stale) = if command == ROLL {
        ("Converting negatives", "convertRoll", "Not converted: a frame was removed or changed while the scans were read")
    } else {
        ("Matching frames", "matchFrames", "Not matched: a frame was removed or changed while the scans were read")
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let count = targets.len();
    let running = (Arc::downgrade(&cancel), library, targets);
    let flag = cancel.clone();
    crate::tasks::spawn_tracked(
        app,
        label,
        kind,
        cancel,
        move |progress| (job.run(Some(&progress)).map_err(|e| e.to_string()), progress),
        move |app, ctx, (read, progress)| {
            if progress.is_cancelled() {
                return then(app, ctx, None);
            }
            let result = read.and_then(|read| {
                // `Null`: stale, which is told in the user's language
                app.session.execute_fn(command, |s| Ok(read.apply(s)?.unwrap_or(Value::Null))).map_err(|e| e.to_string())
            });
            let result = result.and_then(|v| if v.is_null() { Err(crate::i18n::tr(stale).to_string()) } else { Ok(v) });
            drop(flag);
            then(app, ctx, Some(result));
        },
    )?;
    app.negative_jobs.0.push(running);
    Ok(count)
}

/// [`ROLL`] or [`MATCH`] from the panel, a menu or a shortcut: a toast says how it went.
pub(crate) fn command(app: &mut LightcraftApp, command: &'static str, params: &Value) -> Result<Value, String> {
    let count = start(app, command, params, move |app, ctx, end| match end {
        Some(Ok(r)) if command == ROLL => app.toast(ctx, converted_text(&r)),
        Some(Ok(r)) => {
            let count = |unreadable: bool| {
                r["frames"].as_array().map_or(0, |f| f.iter().filter(|f| f["applied"] != true && (f["unreadable"] == true) == unreadable).count())
            };
            let (left, unread) = (count(false), count(true));
            if unread > 0 {
                app.toast(ctx, unreadable_text(unread));
            } else if left > 0 {
                let text = "{n} frames could not be matched: too different from this one, or nothing to measure";
                app.toast(ctx, crate::i18n::tr(text).replace("{n}", &left.to_string()));
            } else if let Some(n) = r["changed"].as_u64().filter(|n| *n > 0) {
                // the matched frames are not on screen: say that it happened
                app.toast(ctx, crate::i18n::tr_format!("Matched {n} frame{} to this one", crate::i18n::plural_s(n as usize), n = n));
            }
        }
        Some(Err(e)) => app.toast(ctx, e),
        None => {}
    })?;
    Ok(json!({"pending": true, "photos": count}))
}

/// [`ROLL`] or [`MATCH`] from the control channel: `reply` gets the command's answer when the job
/// ends.
pub(crate) fn ask(app: &mut LightcraftApp, command: &'static str, params: &Value, reply: Sender<Value>) -> Outcome {
    let answer = reply.clone();
    let started = start(app, command, params, move |_, _, end| {
        let response = match end {
            Some(Ok(v)) => control::success(v),
            Some(Err(e)) => control::failure(e),
            None => control::failure(format!("{command}: cancelled")),
        };
        // (a caller that gave up has no one to send to)
        let _ = answer.send(response);
    });
    match started {
        Ok(_) => Outcome::Later,
        Err(e) => Outcome::Done(control::failure(e)),
    }
}

/// Frames left as they were because their files could not be read.
fn unreadable_text(n: usize) -> String {
    crate::i18n::tr_format!("Left out {n} frame{}, file missing or damaged", crate::i18n::plural_s(n), n = n)
}

/// What Convert Roll answered, as the user reads it.
pub(crate) fn converted_text(r: &Value) -> String {
    let left_out = r["unreadable"].as_array().map_or(0, Vec::len);
    let text = measured_text(r);
    if left_out > 0 { format!("{text} · {}", unreadable_text(left_out)) } else { text }
}

fn measured_text(r: &Value) -> String {
    if let Some(w) = r["baseWarning"].as_str() {
        return crate::i18n::tr(w).to_string();
    }
    if let Some(n) = r["again"].as_u64() {
        return crate::i18n::tr("Measured again together with its roll of {n} frames").replace("{n}", &n.to_string());
    }
    let n = r["changed"].as_u64().unwrap_or(0);
    // Measure Each Frame runs the same job: it must not claim the frames were measured together
    if r["process"] == "frame" {
        return crate::i18n::tr("Converted {n} frames, each measured on its own").replace("{n}", &n.to_string());
    }
    if let Some(m) = r["with"].as_u64() {
        let text = if n == 1 {
            "Converted, measured with {m} frames of its roll converted before"
        } else {
            "Converted {n} frames, measured with {m} of their roll converted before"
        };
        return crate::i18n::tr(text).replace("{n}", &n.to_string()).replace("{m}", &m.to_string());
    }
    let from_border = r["frames"].as_array().map_or(0, |f| f.iter().filter(|f| f["measuredBase"] == "border").count());
    if from_border > 0 {
        crate::i18n::tr("Converted {n} frames as one roll, the film base taken from the border on {b}")
            .replace("{n}", &n.to_string())
            .replace("{b}", &from_border.to_string())
    } else {
        crate::i18n::tr("Converted {n} frames as one roll").replace("{n}", &n.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn app() -> (LightcraftApp, Vec<PhotoId>) {
        let mut app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), crate::Services::default());
        let ids: Vec<PhotoId> = app.session.visible().iter().take(3).copied().collect();
        app.run("library.select", json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
        (app, ids)
    }

    fn finish(app: &mut LightcraftApp) {
        assert!(crate::tasks::wait(app, &egui::Context::default(), std::time::Duration::from_secs(120)));
        assert!(app.session.activity.list().is_empty(), "the row goes with the job");
    }

    fn converted(app: &LightcraftApp, ids: &[PhotoId]) -> usize {
        ids.iter().filter(|id| app.session.develop_of(**id).unwrap().negative.enabled).count()
    }

    #[test]
    fn a_roll_converts_and_matches_off_the_ui_thread_with_the_commands_own_results() {
        let (mut app, ids) = app();
        let (mut script, _) = self::app();
        let negatives = |app: &LightcraftApp| ids.iter().map(|id| app.session.develop_of(*id).unwrap().negative.clone()).collect::<Vec<_>>();
        for command in [ROLL, MATCH] {
            let before = app.session.commits();
            assert_eq!(app.run(command, json!({})).unwrap()["pending"], true);
            assert_eq!(app.session.commits(), before, "read off the UI thread");
            assert!(app.session.activity.list()[0].cancellable);
            assert!(app.run(command, json!({})).is_err(), "not twice over the same frames");
            finish(&mut app);
            script.session.execute(command, &json!({})).unwrap();
            assert_eq!(negatives(&app), negatives(&script), "{command}");
        }
        app.run("edit.undo", json!({})).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(converted(&app, &ids), 0, "one undo step each");
    }

    #[test]
    fn a_scan_converted_after_its_roll_is_said_to_be_measured_with_it() {
        let (mut app, ids) = app();
        app.run("library.select", json!({"ids": [ids[0].0, ids[1].0]})).unwrap();
        app.run(ROLL, json!({})).unwrap();
        finish(&mut app);
        app.run("library.select", json!({"ids": [ids[2].0]})).unwrap();
        assert_eq!(app.run("photo.convertNegative", json!({})).unwrap()["pending"], true);
        finish(&mut app);
        let told = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert!(converted(&app, &ids) == 3 && told.contains("2 frames of its roll"), "{told}");
    }

    #[test]
    fn a_job_left_from_another_library_holds_no_frames_of_this_one() {
        let (mut app, ids) = app();
        app.run(ROLL, json!({})).unwrap();
        // another library, whose photos have the same ids
        let (mut other, _) = self::app();
        std::mem::swap(&mut app.session, &mut other.session);
        app.run(ROLL, json!({})).unwrap();
        finish(&mut app);
        assert_eq!(converted(&app, &ids), ids.len());
    }

    #[test]
    fn a_stopped_job_or_a_lost_frame_sets_nothing() {
        let (mut app, ids) = app();
        let before = app.session.commits();
        app.run(ROLL, json!({})).unwrap();
        let row = app.session.activity.list()[0].id;
        app.session.activity.cancel(row).unwrap();
        finish(&mut app);
        assert_eq!((app.session.commits(), converted(&app, &ids)), (before, 0));

        app.run(ROLL, json!({})).unwrap();
        app.session.execute("photo.delete", &json!({"ids": [ids[2].0]})).unwrap();
        let before = app.session.commits();
        finish(&mut app);
        assert_eq!((app.session.commits(), converted(&app, &ids)), (before, 0));
        assert!(app.ui.toast.is_some(), "the user is told");
    }
}
