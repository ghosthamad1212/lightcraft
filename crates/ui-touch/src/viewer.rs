//! The full-screen viewer: one photo on black, swipe for the next, pinch or double tap to zoom.
//!
//! The photo is rendered at the screen's size in pixels (never the original's), and so are its two
//! neighbours once it has arrived, so a swipe shows the next photo at once.

use lightcraft_engine::catalog::PhotoId;
use lightcraft_ui_egui::i18n::tr;
use lightcraft_ui_egui::theme::Tokens;

use crate::worker::Want;
use crate::{HIT, TouchApp};

/// Most a photo can be enlarged past fitting the screen.
pub const MAX_ZOOM: f32 = 8.0;
/// What a double tap zooms to.
pub const TAP_ZOOM: f32 = 2.5;
/// A drag past this share of the screen's width moves to the neighbour on release.
const SWIPE_SHARE: f32 = 0.2;
/// A flick faster than this (points per second) moves to the neighbour, however short.
const FLICK: f32 = 600.0;
/// How long a tap waits for a second tap before it counts as one, in seconds (egui's own
/// double-click window).
const DOUBLE_TAP: f64 = 0.3;
/// Black between neighbours while swiping, in points.
const GAP: f32 = 16.0;

/// The viewer's gesture state.
#[derive(Clone, Copy, Debug)]
pub struct Viewer {
    /// 1 fits the photo to the screen.
    pub zoom: f32,
    /// Where the zoomed photo's centre is, from the screen's centre, in points.
    pub pan: egui::Vec2,
    /// How far a swipe in progress has moved the photos, in points.
    pub swipe: f32,
    /// The top bar shows; a tap on the photo hides or shows it.
    pub chrome: bool,
    /// When a single tap landed: it hides or shows the top bar once no second tap has followed
    /// (a double tap zooms and leaves the bar alone).
    tapped: Option<f64>,
}

impl Default for Viewer {
    fn default() -> Self {
        Viewer { zoom: 1.0, pan: egui::Vec2::ZERO, swipe: 0.0, chrome: true, tapped: None }
    }
}

impl Viewer {
    pub(crate) fn reset(&mut self) {
        *self = Viewer { chrome: self.chrome, ..Viewer::default() };
    }

    /// Zoom by `factor` keeping the point `at` (from the screen's centre) where it is.
    fn zoom_about(&mut self, factor: f32, at: egui::Vec2) {
        let zoom = (self.zoom * factor).clamp(1.0, MAX_ZOOM);
        let applied = zoom / self.zoom;
        self.pan = at + (self.pan - at) * applied;
        self.zoom = zoom;
        if self.zoom <= 1.0 {
            self.pan = egui::Vec2::ZERO;
        }
    }

    /// Keep a zoomed photo covering the screen: it can't be dragged past its own edges.
    fn clamp_pan(&mut self, shown: egui::Vec2, screen: egui::Vec2) {
        let room = ((shown - screen) / 2.0).max(egui::Vec2::ZERO);
        self.pan = self.pan.clamp(-room, room);
    }
}

/// The rectangle a `size`-pixel picture fills when fitted into `screen` and enlarged by `zoom`.
pub fn fitted(size: egui::Vec2, screen: egui::Rect, zoom: f32, centre: egui::Pos2) -> egui::Rect {
    let scale = (screen.width() / size.x.max(1.0)).min(screen.height() / size.y.max(1.0)) * zoom;
    egui::Rect::from_center_size(centre, size * scale)
}

/// Which picture of a photo to draw: the fit box in pixels, its unedited look or its edit, and
/// whether a draft will do (a slider is moving).
#[derive(Clone, Copy)]
struct Look {
    fit: [usize; 2],
    before: bool,
    draft: bool,
}

/// A slider drag renders at this share of the screen's pixels in each direction: a quarter of the
/// work, and the finished render follows when the finger lifts.
const DRAFT_SCALE: f32 = 0.5;

