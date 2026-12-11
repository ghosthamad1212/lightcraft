//! How accurate is the one-click conversion? A synthetic negative of the 24 ColorChecker patches
//! (their published sRGB values, as in Wikipedia and the usual reference tables) goes through the
//! automatic measurement and conversion, and the positive is compared patch by patch with the patches
//! in CIEDE2000.
//!
//! What this proves: the colour of the positive (hue and chroma) follows the scene through the film
//! model, the mask removal and the automatic balance, to the tolerances below, and neutrals stay
//! neutral and in order. What it does not: the negative is synthesised from the same straight-line
//! film model the converter inverts, so it cannot reveal a mistake in that model, and it says nothing
//! about a real stock, scanner or light. The tone curve is a deliberate film rendition, so lightness
//! is checked for order, not matched.

use super::*;
use lightcraft_film::film;

/// ColorChecker Classic, sRGB 8-bit, patches 1 to 24 in the chart's order.
const PATCHES: [[u8; 3]; 24] = [
    [115, 82, 68],
    [194, 150, 130],
    [98, 122, 157],
    [87, 108, 67],
    [133, 128, 177],
    [103, 189, 170],
    [214, 126, 44],
    [80, 91, 166],
    [193, 90, 99],
    [94, 60, 108],
    [157, 188, 64],
    [224, 163, 46],
    [56, 61, 150],
    [70, 148, 73],
    [175, 54, 60],
    [231, 199, 31],
    [187, 86, 149],
    [8, 133, 161],
    [243, 243, 242],
    [200, 200, 200],
    [160, 160, 160],
    [122, 122, 121],
    [85, 85, 85],
    [52, 52, 52],
];
/// The film base of the synthetic negative: an orange mask, linear sRGB.
const BASE: [f32; 3] = [0.62, 0.36, 0.17];

fn lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
/// CIE Lab (D65) of a linear sRGB colour.
fn lab(c: [f32; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(f64::from);
    let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;
    let f = |t: f64| if t > 216.0 / 24389.0 { t.cbrt() } else { (24389.0 / 27.0 * t + 16.0) / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIEDE2000 (Sharma, Wu and Dalal's formulation, kL = kC = kH = 1).
fn de2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (l1, a1, b1, l2, a2, b2) = (a[0], a[1], a[2], b[0], b[1], b[2]);
    let (c1, c2) = (a1.hypot(b1), a2.hypot(b2));
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (ap1, ap2) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (cp1, cp2) = (ap1.hypot(b1), ap2.hypot(b2));
    let hue = |b: f64, a: f64| if b == 0.0 && a == 0.0 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    let (hp1, hp2) = (hue(b1, ap1), hue(b2, ap2));
    let dl = l2 - l1;
    let dc = cp2 - cp1;
    let dh_deg = if cp1 * cp2 == 0.0 {
        0.0
    } else if (hp2 - hp1).abs() <= 180.0 {
        hp2 - hp1
    } else if hp2 - hp1 > 180.0 {
        hp2 - hp1 - 360.0
    } else {
        hp2 - hp1 + 360.0
    };
    let dh = 2.0 * (cp1 * cp2).sqrt() * (dh_deg.to_radians() / 2.0).sin();
    let lm = (l1 + l2) / 2.0;
    let cpm = (cp1 + cp2) / 2.0;
    let hm = if cp1 * cp2 == 0.0 {
        hp1 + hp2
    } else if (hp1 - hp2).abs() <= 180.0 {
        (hp1 + hp2) / 2.0
    } else if hp1 + hp2 < 360.0 {
        (hp1 + hp2 + 360.0) / 2.0
    } else {
        (hp1 + hp2 - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hm - 30.0).to_radians().cos() + 0.24 * (2.0 * hm).to_radians().cos() + 0.32 * (3.0 * hm + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hm - 63.0).to_radians().cos();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cpm;
    let sh = 1.0 + 0.015 * cpm * t;
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cpm.powi(7) / (cpm.powi(7) + 25f64.powi(7))).sqrt();
    let rt = -rc * (2.0 * dtheta).to_radians().sin();
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dh / sh).powi(2) + rt * (dc / sc) * (dh / sh)).sqrt()
}

#[test]
fn the_colour_difference_matches_published_ciede2000_values() {
    // Rows from Sharma, Wu and Dalal (2005), table 1 (pairs 1, 2, 7, 17).
    for (a, b, want) in [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
        ([50.0, 2.5, 0.0], [50.0, 0.0, -2.5], 4.3065),
        ([60.2574, -34.0099, 36.2677], [60.4626, -34.1751, 39.4387], 1.2644),
    ] {
        let got = de2000(a, b);
        assert!((got - want).abs() < 1e-3, "{a:?} {b:?}: {got} vs {want}");
    }
}

/// The converted positive of the 24 patches, as linear sRGB, and the scene's own.
fn convert() -> Vec<([f32; 3], [f32; 3])> {
    convert_through(lightcraft_film::Light::None, "")
}

/// [`convert`] of a negative digitised through `scanned` (its crosstalk mixed into the dye
/// densities), converted with the settings' `light` correction.
fn convert_through(scanned: lightcraft_film::Light, light: &str) -> Vec<([f32; 3], [f32; 3])> {
    let mix = lightcraft_film::Unmix::mix(scanned, 1.0, BASE);
    let (cols, rows, cell, gap, margin) = (6usize, 4usize, 24usize, 8usize, 20usize);
    let (w, h) = (margin * 2 + cols * cell + (cols - 1) * gap, margin * 2 + rows * cell + (rows - 1) * gap);
    let (into, back) = (to_srgb().to_f32(), to_rec2020().to_f32());
    // scene exposure of a patch: reflectance relative to the darkest patch, so the black patch sits
    // at the film base's first stop
    let scene = |srgb: [u8; 3]| srgb.map(|v| lin(f32::from(v) / 255.0));
    let e_of = |l: f32| (l / lin(52.0 / 255.0)).max(1.0);
    let negative = |e: [f32; 3]| mix.apply([0, 1, 2].map(|ch| film::transmittance(e[ch], BASE[ch])));
    let mut img = Rgb32f::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let inside = (margin..w - margin).contains(&x) && (margin..h - margin).contains(&y);
            let (fx, fy) = (x.wrapping_sub(margin), y.wrapping_sub(margin));
            let patch = (inside && fx % (cell + gap) < cell && fy % (cell + gap) < cell).then(|| (fy / (cell + gap)) * cols + fx / (cell + gap));
            let t = match (inside, patch) {
                (false, _) => BASE,
                // the gaps: mid grey card
                (true, None) => negative([e_of(0.18); 3]),
                (true, Some(k)) => negative(scene(PATCHES[k]).map(e_of)),
            };
            img.data[y * w + x] = back.map(|r| r[0] * t[0] + r[1] * t[1] + r[2] * t[2]);
        }
    }
    let mut s = DevelopSettings::default();
    s.negative.enabled = true;
    s.negative.light = light.into();
    s.negative.border = 10.0;
    s.negative.measured = Some(measure_with(&img, &measure_options(&s.negative)).unwrap());
    apply(&mut img, &s);
    (0..24)
        .map(|k| {
            let (cx, cy) = (margin + (k % cols) * (cell + gap) + cell / 2, margin + (k / cols) * (cell + gap) + cell / 2);
            let p = img.data[cy * w + cx];
            (into.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2]), scene(PATCHES[k]))
        })
        .collect()
}

