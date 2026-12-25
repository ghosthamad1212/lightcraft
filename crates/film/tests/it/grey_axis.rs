//! The opt-in grey-axis balance ([`MeasureOptions::grey_axis`]), on synthetic negatives.

use lightcraft_film::{Converter, Encoding, MeasureOptions, Measurement, Params, RANGE_STOPS, Tone, film, measure::measure, measure::sample, roll};

const BASE: [f32; 3] = [0.6, 0.35, 0.15];
const GAMMA: [f32; 3] = [0.45, 0.6, 0.8];
const W: usize = 120;
const H: usize = 80;

/// A ramp negative with `tinted` rows in every ten of a sandy colour, the rest grey.
fn frame(shift: f32, tinted: usize) -> Vec<[f32; 3]> {
    (0..W * H)
        .map(|i| {
            let e = libm::exp2f(shift + (i % W) as f32 / (W - 1) as f32 * 5.0);
            let r = if (i / W) % 10 < tinted { [1.0, 0.8, 0.65] } else { [1.0; 3] };
            [0, 1, 2].map(|c| film::transmittance_at(e * r[c], BASE[c], GAMMA[c]))
        })
        .collect()
}

/// How far from grey a mid-tone grey of the scene converts.
fn cast(m: &Measurement) -> f32 {
    let p = Params { tone: Tone::Linear, balance: m.balance, ..Params::default() };
    let c = Converter::new(&m.analysis(None).expect("a range"), &p, Encoding::Linear, None);
    let e = libm::exp2f(RANGE_STOPS * 0.5);
    let out = Encoding::Srgb.encode3(c.convert([0, 1, 2].map(|c| film::transmittance_at(e, BASE[c], GAMMA[c]))));
    (out[0] - out[1]).abs().max((out[2] - out[1]).abs())
}

fn options() -> MeasureOptions {
    MeasureOptions { border: 0.0, grey_axis: true, ..MeasureOptions::default() }
}

#[test]
fn a_roll_lends_its_balance_to_a_one_colour_frame() {
    let o = options();
    let frames = [frame(0.0, 0), frame(1.0, 2), frame(0.5, 1), frame(0.5, 9)];
    let samples: Vec<_> = frames.iter().map(|f| sample(f, W, H, &o).expect("samples")).collect();
    let alone = cast(&measure(&frames[3], W, H, &o).expect("measures"));
    let together = cast(&roll::measure_roll(&samples, roll::Process::Adaptive, &o).expect("measures")[3]);
    assert!(together < alone * 0.5, "roll {together} vs alone {alone}");
}

#[test]
fn a_grey_frame_comes_out_grey() {
    let m = measure(&frame(0.0, 0), W, H, &options()).expect("measures");
    assert_eq!(m.balance, [1.0; 3], "the axis was found, so no mid-tone balance");
    assert!(cast(&m) < 0.02, "{}", cast(&m));
}
