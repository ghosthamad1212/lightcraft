//! What a person sees of the per-frame automatic conversion, on synthetic negatives.

use lightcraft_film::{Converter, Encoding, MeasureOptions, Measurement, Params, Tone, film, measure::measure, measure::sample, roll};

const BASE: [f32; 3] = [0.6, 0.35, 0.15];
const W: usize = 240;
const H: usize = 160;

/// A scene of grey tones, `stops` above the darkest one, as a negative scanned with `cast` on it.
fn negative(scene: &[f32], cast: [f32; 3]) -> Vec<[f32; 3]> {
    let gamma = [0.55, 0.6, 0.68];
    scene.iter().map(|s| [0, 1, 2].map(|c| (film::transmittance_at(libm::exp2f(*s), BASE[c], gamma[c]) * cast[c]).min(1.0))).collect()
}

/// A left to right ramp of scene tones from `from` to `to` stops.
fn ramp(from: f32, to: f32) -> Vec<f32> {
    (0..W * H).map(|i| from + (to - from) * (i % W) as f32 / (W - 1) as f32).collect()
}

/// `scene` with a small patch (0.2 % of the picture) holding the two tones `a` and `b`.
fn with_patch(mut scene: Vec<f32>, a: f32, b: f32) -> Vec<f32> {
    for y in 70..78 {
        for x in 100..110 {
            scene[y * W + x] = if x < 105 { a } else { b };
        }
    }
    scene
}

fn options() -> MeasureOptions {
    MeasureOptions { border: 0.0, ..MeasureOptions::default() }
}

fn converter(m: &Measurement) -> Converter {
    let f = m.frame.expect("a frame with a range is fitted");
    let a = lightcraft_film::Analysis::from_scan_values(f.black, f.black, f.white, Encoding::Linear).expect("a range");
    let p = Params { tone: Tone::PerFrame, balance: f.balance, frame: Some(f.knots), ..Params::default() };
    Converter::new(&a, &p, Encoding::Linear, None)
}

/// The positive of `neg` as displayed (sRGB-encoded), converted on its own measurement.
fn show(neg: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let m = measure(neg, W, H, &options()).expect("measures");
    let c = converter(&m);
    neg.iter().map(|p| Encoding::Srgb.encode3(c.convert(*p))).collect()
}

fn luma(p: &[f32; 3]) -> f32 {
    (p[0] + p[1] + p[2]) / 3.0
}

fn median(img: &[[f32; 3]]) -> f32 {
    let mut v: Vec<f32> = img.iter().map(luma).collect();
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

fn at(img: &[[f32; 3]], x: usize, y: usize) -> f32 {
    luma(&img[y * W + x])
}

#[test]
fn a_flat_scan_is_not_flattened_by_a_wider_frame_on_the_roll() {
    let narrow = negative(&ramp(1.0, 4.0), [1.0; 3]);
    let wide = negative(&ramp(0.0, 8.0), [1.0; 3]);
    let o = options();
    let frames = [sample(&narrow, W, H, &o).unwrap(), sample(&wide, W, H, &o).unwrap()];
    let rolled = roll::measure_roll(&frames, roll::Process::Adaptive, &o).unwrap();
    // (all but how light the roll makes it come out)
    let mut own = rolled[0].frame.expect("fits");
    own.knots.lift = 0.0;
    assert_eq!(Some(own), measure(&narrow, W, H, &o).unwrap().frame);
    let out = show(&narrow);
    assert!(at(&out, 0, 0) < 0.12 && at(&out, W - 1, 0) > 0.85, "{} {}", at(&out, 0, 0), at(&out, W - 1, 0));
}

#[test]
fn small_bright_and_dark_areas_keep_detail() {
    for (a, b) in [(7.0, 8.0), (0.0, 0.8)] {
        let out = show(&negative(&with_patch(ramp(2.0, 6.0), a, b), [1.0; 3]));
        let (one, two) = (at(&out, 102, 74), at(&out, 107, 74));
        assert!(two - one > 0.01, "the patch's two tones stay apart: {one} {two}");
        assert!(one > 0.001 && two < 0.999, "and neither clips: {one} {two}");
    }
}

#[test]
fn thin_and_dense_negatives_come_out_alike_and_dark_scenes_stay_darker() {
    let thin = median(&show(&negative(&ramp(0.3, 3.3), [1.0; 3])));
    let dense = median(&show(&negative(&ramp(4.0, 7.0), [1.0; 3])));
    assert!((thin - dense).abs() < 0.05 && (0.3..0.65).contains(&thin), "{thin} {dense}");
    // most of the picture in the lowest, or the highest, quarter of its range
    let mostly = |often: f32, seldom: f32| -> Vec<f32> {
        (0..W * H)
            .map(|i| {
                let t = (i % W) as f32 / (W - 1) as f32;
                if i / W < 130 { often + t } else { seldom + t }
            })
            .collect()
    };
    let dark = median(&show(&negative(&mostly(1.0, 5.0), [1.0; 3])));
    let light = median(&show(&negative(&mostly(5.0, 1.0), [1.0; 3])));
    assert!(light - dark > 0.1 && dark > 0.1 && light < 0.85, "{dark} {light}");
}

#[test]
fn a_cast_is_removed_frame_by_frame() {
    for cast in [[1.0, 1.0, 1.0], [0.7, 1.0, 1.0], [1.0, 0.8, 0.55]] {
        let out = show(&negative(&ramp(1.0, 6.0), cast));
        for x in [20, 60, 120, 180, 220] {
            let p = out[80 * W + x];
            let spread = p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
            assert!(spread < 0.04, "cast {cast:?} at {x}: {p:?}");
        }
    }
}

#[test]
fn greys_rise_smoothly_and_the_result_repeats() {
    let neg = negative(&ramp(0.0, 7.0), [0.8, 1.0, 0.9]);
    let out = show(&neg);
    assert_eq!(out, show(&neg));
    let row: Vec<f32> = (0..W).map(|x| at(&out, x, 0)).collect();
    assert!(row.windows(2).all(|w| w[1] >= w[0] - 1e-4), "monotone");
    let steps: Vec<f32> = row.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < 0.004), "no kinks");
}

