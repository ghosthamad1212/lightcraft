//! LightCraft's touch-first editor for phones.
//!
//! The screens a phone shows (the library grid and the full-screen viewer), sized and driven for
//! fingers. Nothing here is platform code: a shell (Android activity, iOS app, the desktop preview
//! in `examples/`) owns the window and hands this crate a [`Host`] for what only the platform can do,
//! such as opening the system photo picker. The same code runs in tests, headlessly.
//!
//! Engine state changes only through commands ([`Session::execute`]); pictures come from the
//! engine's render jobs, run on one worker thread ([`worker`]). See `docs/mobile-architecture.md`.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod library;
mod textures;
mod viewer;
pub mod worker;

use std::path::PathBuf;

use lightcraft_engine::Session;
use lightcraft_engine::catalog::PhotoId;
use lightcraft_ui_egui::i18n::{dropped_import_failed, dropped_photos_added, tr};
use serde_json::json;

pub use viewer::Viewer;

/// What only the platform can do. The shell implements it; the UI calls it.
pub trait Host {
    /// Open the system photo picker. `Ok` when it opened: the photos the person picks arrive later
    /// through [`TouchApp::import_paths`], copied into the app's own storage. `Err` says why there
    /// is no picker (shown to the person as it is).
    fn pick_photos(&mut self) -> Result<(), String>;
}

/// A host with no photo picker (tests, and the desktop preview, which imports dropped files).
pub struct NoPicker;

impl Host for NoPicker {
    fn pick_photos(&mut self) -> Result<(), String> {
        Err(tr("This build has no photo picker. Drop photos on the window to import them.").to_string())
    }
}

/// Which screen is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Library,
    /// The full-screen viewer, at this position in the library's order.
    Viewer(usize),
}

/// A short message at the bottom of the screen.
struct Notice {
    text: String,
    until: f64,
}

/// How long a notice stays, in seconds.
const NOTICE_SECONDS: f64 = 4.0;

/// The phone app's state: the engine session, the screen, and the pictures on screen.
pub struct TouchApp {
    pub session: Session,
    host: Box<dyn Host>,
    screen: Screen,
    viewer: Viewer,
    textures: textures::Textures,
    worker: worker::Worker,
    notice: Option<Notice>,
}

impl TouchApp {
    /// An app over `session`, drawing into `ctx`, asking `host` for platform services.
    pub fn new(session: Session, ctx: &egui::Context, host: Box<dyn Host>) -> TouchApp {
        lightcraft_ui_egui::theme::install_fonts(ctx);
        lightcraft_ui_egui::theme::apply(ctx);
        TouchApp {
            session,
            host,
            screen: Screen::Library,
            viewer: Viewer::default(),
            textures: textures::Textures::default(),
            worker: worker::Worker::start(ctx.clone()),
            notice: None,
        }
    }

    /// The screen showing now.
    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The photos in the library's current order.
    pub fn photos(&mut self) -> Vec<PhotoId> {
        self.session.visible_cloned()
    }

