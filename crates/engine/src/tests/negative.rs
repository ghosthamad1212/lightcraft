//! Convert Negative through the command layer: switching it on measures the scan, the preset and
//! choices are validated, the sliders are ordinary develop controls, the picker stores the film
//! base and the gray point, and copy / paste carries the conversion to the rest of a roll.

use serde_json::json;

use crate::Session;

fn negative(s: &Session) -> lightcraft_develop::Negative {
    s.develop_of(s.active().unwrap()).unwrap().negative.clone()
}

#[test]
fn switching_on_measures_and_settings_follow() {
    let mut s = Session::with_demo();
    assert!(!negative(&s).enabled);
    let r = s.execute("develop.negative", &json!({})).unwrap();
    assert_eq!(r["enabled"], true, "{r}");
    assert_eq!(r["presetName"], "Standard");
    let n = negative(&s);
    let m = n.measured.expect("measured when switched on");
    assert!((0..3).all(|ch| m.white[ch] < m.black[ch]), "{m:?}");
    // a preset by any spelling, the advanced choices by name ("" = the preset's)
    s.execute("develop.negative", &json!({"preset": "portra400", "advanced": true, "tone": "cinematic", "look": "", "wb": "warm"})).unwrap();
    let n = negative(&s);
    assert_eq!((n.preset.as_str(), n.advanced, n.tone.as_str(), n.wb.as_str()), ("Portra 400", true, "cinematic", "warm"));
    assert_eq!(n.measured, Some(m), "not measured again unless asked");
    // the sliders are develop controls
    s.execute("develop.set", &json!({"control": "negative.exposure", "value": 9})).unwrap();
    assert_eq!(negative(&s).exposure, 5.0, "clamped by its spec");
    // off keeps everything, so on again is the same conversion
    s.execute("develop.negative", &json!({"on": false})).unwrap();
    assert!(!negative(&s).enabled && negative(&s).measured == Some(m));
    // one undo step per change
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(negative(&s).enabled);
}

#[test]
fn bad_arguments_are_errors() {
    let mut s = Session::with_demo();
    for p in [
        json!({"preset": "Kodachrome 25"}),
        json!({"preset": 3}),
        json!({"tone": "spicy"}),
        json!({"look": 1}),
        json!({"paper": "velvet"}),
        json!({"border": 90}),
        json!({"border": "x"}),
    ] {
        assert!(s.execute("develop.negative", &p).is_err(), "{p}");
    }
    for p in [json!({}), json!({"x": 0.5}), json!({"x": 0.5, "y": 0.5, "target": "sky"})] {
        assert!(s.execute("develop.negativePick", &p).is_err(), "{p}");
    }
    assert!(!negative(&s).enabled, "nothing changed");
}

#[test]
fn the_picker_stores_the_base_and_the_gray_point() {
    let mut s = Session::with_demo();
    // picking the film edge sets the white the conversion will use; it does not switch the conversion on
    let r = s.execute("develop.negativePick", &json!({"x": 0.01, "y": 0.01})).unwrap();
    assert_eq!((r["enabled"].as_bool(), r["advanced"].as_bool()), (Some(false), Some(true)), "{r}");
    let n = negative(&s);
    let base = n.base.expect("a base");
    assert!(base.iter().all(|v| (0.0..=1.0).contains(v)), "{base:?}");
    assert!(n.measured.is_some());
    s.execute("develop.negativePick", &json!({"x": 2.0, "y": -1.0, "target": "gray"})).unwrap();
    assert!(negative(&s).gray.is_some(), "points outside the photo clamp to its edge");
    assert!(negative(&s).enabled, "a gray point is read through the conversion, so picking one switches it on");
    s.execute("develop.negative", &json!({"clearBase": true, "clearGray": true})).unwrap();
    let n = negative(&s);
    assert!(n.base.is_none() && n.gray.is_none());
}

#[test]
fn copy_and_paste_carries_the_conversion_to_another_frame() {
    let mut s = Session::with_demo();
    s.execute("develop.negative", &json!({"preset": "Gold 200"})).unwrap();
    let first = negative(&s);
    s.execute("develop.copy", &json!({"groups": ["negative"]})).unwrap();
    let ids: Vec<u64> = s.visible_cloned().iter().map(|p| p.0).collect();
    s.execute("library.select", &json!({"ids": [ids[1]], "active": ids[1]})).unwrap();
    assert!(!negative(&s).enabled);
    s.execute("develop.paste", &json!({})).unwrap();
    assert_eq!(negative(&s), first, "the roll converts with the first frame's measurement");
}

#[test]
fn booleans_must_be_booleans_and_atomic_on_error() {
    let mut s = Session::with_demo();
    for p in [json!({"on": "false"}), json!({"advanced": 1}), json!({"measure": "yes"}), json!({"clearBase": 0}), json!({"clearGray": "x"})] {
        assert!(s.execute("develop.negative", &p).is_err(), "{p}");
    }
    // a valid preset next to an invalid tone changes nothing
    assert!(s.execute("develop.negative", &json!({"preset": "Gold 200", "tone": "spicy"})).is_err());
    assert_eq!(negative(&s), lightcraft_develop::Negative::default());
    for p in [json!({"target": 123}), json!({"x": 0.5, "y": 0.5, "target": 7})] {
        assert!(s.execute("develop.negativePick", &p).is_err(), "{p}");
    }
    assert_eq!(negative(&s), lightcraft_develop::Negative::default());
}

#[test]
fn off_changes_the_choices_and_can_still_measure() {
    let mut s = Session::with_demo();
    s.execute("develop.negative", &json!({"on": false, "preset": "Gold 200"})).unwrap();
    let n = negative(&s);
    assert!(!n.enabled && n.measured.is_none());
    assert_eq!(n.preset, "Gold 200");
    let r = s.execute("develop.negative", &json!({"on": false, "measure": true, "border": 20})).unwrap();
    assert!(!negative(&s).enabled && negative(&s).measured.is_some());
    assert_eq!(r["border"], json!(20.0));
}

#[test]
fn the_border_is_validated_and_changes_the_measurement() {
    let mut s = Session::with_demo();
    for b in [json!(-1), json!(46), json!("8")] {
        assert!(s.execute("develop.negative", &json!({"border": b})).is_err(), "{b}");
    }
    s.execute("develop.negative", &json!({"border": 0})).unwrap();
    let none = negative(&s).measured.unwrap();
    s.execute("develop.negative", &json!({"measure": true, "border": 40})).unwrap();
    let wide = negative(&s).measured.unwrap();
    assert_ne!(none, wide, "a different border measures a different area");
    s.execute("develop.negative", &json!({"measure": true, "border": 45})).unwrap();
}

#[test]
fn the_measurement_is_taken_inside_the_crop_and_orientation() {
    let mut s = Session::with_demo();
    s.execute("develop.negative", &json!({"on": false, "measure": true})).unwrap();
    let whole = negative(&s).measured.unwrap();
    s.execute("crop.set", &json!({"rect": [0.5, 0.5, 1.0, 1.0]})).unwrap();
    s.execute("develop.negative", &json!({"on": false, "measure": true})).unwrap();
    let cropped = negative(&s).measured.unwrap();
    assert_ne!(whole, cropped, "the measurement follows the crop");
    assert!(cropped.base.iter().chain(&cropped.black).chain(&cropped.white).all(|v| v.is_finite()));
}

#[test]
fn a_second_pick_keeps_the_measurement_and_each_pick_is_one_undo_step() {
    let mut s = Session::with_demo();
    s.execute("develop.negativePick", &json!({"x": 0.01, "y": 0.01})).unwrap();
    let m = negative(&s).measured;
    s.execute("develop.negativePick", &json!({"x": 0.5, "y": 0.5, "target": "gray"})).unwrap();
    assert_eq!(negative(&s).measured, m);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(negative(&s).gray.is_none() && negative(&s).base.is_some());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!negative(&s).enabled);
}

#[test]
fn without_a_photo_the_commands_fail_and_change_nothing() {
    let mut s = Session::new();
    assert!(s.execute("develop.negative", &json!({})).is_err());
    assert!(s.execute("develop.negativePick", &json!({"x": 0.5, "y": 0.5})).is_err());
}

