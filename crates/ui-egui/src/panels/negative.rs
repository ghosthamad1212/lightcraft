//! The Convert Negative panel (Photo ▸ Convert Negative): a scanned film negative as a positive.
//!
//! Kept simple, in the order of a film-scanning workflow as public guides for dedicated
//! film-conversion tools describe it (see `docs/film-workflow.md`); the layout follows that
//! workflow only, every control, word and colour is ours. From the top:
//!
//! - the scan as it is, with the crop and the measured area drawn on it;
//! - Convert: sample the film border (the `negBase` selector), the film and its look, a saved
//!   film stock (its print sliders), the edge margin, and one button for the frame or the selected roll (`develop.negative`,
//!   `develop.negativeRoll`); once converted, the button shows the negative again;
//! - Basic: tone profile, exposure, brightness, contrast, the tone sliders, temperature and tint;
//! - a bar of Copy, Paste, Sync (the roll), Match (brightness and colour) and Reset;
//! - More, closed at first: the switch, the Simple / Advanced mode, measuring again or frame by
//!   frame, film base and gray point, white balance, the remaining sliders and colour balance;
//! - Export and Done.
//!
//! The sliders are develop controls (`negative.*`). The tone profile, look, white balance and the
//! extra tone sliders apply in the Advanced mode, which the panel's Convert switches on.

use egui::{Color32, Sense, vec2};
use lightcraft_catalog::PhotoId;
use lightcraft_engine::cmd::{FILM_STOCKS, has_stock};
use lightcraft_pipeline::negative::film::PRESETS;
use serde_json::{Value, json};

use super::edit::control;
use crate::LightcraftApp;
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::{divider, register, slider_salted};
use lightcraft_develop::ControlSpec;

/// The sliders under Advanced in either mode.
const MORE_SLIDERS: [&str; 3] = ["negative.saturation", "negative.softHighs", "negative.softLows"];

/// Scan Deblur: how much of the scan's blur comes out of its edges, and the blur's size (Measure
/// Blur sets it from the scan).
const DEBLUR: [&str; 2] = ["negative.deblur", "negative.deblurRadius"];

/// The colour balance by tonal range, under Advanced in either mode.
const BALANCE: [&str; 11] = [
    "negative.highsRed",
    "negative.highsGreen",
    "negative.highsBlue",
    "negative.highsRange",
    "negative.midsRed",
    "negative.midsGreen",
    "negative.midsBlue",
    "negative.lowsRed",
    "negative.lowsGreen",
    "negative.lowsBlue",
    "negative.lowsRange",
];

/// The tone sliders the Advanced mode adds.
const TONE_ADVANCED: [&str; 7] =
    ["negative.highlights", "negative.shadows", "negative.whites", "negative.blacks", "negative.fade", "negative.glow", "negative.range"];

