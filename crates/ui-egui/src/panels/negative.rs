//! The Convert Negative panel (Photo ▸ Convert Negative): a scanned film negative as a positive.
//!
//! Kept simple, in the order of a film-scanning workflow as public guides for dedicated
//! film-conversion tools describe it (see `docs/film-workflow.md`); the layout follows that
//! workflow only, every control, word and colour is ours. What every roll needs is on show:
//!
//! - the film, a saved film stock (once there is one), the film border and one button for the
//!   frame or the selected roll (`develop.negative`, `develop.negativeRoll`); once converted, the
//!   button shows the negative again;
//! - the five print sliders, the ones a film stock saves: exposure, contrast, saturation,
//!   temperature and tint;
//! - pinned at the foot, Copy, Paste and Reset (with a roll selected also Sync and Match), Export
//!   and, outside film-only mode, Done.
//!
//! The rest is in folds, closed at first: Test Prints (the frame a step lighter, warmer and so on,
//! to pick the best of), Look, Tone, Color Balance, Scan Detail, and Setup (the
//! measured area, the edge margin, measuring again, the switch and the Simple / Advanced mode).
//! The accent marks the next step: Convert until the frames are converted, then Export.
//!
//! The sliders are develop controls (`negative.*`). The tone profile, look, white balance and the
//! extra tone sliders apply in the Advanced mode, which the panel's Convert switches on.

use egui::{Color32, Sense, vec2};
use lightcraft_catalog::PhotoId;
use lightcraft_engine::cmd::{FILM_STOCKS, TEST_PRINTS, TONE_PRINTS, TestPrint, has_stock};
use lightcraft_pipeline::negative::film::PRESETS;
use serde_json::{Value, json};

use super::edit::{apply_slider_out, control};
use crate::LightcraftApp;
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::{register, slider_salted};
use lightcraft_develop::{ControlSpec, controls};

/// The sliders on show: a print's brightness, contrast and colour, the ones a film stock saves.
const PRINT: [&str; 5] = ["negative.exposure", "negative.contrast", "negative.saturation", "negative.temp", "negative.tint"];

/// The Tone fold's sliders in either mode, before and after the ones the Advanced mode adds.
const TONE_FIRST: &str = "negative.brightness";
const TONE_LAST: [&str; 2] = ["negative.softHighs", "negative.softLows"];

/// Scan Deblur: how much of the scan's blur comes out of its edges, and the blur's size (Measure
/// Blur sets it from the scan).
const DEBLUR: [&str; 2] = ["negative.deblur", "negative.deblurRadius"];

/// The colour balance by tonal range, in either mode: one range is shown at a time, picked in the
/// cells above its sliders.
const RANGES: [(&str, &str, &[&str]); 3] = [
    ("Highlights", "highs", &["negative.highsRed", "negative.highsGreen", "negative.highsBlue", "negative.highsRange"]),
    ("Midtones", "mids", &["negative.midsRed", "negative.midsGreen", "negative.midsBlue"]),
    ("Shadows", "lows", &["negative.lowsRed", "negative.lowsGreen", "negative.lowsBlue", "negative.lowsRange"]),
];

/// The balance sliders' captions under their range: the colour each one adds, and the range's reach.
const RANGE_LABELS: [&str; 4] = ["Red", "Green", "Blue", "Range"];

/// The tone sliders the Advanced mode adds.
const TONE_ADVANCED: [&str; 7] =
    ["negative.highlights", "negative.shadows", "negative.whites", "negative.blacks", "negative.fade", "negative.glow", "negative.range"];

/// Menu labels of the tone profiles, colour looks and white-balance presets, by the film model's
/// names.
const TONES: [(&str, &str); 15] = [
    ("lab_standard", "Lab Standard"),
    ("lab_soft", "Lab Soft"),
    ("lab_hard", "Lab Hard"),
    ("lab_highlight_soft", "Lab Highlight Soft"),
    ("lab_highlight_hard", "Lab Highlight Hard"),
    ("lab_shadow_soft", "Lab Shadow Soft"),
    ("lab_shadow_hard", "Lab Shadow Hard"),
    ("linear", "Linear"),
    ("linear_deep", "Linear Deep"),
    ("linear_flat", "Linear Flat"),
    ("cinematic", "Cinematic"),
    ("cinematic_flat", "Cinematic Flat"),
    ("cinematic_rich", "Cinematic Rich"),
    ("paper", "Paper Print"),
    ("per_frame", "Automatic per Frame"),
];
const LOOKS: [(&str, &str); 7] = [
    ("neutral", "Neutral"),
    ("lab_warm", "Lab Warm"),
    ("lab_cool", "Lab Cool"),
    ("print", "Print"),
    ("clean", "Clean"),
    ("scan_crisp", "Crisp Scan"),
    ("scan_open", "Open Scan"),
];
const WBS: [(&str, &str); 4] = [("as_is", "As Shot"), ("warm", "Warm"), ("cool", "Cool"), ("tungsten_film", "Tungsten Film")];

fn padded(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 16, top: 3, bottom: 3 }).show(ui, add);
}

/// Runs `develop.negative` with `p`, telling the user when it fails.
fn set(app: &mut LightcraftApp, ui: &egui::Ui, p: Value) {
    if let Err(e) = app.run("develop.negative", p) {
        app.toast(ui.ctx(), e);
    }
}

/// A labelled dropdown of `options` (value, label) plus "From Preset" (the empty value) when
/// `from_preset` names what the preset uses; picking one sets `key`.
fn choice(app: &mut LightcraftApp, ui: &mut egui::Ui, key: &str, label: &str, current: &str, options: &[(&str, &str)], from_preset: Option<&str>) {
    let shown = match (current, from_preset) {
        ("", Some(p)) => format!("{} ({})", crate::i18n::tr("From Preset"), crate::i18n::tr(p)),
        (v, _) => crate::i18n::tr(options.iter().find(|(k, _)| *k == v).map_or("From Preset", |(_, l)| *l)).to_string(),
    };
    let r = flat_dropdown(ui, &format!("negative-{key}"), label, &shown);
    egui::Popup::menu(&r).show(|ui| {
        if from_preset.is_some() && ui.selectable_label(current.is_empty(), crate::i18n::tr("From Preset")).clicked() {
            set(app, ui, json!({ key: "" }));
        }
        for (value, name) in options {
            if ui.selectable_label(current == *value, crate::i18n::tr(name)).clicked() {
                // (a profile, look or white balance applies in the Advanced mode)
                set(app, ui, json!({ key: value, "advanced": true }));
            }
        }
    });
}

/// The width of the panel's label column, which right-aligns captions as the slider rows do.
const LABEL_COLUMN: f32 = 96.0;

/// A caption in the label column, right-aligned, then whatever `add` lays out after it; `height` is
/// the row's, so the caption lines up with what follows.
fn labelled_row<R>(ui: &mut egui::Ui, label: &str, height: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    egui::Frame::NONE
        .inner_margin(egui::Margin { left: 16, right: 16, top: 2, bottom: 2 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(LABEL_COLUMN, height), Sense::hover());
                let g = egui::WidgetText::from(egui::RichText::new(crate::i18n::tr(label)).font(t.font(12.0))).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    LABEL_COLUMN - 10.0,
                    egui::TextStyle::Body,
                );
                ui.painter().galley(egui::pos2(r.right() - 10.0 - g.size().x, r.center().y - g.size().y / 2.0), g, t.text_dim);
                add(ui)
            })
            .inner
        })
        .inner
}

