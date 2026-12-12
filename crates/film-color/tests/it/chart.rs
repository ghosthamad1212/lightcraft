//! The published ColorChecker through a synthetic film whose layers record ProPhoto-like
//! primaries, so the generic profile (Rec.2020 primaries) is wrong and a chart fit has
//! something to find.

use lightcraft_color::PROPHOTO;
use lightcraft_film_color::calibrate::{balance_on_grey, fit_forward};
use lightcraft_film_color::metrics::{COLORCHECKER_LAB_D50, de2000, lab_of_working, xyz_d50_of_lab};
use lightcraft_film_color::{Compiled, FilmProfile, Settings};

use crate::synth::Film;

/// Patch 22, neutral 5.
const GREY: usize = 21;

fn chart_xyz() -> Vec<[f64; 3]> {
    COLORCHECKER_LAB_D50.iter().map(|l| xyz_d50_of_lab(*l)).collect()
}

/// Scan values of the chart, `stops` over normal exposure.
fn chart_scans(film: &Film, stops: f32) -> Vec<[f32; 3]> {
    let to_film = PROPHOTO.from_xyz();
    chart_xyz()
        .iter()
        .map(|xyz| {
            let e = to_film.apply(*xyz).map(|v| v as f32 * 2f32.powf(stops));
            film.scan_rgb(e, 1.0)
        })
        .collect()
}

fn errors(profile: &FilmProfile, film: &Film, scans: &[[f32; 3]]) -> Vec<f64> {
    let y = chart_xyz()[GREY][1] as f32;
    let s = balance_on_grey(profile, &Settings { base: film.base, ..Settings::default() }, scans[GREY], y);
    let c = Compiled::new(profile, &s);
    scans.iter().zip(COLORCHECKER_LAB_D50).map(|(p, want)| de2000(lab_of_working(c.apply(*p)), want)).collect()
}

fn fitted(film: &Film, scans: &[[f32; 3]], use_patch: impl Fn(usize) -> bool) -> FilmProfile {
    let mut profile = film.profile();
    let y = chart_xyz()[GREY][1] as f32;
    let s = balance_on_grey(&profile, &Settings { base: film.base, ..Settings::default() }, scans[GREY], y);
    let c = Compiled::new(&profile, &s);
    let (rgb, xyz): (Vec<[f32; 3]>, Vec<[f64; 3]>) =
        scans.iter().zip(chart_xyz()).enumerate().filter(|(i, _)| use_patch(*i)).map(|(_, (p, x))| (c.film_rgb(*p), x)).unzip();
    profile.calibrations[0].forward = fit_forward(&rgb, &xyz).unwrap();
    profile
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

#[test]
fn a_chart_fit_recovers_the_published_colours_and_holds_on_patches_it_did_not_see() {
    let film = Film::orange();
    let scans = chart_scans(&film, 0.0);
    let generic = errors(&film.profile(), &film, &scans);
    let all = errors(&fitted(&film, &scans, |_| true), &film, &scans);
    // fit on odd patches and the greys, judge the even colour patches
    let half = fitted(&film, &scans, |i| i % 2 == 1 || i >= 18);
    let held: Vec<f64> = errors(&half, &film, &scans).into_iter().enumerate().filter(|(i, _)| i % 2 == 0 && *i < 18).map(|(_, e)| e).collect();
    eprintln!("synthetic chart ΔE2000: generic {:.2}, fitted {:.3}, held-out {:.3}", mean(&generic), mean(&all), mean(&held));
    // The film is exactly a 3×3 from XYZ, so the fit finds it; what is left comes from balancing
    // on the published neutral 5, which is not quite neutral (a* −0.13, b* 0.14).
    assert!(mean(&all) < 0.3 && mean(&held) < 0.3, "fitted {} held-out {}", mean(&all), mean(&held));
    assert!(mean(&generic) > 10.0 * mean(&all), "the generic profile should be visibly wrong for this film");
}

#[test]
fn a_profile_fitted_at_normal_exposure_holds_a_stop_either_side() {
    let film = Film::orange();
    let profile = fitted(&film, &chart_scans(&film, 0.0), |_| true);
    for stops in [-1.0f32, 1.0] {
        // the grey patch re-sets balance and exposure, as a grey pick would
        let e = errors(&profile, &film, &chart_scans(&film, stops));
        assert!(mean(&e) < 0.3, "{stops} stops: mean {}", mean(&e));
    }
}
