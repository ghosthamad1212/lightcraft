//! Editing in the viewer: a bottom toolbar of tool groups, a sheet of full-width sliders above it,
//! Before held down, Undo and Redo.
//!
//! The sliders are the engine's own develop controls (`develop.controls`: id, label, range, default,
//! current value), changed through `develop.set` inside `develop.beginInteraction` /
//! `develop.endInteraction`, so one drag is one undo step and automation sees every change. While a
//! finger moves, the photo renders as a reduced-size draft; the finished render follows the lift.

use lightcraft_engine::catalog::PhotoId;
use lightcraft_ui_egui::i18n::tr;
use lightcraft_ui_egui::theme::Tokens;
use serde_json::{Value, json};

use crate::{HIT, TouchApp};

/// A group of controls behind one toolbar button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Light,
    Color,
    Effects,
}

impl Tool {
    pub const ALL: [Tool; 3] = [Tool::Light, Tool::Color, Tool::Effects];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Light => "Light",
            Tool::Color => "Color",
            Tool::Effects => "Effects",
        }
    }

    /// The engine's control ids in this group, in the order they show.
    pub fn controls(self) -> &'static [&'static str] {
        match self {
            Tool::Light => &["light.exposure", "light.contrast", "light.highlights", "light.shadows", "light.whites", "light.blacks"],
            Tool::Color => &["wb.temp", "wb.tint", "color.vibrance", "color.saturation"],
            Tool::Effects => &["effects.texture", "effects.clarity", "effects.dehaze"],
        }
    }
}

/// The editor's state in the viewer.
#[derive(Default)]
pub struct Editor {
    /// The open tool's sheet, if any.
    pub tool: Option<Tool>,
    /// Before is held: the photo shows unedited.
    pub before: bool,
    /// The control a finger is dragging.
    pub dragging: Option<String>,
}

/// One slider, as `develop.controls` describes it for the active photo.
#[derive(Clone, Debug)]
pub struct Control {
    pub id: String,
    pub label: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub value: f64,
    pub decimals: usize,
    pub centered: bool,
}

impl Control {
    fn from_json(v: &Value) -> Option<Control> {
        Some(Control {
            id: v["id"].as_str()?.to_string(),
            label: v["label"].as_str()?.to_string(),
            min: v["min"].as_f64()?,
            max: v["max"].as_f64()?,
            default: v["default"].as_f64()?,
            value: v["value"].as_f64()?,
            decimals: v["decimals"].as_u64().unwrap_or(0) as usize,
            centered: v["track"]["kind"].as_str() == Some("centered"),
        })
    }

    /// Where the value sits on the track, 0 to 1.
    fn position(&self, value: f64) -> f32 {
        ((value - self.min) / (self.max - self.min).max(f64::EPSILON)).clamp(0.0, 1.0) as f32
    }

    fn text(&self) -> String {
        let v = format!("{:.*}", self.decimals, self.value);
        if self.centered && self.value > 0.0 { format!("+{v}") } else { v }
    }
}

/// Height of the toolbar and of one slider row, in points.
const BAR: f32 = HIT + 8.0;
const ROW: f32 = 56.0;
/// A full drag across the track moves a slider through this share of its range: fine control
/// with a finger, as phone editors give it.
const DRAG_RANGE: f64 = 0.5;