    /// The message showing at the bottom of the screen, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_ref().map(|n| n.text.as_str())
    }

    /// Open the viewer at position `index` of the library (clamped to the library).
    pub fn open(&mut self, index: usize) {
        let n = self.photos().len();
        if n == 0 {
            return;
        }
        let index = index.min(n - 1);
        self.viewer.reset();
        self.screen = Screen::Viewer(index);
        self.select(index);
    }

    /// Back to the library.
    pub fn close_viewer(&mut self) {
        self.screen = Screen::Library;
    }

    /// Show the photo `step` places away in the viewer (negative: earlier). Stays put at either end.
    pub fn step(&mut self, step: isize) {
        let Screen::Viewer(i) = self.screen else { return };
        let n = self.photos().len();
        let next = i.saturating_add_signed(step).min(n.saturating_sub(1));
        if next != i {
            self.viewer.reset();
            self.screen = Screen::Viewer(next);
            self.select(next);
        }
    }

    /// Make the photo at `index` the active photo, through the engine's command, so automation and
    /// a later editor see the same photo.
    fn select(&mut self, index: usize) {
        let Some(id) = self.photos().get(index).copied() else { return };
        if let Err(e) = self.session.execute("library.select", &json!({"ids": [id.0], "active": id.0})) {
            log::warn!("touch: selecting photo {}: {e}", id.0);
        }
    }

    /// Import photo files the host has put in the app's storage (after a pick, a share to the app,
    /// or a drop on the desktop preview). Says how it went in a notice. Returns how many were added.
    pub fn import_paths(&mut self, paths: &[PathBuf], now: f64) -> usize {
        if paths.is_empty() {
            return 0;
        }
        let list: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        match self.session.execute("library.import", &json!({"paths": list})) {
            Ok(report) => {
                let added = report.get("imported").and_then(|v| v.as_array()).map_or(0, Vec::len);
                self.say(dropped_photos_added(added), now);
                added
            }
            Err(e) => {
                self.say(dropped_import_failed(&e.to_string()), now);
                0
            }
        }
    }

    /// Ask the host for its photo picker; a host without one says why.
    fn pick(&mut self, now: f64) {
        if let Err(why) = self.host.pick_photos() {
            self.say(why, now);
        }
    }

    fn say(&mut self, text: String, now: f64) {
        self.notice = Some(Notice { text, until: now + NOTICE_SECONDS });
    }

    /// The app is going to the background, where the system may end it without warning: write
    /// every pending library change now.
    pub fn on_pause(&mut self) {
        // `persist` hands the changes to the journal's own thread; `flush_log` waits until they are on disk
        if let Err(e) = self.session.persist().and_then(|()| self.session.flush_log()) {
            log::error!("touch: saving the library before pausing: {e}");
        }
    }

    /// The system is short of memory: let go of every picture and decoded source. What is on
    /// screen is asked for again on the next frame.
    pub fn on_memory_warning(&mut self) {
        self.textures.clear();
        self.worker.forget_pending();
        self.session.media.clear_sources();
    }

    /// The viewer's zoom, pan and swipe.
    pub fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// The size in pixels of the largest picture held as a texture.
    pub fn largest_picture(&self) -> [usize; 2] {
        self.textures.largest()
    }

    /// Bytes of pictures held as textures now (for tests and the memory report).
    pub fn texture_bytes(&self) -> usize {
        self.textures.bytes()
    }

    /// True while renders are queued or running.
    pub fn busy(&self) -> bool {
        self.worker.busy()
    }

    /// Draw one frame into `ui`, which covers the whole screen.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        for (want, result) in self.worker.finished() {
            self.session.accept(&result);
            self.textures.receive(ui.ctx(), want, result);
        }
        let photos = self.photos();
        if let Screen::Viewer(i) = self.screen
            && i >= photos.len()
        {
            self.screen = Screen::Library;
        }
        match self.screen {
            Screen::Library => self.library_ui(ui, &photos, now),
            Screen::Viewer(i) => self.viewer_ui(ui, &photos, i),
        }
        self.textures.evict(ui.ctx().cumulative_frame_nr());
        self.session.persist_if_dirty();
        self.notice_ui(ui, now);
    }

    fn notice_ui(&mut self, ui: &mut egui::Ui, now: f64) {
        let Some(notice) = &self.notice else { return };
        if now > notice.until {
            self.notice = None;
            return;
        }
        let t = lightcraft_ui_egui::theme::Tokens::get(ui.ctx());
        let screen = ui.max_rect();
        let galley = ui.painter().layout(notice.text.clone(), t.font(15.0), t.text, screen.width() - 64.0);
        let size = galley.size() + egui::vec2(32.0, 20.0);
        let rect = egui::Rect::from_center_size(egui::pos2(screen.center().x, screen.bottom() - 48.0 - size.y / 2.0), size);
        ui.painter().rect_filled(rect, size.y / 2.0, t.chrome.gamma_multiply(0.95));
        ui.painter().galley(rect.min + egui::vec2(16.0, 10.0), galley, t.text);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((notice.until - now).max(0.0)));
    }
}

/// The smallest side of anything a finger has to hit, in points (Apple's and Google's guidance
/// agree on about 44–48).
pub const HIT: f32 = 48.0;