/// A flat filled dropdown box in a labelled row (`button:{id}`), its menu opened with
/// `egui::Popup::menu` on the returned response.
fn flat_dropdown(ui: &mut egui::Ui, id: &str, label: &str, shown: &str) -> egui::Response {
    labelled_row(ui, label, 22.0, |ui| {
        let t = Tokens::get(ui.ctx());
        let (_, r) = ui.allocate_space(vec2(ui.available_width(), 22.0));
        let resp = crate::widgets::HitArea::new(format!("{}: {shown}", crate::i18n::tr(label)), ui.scope_id().with(("flat-dropdown", id)))
            .widget(format!("button:{id}"))
            .show_at(ui, r);
        let p = ui.painter();
        p.rect_filled(r, 0.0, if resp.response.hovered() { t.hover } else { t.field });
        let g = egui::WidgetText::from(egui::RichText::new(shown).font(t.font(12.0))).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            r.width() - 26.0,
            egui::TextStyle::Body,
        );
        ui.painter().galley(egui::pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, t.text_label);
        // a small caret drawn as a triangle
        let c = egui::pos2(r.right() - 10.0, r.center().y);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)],
            t.text_dim,
            egui::Stroke::NONE,
        ));
        resp.face_under_ring();
        resp.response
    })
}

/// A row of equal flat cells, the one at `on` picked (`button:{prefix}-{key}`); `marked` cells get a
/// dot. Says which other one was clicked.
fn cells(ui: &mut egui::Ui, prefix: &str, items: &[(&str, &str)], on: usize, marked: &[bool]) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let w = row.width() / items.len().max(1) as f32;
    let mut picked = None;
    for (i, (label, key)) in items.iter().enumerate() {
        let r = egui::Rect::from_min_size(egui::pos2(row.left() + w * i as f32, row.top()), vec2(w, row.height()));
        let selected = i == on;
        let edited = marked.get(i).copied().unwrap_or(false);
        let text = crate::i18n::tr(label);
        let resp = crate::widgets::HitArea::new(text.to_string(), ui.scope_id().with((prefix, *key)))
            .widget(format!("button:{prefix}-{key}"))
            .selected(selected)
            .show_at(ui, r);
        let fill = if selected {
            t.inset
        } else if resp.response.hovered() {
            t.hover
        } else {
            t.chrome
        };
        ui.painter().rect_filled(r, 0.0, fill);
        let ink = if selected { t.text } else { t.text_dim };
        let g = egui::WidgetText::from(egui::RichText::new(text.to_uppercase()).font(t.semibold(10.5)).extra_letter_spacing(1.0).color(ink))
            .into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 12.0, egui::TextStyle::Button);
        ui.painter().galley(r.center() - g.size() / 2.0, g, ink);
        if selected {
            ui.painter().hline(r.shrink(12.0).x_range(), r.bottom() - 2.0, egui::Stroke::new(2.0, t.text));
        }
        if edited {
            ui.painter().circle_filled(egui::pos2(r.right() - 8.0, r.top() + 9.0), 2.5, t.accent);
        }
        resp.face_under_ring();
        if resp.clicked() && !selected {
            picked = Some(i);
        }
    }
    ui.painter().hline(row.x_range(), row.bottom(), egui::Stroke::new(1.0, t.divider));
    picked
}

/// The film border / gray point row: a swatch of the colour in use (the picked one, else the
/// `measured` one) and where it comes from, the selector, and a clear button for a picked one.
fn picker_row(
    app: &mut LightcraftApp,
    ui: &mut egui::Ui,
    tool: &str,
    label: &str,
    picked: Option<[f64; 3]>,
    measured: Option<[f64; 3]>,
    unpicked: &str,
) {
    labelled_row(ui, label, 28.0, |ui| {
        let t = Tokens::get(ui.ctx());
        if let Some(c) = picked.or(measured) {
            swatch(ui, c);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let active = app.ui.tool == tool;
            let tip = if tool == "negBase" { "Pick the film base from the unexposed border" } else { "Pick something that should be gray" };
            if crate::widgets::icon_button(ui, tool, Icon::Picker, vec2(28.0, 28.0), active, true, tip).clicked() {
                if active {
                    app.ui.tool.clear();
                } else if let Err(e) = app.run(&format!("tool.{tool}"), json!({})) {
                    app.toast(ui.ctx(), e);
                }
            }
            let clear = if tool == "negBase" { "clearBase" } else { "clearGray" };
            if picked.is_some() && flat_button(ui, &format!("negative-{clear}"), "Clear", 0.0, false, true) {
                // (the mode as it is: clearing does not convert a scan that is not)
                let on = app.session.active().and_then(|p| app.session.develop_of(p)).is_some_and(|d| d.negative.enabled);
                let mut p = json!({ clear: true, "on": on });
                if clear == "clearBase" {
                    p["ids"] = selected_ids(app);
                }
                set(app, ui, p);
            }
            let source = crate::i18n::tr(if picked.is_some() { "Picked" } else { unpicked });
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(source).font(t.font(12.0)).color(t.text_label)).truncate());
            });
        });
    });
}

/// This frame's own white balance: click something neutral in the picture. It is applied after
/// the conversion, so converting the roll again keeps it.
fn white_balance_row(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    labelled_row(ui, "White Balance", 28.0, |ui| {
        let t = Tokens::get(ui.ctx());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let active = app.ui.tool == "wbPicker";
            let tip = crate::i18n::tr("White Balance Selector");
            if crate::widgets::icon_button(ui, "wbPicker", Icon::Picker, vec2(28.0, 28.0), active, true, tip).clicked() {
                if active {
                    app.ui.tool.clear();
                } else if let Err(e) = app.run("tool.wbPicker", json!({})) {
                    app.toast(ui.ctx(), e);
                }
            }
            let picked = d.wb.mode != lightcraft_develop::WbMode::AsShot;
            if picked
                && flat_button(ui, "negative-clearWb", "Clear", 0.0, false, true)
                && let Err(e) = app.run("develop.wb", json!({"mode": "asShot"}))
            {
                app.toast(ui.ctx(), e);
            }
            let source = crate::i18n::tr(if picked { "Picked" } else { "As Shot" });
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(source).font(t.font(12.0)).color(t.text_label)).truncate());
            });
        });
    });
}

/// The selected frames, which the film and a picked film border (and clearing it) cover.
fn selected_ids(app: &LightcraftApp) -> Value {
    json!(app.session.selected().iter().map(|p| p.0).collect::<Vec<_>>())
}

/// Under the border selector, while the picked film base is not clear film: what is wrong, and the
/// way back to the measured one.
fn base_pick_warning(app: &mut LightcraftApp, ui: &mut egui::Ui, n: &lightcraft_develop::Negative) {
    let Some(text) = lightcraft_engine::cmd::base_warning(n) else { return };
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        let label = ui.add(egui::Label::new(egui::RichText::new(crate::i18n::tr(text)).font(t.font(12.0)).color(t.text_label)).wrap());
        ui.ctx().accesskit_node_builder(label.id, |node| node.set_live(egui::accesskit::Live::Polite));
        if flat_button(ui, "negative-dropBase", "Use the Measured Base", 0.0, false, true) {
            let ids = selected_ids(app);
            set(app, ui, json!({"clearBase": true, "on": n.enabled, "ids": ids}));
        }
    });
}

