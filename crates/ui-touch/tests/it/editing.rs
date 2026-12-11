use lightcraft_engine::Session;
use lightcraft_ui_touch::Tool;
use serde_json::json;

use crate::{PHONE, Phone};

/// The toolbar's buttons: Light, Color, Effects, Negative, Before, in five equal parts of the bottom bar.
fn toolbar(k: usize) -> egui::Pos2 {
    egui::pos2(PHONE.x / 5.0 * (k as f32 + 0.5), PHONE.y - 28.0)
}

/// The middle of slider row `k` of an open sheet of `rows` rows.
fn slider_row(k: usize, rows: usize) -> egui::Pos2 {
    let top = PHONE.y - 56.0 - (rows as f32 * 56.0 + 8.0) + 4.0;
    egui::pos2(PHONE.x / 2.0, top + 56.0 * k as f32 + 28.0)
}

fn exposure(phone: &mut Phone) -> f64 {
    phone.app.session.execute("develop.get", &json!({})).ok().and_then(|v| v["light"]["exposure"].as_f64()).unwrap_or(f64::NAN)
}

fn opened() -> Phone {
    let mut phone = Phone::new(Session::with_demo());
    phone.app.open(1);
    phone.settle();
    phone
}

#[test]
fn the_light_tool_opens_the_engines_sliders() {
    let mut phone = opened();
    phone.tap(toolbar(0));
    assert_eq!(phone.app.editor().tool, Some(Tool::Light));
    for label in ["Exposure", "Contrast", "Highlights", "Shadows", "Whites", "Blacks"] {
        assert!(phone.shows(label), "{label} shows");
    }
    phone.tap(toolbar(0));
    assert_eq!(phone.app.editor().tool, None, "a second tap closes it");
}

#[test]
fn a_slider_drag_edits_the_photo_as_one_undo_step() {
    let mut phone = opened();
    phone.tap(toolbar(0));
    let before = exposure(&mut phone);
    let undo0 = phone.app.session.undo.len();
    phone.drag(slider_row(0, 6), egui::vec2(120.0, 0.0));
    let after = exposure(&mut phone);
    assert!(after > before, "dragged right: brighter ({before} → {after})");
    assert_eq!(phone.app.session.undo.len(), undo0 + 1, "one drag, one undo step");
    phone.app.undo(false);
    assert_eq!(exposure(&mut phone), before, "undone");
    phone.app.undo(true);
    assert_eq!(exposure(&mut phone), after, "redone");
}

#[test]
fn a_double_tap_on_a_slider_puts_it_back_to_its_default() {
    let mut phone = opened();
    phone.tap(toolbar(0));
    phone.drag(slider_row(0, 6), egui::vec2(-90.0, 0.0));
    assert!(exposure(&mut phone) < 0.0);
    phone.time += 1.0;
    phone.double_tap(slider_row(0, 6));
    assert_eq!(exposure(&mut phone), 0.0);
}

/// Mean brightness of the photo area's middle, from the CPU-painted frame.
fn brightness(phone: &Phone) -> f64 {
    let img = phone.view.paint(&Default::default());
    let [w, h] = img.size;
    let (x0, x1, y0, y1) = (w / 4, 3 * w / 4, h / 5, h / 2);
    let mut sum = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            let c = img.pixels[y * w + x];
            sum += f64::from(c.r()) + f64::from(c.g()) + f64::from(c.b());
        }
    }
    sum / ((x1 - x0) * (y1 - y0) * 3) as f64
}

#[test]
fn holding_before_shows_the_unedited_photo() {
    let mut phone = opened();
    phone.app.session.execute("develop.set", &json!({"control": "light.exposure", "value": 2.0})).ok();
    phone.settle();
    let edited = brightness(&phone);
    let at = toolbar(4);
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    phone.frame(vec![egui::Event::PointerMoved(at), press(true)]);
    phone.settle();
    assert!(phone.app.editor().before);
    let unedited = brightness(&phone);
    assert!(unedited < edited, "before is darker than +2 EV ({unedited} vs {edited})");
    phone.frame(vec![press(false), egui::Event::PointerGone]);
    phone.settle();
    assert!(!phone.app.editor().before);
    assert!(brightness(&phone) > unedited, "the edit is back on release");
}

fn is_negative(phone: &mut Phone) -> bool {
    phone.app.session.execute("develop.get", &json!({})).ok().and_then(|v| v["negative"]["enabled"].as_bool()).unwrap_or(false)
}

#[test]
fn one_tap_on_negative_converts_and_undo_puts_the_scan_back() {
    let mut phone = opened();
    assert!(!is_negative(&mut phone));
    phone.tap(toolbar(3));
    phone.settle();
    assert!(is_negative(&mut phone), "one tap, no dialog: the conversion is on");
    let measured = phone.app.session.execute("develop.get", &json!({})).ok().map(|v| !v["negative"]["measured"].is_null());
    assert_eq!(measured, Some(true), "the scan was measured by that tap");
    phone.app.undo(false);
    phone.settle();
    assert!(!is_negative(&mut phone), "the tap was one undo step");
    phone.tap(toolbar(3));
    phone.tap(toolbar(3));
    phone.settle();
    assert!(!is_negative(&mut phone), "a second tap switches it off");
}
