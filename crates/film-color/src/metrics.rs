//! Colour differences and reference data for tests and calibration.
//!
//! - CIELAB relative to the D50 white, and CIEDE2000 (Sharma, Wu and Dalal, "The CIEDE2000
//!   Color-Difference Formula: Implementation Notes, Supplementary Test Data, and Mathematical
//!   Observations", Color Research & Application 30(1), 2005).
//! - The ColorChecker Classic's published L*a*b* (D50) for charts made after November 2014,
//!   X-Rite's release as reproduced in colour-science v0.4.2 (BSD-3-Clause,
//!   `colour/characterisation/datasets/colour_checkers/chromaticity_coordinates.py`). Reference
//!   data, the chart's measured colours.

use lightcraft_color::Mat3;

use crate::profile::{d50_white, xyz_d50_to_working};

/// ColorChecker Classic (after November 2014), L*a*b* D50, patches 1 to 24 in chart order;
/// 19 to 24 are the grey row, white to black.
pub const COLORCHECKER_LAB_D50: [[f64; 3]; 24] = [
    [37.54, 14.37, 14.92],
    [64.66, 19.27, 17.5],
    [49.32, -3.82, -22.54],
    [43.46, -12.74, 22.72],
    [54.94, 9.61, -24.79],
    [70.48, -32.26, -0.37],
    [62.73, 35.83, 56.5],
    [39.43, 10.75, -45.17],
    [50.57, 48.64, 16.67],
    [30.1, 22.54, -20.87],
    [71.77, -24.13, 58.19],
    [71.51, 18.24, 67.37],
    [28.37, 15.42, -49.8],
    [54.38, -39.72, 32.27],
    [42.43, 51.05, 28.62],
    [81.8, 2.67, 80.41],
    [50.63, 51.28, -14.12],
    [49.57, -29.71, -28.32],
    [95.19, -1.03, 2.93],
    [81.29, -0.57, 0.44],
    [66.89, -0.75, -0.06],
    [50.76, -0.13, 0.14],
    [35.63, -0.46, -0.48],
    [20.64, 0.07, -0.46],
];

const EPS: f64 = 216.0 / 24389.0;
const KAPPA: f64 = 24389.0 / 27.0;

/// CIELAB of XYZ (D50 white, Y = 1).
pub fn lab_of_xyz_d50(xyz: [f64; 3]) -> [f64; 3] {
    let w = d50_white();
    let f = |t: f64| if t > EPS { t.cbrt() } else { (KAPPA * t + 16.0) / 116.0 };
    let (fx, fy, fz) = (f(xyz[0] / w[0]), f(xyz[1] / w[1]), f(xyz[2] / w[2]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// XYZ (D50 white, Y = 1) of CIELAB.
pub fn xyz_d50_of_lab(lab: [f64; 3]) -> [f64; 3] {
    let w = d50_white();
    let fy = (lab[0] + 16.0) / 116.0;
    let (fx, fz) = (fy + lab[1] / 500.0, fy - lab[2] / 200.0);
    let inv = |f: f64| if f * f * f > EPS { f * f * f } else { (116.0 * f - 16.0) / KAPPA };
    let y = if lab[0] > KAPPA * EPS { fy * fy * fy } else { lab[0] / KAPPA };
    [inv(fx) * w[0], y, inv(fz) * w[2]]
}

/// Linear working space (Rec.2020 D65) → XYZ D50.
pub fn working_to_xyz_d50() -> Mat3 {
    xyz_d50_to_working().inverse().unwrap_or(Mat3::IDENTITY)
}

/// CIELAB (D50) of a linear working-space colour.
pub fn lab_of_working(rgb: [f32; 3]) -> [f64; 3] {
    lab_of_xyz_d50(working_to_xyz_d50().apply(rgb.map(f64::from)))
}

/// CIEDE2000 colour difference (kL = kC = kH = 1).
pub fn de2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    use core::f64::consts::PI;
    let deg = |r: f64| r * 180.0 / PI;
    let rad = |d: f64| d * PI / 180.0;
    let c1 = a[1].hypot(a[2]);
    let c2 = b[1].hypot(b[2]);
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (a1, a2) = ((1.0 + g) * a[1], (1.0 + g) * b[1]);
    let (c1p, c2p) = (a1.hypot(a[2]), a2.hypot(b[2]));
    let hue = |x: f64, y: f64| if x == 0.0 && y == 0.0 { 0.0 } else { deg(y.atan2(x)).rem_euclid(360.0) };
    let (h1, h2) = (hue(a1, a[2]), hue(a2, b[2]));
    let dl = b[0] - a[0];
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else if (h2 - h1).abs() <= 180.0 {
        h2 - h1
    } else if h2 - h1 > 180.0 {
        h2 - h1 - 360.0
    } else {
        h2 - h1 + 360.0
    };
    let dhh = 2.0 * (c1p * c2p).sqrt() * rad(dh / 2.0).sin();
    let lm = (a[0] + b[0]) / 2.0;
    let cmp = (c1p + c2p) / 2.0;
    let hm = if c1p * c2p == 0.0 {
        h1 + h2
    } else if (h1 - h2).abs() <= 180.0 {
        (h1 + h2) / 2.0
    } else if h1 + h2 < 360.0 {
        (h1 + h2 + 360.0) / 2.0
    } else {
        (h1 + h2 - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * rad(hm - 30.0).cos() + 0.24 * rad(2.0 * hm).cos() + 0.32 * rad(3.0 * hm + 6.0).cos() - 0.20 * rad(4.0 * hm - 63.0).cos();
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cmp.powi(7) / (cmp.powi(7) + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cmp;
    let sh = 1.0 + 0.015 * cmp * t;
    let rt = -(rad(2.0 * dtheta)).sin() * rc;
    ((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh)).sqrt()
}

/// CIEDE2000 with lightness left out: hue and chroma only, for renditions whose tone is a
/// deliberate choice.
pub fn de2000_chroma(a: [f64; 3], b: [f64; 3]) -> f64 {
    de2000(a, [a[0], b[1], b[2]])
}

/// Chroma C*ab of a Lab colour.
pub fn chroma(lab: [f64; 3]) -> f64 {
    lab[1].hypot(lab[2])
}