/// A swatch of a scan colour (linear), its numbers on hover (0–255 sRGB, as a colour picker reports
/// them).
fn swatch(ui: &mut egui::Ui, c: [f64; 3]) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let enc = |v: f64| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0) as f32) * 255.0).round() as u8;
    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(enc(c[0]), enc(c[1]), enc(c[2])));
    ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
    resp.on_hover_text(format!("RGB {} {} {}", enc(c[0]), enc(c[1]), enc(c[2])));
}

/// Puts away an armed Film Base or Gray Point selector (its row is gone, or the conversion is off).
fn put_selector_away(app: &mut LightcraftApp) {
    if matches!(app.ui.tool.as_str(), "negBase" | "negGray" | "wbPicker") {
        app.ui.tool.clear();
    }
}

/// The edge margin a measurement leaves out (% of each edge): `develop.negative {border}` takes it.
const BORDER: ControlSpec = ControlSpec {
    id: "negative.border",
    label: "Edge Margin",
    section: lightcraft_develop::controls::Section::Light,
    min: 0.0,
    max: 45.0,
    default: 15.0,
    step: 1.0,
    decimals: 0,
    track: lightcraft_develop::Track::Plain,
};

/// Where a margin set but not measured with yet is kept: one for the scans still to convert, and
/// one per photo measured already.
fn border_key(id: PhotoId, n: &lightcraft_develop::Negative) -> egui::Id {
    if n.measured.is_some() { egui::Id::unique(("negative-border", id.0)) } else { egui::Id::unique("negative-border") }
}

/// The margin to show and measure with: the one just set, else the one the photo was measured with.
fn border_of(ui: &egui::Ui, id: PhotoId, n: &lightcraft_develop::Negative) -> f64 {
    let own = if n.measured.is_some() { n.border } else { BORDER.default };
    ui.ctx().data(|d| d.get_temp::<f64>(border_key(id, n))).unwrap_or(own)
}

/// Forgets the margin set for photo `id`, which a measurement has used.
fn border_used(ui: &egui::Ui, id: PhotoId, n: &lightcraft_develop::Negative) {
    if n.measured.is_some() {
        ui.ctx().data_mut(|d| d.remove_temp::<f64>(border_key(id, n)));
    }
}

/// The edge margin slider. A converted frame measured on its own is measured again when the slider
/// is let go; otherwise (a scan still to convert, a frame of a roll, which measuring alone would
/// take out of its roll) the margin waits for Convert or Measure Again.
fn border_slider(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, n: &lightcraft_develop::Negative) {
    let v = border_of(ui, id, n);
    let out = slider_salted(ui, &BORDER, v, true, None, egui::Id::unique(("negative-border-row", id.0)));
    if let Some(nv) = out.value {
        ui.ctx().data_mut(|d| d.insert_temp(border_key(id, n), BORDER.clamp(nv)));
    }
    if out.cancelled {
        border_used(ui, id, n);
    } else if out.drag_stopped && n.enabled && n.measured.is_some() && n.roll.is_empty() {
        let border = border_of(ui, id, n);
        border_used(ui, id, n);
        if border != n.border {
            set(app, ui, json!({"border": border}));
        }
    }
}

/// The look beside the film: the film's own, or one of [`LOOKS`]. A look applies in the Advanced
/// conversion mode, so picking one switches the conversion to it (the other Advanced choices start
/// at the film's own); the film's own look works in either mode.
fn look_picker(app: &mut LightcraftApp, ui: &mut egui::Ui, n: &lightcraft_develop::Negative, film_look: &str) {
    let current = if n.advanced { n.look.as_str() } else { "" };
    let shown = match current {
        "" => crate::i18n::tr(label_of(&LOOKS, film_look)).to_string(),
        v => crate::i18n::tr(label_of(&LOOKS, v)).to_string(),
    };
    let r = flat_dropdown(ui, "negative-look", "Look", &shown);
    egui::Popup::menu(&r).show(|ui| {
        let own = format!("{} ({})", crate::i18n::tr("Film's Own"), crate::i18n::tr(label_of(&LOOKS, film_look)));
        if ui.selectable_label(current.is_empty(), own).clicked() {
            set(app, ui, json!({"look": ""}));
        }
        for (value, name) in LOOKS {
            if ui.selectable_label(current == value, crate::i18n::tr(name)).clicked() {
                set(app, ui, json!({"look": value, "advanced": true}));
            }
        }
    });
}

/// The selected photos, the active one first.
fn frames(app: &LightcraftApp, id: PhotoId) -> Vec<PhotoId> {
    let mut v = app.session.selected();
    v.retain(|x| *x != id);
    v.insert(0, id);
    v
}

/// Converts the active photo (`develop.negative`), or, with `frames` selected or converted frames of
/// its roll beside it, the roll together (`develop.negativeRoll`: one film base and colour for the roll, each frame's own exposure,
/// unless `p` names another process), in one undo step. A roll is converted in the background and
/// its toast says how it went.
fn convert(app: &mut LightcraftApp, ui: &egui::Ui, frames: usize, p: Value) {
    let joins = app.session.active().is_some_and(|id| lightcraft_engine::cmd::NegativeJob::joins_a_roll(&app.session, id));
    if frames <= 1 && !joins {
        let mut p = p;
        if let Some(o) = p.as_object_mut() {
            o.remove("process");
            o.insert("on".into(), json!(true));
        }
        set(app, ui, p);
        return;
    }
    if let Err(e) = app.run("develop.negativeRoll", p) {
        app.toast(ui.ctx(), e);
    }
}

/// The film stock picked in the panel (a saved Film Stocks preset's id, since imported stocks may
/// share a name; "" for none), kept for the panel's lifetime: Convert passes it as `stock`.
fn stock_key() -> egui::Id {
    egui::Id::unique("negative-stock")
}

/// The name typed for Save as Film Stock while its row is open (`None`: closed).
fn stock_draft_key() -> egui::Id {
    egui::Id::unique("negative-stock-draft")
}

/// The film stock to show and convert with: one whose sliders and colour curves the photo has (the
/// picked one first), or, on a scan still to convert with its sliders untouched, the picked one.
/// `None` when there is none or it is no longer saved. The stock's id.
fn stock_of(app: &LightcraftApp, ui: &egui::Ui, d: &lightcraft_develop::DevelopSettings) -> Option<String> {
    let n = &d.negative;
    let picked = ui.ctx().data(|d| d.get_temp::<String>(stock_key()));
    let untouched = !n.enabled && [n.exposure, n.contrast, n.saturation, n.temp, n.tint] == [0.0; 5];
    let mut fits = app.session.presets.iter().filter(|p| p.group == FILM_STOCKS && (untouched || has_stock(d, p))).map(|p| &p.id);
    let named = fits.clone().find(|id| Some(*id) == picked.as_ref());
    named.or_else(|| fits.next().filter(|_| !untouched)).cloned()
}

