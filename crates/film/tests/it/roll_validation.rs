//! The measurement against what a camera scan really looks like: light that falls off towards
//! the edges, and rolls whose frames are each dominated by one colour, on the spectral film model.
//! The chart sits small in the middle of each frame; its patches are scored as in
//! [`super::spectral_accuracy`].

use super::spectral_accuracy::{Score, chart_of, colorimetric, score_of};
use lightcraft_film::spectral::{self, Camera, FilmModel, Light, SAMPLES, Spectrum};
use lightcraft_film::{Converter, Encoding, MeasureOptions, Measurement, Params, Preset, Sliders, measure, roll};

const W: usize = 200;
const H: usize = 140;
/// Unexposed film around the picture (the rebate).
const REBATE: usize = 12;
const CELL: usize = 8;
const GAP: usize = 2;

struct Frame {
    px: Vec<[f32; 3]>,
    centres: Vec<usize>,
}

/// A frame of the chart on a `background` colour, exposed `stops` from normal, with the light
/// falling off by `falloff` from the centre to the corners.
fn frame(film: &FilmModel, light: Light, cam: &Camera, stops: f64, background: [u8; 3], falloff: f64) -> Frame {
    let scene = spectral::planck(5500.0);
    let patches = chart_of(&scene, &spectral::COLOR_CHECKER);
    let bg = spectral::Reflectance::fit(spectral::srgb8_linear(background), &scene).map(|r| r.spectrum()).unwrap_or([0.18; SAMPLES]);
    let back = light.spectrum();
    let read = |t: &Spectrum| cam.scan(&back, t).map(|v| v.clamp(0.0, 1.0));
    let base = read(&film.unexposed());
    let card = read(&film.negative(&bg, &scene, stops));
    let neg: Vec<[f64; 3]> = patches.iter().map(|r| read(&film.negative(r, &scene, stops))).collect();
    let (cw, ch) = (6 * CELL + 5 * GAP, 4 * CELL + 3 * GAP);
    let (cx, cy) = ((W - cw) / 2, (H - ch) / 2);
    let mut px = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let rebate = x < REBATE || y < REBATE || x >= W - REBATE || y >= H - REBATE;
            let (fx, fy) = (x.wrapping_sub(cx), y.wrapping_sub(cy));
            let patch =
                (fx < cw && fy < ch && fx % (CELL + GAP) < CELL && fy % (CELL + GAP) < CELL).then(|| (fy / (CELL + GAP)) * 6 + fx / (CELL + GAP));
            let v = match (rebate, patch) {
                (true, _) => base,
                (false, Some(k)) => neg[k],
                (false, None) => card,
            };
            let (dx, dy) = ((x as f64 - W as f64 / 2.0) / (W as f64 / 2.0), (y as f64 - H as f64 / 2.0) / (H as f64 / 2.0));
            let light = 1.0 - falloff * (dx * dx + dy * dy) / 2.0;
            px.push(v.map(|c| (c * light) as f32));
        }
    }
    let centres = (0..24).map(|k| (cy + (k / 6) * (CELL + GAP) + CELL / 2) * W + cx + (k % 6) * (CELL + GAP) + CELL / 2).collect();
    Frame { px, centres }
}

fn options(base_from_border: bool) -> MeasureOptions {
    MeasureOptions { border: 0.1, base_from_border, ..MeasureOptions::default() }
}

fn convert(f: &Frame, m: &Measurement, p: Params) -> Vec<[f64; 3]> {
    let Some(a) = m.analysis(None) else { panic!("no analysis") };
    let c = Converter::new(&a, &Params { balance: m.balance, ..p }, Encoding::Linear, None);
    f.centres.iter().map(|i| c.convert(f.px[*i]).map(f64::from)).collect()
}

fn summary(label: &str, all: &[Score]) -> (f64, f64) {
    let n = all.len() as f64;
    let mean = all.iter().map(|s| s.mean).sum::<f64>() / n;
    let neutral = all.iter().map(|s| s.neutral_chroma).sum::<f64>() / n;
    eprintln!("{label}: mean hue/chroma ΔE2000 {mean:.2}, mean neutral chroma {neutral:.2}");
    (mean, neutral)
}

const SETUPS: [(usize, Light, usize); 4] = [(0, Light::HighCriLed, 0), (1, Light::Halogen, 1), (2, Light::RgbLed, 2), (3, Light::Daylight, 0)];

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it roll_validation -- --ignored --nocapture"]
fn report_border_base_under_light_falloff() {
    let films = FilmModel::variants();
    let cams = Camera::variants();
    for falloff in [0.0, 0.05, 0.10] {
        for border in [false, true] {
            let mut all = Vec::new();
            let mut found = 0;
            for (fi, light, ci) in SETUPS {
                let f = frame(&films[fi], light, &cams[ci], 0.0, [122, 122, 121], falloff);
                let m = measure::measure(&f.px, W, H, &options(border)).unwrap_or_else(|e| panic!("{e}"));
                found += usize::from(m.base_from_border);
                if fi == 0 {
                    eprintln!("  base {:?} black {:?} (rebate {:?})", m.base, m.black, f.px[0]);
                }
                all.push(score_of(&convert(&f, &m, Preset::default_preset().params(&Sliders::default())), &spectral::COLOR_CHECKER));
            }
            summary(&format!("falloff {falloff:.2} base from border {border} (found in {found} of 4)"), &all);
        }
    }
}

/// A roll: the chart on grey, on foliage, on sky and on brick, at different exposures.
fn roll_frames(fi: usize, light: Light, ci: usize, falloff: f64) -> Vec<Frame> {
    let (film, cam) = (&FilmModel::variants()[fi], &Camera::variants()[ci]);
    [([122, 122, 121], 0.0), ([70, 110, 50], -0.7), ([95, 140, 200], 0.5), ([170, 85, 60], 0.0), ([200, 170, 120], 1.0)]
        .iter()
        .map(|(bg, stops)| frame(film, light, cam, *stops, *bg, falloff))
        .collect()
}

#[test]
#[ignore = "research report, prints numbers: cargo test -p lightcraft-film --test it roll_validation -- --ignored --nocapture"]
fn report_roll_processes() {
    for falloff in [0.0, 0.05] {
        for process in [roll::Process::Frame, roll::Process::Adaptive, roll::Process::Fixed] {
            let mut all = Vec::new();
            for (fi, light, ci) in SETUPS {
                let frames = roll_frames(fi, light, ci, falloff);
                let samples: Vec<_> = frames.iter().map(|f| measure::sample(&f.px, W, H, &options(true)).unwrap_or_else(|e| panic!("{e}"))).collect();
                let ms = roll::measure_roll(&samples, process, &options(true)).unwrap_or_else(|e| panic!("{e}"));
                for (f, m) in frames.iter().zip(&ms) {
                    all.push(score_of(&convert(f, m, colorimetric()), &spectral::COLOR_CHECKER));
                }
            }
            summary(&format!("falloff {falloff:.2} {process:?}"), &all);
        }
    }
}