/// Menu labels of the tone profiles, colour looks and white-balance presets, by the film model's
/// names.
const TONES: [(&str, &str); 14] = [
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

/// A caption in the label column, right-aligned, then whatever `add` lays out after it.
fn labelled_row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    egui::Frame::NONE
        .inner_margin(egui::Margin { left: 16, right: 16, top: 2, bottom: 2 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(LABEL_COLUMN, 22.0), Sense::hover());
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
    labelled_row(ui, label, |ui| {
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

/// The panel's two tabs as a row of equal flat cells; says which one was picked (`true`: Crop).
fn tabs(ui: &mut egui::Ui, crop: bool) -> Option<bool> {
    let t = Tokens::get(ui.ctx());
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let mut picked = None;
    for (i, (label, key)) in [("Convert", "convert"), ("Crop", "crop")].into_iter().enumerate() {
        let w = row.width() / 2.0;
        let r = egui::Rect::from_min_size(egui::pos2(row.left() + w * i as f32, row.top()), vec2(w, row.height()));
        let on = crop == (i == 1);
        let text = crate::i18n::tr(label);
        let resp = crate::widgets::HitArea::new(text.to_string(), ui.scope_id().with(("negative-tab", key)))
            .widget(format!("button:negativeTab-{key}"))
            .selected(on)
            .show_at(ui, r);
        let fill = if on {
            t.inset
        } else if resp.response.hovered() {
            t.hover
        } else {
            t.chrome
        };
        ui.painter().rect_filled(r, 0.0, fill);
        let g = egui::WidgetText::from(egui::RichText::new(text.to_uppercase()).font(t.semibold(10.5)).extra_letter_spacing(2.0)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            r.width() - 8.0,
            egui::TextStyle::Button,
        );
        ui.painter().galley(r.center() - g.size() / 2.0, g, if on { t.text } else { t.text_dim });
        resp.face_under_ring();
        if resp.clicked() && !on {
            picked = Some(i == 1);
        }
    }
    ui.painter().hline(row.x_range(), row.bottom(), egui::Stroke::new(1.0, t.divider));
    picked
}

/// The film base / gray point row: a swatch of the picked colour (none: what is used instead),
/// the selector and a clear button.
fn picker_row(app: &mut LightcraftApp, ui: &mut egui::Ui, tool: &str, label: &str, picked: Option<[f64; 3]>, fallback: &str) {
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr(label)).font(t.font(13.0)).color(t.text_dim));
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            match picked {
                Some(c) => {
                    let enc = |v: f64| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0) as f32) * 255.0).round() as u8;
                    let colour = Color32::from_rgb(enc(c[0]), enc(c[1]), enc(c[2]));
                    ui.painter().rect_filled(r, 4.0, colour);
                    ui.painter().rect_stroke(r, 4.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
                    // (the numbers of the colour shown, 0–255 sRGB, as a colour picker reports them)
                    resp.on_hover_text(format!("RGB {} {} {}", enc(c[0]), enc(c[1]), enc(c[2])));
                }
                None => {
                    ui.painter().rect_stroke(r, 4.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
                    ui.label(egui::RichText::new(crate::i18n::tr(fallback)).font(t.font(12.0)).color(t.text_dim));
                }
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
                    set(app, ui, json!({ clear: true }));
                }
            });
        });
    });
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
            set(app, ui, json!({"clearBase": true, "on": n.enabled}));
        }
    });
}

/// Puts away an armed Film Base or Gray Point selector (its row is gone, or the conversion is off).
fn put_selector_away(app: &mut LightcraftApp) {
    if matches!(app.ui.tool.as_str(), "negBase" | "negGray") {
        app.ui.tool.clear();
    }
}

/// The Done button: as Return (`tool.done`), back to the Edit panel.
fn done_button(app: &mut LightcraftApp, ui: &mut egui::Ui) {
    if flat_button(ui, "negative-done", "Done", 0.0, false, true) {
        let _ = app.run("tool.done", json!({}));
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
    let t = Tokens::get(ui.ctx());
    let current = if n.advanced { n.look.as_str() } else { "" };
    let shown = match current {
        "" => crate::i18n::tr(label_of(&LOOKS, film_look)).to_string(),
        v => crate::i18n::tr(label_of(&LOOKS, v)).to_string(),
    };
    let _ = t;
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

/// A small caption heading a group of controls.
fn note(ui: &mut egui::Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.label(egui::RichText::new(crate::i18n::tr(text)).font(t.font(12.0)).color(t.text_dim));
    });
}

/// The selected photos, the active one first.
fn frames(app: &LightcraftApp, id: PhotoId) -> Vec<PhotoId> {
    let mut v = app.session.selected();
    v.retain(|x| *x != id);
    v.insert(0, id);
    v
}