impl TouchApp {
    /// The open tool's controls for the active photo, in the tool's order.
    pub fn controls(&mut self) -> Vec<Control> {
        let Some(tool) = self.editor.tool else { return vec![] };
        let all = match self.session.execute("develop.controls", &json!({})) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("touch: develop.controls: {e}");
                return vec![];
            }
        };
        let list: Vec<Control> = all.as_array().into_iter().flatten().filter_map(Control::from_json).collect();
        tool.controls().iter().filter_map(|id| list.iter().find(|c| c.id == *id).cloned()).collect()
    }

    /// Open `tool`'s sheet, or close it when it is open.
    pub fn toggle_tool(&mut self, tool: Tool) {
        self.editor.tool = if self.editor.tool == Some(tool) { None } else { Some(tool) };
    }

    /// Whether the active photo is converted as a film negative.
    pub fn negative_on(&mut self) -> bool {
        self.session.execute("develop.get", &json!({})).ok().and_then(|v| v["negative"]["enabled"].as_bool()).unwrap_or(false)
    }

    /// The one-tap Negative button: the engine measures the film base and the scan, removes the
    /// mask, inverts and sets levels and colour balance, as one undo step. A second tap switches the
    /// conversion off, again as one step.
    pub fn toggle_negative(&mut self, now: f64) {
        let on = !self.negative_on();
        self.develop("develop.negative", json!({ "on": on }), now);
    }

    /// The editor's state.
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Points the editor's controls take at the bottom of the viewer.
    pub(crate) fn editor_height(&self) -> f32 {
        BAR + self.editor.tool.map_or(0.0, |t| t.controls().len() as f32 * ROW + 8.0)
    }

    /// Run a develop command on the active photo; a refusal is shown, not hidden.
    fn develop(&mut self, command: &str, params: Value, now: f64) {
        if let Err(e) = self.session.execute(command, &params) {
            self.say(e.to_string(), now);
        }
    }

    pub(crate) fn editor_ui(&mut self, ui: &mut egui::Ui, screen: egui::Rect, _photo: PhotoId) {
        let t = Tokens::get(ui.ctx());
        let now = ui.input(|i| i.time);
        let bottom = egui::Rect::from_min_max(egui::pos2(screen.left(), screen.bottom() - self.editor_height()), screen.max);
        ui.painter().rect_filled(bottom, 0.0, t.chrome);
        let bar = egui::Rect::from_min_max(egui::pos2(screen.left(), screen.bottom() - BAR), screen.max);
        if self.editor.tool.is_some() {
            let controls = self.controls();
            for (k, c) in controls.iter().enumerate() {
                let row = egui::Rect::from_min_size(egui::pos2(screen.left(), bottom.top() + 4.0 + k as f32 * ROW), egui::vec2(screen.width(), ROW));
                self.slider(ui, row, c, &t, now);
            }
        }
        self.toolbar(ui, bar, &t);
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, bar: egui::Rect, t: &Tokens) {
        let n = Tool::ALL.len() + 2;
        let w = bar.width() / n as f32;
        for (k, tool) in Tool::ALL.into_iter().enumerate() {
            let rect = egui::Rect::from_min_size(egui::pos2(bar.left() + k as f32 * w, bar.top()), egui::vec2(w, BAR));
            let on = self.editor.tool == Some(tool);
            let colour = if on { t.accent } else { t.text };
            let button = egui::Button::new(egui::RichText::new(tr(tool.label())).font(t.semibold(15.0)).color(colour)).frame(false).selected(on);
            if ui.put(rect, button).clicked() {
                self.toggle_tool(tool);
            }
        }
        // Negative: one tap converts a film scan, a second tap puts the scan back
        let rect = egui::Rect::from_min_size(egui::pos2(bar.left() + (n - 2) as f32 * w, bar.top()), egui::vec2(w, BAR));
        let on = self.negative_on();
        let colour = if on { t.accent } else { t.text };
        let button = egui::Button::new(egui::RichText::new(tr("Negative")).font(t.semibold(15.0)).color(colour)).frame(false).selected(on);
        if ui.put(rect, button).clicked() {
            self.toggle_negative(ui.input(|i| i.time));
        }
        // Before: the unedited photo while held
        let rect = egui::Rect::from_min_size(egui::pos2(bar.left() + (n - 1) as f32 * w, bar.top()), egui::vec2(w, BAR));
        let r = ui.interact(rect, ui.scope_id().with("touch-before"), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Before")));
        self.editor.before = r.is_pointer_button_down_on();
        let colour = if self.editor.before { t.accent } else { t.text };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("Before"), t.semibold(15.0), colour);
    }

    fn slider(&mut self, ui: &mut egui::Ui, row: egui::Rect, c: &Control, t: &Tokens, now: f64) {
        let label = tr(&c.label).to_string();
        let r = ui.interact(row, ui.scope_id().with(("touch-slider", &c.id)), egui::Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::slider(true, c.value, &label));
        let track = egui::Rect::from_min_max(egui::pos2(row.left() + 20.0, row.top() + 36.0), egui::pos2(row.right() - 20.0, row.top() + 40.0));
        if r.drag_started() {
            self.develop("develop.beginInteraction", json!({"label": c.label}), now);
            self.editor.dragging = Some(c.id.clone());
        }
        if r.dragged() && self.editor.dragging.as_deref() == Some(c.id.as_str()) {
            let dx = f64::from(r.drag_delta().x / track.width().max(1.0));
            let value = (c.value + dx * (c.max - c.min) * DRAG_RANGE).clamp(c.min, c.max);
            if value != c.value {
                self.develop("develop.set", json!({"control": c.id, "value": value}), now);
            }
        }
        if r.drag_stopped() {
            self.develop("develop.endInteraction", json!({}), now);
            self.editor.dragging = None;
        }
        if r.double_clicked() && c.value != c.default {
            // one undo step back to the control's default
            self.develop("develop.set", json!({"control": c.id, "value": c.default}), now);
        }
        let p = ui.painter();
        p.text(row.left_top() + egui::vec2(20.0, 16.0), egui::Align2::LEFT_CENTER, &label, t.font(15.0), t.text);
        p.text(row.right_top() + egui::vec2(-20.0, 16.0), egui::Align2::RIGHT_CENTER, c.text(), t.font(15.0), t.text_dim);
        p.rect_filled(track, 2.0, t.track);
        let at = track.left() + track.width() * c.position(c.value);
        let from = if c.centered { track.left() + track.width() * c.position(c.default) } else { track.left() };
        let fill = egui::Rect::from_min_max(egui::pos2(from.min(at), track.top()), egui::pos2(from.max(at), track.bottom()));
        p.rect_filled(fill, 2.0, t.accent);
        let knob = if r.dragged() { 12.0 } else { 10.0 };
        p.circle_filled(egui::pos2(at, track.center().y), knob, t.text);
    }
}
