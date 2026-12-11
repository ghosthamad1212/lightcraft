//! The touch UI driven headlessly, frame by frame, with real engine sessions.

mod editing;
mod screens;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lightcraft_engine::Session;
use lightcraft_engine::export::{ExportOptions, export_photo};
use lightcraft_ui_egui::headless::HeadlessView;
use lightcraft_ui_touch::{Host, NoPicker, TouchApp};
use serde_json::json;

/// An iPhone-sized screen, in points, at 3 pixels per point.
pub const PHONE: egui::Vec2 = egui::vec2(390.0, 844.0);
pub const PPP: f32 = 3.0;

/// The app in a headless window, with a clock that moves one frame per step.
pub struct Phone {
    pub view: HeadlessView,
    pub app: TouchApp,
    pub time: f64,
}

impl Phone {
    pub fn new(session: Session) -> Phone {
        Phone::with_host(session, Box::new(NoPicker))
    }

    pub fn with_host(session: Session, host: Box<dyn Host>) -> Phone {
        let view = HeadlessView::new();
        let app = TouchApp::new(session, &view.ctx, host);
        let mut phone = Phone { view, app, time: 0.0 };
        phone.frame(vec![]);
        phone
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        let raw = HeadlessView::raw_input(PHONE, PPP, self.time, events);
        let app = &mut self.app;
        self.view.run(raw, |ui| app.ui(ui));
    }

    /// Frames until every render asked for has arrived (and been asked for by a later frame).
    pub fn settle(&mut self) {
        let start = Instant::now();
        loop {
            self.frame(vec![]);
            if !self.app.busy() {
                self.frame(vec![]);
                if !self.app.busy() {
                    return;
                }
            }
            if start.elapsed() > Duration::from_secs(120) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A finger down at `at`, moved by `by` over a few frames, and lifted.
    pub fn drag(&mut self, at: egui::Pos2, by: egui::Vec2) {
        self.frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
        let steps = 6;
        for k in 1..=steps {
            let p = at + by * (k as f32 / steps as f32);
            self.frame(vec![egui::Event::PointerMoved(p)]);
        }
        self.frame(vec![press(at + by, false)]);
        self.frame(vec![egui::Event::PointerGone]);
    }

    pub fn tap(&mut self, at: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
        self.frame(vec![press(at, false)]);
        self.frame(vec![egui::Event::PointerGone]);
        // past the double-tap window, so the next tap is a tap of its own
        self.time += 0.5;
    }

    pub fn double_tap(&mut self, at: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(at), press(at, true)]);
        self.frame(vec![press(at, false)]);
        self.frame(vec![press(at, true)]);
        self.frame(vec![press(at, false)]);
        self.frame(vec![egui::Event::PointerGone]);
    }

    /// Two fingers around `centre` moving apart from `from` to `to` points between them.
    pub fn pinch(&mut self, centre: egui::Pos2, from: f32, to: f32) {
        let touch = |id: u64, phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None };
        let at = |d: f32| (centre - egui::vec2(d / 2.0, 0.0), centre + egui::vec2(d / 2.0, 0.0));
        let (a, b) = at(from);
        // as egui-winit does, the first finger also moves the pointer (a gesture starts from it)
        self.frame(vec![egui::Event::PointerMoved(a), touch(0, egui::TouchPhase::Start, a), touch(1, egui::TouchPhase::Start, b)]);
        for k in 1..=6 {
            let (a, b) = at(from + (to - from) * k as f32 / 6.0);
            self.frame(vec![touch(0, egui::TouchPhase::Move, a), touch(1, egui::TouchPhase::Move, b)]);
        }
        let (a, b) = at(to);
        self.frame(vec![touch(0, egui::TouchPhase::End, a), touch(1, egui::TouchPhase::End, b), egui::Event::PointerGone]);
        self.frame(vec![]);
    }

    pub fn text(&self) -> Vec<String> {
        self.view.painted_text()
    }

    pub fn shows(&self, text: &str) -> bool {
        self.text().iter().any(|t| t.contains(text))
    }
}

fn press(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
}

/// A fresh, empty folder under the system's temporary folder.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lightcraft-ui-touch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `n` demo photos written as JPEG files into `dir`, as a picker would leave them.
pub fn demo_jpegs(dir: &Path, n: usize) -> Vec<PathBuf> {
    let mut demo = Session::with_demo();
    let ids = demo.visible_cloned();
    let Ok(o) = ExportOptions::from_params(&json!({"format": "jpg", "longEdge": 900, "quality": 85})) else { return vec![] };
    ids.iter()
        .take(n)
        .enumerate()
        .filter_map(|(i, &id)| {
            let e = export_photo(&mut demo, id, &o, i + 1).ok()?;
            let path = dir.join(format!("IMG_{:04}.jpg", i + 1));
            std::fs::write(&path, &e.bytes).ok()?;
            Some(path)
        })
        .collect()
}

/// A session over a library folder on disk.
pub fn disk_session(dir: &Path) -> Session {
    let mut s = Session::new().with_fs().with_system_clock();
    if let Err(e) = s.open_library(dir, false) {
        eprintln!("opening the test library: {e}");
    }
    s
}