#[test]
fn the_sliders_still_move_the_automatic_result() {
    let neg = negative(&ramp(1.0, 6.0), [1.0; 3]);
    let m = measure(&neg, W, H, &options()).unwrap();
    let f = m.frame.unwrap();
    let a = lightcraft_film::Analysis::from_scan_values(f.black, f.black, f.white, Encoding::Linear).unwrap();
    let base = Params { tone: Tone::PerFrame, balance: f.balance, frame: Some(f.knots), ..Params::default() };
    let mid = neg[80 * W + 120];
    let with = |p: Params| Converter::new(&a, &p, Encoding::Linear, None).convert(mid);
    let was = with(base);
    for p in [Params { exposure: 1.0, ..base }, Params { brightness: 25.0, ..base }] {
        assert!(luma(&with(p)) > luma(&was));
    }
    let warm = with(Params { temp: 30.0, ..base });
    assert!(warm[0] / warm[2] > was[0] / was[2]);
}

/// Luma of `neg`'s positive, sorted, converted with what the roll measured for its frame `m`.
fn tones(neg: &[[f32; 3]], m: &Measurement) -> Vec<f32> {
    let c = converter(m);
    let mut v: Vec<f32> = neg.iter().map(|p| luma(&Encoding::Srgb.encode3(c.convert(*p)))).collect();
    v.sort_by(f32::total_cmp);
    v
}

/// The darkest hundredth and the median of the last of `frames` on a roll, in which only the
/// frames with a `ring_base` show their film border.
fn shadows_on_a_roll(frames: &[(&[[f32; 3]], bool)], picture: &[[f32; 3]]) -> (f32, f32) {
    let samples: Vec<_> = frames
        .iter()
        .map(|(neg, border)| {
            let mut s = sample(neg, W, H, &options()).unwrap();
            s.ring_base = border.then_some(BASE);
            s
        })
        .collect();
    let rolled = roll::measure_roll(&samples, roll::Process::Adaptive, &options()).unwrap();
    let v = tones(picture, rolled.last().unwrap());
    (v[v.len() / 100], v[v.len() / 2])
}

#[test]
fn a_brighter_scan_without_a_border_keeps_its_shadows() {
    let usual = negative(&ramp(0.1, 5.0), [1.0; 3]);
    let brighter: Vec<[f32; 3]> = usual.iter().map(|p| p.map(|v| v * 1.5)).collect();
    let same = shadows_on_a_roll(&[(&usual, true), (&usual, true), (&usual, false)], &usual);
    let bright = shadows_on_a_roll(&[(&usual, true), (&usual, true), (&brighter, false)], &brighter);
    assert!(bright.0 > 0.005 && (bright.0 - same.0).abs() < 0.04 && (bright.1 - same.1).abs() < 0.04, "{same:?} {bright:?}");
}

#[test]
fn bare_light_without_a_border_does_not_lift_the_blacks() {
    let usual = negative(&ramp(0.1, 1.5), [1.0; 3]);
    // sprocket holes over a twentieth of the frame, clipped and not
    for light in [1.0, 0.9] {
        let mut holes = usual.clone();
        holes[..W * 8].fill([light; 3]);
        let dark = shadows_on_a_roll(&[(&usual, true), (&usual, true), (&holes, false)], &usual).0;
        assert!(dark < 0.12, "light {light}: {dark}");
    }
}

#[test]
fn a_night_frame_prints_darker_converted_with_its_roll_than_alone() {
    // three daylight frames and one shot at night: the same kind of scene some stops down
    let shot = |from: f32, to: f32| sample(&negative(&ramp(from, to), [1.0; 3]), W, H, &options()).expect("samples");
    let frames = [shot(3.0, 10.0), shot(3.5, 10.5), shot(3.2, 10.2), shot(0.0, 6.0)];
    let night = negative(&ramp(0.0, 6.0), [1.0; 3]);
    let shown = |process| {
        let m = roll::measure_roll(&frames, process, &options()).expect("measures");
        let c = converter(&m[3]);
        median(&night.iter().map(|p| Encoding::Srgb.encode3(c.convert(*p))).collect::<Vec<_>>())
    };
    let (alone, with_roll) = (shown(roll::Process::Frame), shown(roll::Process::Adaptive));
    assert!(with_roll < alone - 0.01, "night frame: {with_roll} with its roll, {alone} alone");
}
