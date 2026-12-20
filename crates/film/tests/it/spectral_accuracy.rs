//! How accurate is the conversion on a negative it did not make? A ColorChecker is photographed
//! on a spectrally modelled colour negative ([`lightcraft_film::spectral`]), lit by several
//! backlights and digitised by several cameras, then measured and converted; the positive is
//! compared with the chart in CIEDE2000.

use lightcraft_film::spectral::{self, Camera, FilmModel, Light, Reflectance, SAMPLES, Spectrum};
use lightcraft_film::{Converter, Encoding, MeasureOptions, Params, Preset, Sliders, Tone, measure};

/// The chart's reflectances under the scene light.
fn chart(scene: &Spectrum) -> Vec<Spectrum> {
    chart_of(scene, &spectral::COLOR_CHECKER)
}

pub(crate) fn chart_of(scene: &Spectrum, colours: &[[u8; 3]; 24]) -> Vec<Spectrum> {
    colours.iter().map(|p| Reflectance::fit(spectral::srgb8_linear(*p), scene).map(|r| r.spectrum()).unwrap_or([0.18; SAMPLES])).collect()
}

const COLS: usize = 6;
const CELL: usize = 12;
const GAP: usize = 4;
const MARGIN: usize = 16;

/// A scan of the chart on `film`: patches on a mid-grey card, unexposed film around it.
struct Scan {
    px: Vec<[f32; 3]>,
    w: usize,
    h: usize,
    centres: Vec<usize>,
}

fn scan(film: &FilmModel, light: Light, cam: &Camera, stops: f64) -> Scan {
    scan_of(film, light, cam, stops, &spectral::COLOR_CHECKER)
}

fn scan_of(film: &FilmModel, light: Light, cam: &Camera, stops: f64, colours: &[[u8; 3]; 24]) -> Scan {
    scan_with(film, light, cam, stops, colours, false)
}

fn scan_with(film: &FilmModel, light: Light, cam: &Camera, stops: f64, colours: &[[u8; 3]; 24], native: bool) -> Scan {
    let scene = spectral::planck(5500.0);
    let patches = chart_of(&scene, colours);
    let back = light.spectrum();
    let read = |t: &Spectrum| if native { cam.native(&back, t) } else { cam.scan(&back, t) }.map(|v| v.clamp(0.0, 1.0) as f32);
    let base = read(&film.unexposed());
    let card = read(&film.negative(&[0.18; SAMPLES], &scene, stops));
    let neg: Vec<[f32; 3]> = patches.iter().map(|r| read(&film.negative(r, &scene, stops))).collect();
    let (w, h) = (MARGIN * 2 + COLS * CELL + (COLS - 1) * GAP, MARGIN * 2 + 4 * CELL + 3 * GAP);
    let mut px = vec![base; w * h];
    let mut centres = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let inside = (MARGIN..w - MARGIN).contains(&x) && (MARGIN..h - MARGIN).contains(&y);
            if !inside {
                continue;
            }
            let (fx, fy) = (x - MARGIN, y - MARGIN);
            let patch = (fx % (CELL + GAP) < CELL && fy % (CELL + GAP) < CELL).then(|| (fy / (CELL + GAP)) * COLS + fx / (CELL + GAP));
            px[y * w + x] = match patch {
                Some(k) => neg[k],
                None => card,
            };
        }
    }
    for k in 0..24 {
        centres.push((MARGIN + (k / COLS) * (CELL + GAP) + CELL / 2) * w + MARGIN + (k % COLS) * (CELL + GAP) + CELL / 2);
    }
    Scan { px, w, h, centres }
}

/// The one-click conversion's linear sRGB positive of each patch, with `p` as the parameters.
fn convert(s: &Scan, p: Params, gray_pick: bool) -> Vec<[f64; 3]> {
    let o = MeasureOptions { border: 0.1, ..MeasureOptions::default() };
    let m = measure::measure(&s.px, s.w, s.h, &o).unwrap_or_else(|e| panic!("{e}"));
    let Some(a) = m.analysis(None) else { panic!("no analysis") };
    let p = Params { balance: m.balance, key: m.key, ..p };
    let neutral = gray_pick.then(|| s.px[s.centres[21]]);
    let c = Converter::new(&a, &p, Encoding::Linear, neutral);
    s.centres.iter().map(|i| c.convert(s.px[*i]).map(f64::from)).collect()
}

pub(crate) struct Score {
    pub(crate) mean: f64,
    pub(crate) worst: f64,
    pub(crate) neutral_chroma: f64,
}

