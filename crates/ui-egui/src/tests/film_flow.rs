//! The film converter's way from scans to files (View ▸ Film Only): the import review converts the new
//! scans as one roll and leaves them selected, and Export opens short, at full size, without hiding a
//! setting that is in use.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use crate::headless::Headless;
use crate::state::{Dialog, ViewMode};
use crate::{LightcraftApp, Services};

const T: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_secs(120);

/// A folder of three small orange scans, each a little denser than the last.
fn roll(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lc-ui-film-flow-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..3u32 {
        let data = (0..96 * 64u32)
            .map(|k| {
                let v = 40 + (k % 96) + (k / 96) - i * 10;
                [(v + 60) as u8, v as u8, (v / 2) as u8, 255]
            })
            .collect();
        let img = lightcraft_raster::Rgba8 { width: 96, height: 64, data };
        let png = lightcraft_codecs::encode_png(&lightcraft_codecs::EncodeImage::rgba8(&img), &lightcraft_codecs::EncodeMeta::default()).unwrap();
        std::fs::write(dir.join(format!("scan{i}.png")), png).unwrap();
    }
    dir
}

/// The film converter with an empty library and the import review open on the roll.
fn review(tag: &str) -> (Headless, PathBuf) {
    let dir = roll(tag);
    let app = LightcraftApp::new(lightcraft_engine::Session::new().with_fs(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    h.app.ui.view = ViewMode::PhotoGrid;
    run(&mut h, "view.filmOnly", json!({"on": true}));
    run(&mut h, "file.addPhotos", json!({"paths": [dir.to_string_lossy()]}));
    assert!(h.step_until(SETTLE, |h| matches!(h.app.ui.dialog, Some(Dialog::Import { .. }))), "the review opens");
    h.settle(SETTLE);
    (h, dir)
}

fn run(h: &mut Headless, command: &str, params: serde_json::Value) {
    let r = h.request("engine.execute", json!({"command": command, "params": params}), T);
    assert_eq!(r["ok"], true, "{command}: {r}");
}

fn click(h: &mut Headless, id: &str) {
    let r = h.request("ui.clickWidget", json!({"id": id}), T);
    assert_eq!(r["ok"], true, "{id}: {r}");
    h.settle(SETTLE);
}

fn shown(h: &Headless, id: &str) -> bool {
    h.app.widgets.iter().any(|(w, _)| w == id)
}

fn import(h: &mut Headless) {
    let r = h.request("ui.dialog.confirm", json!({}), T);
    assert_eq!(r["ok"], true, "{r}");
    assert!(h.step_until(SETTLE, |h| h.app.import.is_none() && h.app.session.catalog.len() == 3), "the import ends");
    h.settle(SETTLE);
}

/// How many photos are converted, and how many are not.
fn converted(h: &Headless) -> (usize, usize) {
    let on = h.app.session.catalog.photos().filter(|p| h.app.session.develop_of(p.id).unwrap().negative.enabled).count();
    (on, h.app.session.catalog.len() - on)
}

#[test]
fn imported_scans_arrive_converted_as_one_roll_and_selected() {
    let (mut h, dir) = review("convert");
    assert!(shown(&h, "check:importConvert") && !shown(&h, "field:importKeywords"), "the review opens short");
    click(&mut h, "button:importMore");
    assert!(shown(&h, "field:importKeywords"), "the rest is one click away");
    import(&mut h);
    assert_eq!(converted(&h), (3, 0), "{:?}", h.app.ui.toast);
    assert!(h.app.session.catalog.photos().all(|p| h.app.session.develop_of(p.id).unwrap().negative.roll == "roll"), "measured together");
    assert_eq!(h.app.session.selection.ids.len(), 3, "the roll is selected, to export at once");
    // the conversion is a step of its own: undoing it leaves the negatives imported
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(converted(&h), (0, 3));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unticking_convert_imports_the_scans_as_they_are_and_is_remembered() {
    let (mut h, dir) = review("plain");
    click(&mut h, "check:importConvert");
    import(&mut h);
    assert_eq!(converted(&h), (0, 3));
    assert_eq!(h.app.session.selection.ids.len(), 3, "the roll is selected, to convert later in one click");
    assert!(!h.app.ui.settings.convert_on_import, "the next review opens unticked");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn film_export_opens_short_at_full_size_and_shows_folded_settings_in_use() {
    let services = Services { png: None, write_shared: Some(std::sync::Arc::new(|_: &str, _: &[u8]| Ok(()))), ..Default::default() };
    let mut h = Headless::new(LightcraftApp::new(lightcraft_engine::Session::with_demo(), services), [1600.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    run(&mut h, "dialog.export", json!({}));
    h.settle(SETTLE);
    assert!(matches!(h.app.ui.dialog, Some(Dialog::Export { full_size: true, .. })), "never shrunk unasked");
    assert!(shown(&h, "field:exportFolder") && !shown(&h, "check:exportWatermark"), "the short dialog");
    click(&mut h, "button:exportMore");
    assert!(shown(&h, "check:exportWatermark"));
    h.request("ui.dialog.cancel", json!({}), T);
    // the last export had a watermark: the next one must not add it out of sight
    h.app.session.last_export = Some(json!({"format": "jpeg", "watermark": {"text": "mine"}}));
    run(&mut h, "dialog.export", json!({}));
    h.settle(SETTLE);
    assert!(shown(&h, "check:exportWatermark"), "a setting in use is shown");
}

/// Film-only menus leave out the digital-editing families, the Map submenu (built apart from the
/// other entries) included.
#[test]
fn film_menus_have_no_map_or_edit_sections() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    for on in [false, true] {
        run(&mut h, "view.filmOnly", json!({"on": on}));
        let tree = h.request("ui.menu.tree", json!({}), T).to_string();
        for gone in ["map.settings", "section.light", "view.maskPins"] {
            assert_eq!(tree.contains(gone), !on, "{gone}, film only: {on}");
        }
    }
}

/// The Crop tab names the ratio as the crop tool does (never its stored numbers), and says when a
/// turn goes to more than one frame.
#[test]
fn the_film_crop_tab_names_the_ratio_and_the_frames_a_turn_takes() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|i| i.0).collect();
    run(&mut h, "library.select", json!({"ids": ids}));
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    click(&mut h, "button:negativeTab-crop");
    let says = |h: &Headless, text: &str| h.painted_text().iter().any(|t| t == text);
    assert!(says(&h, "Original"), "an untouched crop: {:?}", h.painted_text());
    assert!(says(&h, "Rotate All 3"));
    run(&mut h, "crop.aspect", json!({"aspect": "original"}));
    h.settle(SETTLE);
    assert!(says(&h, "Original"), "{:?}", h.painted_text());
    run(&mut h, "library.select", json!({"ids": [ids[0]]}));
    h.settle(SETTLE);
    assert!(says(&h, "Rotate"));
}

/// With a roll selected and one frame on screen, the arrows walk the roll and keep it selected, so
/// Export still takes every frame; the dialog says when some of them would come out as negatives.
#[test]
fn arrows_keep_the_roll_selected_and_export_says_what_is_not_converted() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|i| i.0).collect();
    run(&mut h, "library.select", json!({"ids": ids}));
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    // past either end it stays inside the roll
    for (key, at) in [("ArrowRight", 1), ("ArrowRight", 2), ("ArrowRight", 2), ("ArrowLeft", 1)] {
        let r = h.request("ui.key", json!({"key": key}), T);
        assert_eq!(r["ok"], true, "{r}");
        h.settle(SETTLE);
        assert_eq!(h.app.session.active().map(|p| p.0), Some(ids[at]), "{key}");
        assert_eq!(h.app.session.selection.ids.len(), 3, "{key}");
    }
    // one frame converted, two not
    run(&mut h, "dialog.export", json!({}));
    h.settle(SETTLE);
    let text = h.painted_text().join(" ");
    assert!(text.contains("2 of 3 frames"), "{text}");
}

/// Match and Sync change frames that are not on screen, so each says so; and Sync from a frame
/// showing its negative does not turn the converted frames back.
#[test]
fn match_and_sync_say_what_they_did_and_sync_keeps_the_roll_converted() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|i| i.0).collect();
    run(&mut h, "library.select", json!({"ids": ids}));
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    run(&mut h, "develop.negativeRoll", json!({}));
    h.settle(SETTLE);
    let on = |h: &Headless| ids.iter().filter(|id| h.app.session.develop_of(lightcraft_catalog::PhotoId(**id)).unwrap().negative.enabled).count();
    let toast = |h: &Headless| h.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert_eq!(on(&h), 3);
    click(&mut h, "button:negative-match");
    assert!(h.step_until(SETTLE, |h| toast(h).to_lowercase().contains("match")), "{:?}", h.app.ui.toast);
    click(&mut h, "button:negative-syncRoll");
    assert!(toast(&h).contains("Synced"), "{:?}", h.app.ui.toast);
    click(&mut h, "button:negative-revert");
    assert_eq!(on(&h), 2, "only the frame on screen shows its negative");
    click(&mut h, "button:negative-syncRoll");
    assert_eq!(on(&h), 2, "Sync is off from a frame showing its negative");
}