#[test]
fn the_default_copy_carries_the_conversion_and_its_measurement() {
    let mut s = Session::with_demo();
    s.execute("develop.negativePick", &json!({"x": 0.01, "y": 0.01})).unwrap();
    s.execute("develop.negative", &json!({"preset": "Gold 200"})).unwrap();
    s.execute("develop.copy", &json!({})).unwrap();
    let ids: Vec<u64> = s.visible_cloned().iter().map(|p| p.0).collect();
    s.execute("library.select", &json!({"ids": [ids[1]], "active": ids[1]})).unwrap();
    s.execute("develop.paste", &json!({})).unwrap();
    let n = negative(&s);
    assert!(n.enabled && n.preset == "Gold 200");
    assert!(n.base.is_some() && n.measured.is_some(), "the roll converts with the first frame's measurement: {n:?}");
}

/// The automatic adjustments read the positive: a converted negative gives other answers than the
/// same pixels left as they are.
#[test]
fn the_auto_commands_read_the_positive() {
    let run = |on: bool| {
        let mut s = Session::with_demo();
        if on {
            s.execute("develop.negative", &json!({})).unwrap();
        }
        let wb = s.execute("develop.wb", &json!({"mode": "auto"})).unwrap();
        let pick = s.execute("develop.wbPick", &json!({"x": 0.5, "y": 0.5})).unwrap();
        s.execute("develop.autoBwMix", &json!({})).unwrap();
        let bw = s.develop_of(s.active().unwrap()).unwrap().bw_mix;
        s.execute("develop.auto", &json!({})).unwrap();
        let d = s.develop_of(s.active().unwrap()).unwrap();
        (wb, pick, format!("{bw:?}"), format!("{:?}", d.light))
    };
    let (raw, positive) = (run(false), run(true));
    assert_ne!(raw.0, positive.0, "auto white balance");
    assert_ne!(raw.1, positive.1, "white balance selector");
    assert_ne!(raw.2, positive.2, "auto B&W mix");
    assert_ne!(raw.3, positive.3, "auto");
}

/// A recipe that resets a Convert Negative slider to its default is a recipe, as for any slider
/// (the conversion is left out of stored settings at its defaults).
#[test]
fn a_recipe_can_reset_a_negative_slider() {
    let mut s = Session::with_demo();
    let r = s.execute("preset.saveRecipe", &json!({"name": "Neg reset", "recipe": [{"id": "negative.exposure", "value": 0}]}));
    let id = r.expect("saved")["id"].as_str().unwrap().to_string();
    let p = s.presets.iter().find(|p| p.id == id).unwrap();
    assert_eq!(p.settings, json!({"negative": {"exposure": 0.0}}));
}

#[test]
fn measurement_choices_are_stored_and_changing_them_measures_again() {
    let mut s = Session::with_demo();
    s.execute("develop.negative", &json!({})).unwrap();
    let first = negative(&s).measured.unwrap();
    // choices the measurement does not read change nothing measured
    s.execute("develop.negative", &json!({"autoBalance": "warm", "presat": 4})).unwrap();
    let n = negative(&s);
    assert_eq!((n.auto_balance.as_str(), n.presat), ("warm", Some(4.0)));
    assert_eq!(n.measured, Some(first));
    // a clip, a border or the clip method does
    let r = s.execute("develop.negative", &json!({"whiteClip": 2, "clipMethod": "shared", "border": 12})).unwrap();
    assert_eq!(r["border"], 12.0, "{r}");
    let n = negative(&s);
    assert_eq!((n.white_clip, n.clip_method.as_str(), n.border), (2.0, "shared", 12.0));
    assert_ne!(n.measured, Some(first), "measured again");
    s.execute("develop.negative", &json!({"presat": null})).unwrap();
    assert_eq!(negative(&s).presat, None, "null is the preset's own");
    for p in
        [json!({"autoBalance": "sepia"}), json!({"clipMethod": 2}), json!({"whiteClip": 9}), json!({"presat": 0.5}), json!({"baseFromBorder": "yes"})]
    {
        assert!(s.execute("develop.negative", &p).is_err(), "{p}");
    }
}

#[test]
fn a_second_gray_point_makes_a_neutral_pair() {
    let mut s = Session::with_demo();
    s.execute("develop.negativePick", &json!({"x": 0.3, "y": 0.3, "target": "gray"})).unwrap();
    s.execute("develop.negativePick", &json!({"x": 0.7, "y": 0.6, "target": "gray2"})).unwrap();
    let n = negative(&s);
    assert!(n.gray.is_some() && n.gray2.is_some(), "{n:?}");
    s.execute("develop.negative", &json!({"clearGray": true})).unwrap();
    let n = negative(&s);
    assert!(n.gray.is_none() && n.gray2.is_none(), "clearing removes both");
}

#[test]
fn a_roll_converts_together_in_one_undo_step() {
    let mut s = Session::with_demo();
    let ids: Vec<u64> = s.visible_cloned().iter().take(3).map(|p| p.0).collect();
    assert_eq!(ids.len(), 3, "the demo has photos to treat as a roll");
    s.execute("develop.negative", &json!({"preset": "Portra 400"})).unwrap();
    let r = s.execute("develop.negativeRoll", &json!({"ids": ids, "autoBalance": "average"})).unwrap();
    assert_eq!((r["changed"].as_u64(), r["process"].as_str()), (Some(3), Some("roll")), "{r}");
    let frames: Vec<_> = ids.iter().map(|id| s.develop_of(crate::PhotoId(*id)).unwrap().negative.clone()).collect();
    for n in &frames {
        assert!(n.enabled && n.preset == "Portra 400" && n.auto_balance == "average" && n.roll == "roll", "{n:?}");
    }
    let m: Vec<_> = frames.iter().map(|n| n.measured.unwrap()).collect();
    // one film base for the roll; each frame keeps the balance of the light it was shot under
    assert!(m.iter().all(|x| x.base == m[0].base), "one base for the roll");
    let fixed = s.execute("develop.negativeRoll", &json!({"ids": ids, "process": "roll_fixed"})).unwrap();
    assert_eq!(fixed["process"], "roll_fixed");
    let m: Vec<_> = ids.iter().map(|id| s.develop_of(crate::PhotoId(*id)).unwrap().negative.measured.unwrap()).collect();
    assert!(m.windows(2).all(|w| w[0] == w[1]), "one measurement for every frame");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.develop_of(crate::PhotoId(ids[1])).unwrap().negative.roll, "roll", "one undo step");
    assert!(s.execute("develop.negativeRoll", &json!({"ids": ids, "process": "darkroom"})).is_err());
    assert!(s.execute("develop.negativeRoll", &json!({"ids": []})).is_err());
}

