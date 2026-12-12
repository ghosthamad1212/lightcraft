use lightcraft_film_color::analysis::{FrameStats, MeasureOptions, frame_settings};
use lightcraft_film_color::look::{LookEntry, LookTable, hsv};
use lightcraft_film_color::metrics::{chroma, lab_of_working};
use lightcraft_film_color::{Compiled, ScanSource, Settings, Tone, Transfer, curve};

use crate::synth::Film;

const ABOVE_TOE: f32 = 1.0;

fn colours() -> Vec<[f32; 3]> {
    let mut v = Vec::new();
    for r in [0.01f32, 0.05, 0.18, 0.6, 2.0] {
        for g in [0.02f32, 0.18, 0.9] {
            for b in [0.01f32, 0.1, 0.4, 1.5] {
                v.push([r, g, b]);
            }
        }
    }
    v
}

#[test]
fn the_characteristic_curve_inverts_exactly() {
    // deep in the toe the density is too close to the base for f32 to tell exposures apart,
    // as on film; the curve is checked down to three toe widths under
    for toe in [0.0f32, 0.1, 0.3] {
        for x in [if toe > 0.0 { -3.0 * toe } else { -1.5 }, -toe, 0.0, 0.7, 2.5] {
            let d = curve::density(x, 0.6, toe);
            let back = curve::exposure(d, 0.6, toe);
            assert!((back - x).abs() < 2e-4, "toe {toe} x {x}: density {d} back {back}");
        }
    }
}

#[test]
fn a_known_film_converts_back_to_the_scene_exposures() {
    for transfer in [Transfer::Linear, Transfer::Srgb, Transfer::Gamma(2.2)] {
        for toe in [0.0f32, 0.2] {
            let film = Film { toe, transfer, ..Film::orange() };
            let source = if transfer == Transfer::Linear { ScanSource::Camera } else { ScanSource::Scanner { transfer } };
            let s = Settings { source, base: film.base, exposure: 0.18f32.log10() - ABOVE_TOE, ..Settings::default() };
            let c = Compiled::new(&film.profile(), &s);
            for e in colours() {
                let got = c.film_rgb(film.scan_rgb(e, ABOVE_TOE));
                for k in 0..3 {
                    let rel = (got[k] - e[k]).abs() / e[k];
                    assert!(rel < 2e-3, "{transfer:?} toe {toe}: {e:?} came back as {got:?}");
                }
            }
        }
    }
}

/// A frame of grey patches from 4 stops under to 4 over, plus a few colours.
fn ramp_frame(film: &Film) -> (Vec<[f32; 3]>, usize, usize, Vec<f32>) {
    let stops: Vec<f32> = (-8..=8).map(|s| s as f32 * 0.5).collect();
    let (w, h) = (stops.len() * 8, 40);
    let mut px = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let e = 0.18 * 2f32.powf(stops[x / 8]);
            let scene = if y >= 32 { [e * 1.6, e * 0.9, e * 0.5] } else { [e; 3] };
            px[y * w + x] = film.scan_rgb(scene, ABOVE_TOE);
        }
    }
    (px, w, h, stops)
}

fn ramp_out(c: &Compiled, film: &Film, stops: &[f32]) -> Vec<[f32; 3]> {
    stops.iter().map(|s| c.apply(film.scan_rgb([0.18 * 2f32.powf(*s); 3], ABOVE_TOE))).collect()
}

#[test]
fn an_automatic_conversion_keeps_a_grey_ramp_grey_and_in_order() {
    let film = Film::orange();
    let (px, w, h, stops) = ramp_frame(&film);
    let profile = film.profile();
    let o = MeasureOptions { border: 0.0, ..MeasureOptions::default() };
    let front = lightcraft_film_color::Front::new(&profile, ScanSource::Camera, film.base);
    let stats = FrameStats::measure(&front, &px, w, h, &o).unwrap();
    let s = frame_settings(film.base, &stats, &o, &Settings::default());
    let c = Compiled::new(&profile, &s);
    let out = ramp_out(&c, &film, &stops);
    let labs: Vec<[f64; 3]> = out.iter().map(|p| lab_of_working(*p)).collect();
    for (st, lab) in stops.iter().zip(&labs) {
        assert!(chroma(*lab) < 0.5, "{st} stops: {lab:?}");
    }
    assert!(labs.windows(2).all(|p| p[1][0] > p[0][0]), "lightness out of order: {labs:?}");
    // the frame is mostly grey around mid-grey, so the middle patch lands near mid-grey
    let mid = out[stops.iter().position(|s| *s == 0.0).unwrap()];
    assert!((mid[1] / 0.18 - 1.0).abs() < 0.25, "mid-grey {mid:?}");
}

