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

mod editor;
mod importer;
mod library;
mod textures;
mod viewer;
pub mod worker;

use std::path::PathBuf;

use lightcraft_engine::Session;
use lightcraft_engine::catalog::PhotoId;
use lightcraft_ui_egui::i18n::{dropped_import_failed, dropped_photos_added, tr};
use serde_json::json;

pub use editor::{Control, Editor, Tool};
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
    editor: Editor,
    textures: textures::Textures,
    worker: worker::Worker,
    notice: Option<Notice>,
    import: Option<importer::Import>,
    /// Files waiting for the running import to finish.
    queued: Vec<PathBuf>,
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
            editor: Editor::default(),
            textures: textures::Textures::default(),
            worker: worker::Worker::start(ctx.clone()),
            notice: None,
            import: None,
            queued: Vec::new(),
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
        self.end_drag();
        self.screen = Screen::Library;
    }

    /// A slider drag still open (the photo changed under it, or the viewer closed) ends as it is.
    fn end_drag(&mut self) {
        if self.editor.dragging.take().is_some()
            && let Err(e) = self.session.execute("develop.endInteraction", &json!({}))
        {
            log::warn!("touch: ending a slider drag: {e}");
        }
    }

    /// Undo or redo the last edit (`edit.undo` / `edit.redo`).
    pub fn undo(&mut self, redo: bool) {
        self.end_drag();
        let command = if redo { "edit.redo" } else { "edit.undo" };
        if let Err(e) = self.session.execute(command, &json!({})) {
            log::info!("touch: {command}: {e}");
        }
    }

    /// Show the photo `step` places away in the viewer (negative: earlier). Stays put at either end.
    pub fn step(&mut self, step: isize) {
        let Screen::Viewer(i) = self.screen else { return };
        let n = self.photos().len();
        let next = i.saturating_add_signed(step).min(n.saturating_sub(1));
        if next != i {
            self.end_drag();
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
    /// or a drop on the desktop preview). The files are read on a thread of their own and join the
    /// library a batch at a time between frames; a notice says how it went once it is done. An
    /// import already running finishes first: these files wait for it.
    pub fn import_paths(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        if paths.is_empty() {
            return;
        }
        self.queued.extend(paths.iter().cloned());
        self.start_import(ctx);
    }

    fn start_import(&mut self, ctx: &egui::Context) {
        if self.import.is_some() || self.queued.is_empty() {
            return;
        }
        let list: Vec<String> = self.queued.drain(..).map(|p| p.to_string_lossy().into_owned()).collect();
        match importer::Import::start(&mut self.session, list, ctx) {
            Ok(run) => self.import = Some(run),
            Err(e) => self.say(dropped_import_failed(&e), ctx.input(|i| i.time)),
        }
    }

    /// Files read and files found by the import running now.
    pub fn importing(&self) -> Option<(usize, usize)> {
        self.import.as_ref().map(|i| (i.done.load(std::sync::atomic::Ordering::Relaxed), i.total.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// Add what the import thread has readied; at its end, say how it went.
    fn import_step(&mut self, ctx: &egui::Context, now: f64) {
        let Some(run) = self.import.as_mut() else { return };
        if let importer::Step::Running = run.step(&mut self.session) {
            return;
        }
        let text = match (&run.error, run.added, run.failed) {
            (Some(e), 0, _) => dropped_import_failed(e),
            (_, 0, f) if f > 0 => dropped_import_failed(tr("the files are not photos LightCraft can read")),
            (_, n, _) => dropped_photos_added(n),
        };
        self.import = None;
        self.say(text, now);
        self.start_import(ctx);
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
        self.import.is_some() || self.worker.busy()
    }

    /// Draw one frame into `ui`, which covers the whole screen.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let now = ui.input(|i| i.time);
        self.import_step(&ui.ctx().clone(), now);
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
        if let Some((done, total)) = self.importing() {
            let text = format!("{} {done} / {total}", tr("Importing"));
            self.notice = Some(Notice { text, until: now + NOTICE_SECONDS });
        }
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

/// Which edit photo `id` is at: its develop settings are replaced (a new `Arc`) by every change,
/// edit, undo or redo, so their address tells one edit from the next while the photo keeps them.
pub fn edit_of(s: &Session, id: PhotoId) -> u64 {
    s.catalog.photo(id).map_or(0, |p| std::sync::Arc::as_ptr(&p.develop) as usize as u64)
}

/// The smallest side of anything a finger has to hit, in points (Apple's and Google's guidance
/// agree on about 44–48).
pub const HIT: f32 = 48.0;