/// The film stock row: a dropdown of None and the saved film stocks (picking one sets the selected
/// frames' print sliders to the stock's with `preset.apply`, and Convert passes it). Left out while
/// no stock is saved.
fn stock_row(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, frames: usize) {
    let stocks: Vec<(String, String)> =
        app.session.presets.iter().filter(|p| p.group == FILM_STOCKS).map(|p| (p.id.clone(), p.name.clone())).collect();
    if stocks.is_empty() {
        return;
    }
    let current = stock_of(app, ui, d);
    let at = current.as_ref().and_then(|c| stocks.iter().position(|(id, _)| id == c)).map_or(0, |i| i + 1);
    let mut items: Vec<(usize, &str, &str)> = vec![(0, "None", "none")];
    items.extend(stocks.iter().enumerate().map(|(i, (id, name))| (i + 1, name.as_str(), id.as_str())));
    let shown = at.checked_sub(1).and_then(|i| stocks.get(i)).map_or(crate::i18n::tr("None"), |(_, name)| name).to_string();
    let r = flat_dropdown(ui, "negative-stock", "Film stock", &shown);
    let mut chosen = None;
    egui::Popup::menu(&r).show(|ui| {
        for (i, name, key) in &items {
            let name = if *i == 0 { crate::i18n::tr(name) } else { name };
            let item = ui.selectable_label(at == *i, name);
            register(ui, format!("negative-stock:{key}"), item.rect);
            if item.clicked() {
                chosen = Some(*i);
            }
        }
    });
    r.on_hover_text(crate::i18n::tr(
        "Saved print sliders (Exposure, Contrast, Saturation, Temp, Tint) and red, green and blue curves for a film stock",
    ));
    if let Some(i) = chosen {
        let stock = i.checked_sub(1).and_then(|i| stocks.get(i)).cloned();
        ui.ctx().data_mut(|d| d.insert_temp(stock_key(), stock.as_ref().map(|(id, _)| id.clone()).unwrap_or_default()));
        // picked again too: the sliders may have moved since. Every selected frame takes the
        // stock's sliders in one undo step (a saved stock is a preset of only those).
        if let Some((id, name)) = stock {
            match app.run("preset.apply", json!({"id": id})) {
                Ok(_) if frames > 1 => app.toast(
                    ui.ctx(),
                    crate::i18n::tr("Applied film stock {name} to {n} frames").replace("{name}", &name).replace("{n}", &frames.to_string()),
                ),
                Ok(_) => {}
                Err(e) => app.toast(ui.ctx(), e),
            }
        } else if let Some(stock) = &current {
            // None: the stock comes off the frames it was applied to
            if let Err(e) = app.run("negative.clearStock", json!({"stock": stock})) {
                app.toast(ui.ctx(), e);
            }
        }
    }
}

/// Save as Film Stock with a name field (`negative.saveStock`), offering the name of the stock the
/// frame has.
fn save_stock(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    let mut draft = ui.ctx().data(|d| d.get_temp::<Option<String>>(stock_draft_key())).flatten();
    padded(ui, |ui| {
        if draft.is_none() && step_button(ui, "negative-saveStock", "Save as Film Stock…", false, true) {
            let has = stock_of(app, ui, d);
            draft = Some(app.session.presets.iter().find(|p| has.as_ref() == Some(&p.id)).map(|p| p.name.clone()).unwrap_or_default());
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("negative-stock-focus"), true));
        }
        if draft.is_none() {
            ui.add_space(6.0);
            if step_button(ui, "negative-references", "Set Sliders from References…", false, true)
                && let Err(e) = app.run("negative.chooseReferences", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
        }
        let Some(text) = draft.as_mut() else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            let field = crate::text_field::TextField::singleline("field:negativeStockName", text)
                .label(crate::i18n::tr("Film stock name"))
                .hint(crate::i18n::tr("Film stock name"))
                .width(120.0)
                .select_on_focus(true)
                .show(ui);
            if ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("negative-stock-focus"))).unwrap_or(false) {
                crate::text_field::focus_id(ui.ctx(), field.response.id);
            }
            let name = text.trim().to_string();
            let save =
                flat_button(ui, "negative-saveStockConfirm", "Save", 0.0, false, true) || field.ending == Some(crate::text_field::Ending::Return);
            let cancel = flat_button(ui, "negative-saveStockCancel", "Cancel", 0.0, false, true) || field.cancelled();
            if save && !name.is_empty() {
                match app.run("negative.saveStock", json!({"name": name})) {
                    Ok(r) => {
                        let saved = r["name"].as_str().unwrap_or(&name).to_string();
                        app.toast(ui.ctx(), crate::i18n::tr("Saved film stock {name}").replace("{name}", &saved));
                        ui.ctx().data_mut(|d| d.insert_temp(stock_key(), r["id"].as_str().unwrap_or_default().to_string()));
                        close = true;
                    }
                    Err(e) => app.toast(ui.ctx(), e),
                }
            } else if save {
                app.toast(ui.ctx(), crate::i18n::tr("Name the film stock first"));
            } else {
                close = cancel;
            }
        });
        if close {
            draft = None;
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(stock_draft_key(), draft));
}

/// A flat, square button with a small spaced capital label, `width` wide (`button:{widget}`;
/// its accessible name is the label as written). `strong` fills it with the accent.
fn flat_button(ui: &mut egui::Ui, widget: &str, label: &str, width: f32, strong: bool, enabled: bool) -> bool {
    flat_button_tip(ui, widget, label, width, strong, enabled, "")
}

/// [`flat_button`] with a tooltip (`tip`, translated; empty for none). A `width` of 0 fits the
/// label.
pub(crate) fn flat_button_tip(ui: &mut egui::Ui, widget: &str, label: &str, width: f32, strong: bool, enabled: bool, tip: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let text = crate::i18n::tr(label);
    let width = if width > 0.0 {
        width
    } else {
        let g = ui.painter().layout_no_wrap(text.to_uppercase(), t.semibold(10.5), t.text);
        g.size().x + text.chars().count() as f32 * 1.4 + 20.0
    };
    let (_, r) = ui.allocate_space(vec2(width, 28.0));
    let resp = crate::widgets::HitArea::new(text.to_string(), ui.scope_id().with(("flat-button", widget)))
        .widget(format!("button:{widget}"))
        .enabled(enabled)
        .show_at(ui, r);
    let fill = match (strong, resp.response.hovered() && enabled) {
        (true, false) => t.accent,
        (true, true) => t.accent.gamma_multiply(1.15),
        (false, true) => t.hover,
        (false, false) => t.button,
    };
    // (white or black, whichever reads better on the theme's accent)
    let ink = if !enabled {
        t.text_disabled
    } else if !strong {
        t.text_label
    } else if egui::Rgba::from(t.accent).intensity() > 0.2 {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let p = ui.painter();
    p.rect_filled(r, 0.0, fill);
    // spaced capitals, closer together when the cell is narrow
    let caps =
        |spacing: f32| {
            egui::WidgetText::from(egui::RichText::new(text.to_uppercase()).font(t.semibold(10.5)).extra_letter_spacing(spacing).color(ink))
                .into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 4.0, egui::TextStyle::Button)
        };
    let mut galley = caps(2.0);
    if galley.elided {
        galley = caps(0.6);
    }
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, ink);
    resp.face_under_ring();
    let clicked = enabled && resp.clicked();
    if !tip.is_empty() {
        let _ = resp.on_hover_text(crate::i18n::tr(tip));
    }
    clicked
}

/// [`flat_button`] across the row.
fn step_button(ui: &mut egui::Ui, widget: &str, label: &str, strong: bool, enabled: bool) -> bool {
    let w = ui.available_width();
    flat_button(ui, widget, label, w, strong, enabled)
}

/// The folds past the essentials (`section:{id}`), in order; each starts closed.
const PRINTS: &str = "neg-prints";
const LOOK: &str = "neg-look";
const TONE: &str = "neg-tone";
const COLOR: &str = "neg-color";
const DETAIL: &str = "neg-detail";
const SETUP: &str = "neg-setup";
const FOLDS: [&str; 6] = [PRINTS, LOOK, TONE, COLOR, DETAIL, SETUP];

