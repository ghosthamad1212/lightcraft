//! The Convert Negative panel (Photo ▸ Convert Negative): a scanned film negative as a positive.
//!
//! The sections follow a film-scanning workflow from top to bottom, as public guides for
//! dedicated film-conversion tools describe it (see `docs/film-workflow.md`'s sources): set up and
//! convert the scan (film, edge margin, one button for the frame or the whole selection), then
//! tone, colour and the film base, then carry the conversion across the roll and export. Each
//! section folds. The layout follows that workflow only; every control, word and colour is ours.
//!
//! Simple shows the film, six sliders and the roll and export steps. Advanced adds the tone
//! profile, white balance, colour look, the extra tone sliders, and the film base and gray point
//! picked from the scan with the selector (the `negBase` / `negGray` canvas tools, which run
//! `develop.negativePick`). The sliders are develop controls (`negative.*`); the conversion goes
//! through `develop.negative`, the roll through `develop.sync` and `develop.negative` per frame.

use egui::{Color32, Sense, vec2};
use lightcraft_catalog::PhotoId;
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

/// The Tone section's sliders, in Simple and Advanced.
const TONE_SIMPLE: [&str; 3] = ["negative.exposure", "negative.brightness", "negative.contrast"];

/// The tone sliders Advanced adds.
const TONE_ADVANCED: [&str; 7] =
    ["negative.highlights", "negative.shadows", "negative.whites", "negative.blacks", "negative.fade", "negative.glow", "negative.range"];

/// The Color section's sliders.
const COLOR: [&str; 3] = ["negative.temp", "negative.tint", "negative.saturation"];

/// Menu labels of the tone profiles, colour looks and white-balance presets, by the film model's
/// names.
const TONES: [(&str, &str); 13] = [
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
];
const LOOKS: [(&str, &str); 5] = [("neutral", "Neutral"), ("lab_warm", "Lab Warm"), ("lab_cool", "Lab Cool"), ("print", "Print"), ("clean", "Clean")];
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

/// A short caption under a section's controls.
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

/// Converts each of `ids` with its own measurement (`develop.negative` on each as the active
/// photo), then makes `back` active again. Says how many were converted.
fn convert_each(app: &mut LightcraftApp, ui: &egui::Ui, ids: &[PhotoId], back: PhotoId, p: Value) -> usize {
    let all: Vec<u64> = app.session.selected().iter().map(|x| x.0).collect();
    let mut done = 0;
    for x in ids {
        if let Err(e) = app.run("library.select", json!({"ids": all, "active": x.0})) {
            app.toast(ui.ctx(), e);
            break;
        }
        match app.run("develop.negative", p.clone()) {
            Ok(_) => done += 1,
            Err(e) => {
                app.toast(ui.ctx(), e);
                break;
            }
        }
    }
    let _ = app.run("library.select", json!({"ids": all, "active": back.0}));
    done
}

/// A wide button for a section's main step.
fn step_button(ui: &mut egui::Ui, widget: &str, label: &str, primary: bool, enabled: bool) -> bool {
    let mut b = Button::new(label).widget(format!("button:{widget}")).min_width(ui.available_width()).enabled(enabled);
    if primary {
        b = b.primary();
    }
    b.show(ui).clicked()
}

