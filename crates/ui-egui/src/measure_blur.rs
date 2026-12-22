//! Measure Blur reads and measures the full-size scan off the UI thread, then sets Scan Deblur.
use crate::LightcraftApp;
use lightcraft_engine::cmd::BlurMeasure;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

const LABEL: &str = "Measuring blur";

pub(crate) fn command(app: &mut LightcraftApp, params: &Value) -> Result<Value, String> {
    if app.tasks.is_running(LABEL) {
        return Err("Measure Blur is already running".into());
    }
    let job = BlurMeasure::prepare(&mut app.session, params).map_err(|e| e.to_string())?;
    let library = app.session.library_generation();
    crate::tasks::spawn_tracked(
        app,
        LABEL,
        "measureBlur",
        Arc::new(AtomicBool::new(false)),
        move |progress| {
            let src = job.source.load()?;
            // `None`: stopped, which needs no message
            if progress.is_cancelled() {
                return Ok(None);
            }
            let radius = job.radius(&src).map_err(|e| e.to_string())?;
            Ok::<_, String>((!progress.is_cancelled()).then_some((job, radius)))
        },
        move |app, ctx, result| {
            let done = match result {
                Ok(None) => return,
                Ok(Some(_)) if app.session.library_generation() != library => return,
                Ok(Some((job, radius))) => {
                    app.session.execute_fn("develop.negativeMeasureBlur", |s| job.apply(s, radius)).map(|_| ()).map_err(|e| e.to_string())
                }
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                app.toast(ctx, e);
            }
        },
    )?;
    Ok(json!({"pending": true}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn measuring_leaves_the_ui_free_and_keeps_edits_made_meanwhile() {
        let mut app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), crate::Services::default());
        app.run("develop.negative", json!({})).unwrap();
        let id = app.session.active().unwrap();
        let before = app.session.commits();
        assert_eq!(app.run("develop.negativeMeasureBlur", json!({"amount": 40})).unwrap()["pending"], true);
        assert_eq!(app.session.commits(), before, "measured off the UI thread");
        app.run("develop.set", json!({"control": "negative.exposure", "value": 0.5})).unwrap();
        assert!(crate::tasks::wait_for(&mut app, &egui::Context::default(), LABEL, std::time::Duration::from_secs(120)));
        let n = app.session.develop_of(id).unwrap().negative.clone();
        assert_eq!((n.deblur, n.exposure), (40.0, 0.5));
    }
}
