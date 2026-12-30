//! Convert Negative on the device (`wgsl/film.wgsl`) against the CPU conversion, rendered through
//! the whole pipeline and compared in 8-bit sRGB with the bounds of [`super::equivalence`].

use std::sync::Arc;

use lightcraft_develop::{DevelopSettings, Negative};
use lightcraft_pipeline::{RenderRequest, SourceInfo, negative, render};
use lightcraft_raster::Rgb32f;

use super::equivalence::{MAX_LSB, MEAN_LSB, diff, gpu, scene};

/// A colour negative of a demo scene: straight-line film behind an orange mask, with a strip of
/// clear film round it.
fn scan(i: usize, w: usize, h: usize, stops: f32) -> Arc<Rgb32f> {
    let positive = scene(i, w, h);
    let base = [0.55f32, 0.30, 0.16];
    let gamma = [0.6f32, 0.65, 0.7];
    let mut out = Rgb32f::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let border = x < w / 20 || x >= w - w / 20 || y < h / 20 || y >= h - h / 20;
            let v = positive.data[y * w + x];
            out.data[y * w + x] =
                if border { base } else { [0, 1, 2].map(|c| base[c] * (1.0 + v[c].clamp(0.0, 1.5) * (2f32.powf(stops) - 1.0)).powf(-gamma[c])) };
        }
    }
    Arc::new(out)
}

type Edit = fn(&mut Negative);

/// A key with more density in the red layer than the light of the scene gives it.
fn warm_light(n: &mut Negative) {
    n.measured.iter_mut().for_each(|m| m.key.iter_mut().for_each(|k| k[0] *= 0.8));
}

const CASES: &[(&str, Edit)] = &[
    ("standard paper", |_| {}),
    ("portra 400", |n| n.preset = "Portra 400".into()),
    ("portra 800", |n| n.preset = "Portra 800".into()),
    ("cinestill", |n| n.preset = "CineStill 800".into()),
    ("monochrome", |n| n.preset = "Monochrome".into()),
    ("tri-x", |n| n.preset = "Tri X 400".into()),
    ("paper sliders", |n| {
        (n.exposure, n.brightness, n.contrast, n.temp, n.tint, n.saturation, n.push) = (0.6, 12.0, 20.0, 9.0, -6.0, 14.0, 1.0);
    }),
    ("paper advanced", |n| {
        n.advanced = true;
        n.paper = "lustre".into();
        (n.highlights, n.shadows, n.whites, n.blacks, n.fade, n.glow) = (15.0, -20.0, 10.0, -12.0, 20.0, -15.0);
        (n.soft_highs, n.soft_lows) = (30.0, 40.0);
        (n.mids_red, n.lows_blue, n.highs_green) = (12.0, 20.0, -15.0);
    }),
    ("lab warm look", |n| {
        n.advanced = true;
        (n.tone, n.look) = ("lab_standard".into(), "lab_warm".into());
        n.whites = 20.0;
    }),
    ("linear", |n| {
        n.advanced = true;
        n.tone = "linear".into();
    }),
    ("per frame", |n| {
        n.advanced = true;
        n.tone = "per_frame".into();
    }),
    ("picked grey", |n| {
        n.advanced = true;
        n.gray = Some([0.2, 0.09, 0.04]);
        // (with a second print to balance on it)
        n.measured.iter_mut().for_each(|m| m.ends = Some([[0.5, 0.25, 0.12], [0.02, 0.008, 0.003]]));
    }),
    ("two greys", |n| {
        n.advanced = true;
        n.gray = Some([0.3, 0.14, 0.06]);
        n.gray2 = Some([0.09, 0.035, 0.014]);
    }),
    ("print alone", |n| n.measured.iter_mut().for_each(|m| m.mixed = false)),
    ("warm light", warm_light),
    ("per frame, warm light", |n| {
        warm_light(n);
        n.advanced = true;
        n.tone = "per_frame".into();
    }),
    ("deblur", |n| (n.deblur, n.deblur_radius) = (60.0, 1.5)),
];

#[test]
fn convert_negative_on_the_device_matches_the_cpu() {
    if !gpu() {
        return;
    }
    let (w, h) = (480, 320);
    let info = SourceInfo::default();
    let req = RenderRequest::fit(w, h);
    let mut worst = (0.0f64, 0u8);
    let mut failed = Vec::new();
    for (i, stops) in [(1, 6.0), (2, 3.5)] {
        let src = scan(i, w, h, stops);
        let measured = negative::measure(&src, 0.15).expect("measures");
        for (name, edit) in CASES {
            let mut s = DevelopSettings::default();
            s.negative.enabled = true;
            s.negative.measured = Some(measured);
            edit(&mut s.negative);
            let cpu = render(&src, &info, &s, &req).image;
            let device = lightcraft_gpu::try_render(&src, &info, &s, &req, None).expect("GPU render without CPU fallback").image;
            let (mean, max, over) = diff(&cpu, &device);
            eprintln!("scene {i} {name:<18} mean {mean:.4}  max {max}  >1: {:.4}%", over * 100.0);
            worst = (worst.0.max(mean), worst.1.max(max));
            if mean >= MEAN_LSB || max > MAX_LSB {
                failed.push(format!("scene {i} {name}: mean {mean:.4}, max {max}"));
            }
        }
    }
    eprintln!("worst mean {:.4}, worst max {}", worst.0, worst.1);
    assert!(failed.is_empty(), "{failed:#?}");
}