/// A section title, small spaced capitals, that folds its section shut and open (`section:{id}`, kept in
/// [`crate::state::UiState::folded_sections`]). Says whether the section is open.
fn fold_section_title(app: &mut LightcraftApp, ui: &mut egui::Ui, id: &str, title: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 36.0));
    let title = crate::i18n::tr(title);
    let resp = crate::panels::detail::host::target(ui, ("fold-header", id), r, crate::panels::detail::host::Target::new(title));
    let open = !app.ui.section_folded(id);
    crate::widgets::announce_disclosure(&resp, true, open, title);
    crate::widgets::register(ui, format!("section:{id}"), r);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 0.0, t.hover);
    }
    if resp.has_focus() {
        p.rect_stroke(r.shrink(1.0), 0.0, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    }
    p.hline(r.x_range(), r.top(), egui::Stroke::new(1.0, t.divider));
    let galley = egui::WidgetText::from(egui::RichText::new(title.to_uppercase()).font(t.semibold(11.0)).extra_letter_spacing(2.0)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        r.width() - 56.0,
        egui::TextStyle::Body,
    );
    ui.painter().galley(egui::pos2(r.left() + 16.0, r.center().y - galley.size().y / 2.0), galley, if open { t.text } else { t.text_label });
    let chevron = egui::Rect::from_center_size(egui::pos2(r.right() - 22.0, r.center().y), vec2(10.0, 10.0));
    crate::icons::paint(ui.painter(), chevron, if open { Icon::ChevronDown } else { Icon::ChevronRight }, t.text_dim);
    if craft::ui::contract::clicked(&resp) {
        app.ui.toggle_folded(id);
    }
    ui.add_space(if open { 6.0 } else { 0.0 });
    open
}