/// Hue and chroma error (ΔE2000 at equal lightness) against the chart, and the largest chroma
/// of the six neutral patches.
fn score(out: &[[f64; 3]]) -> Score {
    score_of(out, &spectral::COLOR_CHECKER)
}

pub(crate) fn score_of(out: &[[f64; 3]], colours: &[[u8; 3]; 24]) -> Score {
    let mut errs = Vec::new();
    let mut neutral_chroma: f64 = 0.0;
    for (k, o) in out.iter().enumerate() {
        let a = spectral::lab_of_srgb(*o);
        let mut b = spectral::lab_of_srgb(spectral::srgb8_linear(colours[k]));
        b[0] = a[0];
        errs.push(spectral::de2000(a, b));
        if k >= 18 {
            neutral_chroma = neutral_chroma.max(a[1].hypot(a[2]));
        }
    }
    Score { mean: errs.iter().sum::<f64>() / errs.len() as f64, worst: errs.iter().cloned().fold(0.0, f64::max), neutral_chroma }
}

/// Every combination of film variant, backlight and camera in the model.
fn setups() -> Vec<(FilmModel, Light, Camera)> {
    let mut v = Vec::new();
    for film in FilmModel::variants() {
        for light in Light::ALL {
            for cam in Camera::variants() {
                v.push((film.clone(), light, cam));
            }
        }
    }
    v
}

#[test]
fn the_one_click_conversion_keeps_chart_colours_on_a_film_it_did_not_model() {
    // 4 films × 4 lights × 3 cameras. Measured on this branch: mean hue/chroma ΔE2000 5.3, mean
    // worst patch 13.9, neutral chroma at most 8.3. The tolerances leave room for rounding, not
    // for a regression.
    let all: Vec<Score> =
        setups().iter().map(|(f, l, c)| score(&convert(&scan(f, *l, c, 0.0), Preset::default_preset().params(&Sliders::default()), false))).collect();
    let n = all.len() as f64;
    let mean = all.iter().map(|s| s.mean).sum::<f64>() / n;
    let worst = all.iter().map(|s| s.worst).sum::<f64>() / n;
    let neutral = all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max);
    eprintln!("spectral chart: mean {mean:.2}, mean worst {worst:.2}, neutral chroma {neutral:.2}");
    assert!(mean < 6.0, "mean hue/chroma ΔE2000 {mean:.2}");
    assert!(worst < 15.5, "mean worst patch {worst:.2}");
    assert!(neutral < 9.5, "a neutral patch has chroma {neutral:.2}");
}

#[test]
fn the_paper_prints_colour_rendering_keeps_chart_colours_within_the_same_limits() {
    // The print's rendering by hue (`hues::PRINT`) is applied by the host after the conversion, on
    // the display colour. Measured on this branch: mean 5.91, mean worst 14.2, neutral chroma 5.5
    // (5.95, 14.28 and 3.6 without it).
    use lightcraft_color::transfer::{linear_to_srgb, srgb_to_linear};
    let look = |o: [f64; 3]| {
        let e = lightcraft_film::hues::PRINT.apply_srgb(o.map(|v| linear_to_srgb(v.clamp(0.0, 1.0) as f32)));
        e.map(|v| f64::from(srgb_to_linear(v)))
    };
    let all: Vec<Score> = setups()
        .iter()
        .map(|(f, l, c)| {
            score(
                &convert(&scan(f, *l, c, 0.0), Preset::default_preset().params(&Sliders::default()), false).into_iter().map(look).collect::<Vec<_>>(),
            )
        })
        .collect();
    let n = all.len() as f64;
    let mean = all.iter().map(|s| s.mean).sum::<f64>() / n;
    let worst = all.iter().map(|s| s.worst).sum::<f64>() / n;
    let neutral = all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max);
    eprintln!("spectral chart through the print's rendering: mean {mean:.2}, mean worst {worst:.2}, neutral chroma {neutral:.2}");
    assert!(mean < 6.0, "mean hue/chroma ΔE2000 {mean:.2}");
    assert!(worst < 15.5, "mean worst patch {worst:.2}");
    assert!(neutral < 9.5, "a neutral patch has chroma {neutral:.2}");
}