#[test]
fn pre_saturation_look_and_print_tone_leave_greys_grey_and_change_colours() {
    let film = Film::orange();
    let mut profile = film.profile();
    profile.look = Some(LookTable::from_fn(12, 4, |h, s| LookEntry { hue_shift: 20.0 * (h / 60.0).sin(), sat_scale: 1.0 + 0.5 * s }));
    let plain = Settings { base: film.base, exposure: 0.18f32.log10() - ABOVE_TOE, ..Settings::default() };
    let styled = Settings { presat: 1.8, tone: Tone::PRINT, ..plain };
    let a = Compiled::new(&film.profile(), &plain);
    let b = Compiled::new(&profile, &styled);
    for st in [-4.0f32, -1.0, 0.0, 1.0, 3.0] {
        let grey = film.scan_rgb([0.18 * 2f32.powf(st); 3], ABOVE_TOE);
        assert!(chroma(lab_of_working(b.apply(grey))) < 0.5, "{st} stops");
    }
    let colour = film.scan_rgb([0.3, 0.15, 0.06], ABOVE_TOE);
    let (ca, cb) = (chroma(lab_of_working(a.apply(colour))), chroma(lab_of_working(b.apply(colour))));
    assert!(cb > ca * 1.2, "styled chroma {cb} vs plain {ca}");
}

#[test]
fn the_print_tone_is_monotone_bounded_and_keeps_hue() {
    let (kind, c, k) = Tone::PRINT.params();
    let mut last = -1.0;
    for i in 0..200 {
        let v = 2f32.powf(i as f32 * 0.1 - 12.0);
        let out = lightcraft_film_color::tone::apply(kind, c, k, [v * 1.3, v, v * 0.4]);
        assert!(out[0] > last && out[0] <= 1.0, "{v}: {out:?}");
        last = out[0];
        let (h_in, h_out) = (hsv([v * 1.3, v, v * 0.4])[0], hsv(out)[0]);
        assert!((h_in - h_out).abs() < 0.5, "hue {h_in} → {h_out}");
    }
    let mid = lightcraft_film_color::tone::apply(kind, c, k, [0.18; 3]);
    assert!((mid[0] - 0.18).abs() < 1e-3, "{mid:?}");
}

#[test]
fn an_identity_look_table_changes_nothing() {
    let t = LookTable::identity(16, 5);
    for rgb in [[0.3f32, 0.2, 0.1], [0.05, 0.4, 0.9], [0.5, 0.5, 0.5], [1.2, 0.0, 0.3]] {
        let out = t.apply(rgb);
        for k in 0..3 {
            assert!((out[k] - rgb[k]).abs() < 1e-5, "{rgb:?} → {out:?}");
        }
    }
}

#[test]
fn two_calibrations_blend_by_inverse_temperature() {
    use lightcraft_color::Mat3;
    use lightcraft_film_color::{Calibration, FilmProfile};
    let a = Mat3::diag(1.0, 1.0, 1.0);
    let b = Mat3::diag(3.0, 3.0, 3.0);
    let p = FilmProfile {
        calibrations: vec![Calibration { kelvin: 2850.0, forward: a }, Calibration { kelvin: 6500.0, forward: b }],
        ..FilmProfile::generic_negative()
    };
    let at = |k: f64| p.forward_for(k).0[0][0];
    assert!((at(2850.0) - 1.0).abs() < 1e-9 && (at(6500.0) - 3.0).abs() < 1e-9);
    assert!((at(1000.0) - 1.0).abs() < 1e-9 && (at(20000.0) - 3.0).abs() < 1e-9, "held outside the range");
    // halfway in mired, not in kelvin
    let half = 2.0 / (1.0 / 2850.0 + 1.0 / 6500.0);
    assert!((at(half) - 2.0).abs() < 1e-6, "{}", at(half));
}

#[test]
fn the_base_comes_from_the_clear_film_around_the_picture_despite_dust_and_falloff() {
    let film = Film::orange();
    let profile = film.profile();
    let front = lightcraft_film_color::Front::new(&profile, ScanSource::Camera, [1.0; 3]);
    let (w, h) = (120usize, 80usize);
    let px: Vec<[f32; 3]> = (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let edge = x < 10 || x >= w - 10 || y < 8 || y >= h - 8;
            // light falls off by up to 6 % toward the left; specks of dust every 37th pixel
            let falloff = 1.0 - 0.06 * (1.0 - x as f32 / w as f32);
            let dust = if i % 37 == 0 { 0.3 } else { 1.0 };
            if edge { film.base.map(|b| b * falloff * dust) } else { film.scan_rgb([0.18 * (1.0 + (i % 13) as f32 / 6.0); 3], ABOVE_TOE) }
        })
        .collect();
    let got = lightcraft_film_color::analysis::estimate_base(&front, &px, w, h, 0.1).unwrap();
    for c in 0..3 {
        let rel = got[c] / film.base[c];
        assert!(rel > 0.97 && rel <= 1.0 + 1e-6, "channel {c}: {} vs {}", got[c], film.base[c]);
    }
}
