//! The engine against `lightcraft_film::spectral`: a chromogenic negative formed from spectra
//! (layer sensitivities, dyes with side absorptions, coloured couplers, base), lit by a
//! backlight and read by a camera in its own channels. None of the engine's assumptions hold
//! exactly there, so these numbers say how the stages cope with a film that is not their model.
//! They are a model's numbers, not a real stock's.

use lightcraft_color::{SRGB, bradford};
use lightcraft_film::spectral::{COLOR_CHECKER, Camera, FilmModel, Light, Reflectance, Scene, planck, srgb8_linear};
use lightcraft_film_color::calibrate::{balance_on_grey, balance_on_greys, fit_forward, fit_unmix};
use lightcraft_film_color::metrics::{chroma, de2000, lab_of_working, lab_of_xyz_d50};
use lightcraft_film_color::{Compiled, FilmProfile, Front, ScanSource, Settings};

const GREY: usize = 21;

struct Setup {
    film: FilmModel,
    camera: Camera,
    light: Light,
}

struct Chart {
    reflectances: Vec<lightcraft_film::spectral::Spectrum>,
    /// Each patch's colour under the scene light, XYZ D50.
    xyz: Vec<[f64; 3]>,
}

fn chart() -> Chart {
    let scene = planck(5500.0);
    let to_d50 = bradford(SRGB.white, lightcraft_color::D50).mul(&SRGB.to_xyz());
    let mut reflectances = Vec::new();
    let mut xyz = Vec::new();
    for p in COLOR_CHECKER {
        let r = Reflectance::fit(srgb8_linear(p), &scene).unwrap().spectrum();
        xyz.push(to_d50.apply(Scene::colour_under(&r, &scene)));
        reflectances.push(r);
    }
    Chart { reflectances, xyz }
}

impl Setup {
    fn base(&self) -> [f32; 3] {
        self.camera.native(&self.light.spectrum(), &self.film.unexposed()).map(|v| v as f32)
    }

    fn scan(&self, r: &lightcraft_film::spectral::Spectrum, stops: f64) -> [f32; 3] {
        self.camera.native(&self.light.spectrum(), &self.film.negative(r, &planck(5500.0), stops)).map(|v| v as f32)
    }

    /// Dye amounts (analytic densities) of a patch: what stage 3 should recover.
    fn dyes(&self, r: &lightcraft_film::spectral::Spectrum, stops: f64) -> [f32; 3] {
        let e = self.film.exposure(r, &planck(5500.0)).map(|v| v * 2f64.powf(stops));
        core::array::from_fn(|k| self.film.dye_amount(e[k], k) as f32)
    }

    /// The film's own curve parameters, with no unmix and a generic forward matrix.
    fn curves(&self) -> FilmProfile {
        FilmProfile { gamma: self.film.gamma.map(|g| g as f32), toe: self.film.toe as f32, ..FilmProfile::generic_negative() }
    }
}

/// Balance on the chart: on neutral 5 alone, or (`row`) on the whole grey row with slopes.
fn settings(p: &FilmProfile, s: &Setup, scans: &[[f32; 3]], ch: &Chart, row: bool) -> Settings {
    let base = Settings { base: s.base(), source: ScanSource::Camera, ..Settings::default() };
    if row {
        let ys: Vec<f32> = ch.xyz[18..24].iter().map(|v| v[1] as f32).collect();
        balance_on_greys(p, &base, &scans[18..24], &ys)
    } else {
        balance_on_grey(p, &base, scans[GREY], ch.xyz[GREY][1] as f32)
    }
}

/// Fit unmix (from the model's dye amounts) and the forward matrix on the chart at −1, 0 and +1
/// stops.
fn calibrated(s: &Setup, ch: &Chart, unmix: bool, row: bool) -> FilmProfile {
    let mut p = s.curves();
    if unmix {
        let front = Front::new(&p, ScanSource::Camera, s.base());
        let (mut integral, mut analytic) = (Vec::new(), Vec::new());
        for stops in [-1.0, 0.0, 1.0] {
            for r in &ch.reflectances {
                integral.push(front.density(s.scan(r, stops)));
                analytic.push(s.dyes(r, stops));
            }
        }
        p.unmix = fit_unmix(&integral, &analytic).unwrap();
    }
    let (mut rgb, mut xyz) = (Vec::new(), Vec::new());
    for stops in [-1.0, 0.0, 1.0] {
        let scans: Vec<[f32; 3]> = ch.reflectances.iter().map(|r| s.scan(r, stops)).collect();
        let c = Compiled::new(&p, &settings(&p, s, &scans, ch, row));
        for (i, sc) in scans.iter().enumerate() {
            rgb.push(c.film_rgb(*sc));
            xyz.push(ch.xyz[i].map(|v| v * 2f64.powf(stops)));
        }
    }
    p.calibrations[0].forward = fit_forward(&rgb, &xyz).unwrap();
    p
}