#[test]
fn a_grey_scene_stays_grey_on_every_setup_and_exposure() {
    // A grey ramp alone, one stop under to one and a half over. A cast that changes with tone (a
    // crossover) cannot be fixed by any white balance. Measured on this branch: the largest chroma
    // per ramp averages 2.5 (2.5 at −1, 2.5 at 0, 3.3 at +1.5) and reaches 11.6 (RGB LED light,
    // +1.5 stops). Converting in the camera's own channels halves it (`report_native_grey`).
    let greys: [[u8; 3]; 24] = core::array::from_fn(|i| [(40 + i * 9) as u8; 3]);
    let mut worst = Vec::new();
    for (f, l, c) in setups() {
        for stops in [-1.0, 0.0, 1.5] {
            let out = convert(&scan_of(&f, l, &c, stops, &greys), colorimetric(), false);
            worst.push(out.iter().map(|o| spectral::lab_of_srgb(*o)).map(|lab| lab[1].hypot(lab[2])).fold(0.0, f64::max));
        }
    }
    let mean = worst.iter().sum::<f64>() / worst.len() as f64;
    let max = worst.iter().cloned().fold(0.0, f64::max);
    eprintln!("grey ramps: worst chroma mean {mean:.2}, max {max:.2}");
    assert!(mean < 3.0, "mean crossover chroma {mean:.2}");
    assert!(max < 13.0, "largest crossover chroma {max:.2}");
}

