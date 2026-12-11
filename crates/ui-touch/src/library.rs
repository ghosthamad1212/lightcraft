//! The library: every imported photo in a grid of square cells, and the Import action.

use lightcraft_engine::catalog::PhotoId;
use lightcraft_ui_egui::i18n::tr;
use lightcraft_ui_egui::theme::Tokens;

use crate::worker::Want;
use crate::{HIT, TouchApp};

/// Narrowest cell, in points: three columns on a 390-point-wide phone, more on wider screens.
const MIN_CELL: f32 = 110.0;
/// Space between cells, in points.
const GAP: f32 = 2.0;

/// Columns for a grid `width` points wide.
pub fn columns(width: f32) -> usize {
    (((width + GAP) / (MIN_CELL + GAP)).floor() as usize).max(1)
}

impl TouchApp {
    pub(crate) fn library_ui(&mut self, ui: &mut egui::Ui, photos: &[PhotoId], now: f64) {
        let t = Tokens::get(ui.ctx());
        let screen = ui.max_rect();
        ui.painter().rect_filled(screen, 0.0, t.grid_bg);
        let bar = egui::Rect::from_min_size(screen.min, egui::vec2(screen.width(), HIT + 8.0));
        self.library_bar(ui, bar, &t, now);
        let body = egui::Rect::from_min_max(egui::pos2(screen.left(), bar.bottom()), screen.max);
        if photos.is_empty() {
            self.empty_ui(ui, body, &t, now);
        } else {
            self.grid_ui(ui, body, photos, &t);
        }
    }

    fn library_bar(&mut self, ui: &mut egui::Ui, bar: egui::Rect, t: &Tokens, now: f64) {
        ui.painter().rect_filled(bar, 0.0, t.chrome);
        ui.painter().text(bar.left_center() + egui::vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, tr("Library"), t.semibold(20.0), t.text);
        let button = egui::Rect::from_min_size(egui::pos2(bar.right() - 8.0 - 120.0, bar.top() + 4.0), egui::vec2(120.0, HIT));
        let r = ui.put(button, egui::Button::new(egui::RichText::new(tr("Import")).font(t.semibold(16.0))).fill(t.accent).corner_radius(HIT / 2.0));
        if r.clicked() {
            self.pick(now);
        }
    }

    fn empty_ui(&mut self, ui: &mut egui::Ui, body: egui::Rect, t: &Tokens, now: f64) {
        let c = body.center();
        ui.painter().text(c - egui::vec2(0.0, 40.0), egui::Align2::CENTER_CENTER, tr("No photos yet"), t.semibold(20.0), t.text);
        let button = egui::Rect::from_center_size(c + egui::vec2(0.0, 24.0), egui::vec2(220.0, HIT + 8.0));
        let r = ui.put(
            button,
            egui::Button::new(egui::RichText::new(tr("Import Photos")).font(t.semibold(17.0))).fill(t.accent).corner_radius((HIT + 8.0) / 2.0),
        );
        if r.clicked() {
            self.pick(now);
        }
    }

    fn grid_ui(&mut self, ui: &mut egui::Ui, body: egui::Rect, photos: &[PhotoId], t: &Tokens) {
        let cols = columns(body.width());
        let cell = (body.width() - GAP * (cols as f32 - 1.0)) / cols as f32;
        let rows = photos.len().div_ceil(cols);
        let ppp = ui.ctx().pixels_per_point();
        let edge = (cell * ppp).ceil() as usize;
        let mut opened = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        egui::ScrollArea::vertical().id_salt("touch-grid").auto_shrink([false, false]).show_rows(&mut child, cell, rows, |ui, range| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            for row in range {
                ui.horizontal(|ui| {
                    for (index, &id) in photos.iter().enumerate().skip(row * cols).take(cols) {
                        let (rect, r) = ui.allocate_exact_size(egui::vec2(cell, cell), egui::Sense::click());
                        let name = self.session.catalog.photo(id).map(|p| p.file_name.clone()).unwrap_or_default();
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                        self.cell_ui(ui, rect, id, edge, t);
                        if r.clicked() {
                            opened = Some(index);
                        }
                    }
                });
            }
        });
        if let Some(i) = opened {
            self.open(i);
        }
    }

    fn cell_ui(&mut self, ui: &egui::Ui, rect: egui::Rect, id: PhotoId, edge: usize, t: &Tokens) {
        let want = Want { photo: id.0, width: edge, height: edge, edit: crate::edit_of(&self.session, id), before: false };
        match self.textures.get(&want).or_else(|| self.textures.best(id.0, false)) {
            Some(p) => {
                // fill the square, cutting the longer side (a centred crop, as phone galleries do)
                let aspect = p.size.x / p.size.y.max(1.0);
                let uv = if aspect > 1.0 {
                    let w = 1.0 / aspect;
                    egui::Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0), egui::pos2((1.0 + w) / 2.0, 1.0))
                } else {
                    let h = aspect;
                    egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - h) / 2.0), egui::pos2(1.0, (1.0 + h) / 2.0))
                };
                ui.painter().image(p.id, rect, uv, egui::Color32::WHITE);
            }
            None => {
                ui.painter().rect_filled(rect, 0.0, t.skeleton);
            }
        }
        if self.textures.get(&want).is_none()
            && !self.worker.asked(&want)
            && let Some(job) = self.session.thumb_job(id, edge)
        {
            self.worker.ask(want, job);
        }
    }
}
