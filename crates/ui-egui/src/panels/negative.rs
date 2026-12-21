//! The Convert Negative panel (Photo ▸ Convert Negative): a scanned film negative as a positive.
//!
//! Kept simple: the panel shows only the essentials of a film-scanning workflow, in the order
//! public guides for dedicated film-conversion tools describe it (see `docs/film-workflow.md`):
//! pick the film (and a saved film stock: its print sliders), convert (the frame or every selected
//! frame, each measured on its own scan), set exposure, brightness, contrast, temperature and tint,
//! sync the roll, export. The layout follows that workflow only; every control, word and colour is
//! ours.
//!
//! Everything else sits in the Advanced fold, which starts closed: the on/off switch, the
//! Simple / Advanced conversion mode, the edge margin and measuring again, saturation, and in the
//! Advanced mode the tone profile, white balance, colour look, the extra tone sliders and the film
//! base and gray point picked from the scan with the selector (the `negBase` / `negGray` canvas
//! tools, which run `develop.negativePick`). The sliders are develop controls (`negative.*`); the
//! conversion goes through `develop.negative`, the roll through `develop.sync` and
//! `develop.negative` per frame.

use egui::{Color32, Sense, vec2};
use lightcraft_catalog::PhotoId;
use lightcraft_engine::cmd::FILM_STOCKS;
use lightcraft_pipeline::negative::film::PRESETS;
use serde_json::{Value, json};

use super::edit::control;
use super::right::{fold_header, header};
use crate::LightcraftApp;
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::button::Button;
use crate::widgets::{divider, register, slider_salted, text_button};
use lightcraft_develop::ControlSpec;

/// The sliders always on show once the scan is converted.
const ESSENTIAL: [&str; 5] = ["negative.exposure", "negative.brightness", "negative.contrast", "negative.temp", "negative.tint"];

/// The sliders under Advanced in either mode.
const MORE_SLIDERS: [&str; 3] = ["negative.saturation", "negative.softHighs", "negative.softLows"];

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
    egui::Frame::NONE.inner_margin(egui::Margin { left: 24, right: 22, top: 6, bottom: 6 }).show(ui, add);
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
    let t = Tokens::get(ui.ctx());
    let shown = match (current, from_preset) {
        ("", Some(p)) => format!("{} ({})", crate::i18n::tr("From Preset"), crate::i18n::tr(p)),
        (v, _) => crate::i18n::tr(options.iter().find(|(k, _)| *k == v).map_or("From Preset", |(_, l)| *l)).to_string(),
    };
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(crate::i18n::tr(label)).font(t.font(13.0)).color(t.text_dim));
            let r = crate::widgets::dropdown(ui, &format!("negative-{key}"), &shown, t.font(14.0), t.text_label);
            egui::Popup::menu(&r).show(|ui| {
                if from_preset.is_some() && ui.selectable_label(current.is_empty(), crate::i18n::tr("From Preset")).clicked() {
                    set(app, ui, json!({ key: "" }));
                }
                for (value, name) in options {
                    if ui.selectable_label(current == *value, crate::i18n::tr(name)).clicked() {
                        set(app, ui, json!({ key: value }));
                    }
                }
            });
        });
    });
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
                if picked.is_some() && text_button(ui, &format!("negative-{clear}"), "Clear", false).clicked() {
                    set(app, ui, json!({ clear: true }));
                }
            });
        });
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
    if text_button(ui, "negative-done", "Done", false).clicked() {
        let _ = app.run("tool.done", json!({}));
    }
}

/// The edge margin the next measurement leaves out (% of each edge), kept for the panel's
/// lifetime: `develop.negative {border}` takes it, the settings don't store it.
const BORDER: ControlSpec = ControlSpec {
    id: "negative.border",
    label: "Edge Margin",
    section: lightcraft_develop::controls::Section::Light,
    min: 0.0,
    max: 45.0,
    default: 8.0,
    step: 1.0,
    decimals: 0,
    track: lightcraft_develop::Track::Plain,
};

fn border_of(ui: &egui::Ui) -> f64 {
    ui.ctx().data(|d| d.get_temp::<f64>(egui::Id::unique("negative-border"))).unwrap_or(BORDER.default)
}