impl TouchApp {
    pub(crate) fn viewer_ui(&mut self, ui: &mut egui::Ui, photos: &[PhotoId], index: usize) {
        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, 0.0, egui::Color32::BLACK);
        // the photo keeps the part of the screen the editor's controls leave
        let area = egui::Rect::from_min_max(screen.min, egui::pos2(screen.right(), screen.bottom() - self.editor_height()));
        let ppp = ui.ctx().pixels_per_point();
        let fit = [(area.width() * ppp).ceil() as usize, (area.height() * ppp).ceil() as usize];
        let look = Look { fit, before: self.editor.before, draft: self.editor.dragging.is_some() };
        self.gestures(ui, area);
        let centre = area.center() + self.viewer.pan + egui::vec2(self.viewer.swipe, 0.0);
        let shown = self.draw_photo(ui, area, photos[index], look, centre, self.viewer.zoom);
        if let Some(size) = shown {
            self.viewer.clamp_pan(size, area.size());
        }
        let step = area.width() + GAP;
        let neighbours = [(index.checked_sub(1), -step), (index.checked_add(1).filter(|&i| i < photos.len()), step)];
        let plain = Look { fit, before: false, draft: false };
        for (i, dx) in neighbours {
            let Some(i) = i else { continue };
            let c = area.center() + egui::vec2(self.viewer.swipe + dx, 0.0);
            // drawn only while a swipe shows them; asked for once the current photo is in
            if self.viewer.swipe != 0.0 {
                self.draw_photo(ui, area, photos[i], plain, c, 1.0);
            } else if shown.is_some() && !look.draft {
                self.ensure(photos[i], plain);
            }
        }
        self.editor_ui(ui, screen, photos[index]);
        if self.viewer.chrome {
            self.viewer_bar(ui, screen, photos[index], index, photos.len());
        }
    }

    /// The picture `look` asks for of `id`.
    fn want(&self, id: PhotoId, look: Look) -> Want {
        let [w, h] = if look.draft { look.fit.map(|n| ((n as f32 * DRAFT_SCALE) as usize).max(1)) } else { look.fit };
        Want { photo: id.0, width: w, height: h, edit: if look.before { 0 } else { crate::edit_of(&self.session, id) }, before: look.before }
    }

    /// Ask for the picture `look` asks for unless it is here or on its way.
    fn ensure(&mut self, id: PhotoId, look: Look) {
        let want = self.want(id, look);
        if self.textures.get(&want).is_none()
            && !self.worker.asked(&want)
            && let Some(job) = self.session.render_job(id, want.width, want.height, look.before, true)
        {
            self.worker.ask(want, if look.draft { job.draft() } else { job });
        }
    }

    /// Draw `id` centred on `centre`; the newest picture there is until the one asked for arrives.
    /// Returns the size it was drawn at, in points.
    fn draw_photo(&mut self, ui: &egui::Ui, area: egui::Rect, id: PhotoId, look: Look, centre: egui::Pos2, zoom: f32) -> Option<egui::Vec2> {
        self.ensure(id, look);
        let want = self.want(id, look);
        let picture = self.textures.get(&want).or_else(|| self.textures.best(id.0, look.before))?;
        let rect = fitted(picture.size, area, zoom, centre);
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter().with_clip_rect(area).image(picture.id, rect, uv, egui::Color32::WHITE);
        Some(rect.size())
    }

    fn gestures(&mut self, ui: &mut egui::Ui, screen: egui::Rect) {
        let r = ui.interact(screen, ui.scope_id().with("touch-viewer"), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tr("Photo")));
        let (pinch, wheel_zoom, hover, velocity, now) =
            ui.input(|i| (i.multi_touch(), i.zoom_delta(), i.pointer.hover_pos(), i.pointer.velocity(), i.time));
        let v = &mut self.viewer;
        if let Some(touch) = pinch {
            // two fingers: zoom about their centre and follow them; no swipe
            v.zoom_about(touch.zoom_delta, touch.center_pos - screen.center());
            if v.zoom > 1.0 {
                v.pan += touch.translation_delta;
            }
            v.swipe = 0.0;
        } else if wheel_zoom != 1.0 {
            v.zoom_about(wheel_zoom, hover.map_or(egui::Vec2::ZERO, |p| p - screen.center()));
        } else if r.dragged() {
            if v.zoom > 1.0 {
                v.pan += r.drag_delta();
            } else {
                v.swipe += r.drag_delta().x;
            }
        }
        if r.double_clicked() {
            let at = r.interact_pointer_pos().map_or(egui::Vec2::ZERO, |p| p - screen.center());
            if v.zoom > 1.0 {
                v.zoom_about(1.0 / v.zoom, at);
            } else {
                v.zoom_about(TAP_ZOOM, at);
            }
            v.tapped = None;
        } else if r.clicked() {
            v.tapped = Some(now);
        }
        if let Some(at) = v.tapped {
            if now - at > DOUBLE_TAP {
                v.chrome = !v.chrome;
                v.tapped = None;
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(DOUBLE_TAP));
            }
        }
        if r.drag_stopped() && v.zoom <= 1.0 {
            let swipe = v.swipe;
            v.swipe = 0.0;
            let far = swipe.abs() > screen.width() * SWIPE_SHARE || velocity.x.abs() > FLICK;
            if far {
                let step = if swipe < 0.0 { 1 } else { -1 };
                self.step(step);
            }
        }
    }

    fn viewer_bar(&mut self, ui: &mut egui::Ui, screen: egui::Rect, id: PhotoId, index: usize, count: usize) {
        let t = Tokens::get(ui.ctx());
        let bar = egui::Rect::from_min_size(screen.min, egui::vec2(screen.width(), HIT + 8.0));
        ui.painter().rect_filled(bar, 0.0, egui::Color32::from_black_alpha(150));
        let back = egui::Rect::from_min_size(bar.min + egui::vec2(4.0, 4.0), egui::vec2(120.0, HIT));
        let label = format!("‹ {}", tr("Library"));
        if ui.put(back, egui::Button::new(egui::RichText::new(label).font(t.font(17.0)).color(t.text)).frame(false)).clicked() {
            self.close_viewer();
        }
        // Undo and Redo, at the right
        let can = [!self.session.undo.is_empty(), !self.session.redo.is_empty()];
        for (k, (text, redo)) in [(tr("Undo"), false), (tr("Redo"), true)].into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(bar.right() - 4.0 - (2 - k) as f32 * 64.0, bar.top() + 4.0), egui::vec2(64.0, HIT));
            let colour = if can[k] { t.text } else { t.text_disabled };
            let button = egui::Button::new(egui::RichText::new(text).font(t.font(15.0)).color(colour)).frame(false);
            if ui.add_enabled_ui(can[k], |ui| ui.put(rect, button)).inner.clicked() {
                self.undo(redo);
            }
        }
        let name = self.session.catalog.photo(id).map(|p| p.file_name.clone()).unwrap_or_default();
        ui.painter().text(bar.center() - egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, name, t.semibold(15.0), t.text);
        ui.painter().text(
            bar.center() + egui::vec2(0.0, 11.0),
            egui::Align2::CENTER_CENTER,
            format!("{} / {}", index + 1, count),
            t.font(12.0),
            t.text_dim,
        );
    }
}