/// Converts the active photo (`develop.negative`), or, with `frames` selected, the roll together
/// (`develop.negativeRoll`: one film base and colour for the roll, each frame's own exposure,
/// unless `p` names another process), in one undo step. Tells the user how it went.
fn convert(app: &mut LightcraftApp, ui: &egui::Ui, frames: usize, p: Value) {
    if frames <= 1 {
        let mut p = p;
        if let Some(o) = p.as_object_mut() {
            o.remove("process");
            o.insert("on".into(), json!(true));
        }
        set(app, ui, p);
        return;
    }
    match app.run("develop.negativeRoll", p) {
        Ok(r) => {
            let n = r["changed"].as_u64().unwrap_or(0);
            let from_border = r["frames"].as_array().map_or(0, |f| f.iter().filter(|f| f["measuredBase"] == "border").count());
            let text = if let Some(w) = r["baseWarning"].as_str() {
                crate::i18n::tr(w).to_string()
            } else if from_border > 0 {
                crate::i18n::tr("Converted {n} frames as one roll, the film base taken from the border on {b}")
                    .replace("{n}", &n.to_string())
                    .replace("{b}", &from_border.to_string())
            } else {
                crate::i18n::tr("Converted {n} frames as one roll").replace("{n}", &n.to_string())
            };
            app.toast(ui.ctx(), text);
        }
        Err(e) => app.toast(ui.ctx(), e),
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
/// frames' print sliders to the stock's with `preset.apply`, and Convert passes it), and, once
/// the scan is converted, Save as Film Stock with a name field (`negative.saveStock`).
fn stock_row(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, frames: usize) {
    let stocks: Vec<(String, String)> =
        app.session.presets.iter().filter(|p| p.group == FILM_STOCKS).map(|p| (p.id.clone(), p.name.clone())).collect();
    let current = stock_of(app, ui, d);
    let at = current.as_ref().and_then(|c| stocks.iter().position(|(id, _)| id == c)).map_or(0, |i| i + 1);
    let mut items: Vec<(usize, &str, &str)> = vec![(0, "None", "none")];
    items.extend(stocks.iter().enumerate().map(|(i, (id, name))| (i + 1, name.as_str(), id.as_str())));
    let mut draft = ui.ctx().data(|d| d.get_temp::<Option<String>>(stock_draft_key())).flatten();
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
    if !d.negative.enabled {
        ui.ctx().data_mut(|d| d.insert_temp(stock_draft_key(), None::<String>));
        return;
    }
    padded(ui, |ui| {
        if draft.is_none() && step_button(ui, "negative-saveStock", "Save as Film Stock…", false, true) {
            draft = Some(at.checked_sub(1).and_then(|i| stocks.get(i)).map(|(_, name)| name.clone()).unwrap_or_default());
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("negative-stock-focus"), true));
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
    let ink = if !enabled {
        t.text_disabled
    } else if strong {
        Color32::WHITE
    } else {
        t.text_label
    };
    let p = ui.painter();
    p.rect_filled(r, 0.0, fill);
    // spaced capitals, closer together when the cell is narrow
    let caps = |spacing: f32| {
        egui::WidgetText::from(egui::RichText::new(text.to_uppercase()).font(t.semibold(10.5)).extra_letter_spacing(spacing)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            r.width() - 4.0,
            egui::TextStyle::Button,
        )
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

/// The fold of everything past the essentials; starts closed.
const MORE: &str = "neg-advanced";

/// The Basic section's sliders: these three in either mode.
const BASIC: [&str; 3] = ["negative.exposure", "negative.brightness", "negative.contrast"];

/// The Basic tone sliders that apply in the Advanced mode, which the panel's Convert uses.
const BASIC_ADVANCED: [&str; 4] = ["negative.highlights", "negative.shadows", "negative.whites", "negative.blacks"];

/// The colour sliders closing the Basic section.
const BASIC_COLOR: [&str; 2] = ["negative.temp", "negative.tint"];

/// A section title: small spaced capitals between two hairlines.
fn section_title(ui: &mut egui::Ui, title: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let p = ui.painter();
    p.hline(r.x_range(), r.top(), egui::Stroke::new(1.0, t.divider));
    p.hline(r.x_range(), r.bottom(), egui::Stroke::new(1.0, t.divider));
    let galley = egui::WidgetText::from(egui::RichText::new(crate::i18n::tr(title).to_uppercase()).font(t.semibold(11.0)).extra_letter_spacing(2.0))
        .into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 32.0, egui::TextStyle::Body);
    ui.painter().galley(egui::pos2(r.left() + 16.0, r.center().y - galley.size().y / 2.0), galley, t.text);
    ui.add_space(6.0);
}

/// [`section_title`] that folds its section shut and open (`section:{id}`, kept in
/// [`crate::state::UiState::folded_sections`]). Says whether the section is open.
fn fold_section_title(app: &mut LightcraftApp, ui: &mut egui::Ui, id: &str, title: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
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
    p.hline(r.x_range(), r.bottom(), egui::Stroke::new(1.0, t.divider));
    let galley = egui::WidgetText::from(egui::RichText::new(title.to_uppercase()).font(t.semibold(11.0)).extra_letter_spacing(2.0)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        r.width() - 56.0,
        egui::TextStyle::Body,
    );
    ui.painter().galley(egui::pos2(r.left() + 16.0, r.center().y - galley.size().y / 2.0), galley, t.text);
    let chevron = egui::Rect::from_center_size(egui::pos2(r.right() - 22.0, r.center().y), vec2(10.0, 10.0));
    crate::icons::paint(ui.painter(), chevron, if open { Icon::ChevronDown } else { Icon::ChevronRight }, t.text_dim);
    if craft::ui::contract::clicked(&resp) {
        app.ui.toggle_folded(id);
    }
    ui.add_space(if open { 6.0 } else { 0.0 });
    open
}

/// The scan as it is (the negative, before any conversion) at the top of the panel, with the crop
/// and, inside it, the margin the measurement leaves out drawn on it: what the film base and
/// levels are read from. The picture is read once per photo and orientation.
fn negative_thumb(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId, d: &lightcraft_develop::DevelopSettings, border: f64) {
    let t = Tokens::get(ui.ctx());
    // a fixed height, picture or not, so nothing below moves when it arrives
    const HEIGHT: f32 = 150.0;
    ui.add_space(12.0);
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
    ("original", "As Shot"),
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
fn crop_section(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings) {
    let run = |app: &mut LightcraftApp, ui: &egui::Ui, c: &str, p: Value| {
        if let Err(e) = app.run(c, p) {
            app.toast(ui.ctx(), e);
        }
    };
    section_title(ui, "Auto");
    padded(ui, |ui| {
        if step_button(ui, "negative-autoStraighten", "Straighten Automatically", false, true) {
            run(app, ui, "crop.autoStraighten", json!({}));
        }
    });
    section_title(ui, "Aspect and Rotation");
    let shown = match d.crop.aspect {
        None => crate::i18n::tr("Free").to_string(),
        Some((w, h)) => ASPECTS
            .iter()
            .find(|(k, _)| {
                k.split_once('x')
                    .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
                    .is_some_and(|(a, b)| a * h == b * w || a * w == b * h)
            })
            .map_or_else(|| format!("{w} × {h}"), |(_, l)| crate::i18n::tr(l).to_string()),
    };
    let r = flat_dropdown(ui, "negative-aspect", "Aspect", &shown);
    egui::Popup::menu(&r).show(|ui| {
        for (value, name) in ASPECTS {
            if ui.selectable_label(false, crate::i18n::tr(name)).clicked() {
                run(app, ui, "crop.aspect", json!({"aspect": value}));
            }
        }
    });
    labelled_row(ui, "Rotate", |ui| {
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

/// The bar closing the panel: copy, paste, sync, match and reset, each one command.
fn action_bar(app: &mut LightcraftApp, ui: &mut egui::Ui, n: &lightcraft_develop::Negative, roll: &[PhotoId]) {
    let others = roll.len() - 1;
    let has_clip = app.session.clipboard.is_some();
    ui.add_space(10.0);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let w = ((ui.available_width() - gap * 4.0) / 5.0).max(24.0);
            let button = |ui: &mut egui::Ui, id: &str, label: &str, tip: &str, enabled: bool| flat_button_tip(ui, id, label, w, false, enabled, tip);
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
            // Sync copies every setting as it is, the picked film base and gray point included
            if button(ui, "negative-syncRoll", "Sync", "Give the other selected frames this frame's settings", others > 0)
                && let Err(e) = app.run("develop.sync", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
            // Match Frames: each frame's converted brightness and colour to this one's (a camera-scanned roll
            // has the same exposure details on every frame, so matching those would change nothing)
            let tip = "Match the other selected frames' brightness and colour to this frame";
            if button(ui, "negative-match", "Match", tip, others > 0 && n.enabled) {
                match app.run("develop.negativeMatch", json!({})) {
                    Ok(r) => {
                        let left = r["frames"].as_array().map_or(0, |f| f.iter().filter(|f| f["applied"] != true).count());
                        if left > 0 {
                            let text = "{n} frames could not be matched: too different from this one, or nothing to measure";
                            app.toast(ui.ctx(), crate::i18n::tr(text).replace("{n}", &left.to_string()));
                        }
                    }
                    Err(e) => app.toast(ui.ctx(), e),
                }
            }
            if button(ui, "negative-reset", "Reset", "Reset this photo's edits (Undo brings them back)", true)
                && let Err(e) = app.run("develop.reset", json!({"ids": [roll[0].0]}))
            {
                app.toast(ui.ctx(), e);
            }
        });
    });
}

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let d = app.session.develop_of(id).unwrap_or_default();
    let n = d.negative.clone();
    let t = Tokens::get(ui.ctx());
    let roll = frames(app, id);
    let preset = lightcraft_pipeline::negative::preset_of(&n);
    let border = border_of(ui, id, &n);
    negative_thumb(app, ui, id, &d, border);
    ui.add_space(10.0);
    let tab_key = egui::Id::unique("negative-tab");
    let crop_tab = ui.ctx().data(|m| m.get_temp::<bool>(tab_key)).unwrap_or(false);
    if let Some(crop) = tabs(ui, crop_tab) {
        ui.ctx().data_mut(|m| m.insert_temp(tab_key, crop));
    }
    if crop_tab {
        crop_section(app, ui, &d);
        // in film mode leaving the tab ends cropping; elsewhere Done puts the crop tool away
        if !app.ui.settings.film_only {
            padded(ui, |ui| done_button(app, ui));
        }
        return;
    }

    // Convert (the tab names it): sample the border, the film and look, the margin, and the one button
    ui.add_space(8.0);
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let active = app.ui.tool == "negBase";
            if crate::widgets::icon_button(
                ui,
                "negSampleBorder",
                Icon::Picker,
                vec2(28.0, 28.0),
                active,
                true,
                "Click the film border to convert from it",
            )
            .clicked()
            {
                if active {
                    app.ui.tool.clear();
                } else if let Err(e) = app.run("tool.negBase", json!({})) {
                    app.toast(ui.ctx(), e);
                }
            }
            ui.label(egui::RichText::new(crate::i18n::tr("Sample Film Border")).font(t.font(13.0)).color(t.text_label));
        });
    });
    base_pick_warning(app, ui, &n);
    let r = flat_dropdown(ui, "negative-preset", "Film", preset.name);
    egui::Popup::menu(&r).show(|ui| {
        for p in &PRESETS {
            let item = ui.selectable_label(p.name == preset.name, p.name);
            register(ui, format!("negative-preset:{}", p.name), item.rect);
            if item.clicked() {
                // (choosing the film of a scan still to convert does not convert it)
                set(app, ui, json!({"preset": p.name, "on": n.enabled}));
            }
        }
    });
    if n.enabled {
        look_picker(app, ui, &n, preset.look.name());
    }
    stock_row(app, ui, &d, roll.len());
    border_slider(app, ui, id, &n);
    ui.add_space(6.0);
    let pending = roll.iter().any(|x| app.session.develop_of(*x).is_none_or(|d| !d.negative.enabled || d.negative.measured.is_none()));
    padded(ui, |ui| {
        // a frame of a converted roll showing its negative goes back as it was converted: converting
        // the roll again would give every frame this one's sliders
        let converted = |x: &PhotoId| app.session.develop_of(*x).is_some_and(|d| d.negative.enabled);
        if !n.enabled && n.measured.is_some() && roll.iter().any(converted) {
            if step_button(ui, "negative-showPositive", "Show the Positive", false, true) {
                set(app, ui, json!({"on": true}));
            }
            ui.add_space(4.0);
        }
        if pending {
            let label = if roll.len() == 1 {
                crate::i18n::tr("Convert").to_string()
            } else {
                crate::i18n::tr("Convert {n} Negatives").replace("{n}", &roll.len().to_string())
            };
            if step_button(ui, "negative-convert", &label, false, true) {
                let mut p = json!({"on": true, "advanced": true, "border": border});
                if let Some(stock) = stock_of(app, ui, &d) {
                    p["stock"] = json!(stock);
                }
                convert(app, ui, roll.len(), p);
                border_used(ui, id, &n);
            }
        } else if step_button(ui, "negative-revert", "Show the Negative", false, true) {
            put_selector_away(app);
            set(app, ui, json!({"on": false}));
        }
    });

    // Basic: the tone profile and the sliders most scans need
    if n.enabled {
        section_title(ui, "Basic");
        if n.advanced {
            choice(app, ui, "tone", "Profile", &n.tone, &TONES, Some(label_of(&TONES, preset.tone.name())));
        }
        for c in BASIC {
            control(app, ui, &d, c, true);
        }
        if n.advanced {
            for c in BASIC_ADVANCED {
                control(app, ui, &d, c, true);
            }
        }
        for c in BASIC_COLOR {
            control(app, ui, &d, c, true);
        }
    }

    // Everything else, folded away until asked for.
    let seeded = egui::Id::unique("negative-advanced-seeded");
    if !ui.ctx().data(|m| m.get_temp::<bool>(seeded)).unwrap_or(false) {
        ui.ctx().data_mut(|m| m.insert_temp(seeded, true));
        if !app.ui.section_folded(MORE) {
            app.ui.toggle_folded(MORE);
        }
    }
    if fold_section_title(app, ui, MORE, "More") {
        advanced(app, ui, &d, &roll);
    }
    padded(ui, |ui| {
        ui.vertical(|ui| {
            let label = if roll.len() == 1 {
                crate::i18n::tr("Export…").to_string()
            } else {
                crate::i18n::tr("Export {n} Frames…").replace("{n}", &roll.len().to_string())
            };
            if step_button(ui, "negative-export", &label, false, true)
                && let Err(e) = app.run("dialog.export", json!({}))
            {
                app.toast(ui.ctx(), e);
            }
        });
        if !app.ui.settings.film_only {
            ui.add_space(6.0);
            done_button(app, ui);
        }
    });
}