/// The scan as it is (the negative, before any conversion), with the crop
/// and, inside it, the margin the measurement leaves out drawn on it: what the film base and
/// levels are read from. The picture is read once per photo and orientation.
fn negative_thumb(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, d: &lightcraft_develop::DevelopSettings, border: f64) {
    let t = Tokens::get(ui.ctx());
    // a fixed height, picture or not, so nothing below moves when it arrives
    const HEIGHT: f32 = 150.0;
    ui.add_space(4.0);
    let (outer, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let key = egui::Id::unique(("negative-thumb", id.0, d.orientation));
    let cached: Option<egui::TextureHandle> = ui.ctx().data(|m| m.get_temp(key));
    let tex = match cached {
        Some(tex) => tex,
        None => {
            let Ok(src) = app.session.source_now(id, lightcraft_engine::SourceLevel::Thumb) else { return };
            let o = src.oriented(d.orientation);
            if o.width == 0 || o.height == 0 {
                return;
            }
            let enc = |v: f32| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
            let pixels = o.data.iter().map(|p| Color32::from_rgb(enc(p[0]), enc(p[1]), enc(p[2]))).collect();
            let img = egui::ColorImage { size: [o.width, o.height], source_size: vec2(o.width as f32, o.height as f32), pixels };
            let tex = ui.ctx().load_texture(format!("negative-thumb-{}", id.0), img, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|m| m.insert_temp(key, tex.clone()));
            tex
        }
    };
    let [w, h] = tex.size();
    let room = vec2(outer.width() - 48.0, HEIGHT);
    let scale = (room.x / w as f32).min(room.y / h as f32);
    let r = egui::Rect::from_center_size(outer.center(), vec2(w as f32 * scale, h as f32 * scale));
    register(ui, "image:negativeScan", r);
    resp.on_hover_text(crate::i18n::tr("The scan, with the area the film base and levels are measured in"));
    let p = ui.painter();
    p.image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    let c = d.crop.geometry.rect;
    let at = |x: f64, y: f64| egui::pos2(r.left() + x.clamp(0.0, 1.0) as f32 * r.width(), r.top() + y.clamp(0.0, 1.0) as f32 * r.height());
    let crop = egui::Rect::from_min_max(at(c.x0, c.y0), at(c.x1, c.y1));
    p.rect_stroke(crop, 0.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
    let inner = crop.shrink2(vec2(crop.width() * border as f32 / 100.0, crop.height() * border as f32 / 100.0));
    let corners = [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom(), inner.left_top()];
    p.extend(egui::Shape::dashed_line(&corners, egui::Stroke::new(1.0, t.accent), 4.0, 3.0));
}

/// Crop ratios offered, by `crop.aspect`'s names.
const ASPECTS: [(&str, &str); 8] = [
    ("original", "Original"),
    ("free", "Free"),
    ("2x3", "2 × 3"),
    ("4x5", "4 × 5"),
    ("1x1", "1 × 1"),
    ("5x7", "5 × 7"),
    ("4x3", "4 × 3"),
    ("16x9", "16 × 9"),
];

/// The Crop tab: straighten automatically, the ratio, quarter turns and the straighten angle;
/// the crop box itself is edited on the photo in Crop & Rotate.
fn crop_section(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, d: &lightcraft_develop::DevelopSettings, frames: usize) {
    let run = |app: &mut LightcraftApp, ui: &egui::Ui, c: &str, p: Value| {
        if let Err(e) = app.run(c, p) {
            app.toast(ui.ctx(), e);
        }
    };
    ui.add_space(10.0);
    padded(ui, |ui| {
        if step_button(ui, "negative-autoStraighten", "Straighten Automatically", false, true) {
            app.auto_straighten(ui.ctx());
        }
    });
    // named as the crop tool names it, an untouched crop included
    let original = app.session.catalog.photo(id).map(|p| {
        let (w, h) = (p.width.max(1) as f64, p.height.max(1) as f64);
        if d.orientation.swaps_axes() { h / w } else { w / h }
    });
    let label = crate::panels::right::aspect_label(app.crop_tool_aspect(), original);
    let shown = crate::i18n::tr(&label).to_string();
    let r = flat_dropdown(ui, "negative-aspect", "Aspect", &shown);
    egui::Popup::menu(&r).show(|ui| {
        for (value, name) in ASPECTS {
            if ui.selectable_label(false, crate::i18n::tr(name)).clicked() {
                run(app, ui, "crop.aspect", json!({"aspect": value}));
            }
        }
    });
    // a turn goes to every selected frame (the whole roll, right after its import), so say how many
    let rotate = match frames {
        0 | 1 => crate::i18n::tr("Rotate").to_string(),
        n => crate::i18n::tr("Rotate All {n}").replace("{n}", &n.to_string()),
    };
    labelled_row(ui, &rotate, 28.0, |ui| {
        let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        if flat_button(ui, "negative-rotateLeft", "Left", w, false, true) {
            run(app, ui, "photo.rotateLeft", json!({}));
        }
        if flat_button(ui, "negative-rotateRight", "Right", w, false, true) {
            run(app, ui, "photo.rotateRight", json!({}));
        }
    });
    control(app, ui, d, "crop.angle", true);
    padded(ui, |ui| {
        if step_button(ui, "negative-cropOnPhoto", "Crop on the Photo", false, true) {
            run(app, ui, "panel.crop", json!({}));
        }
    });
}

/// Copy, paste and reset, and with other frames selected sync and match, each one command.
fn action_bar(app: &mut LightcraftApp, ui: &mut egui::Ui, n: &lightcraft_develop::Negative, roll: &[PhotoId]) {
    let several = roll.len() > 1;
    let has_clip = app.session.clipboard.is_some();
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let count = if several { 5.0 } else { 3.0 };
            // each cell as wide as its word plus an even share of what is left, so the longest
            // ("Match") is not cut off in a narrow panel; equal cells when the words cannot all fit
            let labels: &[&str] = if several { &["Copy", "Paste", "Sync", "Match", "Reset"] } else { &["Copy", "Paste", "Reset"] };
            let font = Tokens::get(ui.ctx()).semibold(10.5);
            let natural = |label: &str| {
                let caps = crate::i18n::tr(label).to_uppercase();
                let text = ui.painter().layout_no_wrap(caps.clone(), font.clone(), Color32::WHITE).size().x;
                text + caps.chars().count() as f32 * 0.6 + 5.0
            };
            let room = ui.available_width() - gap * (count - 1.0);
            let slack = room - labels.iter().map(|l| natural(l)).sum::<f32>();
            let widths: Vec<(&str, f32)> =
                labels.iter().map(|&l| (l, if slack >= 0.0 { natural(l) + slack / count } else { room / count }.max(24.0))).collect();
            let button = |ui: &mut egui::Ui, id: &str, label: &str, tip: &str, enabled: bool| {
                let w = widths.iter().find(|(l, _)| *l == label).map_or(24.0, |(_, w)| *w);
                flat_button_tip(ui, id, label, w, false, enabled, tip)
            };
            if button(ui, "negative-copy", "Copy", "Copy this photo's edit settings", true)
                && let Err(e) = app.run("develop.copy", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
            if button(ui, "negative-paste", "Paste", "Paste the copied settings on the selected photos", has_clip)
                && let Err(e) = app.run("develop.paste", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
            // Sync copies every setting as it is, the picked film base and gray point included: so not
            // from a frame showing its negative onto converted ones, which would all turn back unseen
            let can_sync = n.enabled || !roll.iter().any(|x| app.session.develop_of(*x).is_some_and(|d| d.negative.enabled));
            if several && button(ui, "negative-syncRoll", "Sync", "Give the other selected frames this frame's settings", can_sync) {
                match app.run("develop.sync", json!({})) {
                    // the other frames are not on screen: say that they changed
                    Ok(r) => {
                        if let Some(n) = r["changed"].as_u64().filter(|n| *n > 0) {
                            let text = crate::i18n::tr_format!("Synced settings to {n} frame{}", crate::i18n::plural_s(n as usize), n = n);
                            app.toast(ui.ctx(), text);
                        }
                    }
                    Err(e) => app.toast(ui.ctx(), e),
                }
            }
            // Match Frames: each frame's converted brightness and colour to this one's (a camera-scanned roll
            // has the same exposure details on every frame, so matching those would change nothing)
            let tip = "Match the other selected frames' brightness and colour to this frame";
            if several
                && button(ui, "negative-match", "Match", tip, n.enabled)
                && let Err(e) = app.run("develop.negativeMatch", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
            if button(ui, "negative-reset", "Reset", "Reset this photo's edits (Undo brings them back)", true)
                && let Err(e) = app.run("develop.reset", json!({"ids": [roll[0].0]}))
            {
                app.toast(ui.ctx(), e);
            }
        });
    });
}

/// Whether any of `frames` still waits for its conversion.
fn pending(app: &LightcraftApp, frames: &[PhotoId]) -> bool {
    frames.iter().any(|x| app.session.develop_of(*x).is_none_or(|d| !d.negative.enabled || d.negative.measured.is_none()))
}

/// Whether the panel shows its Crop tab.
fn crop_tab_key() -> egui::Id {
    egui::Id::unique("negative-tab")
}

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let d = app.session.develop_of(id).unwrap_or_default();
    let n = d.negative.clone();
    let roll = frames(app, id);
    let crop_tab = ui.ctx().data(|m| m.get_temp::<bool>(crop_tab_key())).unwrap_or(false);
    if let Some(i) = cells(ui, "negativeTab", &[("Convert", "convert"), ("Crop", "crop")], usize::from(crop_tab), &[]) {
        ui.ctx().data_mut(|m| m.insert_temp(crop_tab_key(), i == 1));
    }
    if crop_tab {
        crop_section(app, ui, id, &d, roll.len());
        return;
    }
    ui.add_space(10.0);
    film_rows(app, ui, &d, roll.len());
    ui.add_space(6.0);
    convert_buttons(app, ui, id, &d, &roll);
    ui.add_space(10.0);
    // a black-and-white film has no colour to saturate
    let mono = lightcraft_pipeline::negative::preset_of(&n).monochrome;
    if n.enabled {
        for c in PRINT {
            control(app, ui, &d, c, !(mono && c == "negative.saturation"));
        }
        if !mono {
            white_balance_row(app, ui, &d);
        }
        ui.add_space(10.0);
    } else {
        // (a name being typed for a film stock goes with its row)
        ui.ctx().data_mut(|d| d.insert_temp(stock_draft_key(), None::<String>));
    }

    // Everything else, folded away until asked for.
    let seeded = egui::Id::unique("negative-advanced-seeded");
    if !ui.ctx().data(|m| m.get_temp::<bool>(seeded)).unwrap_or(false) {
        ui.ctx().data_mut(|m| m.insert_temp(seeded, true));
        for fold in FOLDS {
            if !app.ui.section_folded(fold) {
                app.ui.toggle_folded(fold);
            }
        }
    }
    if n.enabled {
        fold(app, ui, PRINTS, "Test Prints", |app, ui| prints_section(app, ui, id, &d, mono));
        fold(app, ui, LOOK, "Look", |app, ui| look_section(app, ui, &d));
        fold(app, ui, TONE, "Tone", |app, ui| tone_section(app, ui, &d));
        fold(app, ui, COLOR, "Color Balance", |app, ui| color_section(app, ui, &d));
        fold(app, ui, DETAIL, "Scan Detail", |app, ui| detail_section(app, ui, &d));
    }
    fold(app, ui, SETUP, "Setup", |app, ui| setup_section(app, ui, &d, &roll));
}

/// A fold titled `title` with `add`'s rows in it while it is open.
fn fold(app: &mut LightcraftApp, ui: &mut egui::Ui, id: &str, title: &str, add: impl FnOnce(&mut LightcraftApp, &mut egui::Ui)) {
    if fold_section_title(app, ui, id, title) {
        add(app, ui);
        ui.add_space(12.0);
    }
}

/// What a conversion starts from: the film, a saved film stock and the film border.
fn film_rows(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, frames: usize) {
    let n = &d.negative;
    let preset = lightcraft_pipeline::negative::preset_of(n);
    let r = flat_dropdown(ui, "negative-preset", "Film", preset.name);
    egui::Popup::menu(&r).show(|ui| {
        for p in &PRESETS {
            let item = ui.selectable_label(p.name == preset.name, p.name);
            register(ui, format!("negative-preset:{}", p.name), item.rect);
            if item.clicked() {
                // (choosing the film of a scan still to convert does not convert it)
                set(app, ui, json!({"preset": p.name, "on": n.enabled, "ids": selected_ids(app)}));
                // the other frames are not on screen: say that they changed
                if frames > 1 && app.session.active().and_then(|x| app.session.develop_of(x)).is_some_and(|d| d.negative.preset == p.name) {
                    let text = crate::i18n::tr("Film {name} set on {n} frames").replace("{name}", p.name).replace("{n}", &frames.to_string());
                    app.toast(ui.ctx(), text);
                }
            }
        }
    });
    stock_row(app, ui, d, frames);
    // without a pick, Convert looks for the border itself
    let unpicked = match (n.enabled, n.measured) {
        (_, Some(_)) => "Measured",
        (true, None) => "From Preset",
        (false, None) => "Automatic",
    };
    picker_row(app, ui, "negBase", "Film Border", n.base, n.measured.map(|m| m.base), unpicked);
    base_pick_warning(app, ui, n);
}

