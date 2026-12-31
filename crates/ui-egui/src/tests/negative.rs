//! Headless tests of Convert Negative: Photo ▸ Convert Negative switches the conversion on and
//! opens its panel, Simple / Advanced switch the panel, and the Film Base selector samples the
//! photo where it is clicked.

use std::time::Duration;

use serde_json::json;

use crate::headless::Headless;
use crate::state::{RightPanel, ViewMode};
use crate::{LightcraftApp, Services};

const T: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_secs(120);

fn negative(h: &Headless) -> lightcraft_develop::Negative {
    let id = h.app.session.active().unwrap();
    h.app.session.develop_of(id).unwrap().negative.clone()
}

#[test]
fn photo_menu_opens_the_panel_and_the_selector_picks_the_film_base() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 2400.0], 1.0);
    let tree = h.request("ui.menu.tree", json!({}), T);
    assert!(tree.to_string().contains("Convert Negative"), "listed in the menus");
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert_eq!((h.app.ui.right, h.app.ui.view), (RightPanel::Negative, ViewMode::Detail));
    let n = negative(&h);
    assert!(n.enabled && !n.advanced && n.measured.is_some(), "{n:?}");
    assert!(!h.app.widgets.iter().any(|(w, _)| w == "button:negativeMode-advanced"), "Setup starts folded");

    let r = h.request("ui.clickWidget", json!({"id": "section:neg-setup"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    let r = h.request("ui.clickWidget", json!({"id": "button:negativeMode-advanced"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert!(negative(&h).advanced);
    assert!(negative(&h).base.is_none());

    let r = h.request("ui.clickWidget", json!({"id": "icon:negBase"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert_eq!(h.app.ui.tool, "negBase");
    let img = h.app.image_rect.expect("the photo is on screen");
    let at = img.left_top() + egui::vec2(4.0, img.height() / 2.0);
    h.request("ui.click", json!({"x": at.x, "y": at.y}), T);
    h.settle(SETTLE);
    assert!(negative(&h).base.is_some(), "the click picked the film base");
    assert_eq!(h.app.ui.tool, "", "one pick, then the selector is put away");

    // the panel's Clear button takes the picked base back
    let r = h.request("ui.clickWidget", json!({"id": "button:negative-clearBase"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert!(negative(&h).base.is_none());

    // the checkbox switches the conversion off, keeping its settings
    let r = h.request("ui.clickWidget", json!({"id": "check:negativeOn"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    let n = negative(&h);
    assert!(!n.enabled && n.advanced && n.measured.is_some(), "{n:?}");
}

fn demo() -> Headless {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    Headless::new(app, [1400.0, 2400.0], 1.0)
}

fn click(h: &mut Headless, id: &str) {
    let r = h.request("ui.clickWidget", json!({"id": id}), T);
    assert_eq!(r["ok"], true, "{id}: {r}");
    h.settle(SETTLE);
}

/// Clicking the picture instead of the film edge says so where the click was made, and the panel
/// keeps saying it, with a button that goes back to the measured base.
#[test]
fn a_film_base_picked_in_the_picture_is_called_out_and_one_click_takes_it_back() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    let shown = |h: &Headless| h.app.widgets.iter().any(|(w, _)| w == "button:negative-dropBase");
    // somewhere the demo picture is dense
    let (x, y) = (1..10)
        .flat_map(|i| (1..10).map(move |j| (f64::from(i) / 10.0, f64::from(j) / 10.0)))
        .find(|(x, y)| {
            let r = h.app.session.execute("develop.negativePick", &json!({"x": x, "y": y})).unwrap();
            h.app.session.execute("edit.undo", &json!({})).unwrap();
            r["baseWarning"].is_string()
        })
        .expect("a dense spot");
    h.settle(SETTLE);
    assert!(!shown(&h), "no pick, no warning");

    click(&mut h, "icon:negBase");
    let r = h.request("ui.clickWidget", json!({"id": "canvas:image", "fx": x, "fy": y}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    let n = negative(&h);
    assert!(n.base.is_some());
    let warning = lightcraft_engine::cmd::base_warning(&n).expect("a bad pick");
    assert_eq!(h.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some(warning), "said at the click");
    assert!(shown(&h), "and kept in the panel");

    click(&mut h, "button:negative-dropBase");
    assert!(negative(&h).base.is_none(), "back to the measured base");
    assert!(!shown(&h));
}

/// The Gray Point selector, as the Film Base one; leaving Advanced or switching the conversion off
/// puts an armed selector away, and switching modes while off leaves it off.
#[test]
fn the_gray_point_selector_and_the_modes() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    click(&mut h, "section:neg-setup");
    click(&mut h, "section:neg-color");
    let shows = |h: &Headless, id: &str| h.app.widgets.iter().any(|(w, _)| w == id);
    assert!(shows(&h, "slider:negative.midsRed") && !shows(&h, "slider:negative.lowsRed"), "one range at a time");
    click(&mut h, "button:negativeRange-lows");
    assert!(shows(&h, "slider:negative.lowsRed") && !shows(&h, "slider:negative.midsRed"));
    assert!(!h.app.widgets.iter().any(|(w, _)| w == "icon:negGray"), "Simple has no gray point");
    click(&mut h, "button:negativeMode-advanced");
    click(&mut h, "icon:negGray");
    assert_eq!(h.app.ui.tool, "negGray");
    let img = h.app.image_rect.expect("the photo is on screen");
    let at = img.center();
    h.request("ui.click", json!({"x": at.x, "y": at.y}), T);
    h.settle(SETTLE);
    let n = negative(&h);
    let gray = n.gray.expect("the click picked a gray point");
    assert!(gray.iter().all(|v| (0.0..=1.0).contains(v)), "{gray:?}");
    assert!(n.base.is_none(), "the film base is left alone");
    assert_eq!(h.app.ui.tool, "");

    // an armed selector goes when its row does
    click(&mut h, "icon:negBase");
    assert_eq!(h.app.ui.tool, "negBase");
    click(&mut h, "button:negativeMode-simple");
    assert_eq!(h.app.ui.tool, "", "Simple leaves no selector armed");
    assert!(!negative(&h).advanced);

    // switching modes while off leaves the conversion off
    click(&mut h, "check:negativeOn");
    assert!(!negative(&h).enabled);
    click(&mut h, "button:negativeMode-advanced");
    let n = negative(&h);
    assert!(n.advanced && !n.enabled, "{n:?}");
}

/// Done and Return close the panel back to Edit, also while the conversion is off; the Photo menu
/// entry keeps a conversion that is on, and measures one that has no measurement.
#[test]
fn done_return_and_the_menu_entry_again() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    h.request("engine.execute", json!({"command": "develop.negative", "params": {"preset": "Gold 200"}}), T);
    let before = negative(&h);
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(negative(&h), before, "invoking it again changes nothing");

    h.request("ui.menu.invoke", json!({"command": "tool.done"}), T);
    h.settle(SETTLE);
    assert_eq!(h.app.ui.right, RightPanel::Edit, "Return leaves the panel");

    // a conversion that is on but was never measured (pasted, or saved by an older build)
    let id = h.app.session.active().unwrap();
    let mut d = (*h.app.session.develop_of(id).unwrap()).clone();
    d.negative.measured = None;
    h.app.session.set_develop(id, d, "test").unwrap();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    assert!(negative(&h).measured.is_some(), "measured on the way in");
    assert_eq!(h.app.ui.right, RightPanel::Negative);

    // off, Done is still there
    click(&mut h, "section:neg-setup");
    click(&mut h, "check:negativeOn");
    click(&mut h, "button:negative-done");
    assert_eq!(h.app.ui.right, RightPanel::Edit);
}

#[test]
fn without_a_photo_the_menu_entry_is_an_error() {
    let app = LightcraftApp::new(lightcraft_engine::Session::new(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1200.0, 800.0], 1.0);
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], false, "{r}");
    assert_ne!(h.app.ui.right, RightPanel::Negative);
}

/// The panel's workflow over a roll: with three frames selected, one button converts them as one
/// roll in one undo step, and the active frame stays active; Sync to Frames gives the others the
/// active frame's film; Measure Each Frame measures each scan on its own.
#[test]
fn the_roll_converts_together_and_syncs_the_film() {
    let mut h = demo();
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|x| x.0).collect();
    let r = h.request("engine.execute", json!({"command": "library.select", "params": {"ids": ids, "active": ids[0]}}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.request("ui.menu.invoke", json!({"command": "panel.negative"}), T);
    h.settle(SETTLE);
    assert!(!negative(&h).enabled);
    click(&mut h, "button:negative-convert");
    assert_eq!(h.app.session.active().map(|x| x.0), Some(ids[0]), "the frame being edited stays active");
    let of = |h: &Headless, id: u64| h.app.session.develop_of(lightcraft_catalog::PhotoId(id)).unwrap().negative.clone();
    assert!(ids.iter().all(|id| of(&h, *id).enabled && of(&h, *id).measured.is_some()));
    h.request("engine.execute", json!({"command": "edit.undo", "params": {}}), T);
    assert!(ids.iter().all(|id| !of(&h, *id).enabled), "one undo takes the whole roll back");
    h.request("engine.execute", json!({"command": "edit.redo", "params": {}}), T);

    h.request("engine.execute", json!({"command": "develop.negative", "params": {"preset": "Gold 200"}}), T);
    let r = h.request("engine.execute", json!({"command": "develop.negativePick", "params": {"x": 0.5, "y": 0.01, "target": "base"}}), T);
    assert_eq!(r["ok"], true, "{r}");
    let picked = of(&h, ids[0]).base;
    assert!(picked.is_some());
    click(&mut h, "button:negative-syncRoll");
    for id in &ids[1..] {
        assert_eq!(of(&h, *id).preset, "Gold 200", "frame {id} took the active frame's film");
    }
    assert_eq!(of(&h, ids[0]).base, picked, "Sync keeps the film base picked on the frame being edited");

    click(&mut h, "section:neg-setup");
    let roll = of(&h, ids[0]).roll;
    click(&mut h, "button:negative-measure");
    assert!(!roll.is_empty() && of(&h, ids[0]).roll == roll, "measuring a frame again keeps it on its roll");
    click(&mut h, "button:negative-measureRoll");
    assert_ne!(of(&h, ids[1]).measured, of(&h, ids[0]).measured, "each frame measured from its own scan");
    assert_eq!(of(&h, ids[1]).preset, "Gold 200");
    assert_eq!(h.app.session.active().map(|x| x.0), Some(ids[0]));
}

/// A scan converted after the rest of its roll joins the roll: Convert measures it with them.
#[test]
fn one_more_scan_joins_its_converted_roll() {
    let mut h = demo();
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|x| x.0).collect();
    let r = h.request("engine.execute", json!({"command": "develop.negativeRoll", "params": {"ids": &ids[1..]}}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.request("engine.execute", json!({"command": "library.select", "params": {"ids": [ids[0]]}}), T);
    h.request("ui.menu.invoke", json!({"command": "panel.negative"}), T);
    h.settle(SETTLE);
    let others = |h: &Headless| -> Vec<_> {
        ids[1..].iter().map(|id| h.app.session.develop_of(lightcraft_catalog::PhotoId(*id)).unwrap().negative.clone()).collect()
    };
    let before = others(&h);
    click(&mut h, "button:negative-convert");
    let n = negative(&h);
    assert!(n.enabled && n.roll == before[0].roll, "{:?}", n.roll);
    assert_eq!(others(&h), before);
}

/// A click on something neutral balances one frame from the film panel: the panel stays and
/// converting the roll again keeps the frame's balance.
#[test]
fn a_click_on_a_neutral_spot_balances_the_frame_from_the_film_panel() {
    let mut h = demo();
    h.app.ui.settings.film_only = true;
    h.request("ui.menu.invoke", json!({"command": "panel.negative"}), T);
    h.settle(SETTLE);
    click(&mut h, "button:negative-convert");
    let id = h.app.session.active().unwrap();
    let wb = |h: &Headless| h.app.session.develop_of(id).unwrap().wb;
    let as_shot = wb(&h);
    click(&mut h, "icon:wbPicker");
    assert_eq!((h.app.ui.tool.as_str(), h.app.ui.right), ("wbPicker", RightPanel::Negative));
    let r = h.request("ui.clickWidget", json!({"id": "canvas:image", "fx": 0.3, "fy": 0.6}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert_eq!(h.app.ui.tool, "");
    let picked = wb(&h);
    assert_ne!((picked.temp, picked.tint), (as_shot.temp, as_shot.tint));
    h.request("engine.execute", json!({"command": "develop.negativeRoll", "params": {}}), T);
    assert_eq!(wb(&h), picked);
    click(&mut h, "button:negative-clearWb");
    assert_eq!(wb(&h).mode, as_shot.mode);
    // showing the negative puts the selector away: a click on the scan must not balance by the orange mask
    click(&mut h, "icon:wbPicker");
    click(&mut h, "button:negative-revert");
    assert_eq!(h.app.ui.tool, "");
}

/// Film Only gives the film panel its room, also once the dock has laid the panels out.
#[test]
fn film_only_widens_a_narrow_film_panel() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 2400.0], 1.0);
    h.app.ui.settings.film_only = false;
    h.settle(SETTLE);
    let before = h.app.ui.right_width;
    assert!(before < crate::film_mode::PANEL_WIDTH, "the panel starts narrower: {before}");
    let r = h.request("ui.menu.invoke", json!({"command": "view.filmOnly"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert!(h.app.ui.settings.film_only);
    assert!(h.app.ui.right_width >= crate::film_mode::PANEL_WIDTH, "{before} -> {}", h.app.ui.right_width);
}

/// Save as Film Stock saves the frame's print sliders under the typed name, and picking that stock
/// in the Film stock menu puts them back on a frame whose sliders moved since.
#[test]
fn a_film_stock_is_saved_and_picked_from_the_panel() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    let tuned = json!({"command": "develop.negative", "params": {"exposure": 0.6, "temp": 12, "tint": -6}});
    h.request("engine.execute", tuned, T);
    let saved = negative(&h);
    click(&mut h, "section:neg-look");
    click(&mut h, "button:negative-saveStock");
    let r = h.request("ui.text", json!({"text": "Roll Stock"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    click(&mut h, "button:negative-saveStockConfirm");
    let stock = h.app.session.presets.iter().find(|p| p.group == lightcraft_engine::cmd::FILM_STOCKS && p.name == "Roll Stock").cloned();
    let stock = stock.expect("saved under the typed name");
    assert!(!h.app.widgets.iter().any(|(w, _)| w == "field:negativeStockName"), "the name row closes once saved");

    h.request("engine.execute", json!({"command": "develop.set", "params": {"control": "negative.exposure", "value": -saved.exposure}}), T);
    assert_ne!(negative(&h).exposure, saved.exposure);
    click(&mut h, "button:negative-stock");
    click(&mut h, &format!("negative-stock:{}", stock.id));
    let n = negative(&h);
    assert_eq!((n.exposure, n.temp, n.tint), (saved.exposure, saved.temp, saved.tint), "the stock's sliders are back");
}

/// The film stock menu says what the frame has: a stock whose sliders moved since is no longer
/// shown, and None takes the stock's sliders off again.
#[test]
fn the_film_stock_shown_is_the_one_the_frame_has_and_none_takes_it_off() {
    let mut h = demo();
    h.view.ctx.clone().enable_accesskit();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    let run = |h: &mut Headless, command: &str, params: serde_json::Value| {
        let r = h.request("engine.execute", json!({"command": command, "params": params}), T);
        assert_eq!(r["ok"], true, "{r}");
        h.settle(SETTLE);
    };
    let shown = |h: &Headless, name: &str| {
        let tree = h.view.accesskit.as_ref().expect("accessibility tree");
        tree.nodes.iter().any(|(_, node)| node.label() == Some(&format!("Film stock: {name}")))
    };
    run(&mut h, "develop.negative", json!({"exposure": 0.6, "temp": 12}));
    run(&mut h, "negative.saveStock", json!({"name": "Roll Stock"}));
    assert!(shown(&h, "Roll Stock"));
    run(&mut h, "develop.set", json!({"control": "negative.temp", "value": 3}));
    assert!(!shown(&h, "Roll Stock"), "the frame no longer prints as the stock");
    run(&mut h, "develop.set", json!({"control": "negative.temp", "value": 12}));
    click(&mut h, "button:negative-stock");
    click(&mut h, "negative-stock:none");
    let n = negative(&h);
    assert_eq!((n.exposure, n.temp), (0.0, 0.0), "None takes the stock's sliders off");
    // a stock's colour curves are part of what the frame has
    let bent = json!([{"x": 0, "y": 0}, {"x": 0.5, "y": 0.4}, {"x": 1, "y": 1}]);
    let curve = |red: &serde_json::Value| json!({"settings": {"curve": {"red": red}}});
    run(&mut h, "develop.merge", curve(&bent));
    run(&mut h, "negative.saveStock", json!({"name": "Bent Stock"}));
    assert!(shown(&h, "Bent Stock"));
    run(&mut h, "develop.merge", curve(&json!([])));
    assert!(!shown(&h, "Bent Stock"), "without its curves the frame does not have the stock");
    run(&mut h, "develop.merge", curve(&bent));
    click(&mut h, "button:negative-stock");
    click(&mut h, "negative-stock:none");
    let d = h.app.session.develop_of(h.app.session.active().unwrap()).unwrap();
    assert!(d.curve.red.is_empty(), "None takes the stock's curves off");
}

/// Reset is for the photo being edited, also with its roll selected; and a frame that showed its
/// negative goes back as it was, leaving the roll's other frames alone.
#[test]
fn reset_and_showing_the_negative_touch_only_the_frame_being_edited() {
    let mut h = demo();
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|x| x.0).collect();
    h.request("engine.execute", json!({"command": "library.select", "params": {"ids": ids, "active": ids[0]}}), T);
    h.request("ui.menu.invoke", json!({"command": "panel.negative"}), T);
    h.settle(SETTLE);
    click(&mut h, "button:negative-convert");
    let of = |h: &Headless, id: u64| h.app.session.develop_of(lightcraft_catalog::PhotoId(id)).unwrap().negative.clone();
    h.request("engine.execute", json!({"command": "develop.set", "params": {"control": "negative.exposure", "value": 0.8, "ids": [ids[1]]}}), T);
    h.settle(SETTLE);
    let before: Vec<_> = ids.iter().map(|id| of(&h, *id)).collect();
    click(&mut h, "button:negative-revert");
    assert!(!of(&h, ids[0]).enabled);
    click(&mut h, "button:negative-showPositive");
    assert_eq!(ids.iter().map(|id| of(&h, *id)).collect::<Vec<_>>(), before);
    click(&mut h, "button:negative-reset");
    assert!(!of(&h, ids[0]).enabled);
    assert_eq!((of(&h, ids[1]), of(&h, ids[2])), (before[1].clone(), before[2].clone()), "the other frames keep their edits");
}

/// The edge margin belongs to the photo: a converted frame shows the margin it was measured with,
/// and moving the slider measures it again.
#[test]
fn the_edge_margin_is_the_photos_own_and_moving_it_measures_again() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.request("engine.execute", json!({"command": "develop.negative", "params": {"border": 30}}), T);
    h.settle(SETTLE);
    click(&mut h, "section:neg-setup");
    let before = negative(&h);
    let track = h.app.widgets.iter().find(|(w, _)| w == "slider:negative.border").map(|(_, r)| *r).expect("the margin slider is on screen");
    // from where the handle stands for 30 of 45 %
    let (x, y) = (track.left() + track.width() * 30.0 / 45.0, track.center().y);
    let r = h.request("ui.drag", json!({"x": x, "y": y, "toX": x - track.width() / 3.0, "toY": y, "steps": 6}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    let n = negative(&h);
    assert!(n.border > 5.0 && n.border < 25.0, "moved from the photo's own 30: {}", n.border);
    assert_ne!(n.measured, before.measured);
}

/// Choosing the film of a scan still to convert does not convert it.
#[test]
fn choosing_a_film_first_leaves_the_scan_a_negative() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "panel.negative"}), T);
    h.settle(SETTLE);
    click(&mut h, "button:negative-preset");
    click(&mut h, "negative-preset:Gold 200");
    let n = negative(&h);
    assert_eq!((n.preset.as_str(), n.enabled), ("Gold 200", false));
}

/// Film-only mode has no panel for the brush, heal or white balance tools, so their keys do nothing;
/// switched off, they work again.
#[test]
fn film_only_mode_keeps_hidden_tools_keys_quiet() {
    let mut h = demo();
    h.app.ui.settings.film_only = true;
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    let press = |h: &mut Headless, key: &str| {
        let r = h.request("ui.key", json!({"key": key}), T);
        assert_eq!(r["ok"], true, "{r}");
        h.settle(SETTLE);
    };
    for key in ["B", "H", "W", "M"] {
        press(&mut h, key);
        assert_eq!(h.app.ui.right, RightPanel::Negative, "{key}");
        assert_eq!(h.app.ui.tool, "", "{key}");
    }
    h.app.ui.settings.film_only = false;
    press(&mut h, "B");
    assert_eq!(h.app.ui.tool, "brush");
}

/// The Test Prints fold shows the frame a step each way; the one picked becomes the frame, and the
/// next ones are a smaller step from it.
#[test]
fn a_test_print_picked_from_the_panel_becomes_the_frame() {
    let mut h = demo();
    h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    h.settle(SETTLE);
    click(&mut h, "section:neg-prints");
    let start = negative(&h);
    click(&mut h, "testPrint:warmer");
    let first = negative(&h);
    assert!(first.temp > start.temp, "{first:?}");
    assert_eq!((first.exposure, first.tint), (start.exposure, start.tint));
    assert!(h.app.hover_preview.is_none(), "the photo shows the print picked, not the next one");
    click(&mut h, "testPrint:warmer");
    let second = negative(&h).temp - first.temp;
    assert!(second > 0.0 && second < first.temp - start.temp, "then smaller steps: {second}");
    // the Tone page has the prints the first one has not
    assert!(!h.app.widgets.iter().any(|(w, _)| w == "testPrint:richer"));
    click(&mut h, "button:negativePrints-tone");
    click(&mut h, "testPrint:richer");
    assert!(negative(&h).saturation > first.saturation);
    click(&mut h, "button:negativePrints-small");
    // resting on a print shows it large, without changing the frame
    let r = h.request("ui.hoverWidget", json!({"id": "testPrint:darker"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert!(h.app.hover_preview.as_ref().is_some_and(|p| p.settings.negative.exposure < start.exposure));
    assert_eq!(negative(&h).exposure, start.exposure);
}