#[test]
fn a_frame_half_filled_with_one_colour_keeps_its_greys_grey() {
    // Half the frame a teal sofa, then the chart's last twelve patches (its six greys among them).
    // A balance that makes the median grey turns the greys red (chroma 25 on average); the
    // near-grey balance measured mean 2.0 and max 8.2 over three such colours.
    let chart = spectral::COLOR_CHECKER;
    let scene: [[u8; 3]; 24] = core::array::from_fn(|i| if i < 12 { [20, 110, 120] } else { chart[i] });
    let mut worst = Vec::new();
    for (f, l, c) in setups() {
        let out = convert(&scan_of(&f, l, &c, 0.0, &scene), Preset::default_preset().params(&Sliders::default()), false);
        worst.push(out[18..24].iter().map(|o| spectral::lab_of_srgb(*o)).map(|lab| lab[1].hypot(lab[2])).fold(0.0, f64::max));
    }
    let mean = worst.iter().sum::<f64>() / worst.len() as f64;
    let max = worst.iter().cloned().fold(0.0, f64::max);
    eprintln!("one-colour frame: grey chroma mean {mean:.2}, max {max:.2}");
    assert!(mean < 5.0, "mean grey chroma {mean:.2}");
    assert!(max < 14.0, "largest grey chroma {max:.2}");
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_native_grey() {
    let greys: [[u8; 3]; 24] = core::array::from_fn(|i| [(40 + i * 9) as u8; 3]);
    for native in [false, true] {
        let mut worst = Vec::new();
        for (f, l, c) in setups() {
            for stops in [-1.0, 0.0, 1.5] {
                let out = convert(&scan_with(&f, l, &c, stops, &greys, native), colorimetric(), false);
                worst.push(out.iter().map(|o| spectral::lab_of_srgb(*o)).map(|lab| lab[1].hypot(lab[2])).fold(0.0, f64::max));
            }
        }
        let mean = worst.iter().sum::<f64>() / worst.len() as f64;
        eprintln!("== native {native}: grey ramp crossover chroma mean {mean:.2}, max {:.2}", worst.iter().cloned().fold(0.0, f64::max));
    }
}

pub(crate) fn colorimetric() -> Params {
    Params { tone: Tone::Linear, ..Preset::default_preset().params(&Sliders::default()) }
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_spectral_accuracy() {
    let cams = Camera::variants();
    for (label, p, pick) in [
        ("default", Preset::default_preset().params(&Sliders::default()), false),
        ("linear", colorimetric(), false),
        ("linear+grey", colorimetric(), true),
    ] {
        let mut all = Vec::new();
        for (fi, film) in FilmModel::variants().iter().enumerate() {
            for light in Light::ALL {
                for (ci, cam) in cams.iter().enumerate() {
                    let s = score(&convert(&scan(film, light, cam, 0.0), p, pick));
                    eprintln!("{label} film {fi} {light:?} cam {ci}: mean {:.2} worst {:.2} neutral {:.2}", s.mean, s.worst, s.neutral_chroma);
                    all.push(s);
                }
            }
        }
        let n = all.len() as f64;
        eprintln!(
            "== {label}: mean {:.2}, mean worst {:.2}, max neutral {:.2}",
            all.iter().map(|s| s.mean).sum::<f64>() / n,
            all.iter().map(|s| s.worst).sum::<f64>() / n,
            all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max)
        );
    }
}

// Research reports (ignored by default): what the error is made of, and which corrections
// generalise. Their numbers are summarised in the module documentation.
use lightcraft_film::spectral::{Mat, apply, invert, least_squares};

/// Camera densities (base-relative) of dye amounts.
fn cam_density(film: &FilmModel, light: Light, cam: &Camera, dyes: [f64; 3]) -> [f64; 3] {
    let back = light.spectrum();
    let b = cam.scan(&back, &film.unexposed());
    let t = cam.scan(&back, &film.transmittance(dyes));
    [0, 1, 2].map(|c| (b[c] / t[c]).log10())
}

fn unmix_matrix(film: &FilmModel, light: Light, cam: &Camera) -> Mat {
    let a0 = [0.8; 3];
    let d0 = cam_density(film, light, cam, a0);
    let mut j = [[0.0; 3]; 3];
    for k in 0..3 {
        let mut a = a0;
        a[k] += 0.05;
        let d = cam_density(film, light, cam, a);
        for c in 0..3 {
            j[c][k] = (d[c] - d0[c]) / 0.05;
        }
    }
    let inv = invert(&j).unwrap();
    // rows scaled so the diagonal is 1
    core::array::from_fn(|r| core::array::from_fn(|c| inv[r][c] / inv[r][r]))
}

fn layer_matrix(film: &FilmModel) -> Mat {
    let scene = spectral::planck(5500.0);
    let rows: Vec<_> = chart(&scene)
        .iter()
        .zip(spectral::COLOR_CHECKER)
        .map(|(r, p)| (film.exposure(r, &scene).map(|v| v * 0.18), spectral::srgb8_linear(p), 1.0))
        .chain([([0.18; 3], [0.18; 3], 1000.0)])
        .collect();
    least_squares(&rows)
}

fn unmixed(s: &Scan, m: &Mat) -> Scan {
    let base = s.px[0];
    let px =
        s.px.iter()
            .map(|p| {
                let d = [0, 1, 2].map(|c| ((base[c] as f64) / (p[c] as f64).max(1e-6)).log10().max(0.0));
                let a = apply(m, d);
                [0, 1, 2].map(|c| (base[c] as f64 * 10f64.powf(-a[c].max(0.0))) as f32)
            })
            .collect();
    Scan { px, w: s.w, h: s.h, centres: s.centres.clone() }
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_prototype() {
    let cams = Camera::variants();
    let ref_film = FilmModel::colour_negative();
    let md = unmix_matrix(&ref_film, Light::HighCriLed, &cams[0]);
    let me = layer_matrix(&ref_film);
    eprintln!("Md {md:.3?}\nMe {me:.3?}");
    for (label, use_d, use_e, oracle) in [
        ("unmix generic", true, false, false),
        ("unmix+layer generic", true, true, false),
        ("unmix+layer oracle", true, true, true),
        ("layer only", false, true, false),
    ] {
        let mut all = Vec::new();
        for film in FilmModel::variants().iter() {
            for light in Light::ALL {
                for cam in cams.iter() {
                    let (md, me) = if oracle { (unmix_matrix(film, light, cam), layer_matrix(film)) } else { (md, me) };
                    let mut s = scan(film, light, cam, 0.0);
                    if use_d {
                        s = unmixed(&s, &md);
                    }
                    let mut out = convert(&s, colorimetric(), false);
                    if use_e {
                        out = out.into_iter().map(|o| apply(&me, o)).collect();
                    }
                    all.push(score(&out));
                }
            }
        }
        let n = all.len() as f64;
        eprintln!(
            "== {label}: mean {:.2}, mean worst {:.2}, max neutral {:.2}",
            all.iter().map(|s| s.mean).sum::<f64>() / n,
            all.iter().map(|s| s.worst).sum::<f64>() / n,
            all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max)
        );
    }
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_range() {
    let cams = Camera::variants();
    let ref_film = FilmModel::colour_negative();
    let md0 = unmix_matrix(&ref_film, Light::HighCriLed, &cams[0]);
    let me0 = layer_matrix(&ref_film);
    let stops = (spectral::srgb8_linear([243, 243, 242])[1] / spectral::srgb8_linear([52, 52, 52])[1]).log2() as f32;
    for (label, use_d, use_e, oracle) in [
        ("none", false, false, false),
        ("unmix", true, false, false),
        ("layer", false, true, false),
        ("unmix+layer", true, true, false),
        ("oracle unmix+layer", true, true, true),
    ] {
        let mut all = Vec::new();
        for film in FilmModel::variants().iter() {
            for light in Light::ALL {
                for cam in cams.iter() {
                    let (md, me) = if oracle { (unmix_matrix(film, light, cam), layer_matrix(film)) } else { (md0, me0) };
                    let mut s = scan(film, light, cam, 0.0);
                    if use_d {
                        s = unmixed(&s, &md);
                    }
                    let mut out = convert(&s, Params { range: stops, ..colorimetric() }, false);
                    if use_e {
                        out = out.into_iter().map(|o| apply(&me, o)).collect();
                    }
                    all.push(score(&out));
                }
            }
        }
        let n = all.len() as f64;
        eprintln!(
            "== range {stops:.2} {label}: mean {:.2}, mean worst {:.2}, max neutral {:.2}",
            all.iter().map(|s| s.mean).sum::<f64>() / n,
            all.iter().map(|s| s.worst).sum::<f64>() / n,
            all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max)
        );
    }
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_patches() {
    let cam = &Camera::variants()[0];
    let film = FilmModel::colour_negative();
    let s = scan(&film, Light::HighCriLed, cam, 0.0);
    let out = convert(&s, colorimetric(), false);
    for (k, o) in out.iter().enumerate() {
        let a = spectral::lab_of_srgb(*o);
        let b = spectral::lab_of_srgb(spectral::srgb8_linear(spectral::COLOR_CHECKER[k]));
        let mut b2 = b;
        b2[0] = a[0];
        eprintln!(
            "p{:2} got L{:5.1} a{:6.1} b{:6.1}  want L{:5.1} a{:6.1} b{:6.1}  dE {:.1}",
            k + 1,
            a[0],
            a[1],
            a[2],
            b[0],
            b[1],
            b[2],
            spectral::de2000(a, b2)
        );
    }
}

fn nelder_mead(f: &dyn Fn(&[f64]) -> f64, x0: &[f64], step: f64, iters: usize) -> Vec<f64> {
    let n = x0.len();
    let mut pts: Vec<Vec<f64>> = vec![x0.to_vec()];
    for i in 0..n {
        let mut p = x0.to_vec();
        p[i] += step;
        pts.push(p);
    }
    let mut vals: Vec<f64> = pts.iter().map(|p| f(p)).collect();
    for _ in 0..iters {
        let mut idx: Vec<usize> = (0..=n).collect();
        idx.sort_by(|a, b| vals[*a].total_cmp(&vals[*b]));
        pts = idx.iter().map(|i| pts[*i].clone()).collect();
        vals = idx.iter().map(|i| vals[*i]).collect();
        let c: Vec<f64> = (0..n).map(|j| pts[..n].iter().map(|p| p[j]).sum::<f64>() / n as f64).collect();
        let lerp = |t: f64| -> Vec<f64> { (0..n).map(|j| c[j] + t * (pts[n][j] - c[j])).collect() };
        let r = lerp(-1.0);
        let fr = f(&r);
        if fr < vals[0] {
            let e = lerp(-2.0);
            let fe = f(&e);
            if fe < fr {
                pts[n] = e;
                vals[n] = fe
            } else {
                pts[n] = r;
                vals[n] = fr
            }
        } else if fr < vals[n - 1] {
            pts[n] = r;
            vals[n] = fr;
        } else {
            let k = lerp(0.5);
            let fk = f(&k);
            if fk < vals[n] {
                pts[n] = k;
                vals[n] = fk;
            } else {
                for i in 1..=n {
                    pts[i] = (0..n).map(|j| pts[0][j] + 0.5 * (pts[i][j] - pts[0][j])).collect();
                    vals[i] = f(&pts[i]);
                }
            }
        }
    }
    let best = (0..=n).min_by(|a, b| vals[*a].total_cmp(&vals[*b])).unwrap_or(0);
    pts[best].clone()
}

/// rows sum to 1: params are the off-diagonals
fn mat6(p: &[f64]) -> Mat {
    [[1.0 - p[0] - p[1], p[0], p[1]], [p[2], 1.0 - p[2] - p[3], p[3]], [p[4], p[5], 1.0 - p[4] - p[5]]]
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_fit() {
    let cams = Camera::variants();
    let films = FilmModel::variants();
    let mut train = Vec::new();
    let mut test = Vec::new();
    for (fi, film) in films.iter().enumerate() {
        for light in Light::ALL {
            for (ci, cam) in cams.iter().enumerate() {
                let s = scan(film, light, cam, 0.0);
                if fi <= 1 && ci <= 1 { train.push(s) } else { test.push(s) }
            }
        }
    }
    let eval = |set: &[Scan], p: &[f64]| -> f64 {
        let (md, me) = (mat6(&p[..6]), mat6(&p[6..]));
        set.iter()
            .map(|s| {
                let out: Vec<_> = convert(&unmixed(s, &md), colorimetric(), false).into_iter().map(|o| apply(&me, o)).collect();
                let sc = score(&out);
                sc.mean + 0.2 * sc.neutral_chroma
            })
            .sum::<f64>()
            / set.len() as f64
    };
    let x0 = vec![0.0; 12];
    eprintln!("start train {:.2} test {:.2}", eval(&train, &x0), eval(&test, &x0));
    let best = nelder_mead(&|p| eval(&train, p), &x0, 0.1, 1500);
    eprintln!("fit {best:.3?}\ntrain {:.2} test {:.2}", eval(&train, &best), eval(&test, &best));
    let only_e = nelder_mead(&|p| eval(&train, &[&[0.0; 6][..], p].concat()), &[0.0; 6], 0.1, 800);
    let pe = [&[0.0; 6][..], &only_e].concat();
    eprintln!("layer-only fit {only_e:.3?}\ntrain {:.2} test {:.2}", eval(&train, &pe), eval(&test, &pe));
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_fit_per_light() {
    let cams = Camera::variants();
    let films = FilmModel::variants();
    let stops = (spectral::srgb8_linear([243, 243, 242])[1] / spectral::srgb8_linear([52, 52, 52])[1]).log2() as f32;
    let p = Params { range: stops, ..colorimetric() };
    for light in Light::ALL {
        let mut train = Vec::new();
        let mut test = Vec::new();
        for (fi, film) in films.iter().enumerate() {
            for (ci, cam) in cams.iter().enumerate() {
                let s = scan(film, light, cam, 0.0);
                if fi <= 1 && ci <= 1 { train.push(s) } else { test.push(s) }
            }
        }
        let eval = |set: &[Scan], x: &[f64]| -> f64 {
            let md = mat6(x);
            set.iter()
                .map(|s| {
                    let sc = score(&convert(&unmixed(s, &md), p, false));
                    sc.mean + 0.2 * sc.neutral_chroma
                })
                .sum::<f64>()
                / set.len() as f64
        };
        let x0 = vec![0.0; 6];
        let best = nelder_mead(&|x| eval(&train, x), &x0, 0.1, 600);
        eprintln!(
            "{light:?}: before train {:.2} test {:.2}; after train {:.2} test {:.2}; {best:.3?}",
            eval(&train, &x0),
            eval(&test, &x0),
            eval(&train, &best),
            eval(&test, &best)
        );
    }
}

/// 24 other colours, none on the chart: a fixed pseudo-random set of moderate chroma, the last
/// six a grey ramp so the levels see a black and a white.
fn other_colours() -> [[u8; 3]; 24] {
    let mut x: u32 = 12345;
    let mut next = || {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((x >> 16) % 160 + 50) as u8
    };
    let mut c = [[0u8; 3]; 24];
    for p in c.iter_mut().take(18) {
        *p = [next(), next(), next()];
    }
    for (i, v) in [243u8, 200, 160, 122, 85, 52].iter().enumerate() {
        c[18 + i] = [*v; 3];
    }
    c
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_calibration() {
    for mode in ["both", "density", "positive"] {
        report_calibration_mode(mode);
    }
}

fn report_calibration_mode(mode: &str) {
    let cams = Camera::variants();
    let films = FilmModel::variants();
    let p = colorimetric();
    let others = other_colours();
    let (mut b_sum, mut a_sum, mut n) = (0.0, 0.0, 0.0);
    for (fi, film) in films.iter().enumerate() {
        for light in [Light::HighCriLed, Light::RgbLed] {
            for (ci, cam) in cams.iter().enumerate() {
                let cal = scan(film, light, cam, 0.0);
                let eval_cal = |x: &[f64]| {
                    let (md, me) = (mat6(&x[..6]), mat6(&x[6..]));
                    let out: Vec<_> = convert(&unmixed(&cal, &md), p, false).into_iter().map(|o| apply(&me, o)).collect();
                    let sc = score(&out);
                    sc.mean + 0.2 * sc.neutral_chroma
                };
                let x = match mode {
                    "density" => [nelder_mead(&|x: &[f64]| eval_cal(&[x, &[0.0; 6][..]].concat()), &[0.0; 6], 0.1, 500), vec![0.0; 6]].concat(),
                    "positive" => [vec![0.0; 6], nelder_mead(&|x: &[f64]| eval_cal(&[&[0.0; 6][..], x].concat()), &[0.0; 6], 0.1, 500)].concat(),
                    _ => nelder_mead(&eval_cal, &[0.0; 12], 0.1, 700),
                };
                for (stops, cols) in [(-1.0, &others), (0.0, &others), (1.5, &others), (1.0, &spectral::COLOR_CHECKER)] {
                    let s = scan_of(film, light, cam, stops, cols);
                    let before = score_of(&convert(&s, p, false), cols).mean;
                    let (md, me) = (mat6(&x[..6]), mat6(&x[6..]));
                    let after = score_of(&convert(&unmixed(&s, &md), p, false).into_iter().map(|o| apply(&me, o)).collect::<Vec<_>>(), cols).mean;
                    b_sum += before;
                    a_sum += after;
                    n += 1.0;
                    let _ = (fi, ci);
                }
            }
        }
    }
    eprintln!("== {mode}: calibrated on the chart, scored elsewhere: before {:.2} after {:.2}", b_sum / n, a_sum / n);
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_native() {
    let cams = Camera::variants();
    for native in [false, true] {
        for (label, p) in [("default", Preset::default_preset().params(&Sliders::default())), ("linear", colorimetric())] {
            let mut all = Vec::new();
            for film in FilmModel::variants().iter() {
                for light in Light::ALL {
                    for cam in cams.iter() {
                        all.push(score(&convert(&scan_with(film, light, cam, 0.0, &spectral::COLOR_CHECKER, native), p, false)));
                    }
                }
            }
            let n = all.len() as f64;
            eprintln!(
                "== native {native} {label}: mean {:.2}, mean worst {:.2}, max neutral {:.2}",
                all.iter().map(|s| s.mean).sum::<f64>() / n,
                all.iter().map(|s| s.worst).sum::<f64>() / n,
                all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max)
            );
        }
    }
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_native_then_matrix() {
    let cams = Camera::variants();
    let mut all = Vec::new();
    let mut before = Vec::new();
    for film in FilmModel::variants().iter() {
        for light in Light::ALL {
            for cam in cams.iter() {
                let m = spectral::matmul(&spectral::xyz_to_srgb(), &cam.to_xyz);
                let out: Vec<_> = convert(&scan_with(film, light, cam, 0.0, &spectral::COLOR_CHECKER, true), colorimetric(), false)
                    .into_iter()
                    .map(|o| apply(&m, o))
                    .collect();
                all.push(score(&out));
                before.push(score(&convert(&scan(film, light, cam, 0.0), colorimetric(), false)));
            }
        }
    }
    for (l, all) in [("matrix before inversion", before), ("native, matrix after inversion", all)] {
        let n = all.len() as f64;
        eprintln!(
            "== {l}: mean {:.2}, mean worst {:.2}, max neutral {:.2}",
            all.iter().map(|s| s.mean).sum::<f64>() / n,
            all.iter().map(|s| s.worst).sum::<f64>() / n,
            all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max)
        );
    }
}

/// Closed form: per output channel, regress log10 of the reference on the scan's densities.
fn fit_density(s: &Scan, colours: &[[u8; 3]; 24]) -> Mat {
    let base = s.px[0];
    let mut m = [[0.0; 3]; 3];
    for c in 0..3 {
        // unknowns: m_c0, m_c1, m_c2, k
        let mut ata = [[0.0f64; 4]; 4];
        let mut atb = [0.0f64; 4];
        for (k, i) in s.centres.iter().enumerate() {
            let p = s.px[*i];
            let d = [0, 1, 2].map(|j| ((base[j] as f64) / (p[j] as f64).max(1e-6)).log10());
            let row = [d[0], d[1], d[2], 1.0];
            let y = spectral::srgb8_linear(colours[k])[c].max(1e-4).log10();
            for a in 0..4 {
                for b in 0..4 {
                    ata[a][b] += row[a] * row[b];
                }
                atb[a] += row[a] * y;
            }
        }
        let x = solve4(ata, atb);
        // scale the row so its diagonal is 1 (the levels set each channel's scale)
        for j in 0..3 {
            m[c][j] = x[j] / x[c];
        }
    }
    m
}

fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> [f64; 4] {
    for i in 0..4 {
        let p = (i..4).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs())).unwrap_or(i);
        a.swap(i, p);
        b.swap(i, p);
        for r in 0..4 {
            if r != i {
                let f = a[r][i] / a[i][i];
                for c in 0..4 {
                    a[r][c] -= f * a[i][c];
                }
                b[r] -= f * b[i];
            }
        }
    }
    [0, 1, 2, 3].map(|i| b[i] / a[i][i])
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_closed_form_calibration() {
    let cams = Camera::variants();
    let p = colorimetric();
    let others = other_colours();
    let (mut b_sum, mut a_sum, mut n, mut worse) = (0.0, 0.0, 0.0, 0);
    for film in FilmModel::variants().iter() {
        for light in Light::ALL {
            for cam in cams.iter() {
                let cal = scan(film, light, cam, 0.0);
                let md = fit_density(&cal, &spectral::COLOR_CHECKER);
                for (stops, cols) in [(-1.0, &others), (0.0, &others), (1.5, &others), (1.0, &spectral::COLOR_CHECKER)] {
                    let s = scan_of(film, light, cam, stops, cols);
                    let before = score_of(&convert(&s, p, false), cols).mean;
                    let after = score_of(&convert(&unmixed(&s, &md), p, false), cols).mean;
                    b_sum += before;
                    a_sum += after;
                    n += 1.0;
                    if after > before {
                        worse += 1;
                    }
                }
            }
        }
    }
    eprintln!("== closed form density calibration: before {:.2} after {:.2}, worse in {worse} of {n}", b_sum / n, a_sum / n);
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_paper_print() {
    for tone in [Tone::LabStandard, Tone::Linear, Tone::Paper] {
        let p = Params { tone, ..Preset::default_preset().params(&Sliders::default()) };
        let mut all = Vec::new();
        let mut greys = [0.0f64; 6];
        let mut n = 0.0;
        for (f, l, c) in setups() {
            let out = convert(&scan(&f, l, &c, 0.0), p, false);
            for (k, g) in greys.iter_mut().enumerate() {
                *g += spectral::lab_of_srgb(out[18 + k])[0];
            }
            n += 1.0;
            all.push(score(&out));
        }
        let m = all.len() as f64;
        eprintln!(
            "== {tone:?}: hue/chroma {:.2}, neutral {:.2}; grey L* {:?} (chart 95.8 80.6 65.9 51.2 36.1 21.7)",
            all.iter().map(|s| s.mean).sum::<f64>() / m,
            all.iter().map(|s| s.neutral_chroma).fold(0.0, f64::max),
            greys.map(|g| (g / n * 10.0).round() / 10.0)
        );
    }
}

/// [`convert`] with the balance `auto` makes of the measurement.
fn convert_balanced(s: &Scan, p: Params, auto: lightcraft_film::look::AutoBalance) -> Vec<[f64; 3]> {
    let o = MeasureOptions { border: 0.1, ..MeasureOptions::default() };
    let m = measure::measure(&s.px, s.w, s.h, &o).unwrap_or_else(|e| panic!("{e}"));
    let Some(a) = m.analysis(None) else { panic!("no analysis") };
    let p = Params { balance: auto.balance(m.balance, m.balance_mean), ..p };
    let c = Converter::new(&a, &p, Encoding::Linear, None);
    s.centres.iter().map(|i| c.convert(s.px[*i]).map(f64::from)).collect()
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it -- --ignored --nocapture"]
fn report_grey_pixel_balance() {
    use lightcraft_film::look::AutoBalance;
    let chart = spectral::COLOR_CHECKER;
    // Scenes one colour dominates: half the frame a warm wall, a teal sofa or a red cloth, with the
    // six greys of the chart and six of its colours.
    let dominated: Vec<[[u8; 3]; 24]> =
        [[205u8, 170, 110], [20, 110, 120], [170, 40, 50]].iter().map(|d| core::array::from_fn(|i| if i < 12 { *d } else { chart[i] })).collect();
    // Neutral is the near-grey balance; with the median instead it measured chart 5.32, neutral
    // chroma 2.39, one-colour scenes 25.1 mean and 49.8 max.
    for auto in [AutoBalance::Neutral, AutoBalance::Average, AutoBalance::Blend, AutoBalance::Off] {
        let p = Preset::default_preset().params(&Sliders::default());
        let all: Vec<Score> = setups().iter().map(|(f, l, c)| score(&convert_balanced(&scan(f, *l, c, 0.0), p, auto))).collect();
        let n = all.len() as f64;
        let mean = all.iter().map(|s| s.mean).sum::<f64>() / n;
        let neutral = all.iter().map(|s| s.neutral_chroma).sum::<f64>() / n;
        let mut grey = Vec::new();
        for d in &dominated {
            for (f, l, c) in setups() {
                let out = convert_balanced(&scan_of(&f, l, &c, 0.0, d), p, auto);
                grey.push(out[18..24].iter().map(|o| spectral::lab_of_srgb(*o)).map(|lab| lab[1].hypot(lab[2])).fold(0.0, f64::max));
            }
        }
        let gm = grey.iter().sum::<f64>() / grey.len() as f64;
        let gx = grey.iter().cloned().fold(0.0, f64::max);
        eprintln!("{auto:?}: chart hue/chroma {mean:.2}, chart neutral chroma {neutral:.2}; one-colour scenes grey chroma mean {gm:.2} max {gx:.2}");
    }
}