/// A film border picked on the photo goes to every selected frame, leaves their sliders, and is
/// cleared from all of them again; each in one undo step.
#[test]
fn a_picked_film_border_covers_the_selected_frames_and_leaves_their_sliders() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|i| i.0).collect();
    run(&mut h, "library.select", json!({"ids": ids}));
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    run(&mut h, "develop.negativeRoll", json!({}));
    run(&mut h, "library.select", json!({"ids": [ids[1]]}));
    run(&mut h, "develop.set", json!({"control": "negative.exposure", "value": 0.5}));
    run(&mut h, "library.select", json!({"ids": ids, "active": ids[0]}));
    h.settle(SETTLE);
    let of = |h: &Headless, i: usize| h.app.session.develop_of(lightcraft_catalog::PhotoId(ids[i])).unwrap().negative.clone();
    let picked = |h: &Headless| (0..3).filter(|i| of(h, *i).base.is_some()).count();
    let before = h.app.session.undo.len();

    click(&mut h, "icon:negBase");
    let at = h.app.image_rect.expect("the photo is on screen").center();
    let r = h.request("ui.click", json!({"x": at.x, "y": at.y}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    assert_eq!(picked(&h), 3);
    assert_eq!((of(&h, 0).exposure, of(&h, 1).exposure), (0.0, 0.5), "each frame keeps its sliders");
    assert_eq!(h.app.session.undo.len(), before + 1, "one undo step");

    click(&mut h, "button:negative-clearBase");
    assert_eq!(picked(&h), 0);
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(picked(&h), 3);
}

/// A roll is one film: picking it goes to every selected frame, leaves their sliders, and is one
/// undo step.
#[test]
fn a_picked_film_covers_the_selected_frames() {
    let app = LightcraftApp::new(lightcraft_engine::Session::with_demo(), Services { png: None, ..Default::default() });
    let mut h = Headless::new(app, [1400.0, 1000.0], 1.0);
    run(&mut h, "view.filmOnly", json!({"on": true}));
    let ids: Vec<u64> = h.app.session.visible().iter().take(3).map(|i| i.0).collect();
    run(&mut h, "library.select", json!({"ids": ids}));
    let r = h.request("ui.menu.invoke", json!({"command": "photo.convertNegative"}), T);
    assert_eq!(r["ok"], true, "{r}");
    h.settle(SETTLE);
    run(&mut h, "develop.negativeRoll", json!({}));
    h.settle(SETTLE);
    let films = |h: &Headless| -> Vec<String> {
        ids.iter().map(|id| h.app.session.develop_of(lightcraft_catalog::PhotoId(*id)).unwrap().negative.preset.clone()).collect()
    };
    let was = films(&h);
    let before = h.app.session.undo.len();
    click(&mut h, "button:negative-preset");
    click(&mut h, "negative-preset:Portra 400");
    assert_eq!(films(&h), ["Portra 400"; 3]);
    assert_eq!(h.app.session.undo.len(), before + 1, "one undo step");
    run(&mut h, "edit.undo", json!({}));
    assert_eq!(films(&h), was);
}