/// Mean hue-and-chroma ΔE2000 of the chart at `stops`, re-balanced on its grey patch, and the
/// worst chroma of a grey ramp from −2 to +2 stops around it.
fn score(p: &FilmProfile, s: &Setup, ch: &Chart, stops: f64, row: bool) -> (f64, f64) {
    let scans: Vec<[f32; 3]> = ch.reflectances.iter().map(|r| s.scan(r, stops)).collect();
    let c = Compiled::new(p, &settings(p, s, &scans, ch, row));
    let de: Vec<f64> = scans
        .iter()
        .zip(&ch.xyz)
        .map(|(sc, want)| {
            let got = lab_of_working(c.apply(*sc));
            let want = lab_of_xyz_d50(want.map(|v| v * 2f64.powf(stops)));
            de2000(want, [want[0], got[1], got[2]])
        })
        .collect();
    let grey = &ch.reflectances[GREY];
    let ramp = (-4..=4).map(|k| chroma(lab_of_working(c.apply(s.scan(grey, stops + k as f64 * 0.5))))).fold(0.0, f64::max);
    (de.iter().sum::<f64>() / de.len() as f64, ramp)
}

#[test]
fn chart_calibration_beats_the_generic_profile_on_setups_and_exposures_it_was_not_fitted_on() {
    let ch = chart();
    let cameras = Camera::variants();
    let films = FilmModel::variants();
    let fit_on = Setup { film: films[0].clone(), camera: cameras[0].clone(), light: Light::HighCriLed };
    let generic_film = FilmProfile::generic_negative();
    let curves = fit_on.curves();
    let matrix = calibrated(&fit_on, &ch, false, false);
    let full = calibrated(&fit_on, &ch, true, false);
    let row = calibrated(&fit_on, &ch, true, true);
    let mut rows = Vec::new();
    // the setup it was fitted on, at an exposure it was not fitted at, then other cameras and
    // lights with the same film (a profile belongs to a film and a scanning setup)
    let held_out = [(0usize, Light::HighCriLed, 1.5f64), (1, Light::HighCriLed, 0.0), (2, Light::Halogen, 0.0), (0, Light::RgbLed, -0.5)];
    for (cam, light, stops) in held_out {
        let s = Setup { film: films[0].clone(), camera: cameras[cam].clone(), light };
        let r = [
            score(&generic_film, &s, &ch, stops, false),
            score(&curves, &s, &ch, stops, false),
            score(&matrix, &s, &ch, stops, false),
            score(&full, &s, &ch, stops, false),
            score(&row, &s, &ch, stops, true),
        ];
        eprintln!(
            "camera {cam} {light:?} {stops:+} stops: chart ΔE generic {:.2}, film curves {:.2}, + forward {:.2}, + unmix {:.2}, + grey row {:.2}; ramp chroma {:.2} {:.2} {:.2} {:.2} {:.2}",
            r[0].0, r[1].0, r[2].0, r[3].0, r[4].0, r[0].1, r[1].1, r[2].1, r[3].1, r[4].1
        );
        rows.push(r);
    }
    let mean = |k: usize, ramp: bool| rows.iter().map(|r| if ramp { r[k].1 } else { r[k].0 }).sum::<f64>() / rows.len() as f64;
    assert!(
        mean(3, false) < mean(0, false),
        "unmix and forward fitted on a chart should beat the generic profile: {} vs {}",
        mean(3, false),
        mean(0, false)
    );
    assert!(mean(4, false) < mean(0, false), "with the grey row too: {} vs {}", mean(4, false), mean(0, false));
    assert!(mean(4, true) < mean(3, true), "grey-row slopes should cut the tone-dependent cast: {} vs {}", mean(4, true), mean(3, true));
}