pub fn show(app: &mut LightcraftApp, ui: &mut egui::Ui, id: PhotoId) {
    let d = app.session.develop_of(id).unwrap_or_default();
    let n = d.negative.clone();
    let t = Tokens::get(ui.ctx());
    let roll = frames(app, id);
    header(ui, "Convert Negative");

    // 1. Convert: the scan settings, then the one-click conversion
    if fold_header(app, ui, "neg-convert", "Conversion") {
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
        let preset = lightcraft_pipeline::negative::preset_of(&n);
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(crate::i18n::tr("Film")).font(t.font(13.0)).color(t.text_dim));
                let r = crate::widgets::dropdown(ui, "negative-preset", preset.name, t.font(14.0), t.text_label);
                egui::Popup::menu(&r).show(|ui| {
                    for p in &PRESETS {
                        if ui.selectable_label(p.name == preset.name, p.name).clicked() {
                            set(app, ui, json!({"preset": p.name}));
                        }
                    }
                });
            });
        });
        padded(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(crate::i18n::tr("Controls")).font(t.font(13.0)).color(t.text_dim));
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
        let border = border_of(ui);
        padded(ui, |ui| {
            let pending: Vec<PhotoId> = roll
                .iter()
                .copied()
                .filter(|x| app.session.develop_of(*x).is_none_or(|d| !d.negative.enabled || d.negative.measured.is_none()))
                .collect();
            if pending.is_empty() {
                if step_button(ui, "negative-measure", "Measure Again", false, true) {
                    set(app, ui, json!({"measure": true, "border": border}));
                }
            } else {
                let label = if pending.len() == 1 {
                    crate::i18n::tr("Convert Negative").to_string()
                } else {
                    crate::i18n::tr("Convert {n} Negatives").replace("{n}", &pending.len().to_string())
                };
                if step_button(ui, "negative-convert", &label, true, true) {
                    let done = convert_each(app, ui, &pending, id, json!({"on": true, "border": border}));
                    if done > 1 {
                        app.toast(ui.ctx(), crate::i18n::tr("Converted {n} negatives, each measured on its own").replace("{n}", &done.to_string()));
                    }
                }
            }
        });
        note(
            ui,
            "The film base and levels are measured inside the crop, this far in from each edge. Crop to the frame and measure again if the holder or the border shows.",
        );
    }

    if !n.enabled {
        divider(ui);
        padded(ui, |ui| {
            ui.label(egui::RichText::new(crate::i18n::tr("Switch on to render this scan of a film negative as a positive.")).color(t.text_dim));
            ui.add_space(6.0);
            done_button(app, ui);
        });
        return;
    }
    let preset = lightcraft_pipeline::negative::preset_of(&n);

    // 2. Tone: the profile, then the tone sliders
    if fold_header(app, ui, "neg-tone", "Tone") {
        if n.advanced {
            choice(app, ui, "tone", "Profile", &n.tone, &TONES, Some(label_of(&TONES, preset.tone.name())));
        }
        for c in TONE_SIMPLE {
            control(app, ui, &d, c, true);
        }
        if n.advanced {
            for c in TONE_ADVANCED {
                control(app, ui, &d, c, true);
            }
        }
    }

    // 3. Color: white balance and the neutral point, then the colour sliders
    if fold_header(app, ui, "neg-color", "Color") {
        if n.advanced {
            let wb = if n.wb.is_empty() { "as_is" } else { n.wb.as_str() };
            choice(app, ui, "wb", "White Balance", wb, &WBS, None);
            picker_row(app, ui, "negGray", "Gray Point", n.gray, "None");
        }
        for c in COLOR {
            control(app, ui, &d, c, true);
        }
        if n.advanced {
            choice(app, ui, "look", "Look", &n.look, &LOOKS, Some(label_of(&LOOKS, preset.look.name())));
        }
    }

    // 4. Film base: what the conversion takes as the unexposed film
    if n.advanced && fold_header(app, ui, "neg-base", "Film Base") {
        picker_row(app, ui, "negBase", "Film Base", n.base, if n.measured.is_some() { "Measured" } else { "From Preset" });
        if n.base.is_none()
            && let Some(m) = n.measured
        {
            swatch_row(ui, "Measured base", m.base);
        }
    }

    // 5. Roll: this frame's conversion to the rest of the selection
    if fold_header(app, ui, "neg-roll", "Roll") {
        let others = roll.len() - 1;
        padded(ui, |ui| {
            let label = if others == 0 {
                crate::i18n::tr("Sync to Roll").to_string()
            } else {
                crate::i18n::tr("Sync to {n} Frames").replace("{n}", &others.to_string())
            };
            if step_button(ui, "negative-syncRoll", &label, false, others > 0) {
                match app.run("develop.sync", json!({"groups": ["negative"]})) {
                    Ok(_) => app.toast(ui.ctx(), crate::i18n::tr("Synced this frame's conversion to {n} frames").replace("{n}", &others.to_string())),
                    Err(e) => app.toast(ui.ctx(), e),
                }
            }
            ui.add_space(4.0);
            if step_button(ui, "negative-measureRoll", "Measure Each Frame", false, others > 0) {
                let rest: Vec<PhotoId> = roll[1..].to_vec();
                let done = convert_each(app, ui, &rest, id, json!({"on": true, "measure": true, "border": border_of(ui)}));
                app.toast(ui.ctx(), crate::i18n::tr("Measured {n} frames on their own").replace("{n}", &done.to_string()));
            }
        });
        note(
            ui,
            if others == 0 {
                "Select the other frames of the roll in the filmstrip to sync this conversion to them."
            } else {
                "Sync gives every selected frame this frame's film, base measurement and sliders, so the roll converts alike. Measure Each Frame keeps their settings and measures each scan again."
            },
        );
    }

    // 6. Export
    if fold_header(app, ui, "neg-export", "Export") {
        padded(ui, |ui| {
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

    divider(ui);
    padded(ui, |ui| done_button(app, ui));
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