/// ΔE2000 of two colours with the same lightness: hue and chroma accuracy alone.
fn chroma_error(out: [f32; 3], want: [f32; 3]) -> f64 {
    let (a, mut b) = (lab(out), lab(want));
    b[0] = a[0];
    de2000(a, b)
}

#[test]
fn the_one_click_conversion_keeps_the_colours_of_a_colour_checker() {
    let patches = convert();
    let errors: Vec<f64> = patches.iter().map(|(o, w)| chroma_error(*o, *w)).collect();
    let mean = errors.iter().sum::<f64>() / 24.0;
    let worst = errors.iter().cloned().fold(0.0, f64::max);
    eprintln!("ColorChecker hue/chroma ΔE2000: mean {mean:.2}, worst {worst:.2}; per patch {errors:.1?}");
    assert!(mean < 6.0, "mean hue/chroma error {mean:.2}");
    assert!(worst < 12.0, "worst patch {worst:.2}");
}

#[test]
fn neutrals_stay_neutral_and_in_order() {
    let patches = convert();
    let mut last = f64::MAX;
    for (k, (out, _)) in patches[18..].iter().enumerate() {
        let l = lab(*out);
        let chroma = l[1].hypot(l[2]);
        eprintln!("neutral {}: L {:.1} chroma {chroma:.1}", k + 19, l[0]);
        assert!(chroma < 2.0, "neutral patch {} has chroma {chroma:.1}", k + 19);
        assert!(l[0] < last, "lightness falls from the white patch to the black one");
        last = l[0];
    }
}

/// Mean and worst ΔE2000 between two conversions of the same patches.
fn between(a: &[([f32; 3], [f32; 3])], b: &[([f32; 3], [f32; 3])]) -> (f64, f64) {
    let errors: Vec<f64> = a.iter().zip(b).map(|(x, y)| de2000(lab(x.0), lab(y.0))).collect();
    (errors.iter().sum::<f64>() / errors.len() as f64, errors.iter().cloned().fold(0.0, f64::max))
}

#[test]
fn the_crosstalk_correction_makes_a_white_light_scan_convert_like_a_clean_one() {
    use lightcraft_film::Light;
    let clean = convert();
    let mixed = between(&convert_through(Light::White, ""), &clean);
    let corrected = between(&convert_through(Light::White, "white"), &clean);
    let scanner = between(&convert_through(Light::Scanner, "scanner"), &clean);
    eprintln!(
        "ΔE2000 from a clean scan's conversion (mean, worst): white light uncorrected {mixed:.2?}, corrected {corrected:.2?}; scanner corrected {scanner:.2?}"
    );
    assert!(mixed.0 > 1.5, "the overlap shows: {mixed:?}");
    assert!(corrected.0 < mixed.0 * 0.1 && corrected.1 < 1.0, "the correction takes it out: {corrected:?} vs {mixed:?}");
    assert!(scanner.1 < 1.0, "{scanner:?}");
}