/// The one button: Convert while a frame waits for it, then Show the Negative.
fn convert_buttons(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, d: &lightcraft_develop::DevelopSettings, roll: &[PhotoId]) {
    let n = &d.negative;
    padded(ui, |ui| {
        if !pending(app, roll) {
            if step_button(ui, "negative-revert", "Show the Negative", false, true) {
                put_selector_away(app);
                set(app, ui, json!({"on": false}));
            }
            return;
        }
        // a frame of a converted roll showing its negative goes back as it was converted: converting
        // the roll again would give every frame this one's sliders
        let converted = |x: &PhotoId| app.session.develop_of(*x).is_some_and(|d| d.negative.enabled);
        // so the way back is the next step, and converting is offered beside it, named for what it does
        let peeking = !n.enabled && n.measured.is_some() && roll.iter().any(converted);
        if peeking {
            if step_button(ui, "negative-showPositive", "Show the Positive", true, true) {
                set(app, ui, json!({"on": true}));
            }
            ui.add_space(4.0);
        }
        let label = if peeking {
            crate::i18n::tr("Convert All {n} Again").replace("{n}", &roll.len().to_string())
        } else if roll.len() == 1 {
            crate::i18n::tr("Convert").to_string()
        } else {
            crate::i18n::tr("Convert {n} Negatives").replace("{n}", &roll.len().to_string())
        };
        if step_button(ui, "negative-convert", &label, !peeking, true) {
            let mut p = json!({"on": true, "advanced": true, "border": border_of(ui, id, n)});
            if let Some(stock) = stock_of(app, ui, d) {
                p["stock"] = json!(stock);
            }
            convert(app, ui, roll.len(), p);
            border_used(ui, id, n);
        }
    });
}

/// The panel's footer, pinned under its scrolling content on both tabs: the action bar, then
/// Export and, outside film-only mode (where leaving the panel means nothing), Done.
pub fn footer(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let n = app.session.develop_of(id).unwrap_or_default().negative.clone();
    let roll = frames(app, id);
    ui.add_space(10.0);
    action_bar(app, ui, &n, &roll);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let label = if roll.len() == 1 {
                crate::i18n::tr("Export…").to_string()
            } else {
                crate::i18n::tr("Export {n} Frames…").replace("{n}", &roll.len().to_string())
            };
            let done = !app.ui.settings.film_only;
            let gap = ui.spacing().item_spacing.x;
            let w = if done { ((ui.available_width() - gap) * 0.7).max(24.0) } else { ui.available_width() };
            if flat_button(ui, "negative-export", &label, w, !pending(app, &roll), true)
                && let Err(e) = app.run("dialog.export", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
            // as Return: back to the Edit panel
            let rest = ui.available_width().max(24.0);
            if done && flat_button(ui, "negative-done", "Done", rest, false, true) {
                let _ = app.run("tool.done", json!({}));
            }
        });
    });
    ui.add_space(10.0);
}

/// Long edge the test prints are rendered at (px).
const PRINT_EDGE: usize = 256;

/// The Test Prints fold: the frame as it is between a step either way of Exposure, Temp and Tint, or
/// on the Tone page of Saturation, Shadows and Highlights (a black-and-white film has no prints of
/// colour). Resting on one shows it large; picking it moves the slider (`develop.negativeTestPrint`),
/// and the next prints of brightness and colour are smaller steps from there.
fn prints_section(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, d: &lightcraft_develop::DevelopSettings, mono: bool) {
    const PAGES: [(&str, &str); 3] = [("Large", "large"), ("Small", "small"), ("Tone", "tone")];
    let key = egui::Id::unique(("negative-print-page", id.0));
    let mut page = ui.ctx().data(|m| m.get_temp::<usize>(key)).unwrap_or(0);
    if let Some(i) = cells(ui, "negativePrints", &PAGES, page, &[]) {
        page = i;
        ui.ctx().data_mut(|m| m.insert_temp(key, page));
    }
    let small = page == 1;
    let prints = if page == 2 { &TONE_PRINTS } else { &TEST_PRINTS };
    ui.add_space(8.0);
    let mut picked = None;
    padded(ui, |ui| {
        for [less, more] in prints.iter().filter(|[p, _]| !(mono && p.colors())) {
            const GAP: f32 = 4.0;
            const CAPTION: f32 = 20.0;
            let w = ((ui.available_width() - 2.0 * GAP) / 3.0).max(24.0);
            let h = (w * 0.75).round();
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + CAPTION + 4.0), Sense::hover());
            for (i, print) in [Some(less), None, Some(more)].into_iter().enumerate() {
                let cell = egui::Rect::from_min_size(row.min + vec2(i as f32 * (w + GAP), 0.0), vec2(w, h + CAPTION));
                if print_cell(app, ui, id, d, print, small, cell, h) {
                    picked = print;
                }
            }
        }
    });
    if let Some(print) = picked {
        match app.run("develop.negativeTestPrint", json!({"print": print.name, "small": small, "ids": [id.0]})) {
            Ok(_) => {
                ui.ctx().data_mut(|m| m.insert_temp(key, page.max(1)));
            }
            Err(e) => app.toast(ui.ctx(), e),
        }
    }
}

/// One of the test prints in `cell`, its picture `height` high over its name: `print`, or the frame
/// as it is, which there is nothing to pick on. Says whether it was picked.
#[allow(clippy::too_many_arguments)]
fn print_cell(
    app: &mut LightcraftApp,
    ui: &mut egui::Ui,
    id: PhotoId,
    d: &lightcraft_develop::DevelopSettings,
    print: Option<&TestPrint>,
    small: bool,
    cell: egui::Rect,
    height: f32,
) -> bool {
    let t = Tokens::get(ui.ctx());
    let label = crate::i18n::tr(print.map_or("Now", |p| p.label));
    let settings = print.map_or_else(|| d.clone(), |p| p.of(d, small));
    // (a slider at its end has no further print)
    let enabled = settings != *d;
    let area = print.map(|p| {
        crate::widgets::HitArea::new(label, egui::Id::unique(("test-print", p.name)))
            .widget(format!("testPrint:{}", p.name))
            .enabled(enabled)
            .show_at(ui, cell)
    });
    let hovered = enabled && area.as_ref().is_some_and(|a| a.hovered());
    let picture = egui::Rect::from_min_size(cell.min, vec2(cell.width(), height));
    let p = ui.painter();
    p.rect_filled(cell, 0.0, if hovered { t.hover } else { t.chrome });
    p.rect_filled(picture, 0.0, t.canvas);
    if (print.is_none() || enabled)
        && let Some(job) = app.session.variant_job(id, &settings, PRINT_EDGE)
        && let Some(tex) = app.renderer.variant(job)
    {
        p.image(tex.id(), picture, super::presets::cover_uv(picture, tex.size), Color32::WHITE);
    }
    let ink = if print.is_some() && !enabled {
        t.text_disabled
    } else if hovered {
        t.text
    } else {
        t.text_label
    };
    let name = crate::widgets::one_line(p, label, t.font(12.0), ink, cell.width() - 4.0);
    p.galley(egui::pos2(cell.center().x - name.size().x / 2.0, (picture.bottom() + cell.bottom() - name.size().y) / 2.0), name, ink);
    let Some(area) = area else { return false };
    area.face_under_ring();
    // Seen large by pointer or by keyboard. Once picked the print is the frame, and the one now in its
    // place a step further, which stays small until it is gone to again: the pick is what to look at.
    let clicked = enabled && area.clicked();
    let key = egui::Id::unique(("test-print-picked", area.response.id));
    let resting = area.hovered() || area.focus_visible;
    if clicked {
        ui.ctx().data_mut(|m| m.insert_temp(key, true));
    } else if !resting {
        ui.ctx().data_mut(|m| m.remove::<bool>(key));
    } else if enabled && !ui.ctx().data(|m| m.get_temp::<bool>(key)).unwrap_or(false) {
        app.hover_preview = Some(crate::HoverPreview { label: format!("{}: {label}", crate::i18n::tr("Test print")), settings });
    }
    clicked
}