#[test]
fn a_film_edge_picked_on_one_frame_sets_the_rolls_base_and_matching_keeps_it() {
    let (dir, _) = exposure_roll("picked");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    let ids = &ids[..3];
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let bases = |s: &Session| ids.iter().map(|id| s.develop_of(*id).unwrap().negative.base).collect::<Vec<_>>();
    s.selection = crate::Selection::single(ids[0]);
    s.execute("develop.negativePick", &json!({"x": 0.03, "y": 0.5})).unwrap();
    let picked = bases(&s)[0].unwrap();
    let r = s.execute("develop.negativeRoll", &json!({"ids": all})).unwrap();
    assert!(r["frames"].as_array().unwrap().iter().all(|f| f["baseFrom"] == "picked"), "{r}");
    let near = |b: &Option<[f64; 3]>| b.is_some_and(|b| (0..3).all(|ch| (b[ch] - picked[ch]).abs() < 1e-6));
    assert!(bases(&s).iter().all(near), "{:?} {picked:?}", bases(&s));
    s.execute("develop.negativeMatch", &json!({"ids": all})).unwrap();
    assert!(bases(&s).iter().all(near), "{:?} {picked:?}", bases(&s));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A scan moved or damaged since its import does not hold up the roll: the others are converted
/// and matched, and the answer names the ones left out.
#[test]
fn a_roll_with_an_unreadable_scan_converts_and_matches_the_rest() {
    let (dir, _) = exposure_roll("unreadable");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    let all: Vec<u64> = ids.iter().take(3).map(|i| i.0).collect();
    // the first is the active one, whose settings the roll takes
    std::fs::remove_file(dir.join("a_normal.png")).unwrap();
    s.selection = crate::Selection::single(ids[0]);
    let r = s.execute("develop.negativeRoll", &json!({"ids": all, "preset": "Portra 400"})).unwrap();
    assert_eq!(r["changed"], 2, "{r}");
    assert_eq!(r["unreadable"][0]["id"], all[0], "{r}");
    let enabled = |s: &Session, i: usize| s.develop_of(ids[i]).unwrap().negative.enabled;
    assert!(!enabled(&s, 0) && enabled(&s, 1) && enabled(&s, 2));
    s.selection = crate::Selection::single(ids[1]);
    let r = s.execute("develop.negativeMatch", &json!({"ids": all})).unwrap();
    assert!(r["frames"].as_array().unwrap().iter().any(|f| f["id"] == all[0] && f["unreadable"] == true), "{r}");
    // with nothing readable there is nothing to convert
    assert!(s.execute("develop.negativeRoll", &json!({"ids": [all[0]]})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A click that misses the film edge and lands in the picture stores a base denser than the picture's
/// own thinnest part, which prints it dark: the pick says so, and so does the conversion until the
/// base is cleared or picked again.
#[test]
fn a_film_base_picked_inside_the_picture_warns_until_it_is_put_right() {
    let (dir, names) = exposure_roll("badpick");
    let mut s = Session::new().with_fs();
    s.execute("library.import", &json!({"paths": [dir.join(names[0]).to_string_lossy(), dir.join(names[2]).to_string_lossy()]})).unwrap();
    let ids = s.visible_cloned();
    s.selection = crate::Selection::single(ids[0]);
    let luma = |s: &mut Session| {
        let src = s.source_now(ids[0], crate::cmd::negative::SCAN).unwrap();
        crate::cmd::negative::converted_mean(&src, &s.develop_of(ids[0]).unwrap()).unwrap()[1]
    };
    s.execute("develop.negative", &json!({})).unwrap();
    let edge = s.execute("develop.negativePick", &json!({"x": 0.03, "y": 0.5})).unwrap();
    assert!(edge["baseWarning"].is_null(), "the film edge is a good pick: {edge}");
    let good = luma(&mut s);

    let inside = s.execute("develop.negativePick", &json!({"x": 0.5, "y": 0.5})).unwrap();
    assert!(inside["baseWarning"].is_string(), "{inside}");
    assert!(luma(&mut s) < good, "what it warns about: the print is darker");
    let r = s.execute("develop.negative", &json!({"preset": "Portra 400"})).unwrap();
    assert!(r["baseWarning"].is_string(), "it lasts as long as the pick: {r}");
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let r = s.execute("develop.negativeRoll", &json!({"ids": all})).unwrap();
    assert!(r["baseWarning"].is_string(), "converting the roll spreads the pick, so it warns too: {r}");

    // a gray point in the picture is where one belongs
    s.execute("develop.negative", &json!({"clearBase": true})).unwrap();
    let r = s.execute("develop.negativePick", &json!({"x": 0.5, "y": 0.5, "target": "gray"})).unwrap();
    assert!(r["baseWarning"].is_null(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_roll_leaves_no_second_gray_point_without_the_first() {
    let mut s = Session::with_demo();
    let ids: Vec<u64> = s.visible_cloned().iter().take(2).map(|p| p.0).collect();
    s.execute("develop.negativePick", &json!({"x": 0.3, "y": 0.3, "target": "gray"})).unwrap();
    s.execute("develop.negativePick", &json!({"x": 0.7, "y": 0.6, "target": "gray2"})).unwrap();
    s.execute("develop.negativeRoll", &json!({"ids": ids})).unwrap();
    for id in ids {
        let n = s.develop_of(crate::PhotoId(id)).unwrap().negative.clone();
        assert!(n.gray2.is_none() || n.gray.is_some(), "photo {id}: a second gray point without the first: {n:?}");
    }
}

#[test]
fn a_roll_prints_lighter_and_richer_on_every_frame_with_its_exposure_and_saturation() {
    let mut s = Session::with_demo();
    let ids: Vec<crate::PhotoId> = s.visible_cloned().iter().take(3).copied().collect();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let look = |s: &mut Session, id: crate::PhotoId| {
        let src = s.source_now(id, crate::cmd::negative::SCAN).unwrap();
        crate::cmd::negative::converted_mean(&src, &s.develop_of(id).unwrap()).unwrap()
    };
    let lum = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let spread = |c: [f64; 3]| (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) / lum(c).max(1e-6);
    s.execute("develop.negativeRoll", &json!({"ids": all, "advanced": true})).unwrap();
    let plain: Vec<_> = ids.iter().map(|id| look(&mut s, *id)).collect();
    let measured: Vec<_> = ids.iter().map(|id| s.develop_of(*id).unwrap().negative.measured).collect();
    s.execute("develop.negativeRoll", &json!({"ids": all, "exposure": 0.5})).unwrap();
    for (id, before) in ids.iter().zip(&plain) {
        let after = look(&mut s, *id);
        assert!(lum(after) > 1.1 * lum(*before), "frame {}: {before:?} -> {after:?}", id.0);
    }
    s.execute("develop.negativeRoll", &json!({"ids": all, "exposure": 0, "saturation": 40})).unwrap();
    for ((id, before), m) in ids.iter().zip(&plain).zip(&measured) {
        let after = look(&mut s, *id);
        assert!(spread(after) > spread(*before), "frame {}: {before:?} -> {after:?}", id.0);
        // a print choice, not a reading of the scan: the roll's measurement stays
        assert_eq!(s.develop_of(*id).unwrap().negative.measured, *m);
    }
    for p in [json!({"ids": all, "exposure": 9}), json!({"ids": all, "saturation": "more"})] {
        assert!(s.execute("develop.negativeRoll", &p).is_err(), "{p}");
    }
}

#[test]
fn film_details_are_set_on_the_photos_in_one_undo_step() {
    let mut s = Session::with_demo();
    let ids: Vec<u64> = s.visible_cloned().iter().take(2).map(|p| p.0).collect();
    let r =
        s.execute("photo.setFilm", &json!({"ids": ids, "stock": "Kodak Portra 800", "camera": "Pentax 67", "ratedIso": 1600, "push": 1})).unwrap();
    assert_eq!(r["changed"], 2);
    let film = |s: &Session, id: u64| s.catalog.photo(crate::PhotoId(id)).unwrap().meta.film.clone();
    assert_eq!((film(&s, ids[1]).stock.as_str(), film(&s, ids[1]).rated_iso, film(&s, ids[1]).push), ("Kodak Portra 800", Some(1600), Some(1.0)));
    s.execute("photo.setFilm", &json!({"ids": [ids[0]], "ratedIso": null, "camera": ""})).unwrap();
    assert_eq!((film(&s, ids[0]).rated_iso, film(&s, ids[0]).camera.as_str(), film(&s, ids[0]).stock.as_str()), (None, "", "Kodak Portra 800"));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(film(&s, ids[0]).rated_iso, Some(1600));
    for p in [json!({"ratedIso": 0}), json!({"push": 9}), json!({"stock": 4})] {
        assert!(s.execute("photo.setFilm", &p).is_err(), "{p}");
    }
}

#[test]
fn matching_gives_frames_the_active_frames_brightness_and_colour() {
    let mut s = Session::with_demo();
    let ids: Vec<crate::PhotoId> = s.visible_cloned().iter().take(3).copied().collect();
    s.execute("develop.negative", &json!({"preset": "Portra 400"})).unwrap();
    for (control, value) in [("negative.exposure", 0.6), ("negative.temp", 20.0), ("negative.tint", -10.0)] {
        s.execute("develop.set", &json!({"control": control, "value": value})).unwrap();
    }
    let reference = s.active().unwrap();
    let look = |s: &mut Session, id: crate::PhotoId| {
        let src = s.source_now(id, crate::cmd::negative::SCAN).unwrap();
        crate::cmd::negative::converted_mean(&src, &s.develop_of(id).unwrap()).unwrap()
    };
    let want = look(&mut s, reference);
    let others: Vec<u64> = ids.iter().filter(|id| **id != reference).map(|id| id.0).collect();
    // what copying the settings alone gives (each frame measured on its own)
    s.execute("develop.negativeRoll", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "process": "frame"})).unwrap();
    let off = |a: [f64; 3], b: [f64; 3]| (0..3).map(|ch| (a[ch] / b[ch]).ln().abs()).fold(0.0, f64::max);
    let before: Vec<f64> = others.iter().map(|id| off(look(&mut s, crate::PhotoId(*id)), want)).collect();
    let r = s.execute("develop.negativeMatch", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    assert_eq!(r["changed"].as_u64(), Some(2), "{r}");
    // the demo's photos are different scenes: one the match cannot reach without a strong colour
    // change takes the active frame's settings alone, and the result says so
    for ((id, before), frame) in others.iter().zip(before).zip(r["frames"].as_array().unwrap()) {
        let after = off(look(&mut s, crate::PhotoId(*id)), want);
        if frame["applied"] == true {
            assert!(after < before && after < 0.1, "frame {id}: {before} -> {after}: {r}");
        } else {
            let (n, active) = (s.develop_of(crate::PhotoId(*id)).unwrap().negative.clone(), &negative(&s));
            assert_eq!((n.exposure, n.temp, n.tint), (active.exposure, active.temp, active.tint), "frame {id}: {r}");
        }
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.develop_of(crate::PhotoId(others[0])).unwrap().negative.roll.is_empty(), "one undo step takes the match back");
    assert!(s.execute("develop.negativeMatch", &json!({"ids": [reference.0]})).is_err(), "nothing to match");
}

/// A roll of negatives of one scene shot at different exposures, plus a blank frame: what Match
/// meets on a real roll. Written as PNGs, since Match reads files.
fn exposure_roll(tag: &str) -> (std::path::PathBuf, Vec<&'static str>) {
    let dir = std::env::temp_dir().join(format!("lc-match-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene = lightcraft_scenes::demo_library()[2].render(240, 160);
    let (w, h) = (scene.width, scene.height);
    // an orange mask, a frame border of bare film, density rising with exposure
    let base = [0.85f32, 0.5, 0.28];
    // each shot under a slightly different light, which Match is there to even out
    let frames = [
        ("a_normal.png", 0.0f32, [1.0f32, 1.0, 1.0]),
        ("b_under.png", -1.0, [1.15, 1.0, 0.85]),
        ("c_over.png", 1.0, [0.9, 1.0, 1.12]),
        ("d_over2.png", 2.0, [1.0, 0.9, 1.0]),
    ];
    let mut names = Vec::new();
    for (name, stops, light) in frames.iter().copied().chain([("e_blank.png", f32::NAN, [1.0; 3])]) {
        let data: Vec<[u8; 4]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let edge = x < w / 12 || x >= w - w / 12 || y < h / 12 || y >= h - h / 12;
                let t = |ch: usize| {
                    if edge || stops.is_nan() {
                        base[ch]
                    } else {
                        let e = (scene.data[i][ch].max(1e-3) * light[ch] * 2f32.powf(stops) / 0.002).max(1.0);
                        base[ch] * e.powf(-0.6)
                    }
                };
                let e = |v: f32| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
                [e(t(0)), e(t(1)), e(t(2)), 255]
            })
            .collect();
        let png = lightcraft_codecs::encode_png(
            &lightcraft_codecs::EncodeImage::rgba8(&lightcraft_raster::Rgba8 { width: w, height: h, data }),
            &Default::default(),
        )
        .unwrap();
        std::fs::write(dir.join(name), png).unwrap();
        names.push(name);
    }
    (dir, names)
}

#[test]
fn match_evens_out_a_roll_without_tinting_it_or_losing_its_roll_measurement() {
    let (dir, names) = exposure_roll("roll");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    assert_eq!(ids.len(), names.len(), "{r}");
    let (blank, scene) = (ids[4], &ids[..4]);
    let look = |s: &mut Session, id: crate::PhotoId| {
        let src = s.source_now(id, crate::cmd::negative::SCAN).unwrap();
        crate::cmd::negative::converted_mean(&src, &s.develop_of(id).unwrap()).unwrap()
    };
    let off = |a: [f64; 3], b: [f64; 3]| (0..3).map(|ch| (a[ch] / b[ch]).log2().abs()).fold(0.0, f64::max);
    s.selection = crate::Selection::single(ids[0]);
    s.execute("develop.negativeRoll", &json!({"ids": scene.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    let want = look(&mut s, ids[0]);
    let rolled: Vec<_> = scene.iter().map(|id| s.develop_of(*id).unwrap().negative.clone()).collect();
    let r = s.execute("develop.negativeMatch", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    let frames = r["frames"].as_array().unwrap();
    let of = |id: crate::PhotoId| frames.iter().find(|f| f["id"] == id.0).unwrap();
    assert!(of(blank)["skipped"].is_string(), "a blank frame is skipped with a reason, not an error for all: {r}");
    assert!(!s.develop_of(blank).unwrap().negative.enabled, "and left as it is");
    for (id, was) in scene.iter().zip(&rolled).skip(1) {
        let (now, after) = (s.develop_of(*id).unwrap().negative.clone(), off(look(&mut s, *id), want));
        assert_eq!((now.measured, &now.roll), (was.measured, &was.roll), "frame {} keeps its roll measurement", id.0);
        assert!((after - of(*id)["error"].as_f64().unwrap()).abs() < 0.01 || of(*id)["applied"] == false, "the reported error is the real one: {r}");
        assert!(of(*id)["applied"] == true && after < 0.06, "one scene under nearly one light matches: {after}: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_frame_measured_again_with_its_roll_keeps_what_the_roll_knew_and_leaves_the_others() {
    let mut s = Session::with_demo();
    let ids: Vec<crate::PhotoId> = s.visible_cloned().iter().take(4).copied().collect();
    let of = |s: &Session, i: usize| s.develop_of(ids[i]).unwrap().negative.clone();
    let again = json!({"again": true});
    s.selection = crate::Selection::single(ids[1]);
    assert!(s.execute("develop.negativeRoll", &again).is_err(), "not converted yet");
    s.execute("develop.negativeRoll", &json!({"ids": ids[..3].iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    // a scan of the same folder converted alone is no part of the roll
    s.selection = crate::Selection::single(ids[3]);
    s.execute("develop.negative", &json!({})).unwrap();
    assert!(s.execute("develop.negativeRoll", &again).is_err(), "it has no roll to be measured with");

    s.selection = crate::Selection::single(ids[1]);
    s.execute("develop.negative", &json!({"exposure": 0.4})).unwrap();
    s.execute("develop.negativePick", &json!({"x": 0.4, "y": 0.4, "target": "gray"})).unwrap();
    let rolled: Vec<_> = (0..4).map(|i| of(&s, i)).collect();
    let r = s.execute("develop.negativeRoll", &again).unwrap();
    assert_eq!((&r["changed"], &r["again"], r["frames"].as_array().unwrap().len()), (&json!(1), &json!(3), 1), "{r}");
    assert_eq!(of(&s, 1), rolled[1], "the same scans and choices measure the same");

    let r = s.execute("develop.negativeRoll", &json!({"again": true, "border": 25})).unwrap();
    assert_eq!((&r["changed"], &r["frames"][0]["id"]), (&json!(1), &json!(ids[1].0)), "{r}");
    let now = of(&s, 1);
    assert_ne!(now.measured, rolled[1].measured);
    assert_eq!((now.border, &now.roll, now.exposure, now.gray), (25.0, &rolled[1].roll, 0.4, rolled[1].gray));
    assert!([0, 2, 3].iter().all(|i| of(&s, *i) == rolled[*i]), "the other frames stay");
}

#[test]
fn a_frame_converted_after_its_roll_is_measured_with_it() {
    let mut s = Session::with_demo();
    let mut ids: Vec<crate::PhotoId> = s.visible_cloned().iter().take(4).copied().collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    let of = |s: &Session, i: usize| s.develop_of(ids[i]).unwrap().negative.clone();
    let convert = |s: &mut Session, which: &[usize], more: serde_json::Value| {
        let mut p = json!({"ids": which.iter().map(|i| ids[*i].0).collect::<Vec<_>>()});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        s.execute("develop.negativeRoll", &p).unwrap()
    };
    convert(&mut s, &[2], json!({}));
    let alone = of(&s, 2).measured;
    let r = convert(&mut s, &[0, 1, 2, 3], json!({}));
    assert_eq!(r.get("with"), None, "the whole roll is there: {r}");
    let together = of(&s, 2).measured;
    assert_ne!(alone, together);
    let others: Vec<_> = [0, 1, 3].iter().map(|i| of(&s, *i)).collect();
    let r = convert(&mut s, &[2], json!({}));
    assert_eq!((&r["changed"], &r["with"], r["frames"].as_array().unwrap().len()), (&json!(1), &json!(3), 1), "{r}");
    assert_eq!(of(&s, 2).measured, together, "as if it had been there from the start");
    assert_eq!([0, 1, 3].iter().map(|i| of(&s, *i)).collect::<Vec<_>>(), others, "the frames converted before stay");
    // unless it is asked for by itself
    for only in [json!({"withRoll": false}), json!({"process": "frame"})] {
        assert_eq!(convert(&mut s, &[2], only).get("with"), None);
    }
    convert(&mut s, &[2], json!({"withRoll": false}));
    assert_eq!(of(&s, 2).measured, alone);
}

#[test]
fn match_evens_out_a_black_and_white_roll_by_exposure_alone() {
    let (dir, names) = exposure_roll("mono");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    assert_eq!(ids.len(), names.len(), "{r}");
    let scene: Vec<u64> = ids[..4].iter().map(|i| i.0).collect();
    s.selection = crate::Selection::single(ids[0]);
    // one measurement for all, so the frames' exposures show
    s.execute("develop.negativeRoll", &json!({"ids": scene, "preset": "HP5 Plus", "process": "roll_fixed"})).unwrap();
    let r = s.execute("develop.negativeMatch", &json!({"ids": scene})).unwrap();
    let frames = r["frames"].as_array().unwrap();
    let under = frames.iter().find(|f| f["id"] == ids[1].0).unwrap();
    assert!(under["applied"] == true && under["exposure"].as_f64().unwrap() > 0.1, "the thin frame is printed lighter: {r}");
    assert!(frames.iter().all(|f| f["temp"] == 0.0 && f["tint"] == 0.0), "no colour moves on a grey print: {r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_film_stock_is_told_from_its_namesake_by_id() {
    let mut s = Session::with_demo();
    let stock = |exposure: f64| lightcraft_develop::Preset {
        id: String::new(),
        name: "Portra".into(),
        group: crate::cmd::FILM_STOCKS.into(),
        settings: json!({"negative": {"exposure": exposure}}),
        favorite: false,
        builtin: false,
    };
    let ids = s.add_presets(vec![stock(0.5), stock(-0.5)]);
    s.execute("develop.negative", &json!({"stock": ids[1]})).unwrap();
    assert_eq!(negative(&s).exposure, -0.5);
}

#[test]
fn recomposing_a_frame_that_shows_its_film_edge_keeps_its_measurement() {
    let (dir, names) = exposure_roll("crop");
    let mut s = Session::new().with_fs();
    s.execute("library.import", &json!({"paths": [dir.join(names[0]).to_string_lossy()]})).unwrap();
    let again = |s: &mut Session, rect: [f64; 4]| {
        s.execute("crop.set", &json!({"rect": rect})).unwrap();
        s.execute("develop.negative", &json!({"measure": true})).unwrap();
        negative(s).measured.unwrap()
    };
    s.selection = crate::Selection::single(s.visible_cloned()[0]);
    let r = s.execute("develop.negative", &json!({})).unwrap();
    assert_eq!(r["measured"]["base_from_border"], true, "the film's edge is found: {r}");
    let whole = negative(&s).measured.unwrap();
    assert_eq!(again(&mut s, [0.3, 0.2, 0.9, 0.8]), whole, "a crop inside the picture leaves its colours alone");
    assert_ne!(again(&mut s, [0.1, 0.1, 0.5, 0.9]), whole, "one frame of a strip is measured on its own");
    // without the film's edge to go by, the crop says where the picture is
    s.execute("develop.negative", &json!({"baseFromBorder": false})).unwrap();
    let (full, inside) = (again(&mut s, [0.0, 0.0, 1.0, 1.0]), again(&mut s, [0.3, 0.2, 0.9, 0.8]));
    assert_ne!(full, inside);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn choosing_the_grey_line_measures_again_and_leaving_it_does_too() {
    let mut s = Session::with_demo();
    s.execute("develop.negative", &json!({})).unwrap();
    let plain = negative(&s).measured.unwrap();
    s.execute("develop.negative", &json!({"autoBalance": "grey_line"})).unwrap();
    let lined = negative(&s).measured.unwrap();
    assert_ne!(lined, plain, "the grey line is fitted when measuring");
    s.execute("develop.negative", &json!({"autoBalance": "warm"})).unwrap();
    assert_eq!(negative(&s).measured, Some(plain), "back to a plain balance, measured as before");
}

#[test]
fn match_never_leaves_a_frame_further_off_than_it_found_it_and_skips_a_blank_one() {
    let (dir, names) = exposure_roll("alone");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    assert_eq!(ids.len(), names.len(), "{r}");
    let look = |s: &mut Session, id: crate::PhotoId| {
        let src = s.source_now(id, crate::cmd::negative::SCAN).unwrap();
        crate::cmd::negative::converted_mean(&src, &s.develop_of(id).unwrap())
    };
    let off = |a: [f64; 3], b: [f64; 3]| (0..3).map(|ch| (a[ch] / b[ch]).log2().abs()).fold(0.0, f64::max);
    for reference in [ids[0], ids[1]] {
        // convert the reference, then copy its settings to the others as Match will, by hand
        s.selection = crate::Selection::single(reference);
        s.execute("develop.negative", &json!({"preset": "Portra 400"})).unwrap();
        let want = look(&mut s, reference).unwrap();
        let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
        let r = s.execute("develop.negativeMatch", &json!({"ids": all})).unwrap();
        let frames = r["frames"].as_array().unwrap();
        assert_eq!(frames.len(), ids.len() - 1, "{r}");
        let blank = frames.iter().find(|f| f["id"] == ids[4].0).unwrap();
        assert!(blank["skipped"].is_string(), "the blank frame is skipped with a reason, not an error: {r}");
        for f in frames.iter().filter(|f| f["applied"] == true) {
            let id = crate::PhotoId(f["id"].as_u64().unwrap());
            let after = off(look(&mut s, id).unwrap(), want);
            let reported = f["error"].as_f64().unwrap();
            std::eprintln!("reference {}: frame {}: {after:.3} stops off, {f}", reference.0, id.0);
            assert!((after - reported).abs() < 0.01, "the reported error is the real one: {after} vs {f}");
            assert!(after < 0.06, "{f}");
        }
        // on frames of one scene a stop or two apart, sliders have room: all of them match
        assert!(frames.iter().filter(|f| f["skipped"].is_null()).all(|f| f["applied"] == true), "reference {}: {r}", reference.0);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_crop_that_leaves_the_film_edge_out_still_takes_the_base_from_it() {
    // a negative with an orange film edge around the picture, as a camera scan has
    let dir = std::env::temp_dir().join(format!("lc-edge-crop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scene = lightcraft_scenes::demo_library()[2].render(240, 160);
    let (w, h) = (scene.width, scene.height);
    let base = [0.8f32, 0.45, 0.25];
    let srgb = |v: f32| (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
    let data: Vec<[u8; 4]> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let edge = x < w / 10 || x >= w - w / 10 || y < h / 10 || y >= h - h / 10;
            // every exposed part of the picture is denser than bare film
            let t = |ch: usize| if edge { base[ch] } else { base[ch] * (4.0 + scene.data[i][ch] / 0.002).powf(-0.6) };
            [srgb(t(0)), srgb(t(1)), srgb(t(2)), 255]
        })
        .collect();
    let png = lightcraft_codecs::encode_png(
        &lightcraft_codecs::EncodeImage::rgba8(&lightcraft_raster::Rgba8 { width: w, height: h, data }),
        &Default::default(),
    )
    .unwrap();
    std::fs::write(dir.join("edge.png"), png).unwrap();
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let id = crate::PhotoId(r["imported"][0].as_u64().unwrap());
    s.selection = crate::Selection::single(id);
    let whole = s.execute("develop.negative", &json!({})).unwrap();
    assert_eq!(whole["measuredBase"], "border", "{whole}");
    let edge = negative(&s).measured.unwrap().base;
    // cropped to the picture: no film edge inside the crop
    s.execute("develop.negative", &json!({"on": false})).unwrap();
    s.execute("crop.set", &json!({"rect": [0.2, 0.2, 0.8, 0.8]})).unwrap();
    let cropped = s.execute("develop.negative", &json!({"on": true, "measure": true})).unwrap();
    assert_eq!(cropped["measuredBase"], "border", "the edge outside the crop still sets the colour: {cropped}");
    let got = negative(&s).measured.unwrap().base;
    assert!((0..3).all(|ch| (got[ch] / edge[ch] - 1.0).abs() < 0.02), "the same base as with the edge in view: {got:?} vs {edge:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_raws_default_detail_is_lowered_on_its_first_conversion_and_a_chosen_one_stays() {
    let mut s = Session::with_demo();
    let id = s.active().unwrap();
    let mut d = (*s.develop_of(id).unwrap()).clone();
    d.detail = lightcraft_develop::DevelopSettings::for_raw(0.0, 0.0).detail;
    let op = s.develop_op(id, d.clone(), "t").unwrap();
    s.commit("t", op).unwrap();
    let r = s.execute("develop.negative", &json!({})).unwrap();
    assert!(r["sharpening"].is_string(), "{r}");
    let (got, raw) = (s.develop_of(id).unwrap().detail, d.detail);
    assert!(got.sharpen_amount > 0.0 && got.sharpen_amount < raw.sharpen_amount, "{got:?}");
    assert!(got.nr_color < raw.nr_color, "{got:?}");
    // sharpening set after converting is kept when the conversion goes off and on again
    s.execute("develop.set", &json!({"control": "detail.sharpenAmount", "value": 60})).unwrap();
    s.execute("develop.negative", &json!({"on": false})).unwrap();
    let r = s.execute("develop.negative", &json!({})).unwrap();
    assert!(r["sharpening"].is_null(), "{r}");
    assert_eq!(s.develop_of(id).unwrap().detail.sharpen_amount, 60.0);
}

/// The print sliders a film stock carries, as `negative.saveStock` reports them.
fn print_sliders(n: &lightcraft_develop::Negative) -> [f64; 5] {
    [n.exposure, n.contrast, n.saturation, n.temp, n.tint]
}

#[test]
fn a_film_stock_saved_from_one_frame_prints_every_frame_of_the_next_roll_alike() {
    let mut s = Session::with_demo();
    let tuned_id = s.active().unwrap();
    let others: Vec<u64> = s.visible_cloned().iter().filter(|x| **x != tuned_id).take(2).map(|x| x.0).collect();
    let sliders = |s: &Session, id: u64| print_sliders(&s.develop_of(crate::PhotoId(id)).unwrap().negative);
    s.execute("develop.negative", &json!({"exposure": 0.7, "contrast": 12, "saturation": -20, "temp": 15, "tint": -8})).unwrap();
    let tuned = print_sliders(&negative(&s));
    let r = s.execute("negative.saveStock", &json!({"name": "Test Stock"})).unwrap();
    let keys = ["exposure", "contrast", "saturation", "temp", "tint"];
    assert_eq!(keys.map(|k| r["values"][k].as_f64().unwrap()), tuned, "{r}");
    for id in &others {
        assert_ne!(sliders(&s, *id), tuned, "frame {id} starts elsewhere");
    }
    // the next roll of the same stock: every frame takes its sliders
    s.execute("develop.negativeRoll", &json!({"ids": others, "stock": "Test Stock"})).unwrap();
    for id in &others {
        assert_eq!(sliders(&s, *id), tuned, "frame {id}");
    }
    // a slider given in the same call wins over the stock's; the rest still come from the stock
    s.execute("develop.negativeRoll", &json!({"ids": others, "stock": "Test Stock", "exposure": -tuned[0]})).unwrap();
    for id in &others {
        let got = sliders(&s, *id);
        assert_eq!((got[0], &got[1..]), (-tuned[0], &tuned[1..]), "frame {id}");
    }
    // saving the name again replaces that stock's values: still one stock by that name
    s.execute("develop.negative", &json!({"saturation": -tuned[2]})).unwrap();
    s.execute("negative.saveStock", &json!({"name": "Test Stock"})).unwrap();
    let stocks = s.execute("negative.stocks", &json!({})).unwrap();
    let named: Vec<_> = stocks.as_array().unwrap().iter().filter(|x| x["name"] == "Test Stock").collect();
    assert_eq!(named.len(), 1, "{stocks}");
    assert_eq!(named[0]["values"]["saturation"].as_f64(), Some(-tuned[2]), "{stocks}");
}

#[test]
fn a_film_stock_carries_its_colour_curves_and_leaves_the_master_curve() {
    let mut s = Session::with_demo();
    let tuned = s.active().unwrap();
    let other = *s.visible_cloned().iter().find(|x| **x != tuned).unwrap();
    let curve = |s: &Session, id| s.develop_of(id).unwrap().curve.clone();
    s.execute("develop.negative", &json!({})).unwrap();
    // a stock saved without colour curves takes them off again
    s.execute("negative.saveStock", &json!({"name": "Plain"})).unwrap();
    let bent = json!([{"x": 0, "y": 0}, {"x": 0.5, "y": 0.44}, {"x": 1, "y": 0.95}]);
    s.execute("develop.merge", &json!({"settings": {"curve": {"red": bent, "master": bent}}})).unwrap();
    let r = s.execute("negative.saveStock", &json!({"name": "Bent"})).unwrap();
    assert_eq!(r["curves"]["red"].as_array().map(Vec::len), Some(3), "{r}");
    let red = curve(&s, tuned).red;
    assert_eq!(red.len(), 3);
    s.execute("develop.negativeRoll", &json!({"ids": [other.0], "stock": "Bent"})).unwrap();
    assert_eq!(curve(&s, other).red, red);
    assert_ne!(curve(&s, other).master, curve(&s, tuned).master, "the master curve is the picture's own");
    s.execute("develop.negativeRoll", &json!({"ids": [other.0]})).unwrap();
    assert_eq!(curve(&s, other).red, red, "converting without a stock leaves the curves");
    s.execute("develop.negativeRoll", &json!({"ids": [other.0], "stock": "Plain"})).unwrap();
    assert!(curve(&s, other).red.is_empty());
}

/// A test print picked: only its slider moves, on from where it is, no further than its end.
#[test]
fn picking_a_test_print_moves_its_slider_one_step_that_way() {
    use lightcraft_develop::controls;
    let mut s = Session::with_demo();
    assert!(s.execute("develop.negativeTestPrint", &json!({"print": "lighter"})).is_err(), "not a converted negative");
    let start = json!({"exposure": 0.4, "contrast": 12, "saturation": 5, "temp": 10, "tint": -6, "shadows": 4, "advanced": true});
    s.execute("develop.negative", &start).unwrap();
    let id = s.active().unwrap();
    let values = |s: &Session| -> Vec<(&str, f64)> {
        let d = s.develop_of(id).unwrap();
        controls::CONTROLS.iter().filter(|c| c.id.starts_with("negative.")).map(|c| (c.id, controls::get(&d, c.id).unwrap())).collect()
    };
    let start = values(&s);
    for (less, more, control) in [
        ("darker", "lighter", "negative.exposure"),
        ("cooler", "warmer", "negative.temp"),
        ("greener", "pinker", "negative.tint"),
        ("duller", "richer", "negative.saturation"),
        ("darkerShadows", "lighterShadows", "negative.shadows"),
        ("darkerHighlights", "lighterHighlights", "negative.highlights"),
    ] {
        for (print, up) in [(less, false), (more, true)] {
            let [step, small] = [false, true].map(|small| {
                let r = s.execute("develop.negativeTestPrint", &json!({"print": print, "small": small})).unwrap();
                assert_eq!(r["changed"], 1, "{r}");
                let now = values(&s);
                s.execute("edit.undo", &json!({})).unwrap();
                assert_eq!(values(&s), start, "one undo step");
                let moved: Vec<_> = now.iter().zip(&start).filter(|(a, b)| a != b).map(|(a, b)| (a.0, a.1 - b.1)).collect();
                assert!(matches!(moved[..], [(c, _)] if c == control), "{print} moves {moved:?}");
                moved[0].1
            });
            assert_eq!(step > 0.0, up, "{print}: {step}");
            assert!(small * step > 0.0 && small.abs() < step.abs(), "{print}: {small} of {step}");
        }
    }
    let end = controls::find("negative.temp").unwrap().max;
    s.execute("develop.negative", &json!({"temp": end - 1.0})).unwrap();
    s.execute("develop.negativeTestPrint", &json!({"print": "warmer"})).unwrap();
    assert_eq!(negative(&s).temp, end);
    assert!(s.execute("develop.negativeTestPrint", &json!({"print": "sideways"})).is_err());
    // the Simple mode leaves Shadows and Highlights out, so a print of theirs switches the Advanced mode on
    s.execute("develop.negative", &json!({"advanced": false})).unwrap();
    s.execute("develop.negativeTestPrint", &json!({"print": "lighterShadows"})).unwrap();
    assert!(negative(&s).advanced);
}

#[test]
fn an_unknown_film_stock_is_an_error_and_changes_nothing() {
    let mut s = Session::with_demo();
    // only a converted negative has a film stock to save
    assert!(s.execute("negative.saveStock", &json!({"name": "Test Stock"})).is_err());
    let ids: Vec<crate::PhotoId> = s.visible_cloned().iter().take(3).copied().collect();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let before: Vec<_> = ids.iter().map(|id| s.develop_of(*id).unwrap()).collect();
    let presets = s.presets.len();
    for (c, p) in
        [("develop.negative", json!({"stock": "Nope 800", "exposure": 1})), ("develop.negativeRoll", json!({"ids": all, "stock": "Nope 800"}))]
    {
        let e = s.execute(c, &p).unwrap_err().to_string();
        assert!(e.contains("Nope 800"), "{c}: {e}");
    }
    for (id, d) in ids.iter().zip(&before) {
        assert_eq!(s.develop_of(*id).unwrap(), *d, "photo {}", id.0);
    }
    assert_eq!(s.presets.len(), presets);
}

/// Sync and paste carry the look to frames that are converted already, not the active frame's
/// exposure: each keeps the measurement of its own scan. A frame not measured yet takes it.
#[test]
fn sync_and_paste_leave_a_converted_frame_its_own_measurement() {
    let (dir, names) = exposure_roll("sync");
    let mut s = Session::new().with_fs();
    let ids: Vec<crate::PhotoId> = names[..3]
        .iter()
        .map(|n| {
            let r = s.execute("library.import", &json!({"paths": [dir.join(n).to_string_lossy()]})).unwrap();
            crate::PhotoId(r["imported"][0].as_u64().unwrap())
        })
        .collect();
    let of = |s: &Session, i: usize| s.develop_of(ids[i]).unwrap().negative.clone();
    s.selection = crate::Selection::single(ids[0]);
    s.selection.ids = ids[..2].to_vec();
    s.execute("develop.negativeRoll", &json!({})).unwrap();
    let own = of(&s, 1);
    assert_ne!(own.measured, of(&s, 0).measured, "the frames were exposed differently");
    s.execute("develop.set", &json!({"control": "negative.temp", "value": 12})).unwrap();
    s.selection.ids = ids.clone();
    for paste in [false, true] {
        if paste {
            s.execute("develop.copy", &json!({})).unwrap();
            s.execute("develop.paste", &json!({})).unwrap();
        } else {
            s.execute("develop.sync", &json!({})).unwrap();
        }
        let n = of(&s, 1);
        assert_eq!(n.temp, 12.0);
        assert_eq!((n.measured, n.scan_space, &n.roll), (own.measured, own.scan_space, &own.roll), "paste: {paste}");
        assert_eq!(of(&s, 2).measured, of(&s, 0).measured, "a frame never measured takes the active one's");
        s.execute("edit.undo", &json!({})).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn converting_a_roll_lowers_a_raws_default_detail_too() {
    let mut s = Session::with_demo();
    let ids: Vec<_> = s.visible_cloned().into_iter().take(2).collect();
    for id in &ids {
        let mut d = (*s.develop_of(*id).unwrap()).clone();
        d.detail = lightcraft_develop::DevelopSettings::for_raw(0.0, 0.0).detail;
        let op = s.develop_op(*id, d, "t").unwrap();
        s.commit("t", op).unwrap();
    }
    let r = s.execute("develop.negativeRoll", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    assert!(r["sharpening"].is_string(), "{r}");
    let raw = lightcraft_develop::DevelopSettings::for_raw(0.0, 0.0).detail;
    let detail = |s: &Session, id| s.develop_of(id).unwrap().detail;
    assert!(ids.iter().all(|id| detail(&s, *id).sharpen_amount < raw.sharpen_amount && detail(&s, *id).nr_color < raw.nr_color));
}

/// A roll of negatives of different scenes, in PNGs, imported and converted together.
fn scene_roll(tag: &str) -> (std::path::PathBuf, Session, Vec<crate::PhotoId>) {
    let dir = std::env::temp_dir().join(format!("lc-refs-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let base = [0.85f32, 0.5, 0.28];
    for (n, scene) in lightcraft_scenes::demo_library().iter().take(4).enumerate() {
        let scene = scene.render(240, 160);
        let (w, h) = (scene.width, scene.height);
        let data = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let edge = x < w / 20 || x >= w - w / 20 || y < h / 20 || y >= h - h / 20;
                let e = |ch: usize| {
                    let v = if edge { base[ch] } else { base[ch] * (scene.data[i][ch].max(1e-3) / 0.002).max(1.0).powf(-0.6) };
                    (lightcraft_color::transfer::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8
                };
                [e(0), e(1), e(2), 255]
            })
            .collect();
        save_png(&dir.join(format!("frame{n}.png")), &lightcraft_raster::Rgba8 { width: w, height: h, data });
    }
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let mut ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    ids.sort_by_key(|id| s.catalog.photo(*id).unwrap().file_name.clone());
    s.selection = crate::Selection::single(ids[0]);
    s.execute("develop.negativeRoll", &json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap();
    (dir, s, ids)
}

fn save_png(path: &std::path::Path, img: &lightcraft_raster::Rgba8) {
    let png = lightcraft_codecs::encode_png(&lightcraft_codecs::EncodeImage::rgba8(img), &Default::default()).unwrap();
    std::fs::write(path, png).unwrap();
}

/// Frame `id` printed with the sliders given, as a lab would hand it over: without its rim.
fn print_of(s: &mut Session, id: crate::PhotoId, sliders: &[(&str, f64)]) -> lightcraft_raster::Rgba8 {
    let src = s.source_now(id, crate::cmd::negative::SCAN).unwrap();
    let mut d = (*s.develop_of(id).unwrap()).clone();
    for (k, v) in sliders {
        assert!(lightcraft_develop::controls::set(&mut d, k, *v));
    }
    let img = lightcraft_pipeline::render(&src, &s.source_info(id), &d, &lightcraft_pipeline::RenderRequest::fit(480, 480)).image;
    let (w, h) = (img.width, img.height);
    img.crop(w / 12, h / 12, w - w / 6, h - h / 6)
}

#[test]
fn reference_pictures_set_every_frames_sliders_from_the_frames_they_show() {
    let (dir, mut s, ids) = scene_roll("set");
    let hand = [("negative.exposure", -0.3), ("negative.saturation", -20.0)];
    // cropped, and one turned on its side: found by their shapes, whatever their names and colours
    let first = print_of(&mut s, ids[2], &hand);
    save_png(&dir.join("a.out"), &first);
    let second = print_of(&mut s, ids[1], &hand).into_oriented(lightcraft_geom::Orientation::from_exif(6));
    save_png(&dir.join("b.out"), &second);
    let paths: Vec<_> = ["a.out", "b.out"].iter().map(|n| dir.join(n).to_string_lossy().into_owned()).collect();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let r = s.execute("develop.negativeReferences", &json!({"paths": paths, "ids": all})).unwrap();
    let refs = r["references"].as_array().unwrap();
    assert_eq!((refs[0]["id"].as_u64(), refs[1]["id"].as_u64()), (Some(ids[2].0), Some(ids[1].0)), "{r}");
    for f in refs {
        assert!(f["after"].as_f64().unwrap() < f["before"].as_f64().unwrap(), "closer to the reference: {r}");
    }
    // toward the hand's settings, on every frame, a frame with no reference too
    for id in &ids {
        let n = s.develop_of(*id).unwrap().negative.clone();
        assert!(n.exposure < -0.1 && n.saturation < -5.0, "{n:?}");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(ids.iter().all(|id| s.develop_of(*id).unwrap().negative.saturation == 0.0), "one undo step");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_frame_follows_its_own_reference_and_the_others_only_what_the_references_share() {
    let (dir, mut s, ids) = scene_roll("own");
    // one print made darker and one lighter: the roll's own print lies between them
    let paths: Vec<String> = [(0, -0.4), (1, 0.4)]
        .map(|(i, v)| {
            let path = dir.join(format!("{i}.out"));
            save_png(&path, &print_of(&mut s, ids[i], &[("negative.exposure", v)]));
            path.to_string_lossy().into_owned()
        })
        .to_vec();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    s.execute("develop.negativeReferences", &json!({"paths": paths, "ids": all})).unwrap();
    let at = |i: usize| s.develop_of(ids[i]).unwrap().negative.exposure;
    assert!(at(0) < at(2) - 0.1 && at(1) > at(2) + 0.1, "{} {} {}", at(0), at(1), at(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn references_that_disagree_on_brightness_pass_on_their_saturation_alone() {
    let (dir, mut s, ids) = scene_roll("agree");
    let paths: Vec<String> = [(0, -0.6), (1, 0.2)]
        .map(|(i, v)| {
            let path = dir.join(format!("{i}.out"));
            save_png(&path, &print_of(&mut s, ids[i], &[("negative.exposure", v), ("negative.saturation", -20.0)]));
            path.to_string_lossy().into_owned()
        })
        .to_vec();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    s.execute("develop.negativeReferences", &json!({"paths": paths, "ids": all})).unwrap();
    let at = |i: usize| s.develop_of(ids[i]).unwrap().negative.clone();
    let (shown, other) = ((at(0).exposure + at(1).exposure) / 2.0, at(2));
    assert!(shown < -0.05 && other.exposure.abs() < shown.abs() / 2.0, "{shown} {}", other.exposure);
    assert!(other.saturation < -2.0, "{}", other.saturation);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_reference_that_shows_no_frame_is_left_out_and_alone_changes_nothing() {
    let (dir, mut s, ids) = scene_roll("none");
    let other = lightcraft_scenes::demo_library()[6].render(240, 160);
    let data = other
        .data
        .iter()
        .map(|p| [0, 1, 2].map(|c| (lightcraft_color::transfer::linear_to_srgb(p[c].clamp(0.0, 1.0)) * 255.0) as u8))
        .map(|p| [p[0], p[1], p[2], 255])
        .collect();
    save_png(&dir.join("other.out"), &lightcraft_raster::Rgba8 { width: other.width, height: other.height, data });
    let other = dir.join("other.out").to_string_lossy().into_owned();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let before = s.develop_of(ids[0]).unwrap();
    for paths in [json!([other]), json!([dir.join("missing.png").to_string_lossy()]), json!([])] {
        assert!(s.execute("develop.negativeReferences", &json!({"paths": paths, "ids": all})).is_err(), "{paths}");
    }
    assert_eq!(*s.develop_of(ids[0]).unwrap(), *before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn picking_the_film_border_first_still_lowers_a_raws_default_detail() {
    let mut s = Session::with_demo();
    let id = s.active().unwrap();
    let raw = lightcraft_develop::DevelopSettings::for_raw(0.0, 0.0).detail;
    let mut d = (*s.develop_of(id).unwrap()).clone();
    d.detail = raw;
    let op = s.develop_op(id, d, "t").unwrap();
    s.commit("t", op).unwrap();
    s.execute("develop.negativePick", &json!({"x": 0.03, "y": 0.5})).unwrap();
    s.execute("develop.negative", &json!({})).unwrap();
    let got = s.develop_of(id).unwrap().detail;
    assert!(got.sharpen_amount < raw.sharpen_amount && got.nr_color < raw.nr_color, "{got:?}");
}

#[test]
fn matching_takes_the_active_frames_white_balance() {
    let (dir, _) = exposure_roll("matchwb");
    let mut s = Session::new().with_fs();
    let r = s.execute("library.import", &json!({"paths": [dir.to_string_lossy()]})).unwrap();
    let ids: Vec<crate::PhotoId> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).map(crate::PhotoId).collect();
    let all: Vec<u64> = ids.iter().map(|i| i.0).collect();
    s.selection = crate::Selection::single(ids[0]);
    s.execute("develop.negativeRoll", &json!({"ids": all})).unwrap();
    s.execute("develop.set", &json!({"control": "wb.temp", "value": 8000})).unwrap();
    let want = s.develop_of(ids[0]).unwrap().wb;
    let r = s.execute("develop.negativeMatch", &json!({"ids": all})).unwrap();
    let applied: Vec<_> = r["frames"].as_array().unwrap().iter().filter(|f| f["applied"] == true).collect();
    assert!(!applied.is_empty(), "{r}");
    assert!(applied.iter().all(|f| s.develop_of(crate::PhotoId(f["id"].as_u64().unwrap())).unwrap().wb == want), "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Converting a roll again, and Match, use what was kept of scans that are no longer decoded. A
/// scan whose file changed meanwhile is read again, not answered from what was kept.
#[test]
fn a_scan_changed_on_disk_is_read_again_when_the_roll_is_converted_again() {
    let (dir, names) = exposure_roll("kept");
    let paths: Vec<_> = names.iter().take(4).map(|n| dir.join(n)).collect();
    let mut s = Session::new().with_fs();
    // room for one decoded preview, so the earlier frames' are gone after a conversion
    s.media.preview_capacity = 1;
    let r = s.execute("library.import", &json!({"paths": paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>()})).unwrap();
    let ids: Vec<u64> = r["imported"].as_array().unwrap().iter().filter_map(|v| v.as_u64()).collect();
    let convert = |s: &mut Session| {
        s.execute("develop.negativeRoll", &json!({"ids": ids, "process": "frame"})).unwrap();
        s.develop_of(crate::PhotoId(ids[0])).unwrap().negative.measured.unwrap()
    };
    let first = convert(&mut s);
    assert_eq!(convert(&mut s), first, "the same scans measure the same");
    let changed = std::fs::read(dir.join(names[3])).unwrap();
    std::fs::write(&paths[0], changed).unwrap();
    assert_ne!(convert(&mut s), first, "the new picture is measured");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app reads a roll on a worker: what was edited meanwhile stays, and a frame whose conversion
/// changed or that was deleted meanwhile stops the whole job.
#[test]
fn a_roll_read_apart_keeps_newer_edits_and_refuses_changed_frames() {
    let (dir, mut s, ids) = scene_roll("apart");
    let all = json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "preset": "Gold 200"});
    let read = |s: &mut Session, command: &str| crate::cmd::NegativeJob::prepare(s, command, &all).unwrap().run(None).unwrap();
    for command in ["develop.negativeRoll", "develop.negativeMatch"] {
        let done = read(&mut s, command);
        s.execute("develop.set", &json!({"control": "light.exposure", "value": 0.7})).unwrap();
        let before = s.commits();
        assert!(done.apply(&mut s).unwrap().is_some(), "{command}");
        assert_eq!(s.commits(), before + 1, "one undo step");
        assert_eq!(s.develop_of(ids[0]).unwrap().light.exposure, 0.7, "{command}");

        let done = read(&mut s, command);
        s.selection = crate::Selection::single(ids[1]);
        s.execute("develop.set", &json!({"control": "negative.exposure", "value": 0.4})).unwrap();
        s.selection = crate::Selection::single(ids[0]);
        let before = s.commits();
        assert!(done.apply(&mut s).unwrap().is_none(), "{command}: a changed conversion");
        assert_eq!(s.commits(), before);

        let done = read(&mut s, command);
        s.execute("photo.delete", &json!({"ids": [ids[2].0]})).unwrap();
        let before = s.commits();
        assert!(done.apply(&mut s).unwrap().is_none(), "{command}: a deleted frame");
        assert_eq!(s.commits(), before);
        s.execute("edit.undo", &json!({})).unwrap();
        s.selection = crate::Selection::single(ids[0]);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_roll_read_apart_with_the_per_frame_tone_measures_every_frame() {
    let (dir, mut s, ids) = scene_roll("apart-per-frame");
    let all = json!({"ids": ids.iter().map(|i| i.0).collect::<Vec<_>>(), "tone": "per_frame"});
    let done = crate::cmd::NegativeJob::prepare(&mut s, "develop.negativeRoll", &all).unwrap().run(None).unwrap();
    assert!(done.apply(&mut s).unwrap().is_some());
    for id in ids {
        let n = s.develop_of(id).unwrap().negative.clone();
        assert_eq!(n.tone, "per_frame");
        assert!(n.measured.unwrap().frame.is_some(), "the frame's own numbers are measured");
    }
    let _ = std::fs::remove_dir_all(dir);
}