/// The panel's footer, pinned under its scrolling content on both tabs: copy, paste, sync,
/// match and reset.
pub fn footer(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let n = app.session.develop_of(id).unwrap_or_default().negative.clone();
    let roll = frames(app, id);
    action_bar(app, ui, &n, &roll);
    ui.add_space(10.0);
}

/// The Advanced fold: the switch, the measurement, the remaining sliders and choices, the film
/// base and gray point, and measuring the roll frame by frame.
fn advanced(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, roll: &[PhotoId]) {
    let n = d.negative.clone();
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
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for (label, advanced) in [("Simple", false), ("Advanced", true)] {
                let key = if advanced { "negativeMode-advanced" } else { "negativeMode-simple" };
                if flat_button(ui, key, label, 0.0, n.advanced == advanced, true) && n.advanced != advanced {
                    if !advanced {
                        put_selector_away(app);
                    }
                    // (the mode alone: a conversion that is off stays off)
                    set(app, ui, json!({"advanced": advanced, "on": n.enabled}));
                }
            }
        });
    });
    if !n.enabled {
        return;
    }
    let others = roll.len() - 1;
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            if flat_button(ui, "negative-measure", "Measure Again", 0.0, false, true) {
                set(app, ui, json!({"measure": true, "border": border_of(ui, roll[0], &n)}));
                border_used(ui, roll[0], &n);
            }
            if others > 0 && flat_button(ui, "negative-measureRoll", "Measure Each Frame", 0.0, false, true) {
                convert(app, ui, roll.len(), json!({"process": "frame", "border": border_of(ui, roll[0], &n)}));
                border_used(ui, roll[0], &n);
            }
        });
    });
    if n.advanced {
        picker_row(app, ui, "negBase", "Film Base", n.base, if n.measured.is_some() { "Measured" } else { "From Preset" });
        if n.base.is_none()
            && let Some(m) = n.measured
        {
            swatch_row(ui, "Measured base", m.base);
        }
        picker_row(app, ui, "negGray", "Gray Point", n.gray, "None");
        let wb = if n.wb.is_empty() { "as_is" } else { n.wb.as_str() };
        choice(app, ui, "wb", "White Balance", wb, &WBS, None);
        // the paper print places its tones by the meter, whatever the range between the points
        let paper = lightcraft_pipeline::negative::converter(&n).prints();
        for c in TONE_ADVANCED.iter().filter(|c| !BASIC_ADVANCED.contains(c)) {
            control(app, ui, d, c, !(paper && *c == "negative.range"));
        }
    }
    // a black-and-white film has no colour to saturate
    let mono = lightcraft_pipeline::negative::preset_of(&n).monochrome;
    for c in MORE_SLIDERS {
        control(app, ui, d, c, !(mono && c == "negative.saturation"));
    }
    divider(ui);
    note(ui, "Scan Detail");
    for c in DEBLUR {
        control(app, ui, d, c, true);
    }
    padded(ui, |ui| {
        if flat_button(ui, "negative-measureBlur", "Measure Blur", 0.0, false, true)
            && let Err(e) = app.run("develop.negativeMeasureBlur", json!({}))
        {
            app.toast(ui.ctx(), e);
        }
    });
    divider(ui);
    note(ui, "Color Balance");
    for c in BALANCE {
        control(app, ui, d, c, true);
    }
}

/// A read-only swatch of a scan colour (linear), with its numbers on hover.
fn swatch_row(ui: &mut egui::Ui, label: &str, c: [f64; 3]) {
    let t = Tokens::get(ui.ctx());
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr(label)).font(t.font(13.0)).color(t.text_dim));
            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            let enc = |v: f64| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0) as f32) * 255.0).round() as u8;
            ui.painter().rect_filled(r, 4.0, Color32::from_rgb(enc(c[0]), enc(c[1]), enc(c[2])));
            ui.painter().rect_stroke(r, 4.0, egui::Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
            resp.on_hover_text(format!("RGB {} {} {}", enc(c[0]), enc(c[1]), enc(c[2])));
        });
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
