//! Rolls: frames each dominated by one colour, on a film whose layers differ in speed (so the
//! profile alone does not balance it). One frame's own measurement mistakes its dominant
//! colour for a cast; the roll's pooled grey line does not.

use lightcraft_film_color::analysis::{FrameStats, MeasureOptions, RollAnalysis, frame_settings};
use lightcraft_film_color::metrics::{chroma, lab_of_working};
use lightcraft_film_color::{Compiled, Front, ScanSource, Settings};

use crate::synth::Film;

const SPEED: [f32; 3] = [0.12, 0.0, -0.1];
const W: usize = 60;
const H: usize = 40;

fn scan(film: &Film, e: [f32; 3], stops: f32) -> [f32; 3] {
    film.scan(core::array::from_fn(|c| (e[c] * 2f32.powf(stops) / 0.18).max(1e-9).log10() + 1.0 + SPEED[c]))
}

/// 85 % one colour with texture, 15 % greys from 2 stops under to 2 over.
fn frame(film: &Film, colour: [f32; 3], stops: f32) -> Vec<[f32; 3]> {
    (0..W * H)
        .map(|i| {
            let t = ((i * 7919) % 101) as f32 / 100.0;
            if i % 20 < 3 { scan(film, [0.18 * 2f32.powf(4.0 * t - 2.0); 3], stops) } else { scan(film, colour.map(|v| v * (0.6 + 0.8 * t)), stops) }
        })
        .collect()
}

fn grey_chroma(c: &Compiled, film: &Film, stops: f32) -> f64 {
    let v: Vec<f64> = (-4..=4).map(|s| chroma(lab_of_working(c.apply(scan(film, [0.18 * 2f32.powf(s as f32 * 0.5); 3], stops))))).collect();
    v.iter().sum::<f64>() / v.len() as f64
}

const SCENES: [[f32; 3]; 5] = [[0.06, 0.12, 0.03], [0.12, 0.2, 0.45], [0.35, 0.12, 0.07], [0.45, 0.36, 0.22], [0.18, 0.18, 0.18]];

#[test]
fn a_roll_balance_keeps_greys_grey_where_single_frames_drift() {
    let film = Film { toe: 0.0, ..Film::orange() };
    let profile = film.profile();
    let o = MeasureOptions { border: 0.0, cast_keep: 0.0, ..MeasureOptions::default() };
    let front = Front::new(&profile, ScanSource::Camera, film.base);
    let stats: Vec<FrameStats> = SCENES.iter().map(|c| FrameStats::measure(&front, &frame(&film, *c, 0.0), W, H, &o).unwrap()).collect();
    let roll = RollAnalysis::new(film.base, &stats, &o).unwrap();
    let mut single = Vec::new();
    let mut rolled = Vec::new();
    for (i, st) in stats.iter().enumerate() {
        single.push(grey_chroma(&Compiled::new(&profile, &frame_settings(film.base, st, &o, &Settings::default())), &film, 0.0));
        rolled.push(grey_chroma(&Compiled::new(&profile, &roll.settings_for(i, &Settings::default())), &film, 0.0));
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    eprintln!("grey chroma per frame: single {single:.2?}, roll {rolled:.2?}");
    assert!(mean(&rolled) < 0.5 * mean(&single), "roll {} vs single {}", mean(&rolled), mean(&single));
    assert!(rolled.iter().all(|c| *c < 2.0), "{rolled:?}");
}

#[test]
fn a_dark_frame_on_a_roll_is_brightened_only_part_of_the_way() {
    let film = Film { toe: 0.0, ..Film::orange() };
    let profile = film.profile();
    let o = MeasureOptions { border: 0.0, ..MeasureOptions::default() };
    let front = Front::new(&profile, ScanSource::Camera, film.base);
    let mut frames: Vec<FrameStats> = SCENES.iter().map(|c| FrameStats::measure(&front, &frame(&film, *c, 0.0), W, H, &o).unwrap()).collect();
    frames.push(FrameStats::measure(&front, &frame(&film, SCENES[4], -3.0), W, H, &o).unwrap());
    let roll = RollAnalysis::new(film.base, &frames, &o).unwrap();
    let grey_out = |s: &Settings| Compiled::new(&profile, s).apply(scan(&film, [0.18; 3], -3.0))[1];
    let partial = grey_out(&roll.settings_for(5, &Settings::default()));
    let none = grey_out(&roll.settings_for(4, &Settings::default()));
    let full = grey_out(&frame_settings(film.base, &frames[5], &o, &Settings::default()));
    assert!(none < partial && partial < full, "uncorrected {none}, roll {partial}, per frame {full}");
}