/// The Look fold: the tone profile and colour look (picking one switches the Advanced mode on),
/// and saving the print sliders as a film stock.
fn look_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    let n = &d.negative;
    let preset = lightcraft_pipeline::negative::preset_of(n);
    // (in the Simple mode the film's own profile applies, whatever is stored)
    let tone = if n.advanced { n.tone.as_str() } else { "" };
    choice(app, ui, "tone", "Profile", tone, &TONES, Some(label_of(&TONES, preset.tone.name())));
    look_picker(app, ui, n, preset.look.name());
    ui.add_space(4.0);
    save_stock(app, ui, d);
}

/// The Tone fold: brightness, the tone sliders of the Advanced mode, and the soft ends.
fn tone_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    control(app, ui, d, TONE_FIRST, true);
    if d.negative.advanced {
        // the paper print places its tones by the meter, whatever the range between the points
        let paper = lightcraft_pipeline::negative::converter(&d.negative).prints();
        for c in TONE_ADVANCED {
            control(app, ui, d, c, !(paper && c == "negative.range"));
        }
    }
    for c in TONE_LAST {
        control(app, ui, d, c, true);
    }
}

/// The Color Balance fold: the gray point and white balance (Advanced mode), and the balance by
/// tonal range.
fn color_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    let n = &d.negative;
    if n.advanced {
        picker_row(app, ui, "negGray", "Gray Point", n.gray, None, "None");
        let wb = if n.wb.is_empty() { "as_is" } else { n.wb.as_str() };
        choice(app, ui, "wb", "White Balance", wb, &WBS, None);
    }
    ui.add_space(6.0);
    balance(app, ui, d);
}

/// The colour balance of one tonal range, picked in the cells above the sliders; a range with its
/// balance moved is marked, so an edit is not hidden behind another range.
fn balance(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    let key = egui::Id::unique("negative-balance-range");
    let on = ui.ctx().data(|m| m.get_temp::<usize>(key)).unwrap_or(1).min(RANGES.len() - 1);
    let moved: Vec<bool> = RANGES.iter().map(|(_, _, c)| c.iter().take(3).any(|c| controls::get(d, c).unwrap_or(0.0) != 0.0)).collect();
    let items = RANGES.map(|(label, key, _)| (label, key));
    if let Some(i) = cells(ui, "negativeRange", &items, on, &moved) {
        ui.ctx().data_mut(|m| m.insert_temp(key, i));
    }
    let Some((_, _, ids)) = RANGES.get(on) else { return };
    for (id, label) in ids.iter().zip(RANGE_LABELS) {
        let Some(spec) = controls::find(id) else { continue };
        let v = controls::get(d, id).unwrap_or(spec.default);
        let out = slider_salted(ui, spec, v, true, Some(label), egui::Id::unique(app.session.active()));
        apply_slider_out(app, spec, out, |app, v| app.run("develop.set", json!({"control": id, "value": v})));
    }
}

/// The Scan Detail fold: Scan Deblur and measuring the scan's blur.
fn detail_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    for c in DEBLUR {
        control(app, ui, d, c, true);
    }
    padded(ui, |ui| {
        if step_button(ui, "negative-measureBlur", "Measure Blur", false, true)
            && let Err(e) = app.run("develop.negativeMeasureBlur", json!({}))
        {
            app.toast(ui.ctx(), e);
        }
    });
}

/// The Setup fold: the scan with its measured area, the edge margin, measuring again, the
/// conversion's switch and its Simple / Advanced mode.
fn setup_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, roll: &[PhotoId]) {
    let n = &d.negative;
    let id = roll[0];
    negative_thumb(app, ui, id, d, border_of(ui, id, n));
    ui.add_space(6.0);
    border_slider(app, ui, id, n);
    if n.enabled {
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                if flat_button(ui, "negative-measure", "Measure Again", 0.0, false, true) {
                    let border = border_of(ui, id, n);
                    if n.roll.is_empty() {
                        set(app, ui, json!({"measure": true, "border": border}));
                    } else if let Err(e) = app.run("develop.negativeRoll", json!({"again": true, "border": border})) {
                        // (its roll tells what one frame cannot: it is measured with the others)
                        app.toast(ui.ctx(), e);
                    }
                    border_used(ui, id, n);
                }
                if roll.len() > 1 && flat_button(ui, "negative-measureRoll", "Measure Each Frame", 0.0, false, true) {
                    convert(app, ui, roll.len(), json!({"process": "frame", "border": border_of(ui, id, n)}));
                    border_used(ui, id, n);
                }
            });
        });
    }
    labelled_row(ui, "Mode", 28.0, |ui| {
        let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
        for (label, advanced) in [("Simple", false), ("Advanced", true)] {
            let key = if advanced { "negativeMode-advanced" } else { "negativeMode-simple" };
            if flat_button(ui, key, label, w, n.advanced == advanced, true) && n.advanced != advanced {
                if !advanced {
                    put_selector_away(app);
                }
                // (the mode alone: a conversion that is off stays off)
                set(app, ui, json!({"advanced": advanced, "on": n.enabled}));
            }
        }
    });
    padded(ui, |ui| {
        let mut on = n.enabled;
        let r = ui.checkbox(&mut on, crate::i18n::tr("Film negative"));
        register(ui, "check:negativeOn", r.rect);
        if r.changed() {
            if !on {
                put_selector_away(app);
            }
            set(app, ui, json!({"on": on}));
        }
    });
}

fn label_of(options: &[(&'static str, &'static str)], name: &str) -> &'static str {
    options.iter().find(|(k, _)| *k == name).map_or("", |(_, l)| *l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lightcraft_pipeline::negative::film::{Look, Tone, WbPreset};

    use std::collections::BTreeSet;

    /// The film model's names are what `develop.negative` takes: each menu lists every one of them,
    /// once.
    #[test]
    fn menus_name_every_choice_of_the_film_model() {
        let keys = |m: &[(&'static str, &'static str)]| m.iter().map(|(k, _)| *k).collect::<Vec<_>>();
        let set = |v: Vec<&'static str>| v.into_iter().collect::<BTreeSet<_>>();
        for (menu, model) in [
            (keys(&TONES), Tone::ALL.iter().map(|(_, n)| *n).collect::<Vec<_>>()),
            (keys(&LOOKS), Look::ALL.iter().map(|(_, n)| *n).collect()),
            (keys(&WBS), WbPreset::ALL.iter().map(|(_, n)| *n).collect()),
        ] {
            assert_eq!(set(menu.clone()).len(), menu.len(), "no entry twice: {menu:?}");
            assert_eq!(set(menu), set(model));
        }
    }
}