/// The edge margin slider: kept here until Convert or Measure Again uses it.
fn border_slider(ui: &mut egui::Ui) {
    let v = border_of(ui);
    let out = slider_salted(ui, &BORDER, v, true, None, egui::Id::unique("negative-border-row"));
    if let Some(nv) = out.value {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("negative-border"), BORDER.clamp(nv)));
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
    let r = crate::widgets::dropdown(ui, "negative-look", &shown, t.font(14.0), t.text_dim);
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
            let text = if from_border > 0 {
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

/// The film stock picked in the panel (a saved Film Stocks preset's name; "" for none), kept for
/// the panel's lifetime: Convert passes it as `stock`.
fn stock_key() -> egui::Id {
    egui::Id::unique("negative-stock")
}

/// The name typed for Save as Film Stock while its row is open (`None`: closed).
fn stock_draft_key() -> egui::Id {
    egui::Id::unique("negative-stock-draft")
}

/// The picked film stock, `None` when there is none or it is no longer saved.
fn stock_of(app: &LightcraftApp, ui: &egui::Ui) -> Option<String> {
    let name = ui.ctx().data(|d| d.get_temp::<String>(stock_key()))?;
    app.session.presets.iter().any(|p| p.group == FILM_STOCKS && p.name == name).then_some(name)
}

/// The film stock row: a dropdown of None and the saved film stocks (picking one sets this frame's
/// print sliders to the stock's with `develop.negative {stock}`, and Convert passes it), and, once
/// the scan is converted, Save as Film Stock with a name field (`negative.saveStock`).
fn stock_row(app: &mut LightcraftApp, ui: &mut egui::Ui, n: &lightcraft_develop::Negative, frames: usize) {
    let stocks: Vec<(String, String)> =
        app.session.presets.iter().filter(|p| p.group == FILM_STOCKS).map(|p| (p.id.clone(), p.name.clone())).collect();
    let current = stock_of(app, ui);
    let at = current.as_ref().and_then(|c| stocks.iter().position(|(_, name)| name == c)).map_or(0, |i| i + 1);
    let mut items: Vec<(usize, &str, &str)> = vec![(0, "None", "none")];
    items.extend(stocks.iter().enumerate().map(|(i, (id, name))| (i + 1, name.as_str(), id.as_str())));
    let mut draft = ui.ctx().data(|d| d.get_temp::<Option<String>>(stock_draft_key())).flatten();
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let hint = "Saved print sliders (Exposure, Contrast, Saturation, Temp, Tint) for a film stock";
            if let Some(i) = crate::widgets::labeled_dropdown(ui, "negative-stock", "Film stock", hint, &items, at) {
                let stock = i.checked_sub(1).and_then(|i| stocks.get(i)).cloned();
                ui.ctx().data_mut(|d| d.insert_temp(stock_key(), stock.as_ref().map(|(_, name)| name.clone()).unwrap_or_default()));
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
                }
            }
            if n.enabled && draft.is_none() && text_button(ui, "negative-saveStock", "Save as Film Stock…", false).clicked() {
                draft = Some(current.clone().unwrap_or_default());
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("negative-stock-focus"), true));
            }
        });
        if !n.enabled {
            draft = None;
        }
        let Some(text) = draft.as_mut() else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            let field = crate::text_field::TextField::singleline("field:negativeStockName", text)
                .label(crate::i18n::tr("Film stock name"))
                .hint(crate::i18n::tr("Film stock name"))
                .width(180.0)
                .select_on_focus(true)
                .show(ui);
            if ui.ctx().data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("negative-stock-focus"))).unwrap_or(false) {
                crate::text_field::focus_id(ui.ctx(), field.response.id);
            }
            let name = text.trim().to_string();
            let save =
                text_button(ui, "negative-saveStockConfirm", "Save", false).clicked() || field.ending == Some(crate::text_field::Ending::Return);
            let cancel = text_button(ui, "negative-saveStockCancel", "Cancel", false).clicked() || field.cancelled();
            if save && !name.is_empty() {
                match app.run("negative.saveStock", json!({"name": name})) {
                    Ok(r) => {
                        let saved = r["name"].as_str().unwrap_or(&name).to_string();
                        app.toast(ui.ctx(), crate::i18n::tr("Saved film stock {name}").replace("{name}", &saved));
                        ui.ctx().data_mut(|d| d.insert_temp(stock_key(), saved));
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

/// A wide button for a section's main step.
fn step_button(ui: &mut egui::Ui, widget: &str, label: &str, primary: bool, enabled: bool) -> bool {
    let mut b = Button::new(label).widget(format!("button:{widget}")).min_width(ui.available_width()).enabled(enabled);
    if primary {
        b = b.primary();
    }
    b.show(ui).clicked()
}

/// The fold of everything past the essentials; starts closed.
const MORE: &str = "neg-advanced";

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let d = app.session.develop_of(id).unwrap_or_default();
    let n = d.negative.clone();
    let t = Tokens::get(ui.ctx());
    let roll = frames(app, id);
    let preset = lightcraft_pipeline::negative::preset_of(&n);
    header(ui, "Convert Negative");

    // The essentials, in the workflow's order: film, convert, a few sliders, roll, export.
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            let r = crate::widgets::dropdown(ui, "negative-preset", preset.name, t.font(14.0), t.text_label);
            egui::Popup::menu(&r).show(|ui| {
                for p in &PRESETS {
                    if ui.selectable_label(p.name == preset.name, p.name).clicked() {
                        set(app, ui, json!({"preset": p.name}));
                    }
                }
            });
            if n.enabled {
                look_picker(app, ui, &n, preset.look.name());
            }
        });
    });
    let pending: Vec<PhotoId> =
        roll.iter().copied().filter(|x| app.session.develop_of(*x).is_none_or(|d| !d.negative.enabled || d.negative.measured.is_none())).collect();
    if !pending.is_empty() {
        padded(ui, |ui| {
            let label = if roll.len() == 1 {
                crate::i18n::tr("Convert").to_string()
            } else {
                crate::i18n::tr("Convert {n} Negatives").replace("{n}", &roll.len().to_string())
            };
            ui.horizontal(|ui| {
                // the border sampler: a click on the film's unexposed border converts with that base
                let active = app.ui.tool == "negBase";
                let side = 32.0;
                let wide = ui.available_width() - side - ui.spacing().item_spacing.x;
                let clicked = Button::new(&label).widget("button:negative-convert").primary().min_width(wide).show(ui).clicked();
                if crate::widgets::icon_button(
                    ui,
                    "negSampleBorder",
                    Icon::Picker,
                    vec2(side, side),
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
                if clicked {
                    let mut p = json!({"on": true, "border": border_of(ui)});
                    if let Some(stock) = stock_of(app, ui) {
                        p["stock"] = json!(stock);
                    }
                    convert(app, ui, roll.len(), p);
                }
            });
        });
    }
    if n.enabled {
        for c in ESSENTIAL {
            control(app, ui, &d, c, true);
        }
        let others = roll.len() - 1;
        padded(ui, |ui| {
            if others > 0 {
                let label = crate::i18n::tr("Sync to {n} Frames").replace("{n}", &others.to_string());
                if step_button(ui, "negative-syncRoll", &label, false, true) {
                    match app.run("develop.sync", json!({"groups": ["negative"]})) {
                        Ok(_) => {
                            app.toast(ui.ctx(), crate::i18n::tr("Synced this frame's conversion to {n} frames").replace("{n}", &others.to_string()))
                        }
                        Err(e) => app.toast(ui.ctx(), e),
                    }
                }
                ui.add_space(4.0);
            }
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
    }

    // Everything else, folded away until asked for.
    let seeded = egui::Id::unique("negative-advanced-seeded");
    if !ui.ctx().data(|m| m.get_temp::<bool>(seeded)).unwrap_or(false) {
        ui.ctx().data_mut(|m| m.insert_temp(seeded, true));
        if !app.ui.section_folded(MORE) {
            app.ui.toggle_folded(MORE);
        }
    }
    if fold_header(app, ui, MORE, "Advanced") {
        advanced(app, ui, &d, &roll);
    }
    stock_row(app, ui, &n, roll.len());
    padded(ui, |ui| done_button(app, ui));
}

/// The Advanced fold: the switch, the measurement, the remaining sliders and choices, the film
/// base and gray point, and measuring the roll frame by frame.
fn advanced(app: &mut LightcraftApp, ui: &mut egui::Ui, d: &lightcraft_develop::DevelopSettings, roll: &[PhotoId]) {
    let n = d.negative.clone();
    let preset = lightcraft_pipeline::negative::preset_of(&n);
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
                if text_button(ui, key, label, n.advanced == advanced).clicked() && n.advanced != advanced {
                    if !advanced {
                        put_selector_away(app);
                    }
                    // (the mode alone: a conversion that is off stays off)
                    set(app, ui, json!({"advanced": advanced, "on": n.enabled}));
                }
            }
        });
    });
    border_slider(ui);
    if !n.enabled {
        return;
    }
    let others = roll.len() - 1;
    padded(ui, |ui| {
        ui.horizontal(|ui| {
            if text_button(ui, "negative-measure", "Measure Again", false).clicked() {
                set(app, ui, json!({"measure": true, "border": border_of(ui)}));
            }
            if others > 0 && text_button(ui, "negative-measureRoll", "Measure Each Frame", false).clicked() {
                convert(app, ui, roll.len(), json!({"process": "frame", "border": border_of(ui)}));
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
        choice(app, ui, "tone", "Profile", &n.tone, &TONES, Some(label_of(&TONES, preset.tone.name())));
        let wb = if n.wb.is_empty() { "as_is" } else { n.wb.as_str() };
        choice(app, ui, "wb", "White Balance", wb, &WBS, None);
        for c in TONE_ADVANCED {
            control(app, ui, d, c, true);
        }
    }
    for c in MORE_SLIDERS {
        control(app, ui, d, c, true);
    }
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
