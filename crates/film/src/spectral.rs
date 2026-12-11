//! A spectral forward model of colour film, light and scanner: a reference to measure the
//! conversion against that does not share its assumptions.
//!
//! The conversion ([`crate::Converter`]) assumes each scan channel sees one dye whose density
//! grows in a straight line with log exposure. Real film does not do that, and this module
//! builds a negative the way it physically forms, from first principles, so that the gap shows:
//!
//! 1. **Scene.** Each patch is a smooth reflectance spectrum ([`Reflectance`]), fitted so that
//!    under the scene's light it has the colour of a target sRGB value.
//! 2. **Film exposure.** Three layers with their own spectral sensitivities integrate the light
//!    the scene reflects; their exposures go through a characteristic curve with a toe.
//! 3. **Dyes.** Each layer forms a dye whose spectral density has a main band and unwanted side
//!    absorptions; coloured couplers (the orange mask) compensate part of the unwanted
//!    absorption; the base adds its own density.
//! 4. **Scan.** A backlight shines through the film into a camera with overlapping channel
//!    sensitivities; a camera profile fitted on reflective colours (what a raw developer uses)
//!    turns the raw values into colorimetric RGB, white balanced on the bare light.
//!
//! Every curve here is an analytic shape (Gaussian bands, a Planck radiator, the multi-lobe
//! fit of the CIE 1931 observer by Wyman, Sloan and Shirley, 2013), not measured data from any
//! manufacturer: the shapes and band positions follow the textbook description of chromogenic
//! film and of camera sensors, and [`FilmModel::variants`], [`Light`] and [`Camera::variants`]
//! span a range of them, so that a correction fitted on one combination can be checked on the
//! others. The model is a stand-in for real scans, not a replacement: nothing here is a measured
//! stock, scanner or light.

/// First wavelength sampled, nm.
pub const LAMBDA_MIN: f64 = 380.0;
/// Sampling step, nm.
pub const LAMBDA_STEP: f64 = 5.0;
/// Number of samples (380 to 730 nm).
pub const SAMPLES: usize = 71;

/// A function of wavelength sampled at [`SAMPLES`] points from [`LAMBDA_MIN`].
pub type Spectrum = [f64; SAMPLES];

/// Wavelength of sample `i`, nm.
pub fn lambda(i: usize) -> f64 {
    LAMBDA_MIN + LAMBDA_STEP * i as f64
}

fn from_fn(f: impl Fn(f64) -> f64) -> Spectrum {
    core::array::from_fn(|i| f(lambda(i)))
}

/// A Gaussian band of height 1 at `mu` (nm) with standard deviation `sigma` (nm).
pub fn band(mu: f64, sigma: f64) -> Spectrum {
    from_fn(|l| libm::exp(-0.5 * ((l - mu) / sigma) * ((l - mu) / sigma)))
}

/// A sum of weighted bands: `(weight, mu, sigma)`.
pub fn bands(parts: &[(f64, f64, f64)]) -> Spectrum {
    from_fn(|l| parts.iter().map(|&(w, mu, s)| w * libm::exp(-0.5 * ((l - mu) / s) * ((l - mu) / s))).sum())
}

/// A black-body radiator at `kelvin`, normalised to 1 at 560 nm.
pub fn planck(kelvin: f64) -> Spectrum {
    let p = |l: f64| {
        let m = l * 1e-9;
        1.0 / (m * m * m * m * m * (libm::exp(1.438_776_9e-2 / (m * kelvin)) - 1.0))
    };
    let norm = p(560.0);
    from_fn(|l| p(l) / norm)
}

fn lobe(x: f64, mu: f64, s1: f64, s2: f64) -> f64 {
    let t = (x - mu) / if x < mu { s1 } else { s2 };
    libm::exp(-0.5 * t * t)
}

/// The CIE 1931 2° colour-matching functions at `l` nm, in the multi-lobe Gaussian fit of
/// Wyman, Sloan and Shirley ("Simple Analytic Approximations to the CIE XYZ Color Matching
/// Functions", JCGT 2013), which stays within a few percent of the tabulated functions.
pub fn cmf(l: f64) -> [f64; 3] {
    [
        1.056 * lobe(l, 599.8, 37.9, 31.0) + 0.362 * lobe(l, 442.0, 16.0, 26.7) - 0.065 * lobe(l, 501.1, 20.4, 26.2),
        0.821 * lobe(l, 568.8, 46.9, 40.5) + 0.286 * lobe(l, 530.9, 16.3, 31.1),
        1.217 * lobe(l, 437.0, 11.8, 36.0) + 0.681 * lobe(l, 459.0, 26.0, 13.8),
    ]
}

/// The integral of a product of spectra.
pub fn dot(a: &Spectrum, b: &Spectrum) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>() * LAMBDA_STEP
}

fn mul(a: &Spectrum, b: &Spectrum) -> Spectrum {
    core::array::from_fn(|i| a[i] * b[i])
}

/// CIE XYZ of a stimulus (light reaching the eye), unnormalised.
pub fn xyz(stimulus: &Spectrum) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (i, s) in stimulus.iter().enumerate() {
        let c = cmf(lambda(i));
        for k in 0..3 {
            out[k] += s * c[k] * LAMBDA_STEP;
        }
    }
    out
}

/// A 3 × 3 matrix, row-major.
pub type Mat = [[f64; 3]; 3];

/// `m · v`.
pub fn apply(m: &Mat, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// `a · b`.
pub fn matmul(a: &Mat, b: &Mat) -> Mat {
    core::array::from_fn(|r| core::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c]))
}

/// The inverse of `m`, `None` when it is singular.
pub fn invert(m: &Mat) -> Option<Mat> {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    Some([
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ])
}

/// Linear sRGB (D65) to CIE XYZ, IEC 61966-2-1.
pub const SRGB_TO_XYZ: Mat = [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]];

/// The D65 white of [`SRGB_TO_XYZ`], Y = 1.
pub const D65: [f64; 3] = [0.95047, 1.0, 1.08883];

/// CIE XYZ to linear sRGB.
pub fn xyz_to_srgb() -> Mat {
    invert(&SRGB_TO_XYZ).unwrap_or([[0.0; 3]; 3])
}

const BRADFORD: Mat = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];

/// Bradford chromatic adaptation from white `from` to white `to` (XYZ).
pub fn bradford(from: [f64; 3], to: [f64; 3]) -> Mat {
    let Some(inv) = invert(&BRADFORD) else { return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
    let (s, d) = (apply(&BRADFORD, from), apply(&BRADFORD, to));
    let scale = [[d[0] / s[0], 0.0, 0.0], [0.0, d[1] / s[1], 0.0], [0.0, 0.0, d[2] / s[2]]];
    matmul(&inv, &matmul(&scale, &BRADFORD))
}

/// CIE L*a*b* of an XYZ colour relative to `white`.
pub fn lab(xyz: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    let f = |t: f64| if t > 216.0 / 24389.0 { libm::cbrt(t) } else { (24389.0 / 27.0 * t + 16.0) / 116.0 };
    let (fx, fy, fz) = (f(xyz[0] / white[0]), f(xyz[1] / white[1]), f(xyz[2] / white[2]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE L*a*b* (D65) of a linear sRGB colour.
pub fn lab_of_srgb(rgb: [f64; 3]) -> [f64; 3] {
    lab(apply(&SRGB_TO_XYZ, rgb), D65)
}

/// CIEDE2000 colour difference (Sharma, Wu and Dalal's formulation, kL = kC = kH = 1).
pub fn de2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (l1, a1, b1, l2, a2, b2) = (a[0], a[1], a[2], b[0], b[1], b[2]);
    let (c1, c2) = (libm::hypot(a1, b1), libm::hypot(a2, b2));
    let cm = (c1 + c2) / 2.0;
    let p7 = |c: f64| libm::pow(c, 7.0);
    let g = 0.5 * (1.0 - libm::sqrt(p7(cm) / (p7(cm) + p7(25.0))));
    let (ap1, ap2) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (cp1, cp2) = (libm::hypot(ap1, b1), libm::hypot(ap2, b2));
    let hue = |b: f64, a: f64| if b == 0.0 && a == 0.0 { 0.0 } else { libm::atan2(b, a).to_degrees().rem_euclid(360.0) };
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
    let dh = 2.0 * libm::sqrt(cp1 * cp2) * libm::sin(dh_deg.to_radians() / 2.0);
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
    let cosd = |d: f64| libm::cos(d.to_radians());
    let t = 1.0 - 0.17 * cosd(hm - 30.0) + 0.24 * cosd(2.0 * hm) + 0.32 * cosd(3.0 * hm + 6.0) - 0.20 * cosd(4.0 * hm - 63.0);
    let sl = 1.0 + 0.015 * (lm - 50.0) * (lm - 50.0) / libm::sqrt(20.0 + (lm - 50.0) * (lm - 50.0));
    let sc = 1.0 + 0.045 * cpm;
    let sh = 1.0 + 0.015 * cpm * t;
    let dtheta = 30.0 * libm::exp(-((hm - 275.0) / 25.0) * ((hm - 275.0) / 25.0));
    let rc = 2.0 * libm::sqrt(p7(cpm) / (p7(cpm) + p7(25.0)));
    let rt = -rc * libm::sin((2.0 * dtheta).to_radians());
    libm::sqrt((dl / sl) * (dl / sl) + (dc / sc) * (dc / sc) + (dh / sh) * (dh / sh) + rt * (dc / sc) * (dh / sh))
}

/// The ColorChecker Classic's 24 patches as published in sRGB (8-bit), in the chart's order:
/// the usual reference values (Wikipedia and colour-reference tables).
pub const COLOR_CHECKER: [[u8; 3]; 24] = [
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

/// A linear sRGB triple of an 8-bit sRGB-encoded one.
pub fn srgb8_linear(v: [u8; 3]) -> [f64; 3] {
    v.map(|c| f64::from(crate::color::srgb_decode(f32::from(c) / 255.0)))
}

/// A smooth reflectance spectrum `sigmoid(c0 x² + c1 x + c2)`, `x` the wavelength scaled to
/// −1..1 over the visible range: the low-dimensional family of Jakob and Hanika (2019), which
/// gives physically plausible (bounded, smooth) spectra for every colour inside the gamut of
/// surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflectance(pub [f64; 3]);

impl Reflectance {
    pub fn spectrum(&self) -> Spectrum {
        let [a, b, c] = self.0;
        from_fn(|l| {
            let x = (l - 555.0) / 175.0;
            let z = a * x * x + b * x + c;
            0.5 + z / (2.0 * libm::sqrt(1.0 + z * z))
        })
    }

    /// The reflectance whose colour under `light` (adapted to D65 with Bradford) is the linear
    /// sRGB `target`: a damped Gauss-Newton fit in CIE Lab. `None` when it does not converge to
    /// within 0.05 ΔE*ab (a colour no smooth reflectance reaches).
    pub fn fit(target: [f64; 3], light: &Spectrum) -> Option<Self> {
        let want = lab_of_srgb(target);
        let colour = |r: &Reflectance| lab_of_srgb(Scene::colour_under(&r.spectrum(), light));
        let y = apply(&SRGB_TO_XYZ, target)[1].clamp(1e-3, 0.999);
        // Start from the flat spectrum of the right lightness.
        let mut r = Reflectance([0.0, 0.0, (2.0 * y - 1.0) / libm::sqrt(1.0 - (2.0 * y - 1.0) * (2.0 * y - 1.0))]);
        for _ in 0..200 {
            let got = colour(&r);
            let res = [want[0] - got[0], want[1] - got[1], want[2] - got[2]];
            let err = libm::sqrt(res.iter().map(|v| v * v).sum::<f64>());
            if err < 0.05 {
                return Some(r);
            }
            let mut j = [[0.0; 3]; 3];
            for k in 0..3 {
                let mut q = r;
                q.0[k] += 1e-4;
                let g = colour(&q);
                for row in 0..3 {
                    j[row][k] = (g[row] - got[row]) / 1e-4;
                }
            }
            let step = apply(&invert(&j)?, res);
            let len = libm::sqrt(step.iter().map(|v| v * v).sum::<f64>());
            let damp = if len > 2.0 { 2.0 / len } else { 1.0 };
            for k in 0..3 {
                r.0[k] += step[k] * damp;
            }
        }
        None
    }
}

/// The lighting of the scene and how a colour is judged under it.
pub struct Scene;

impl Scene {
    /// The colour of a reflectance under `light`, adapted to D65, as linear sRGB (white is 1).
    pub fn colour_under(reflectance: &Spectrum, light: &Spectrum) -> [f64; 3] {
        let white = xyz(light);
        let c = xyz(&mul(reflectance, light));
        let norm = [c[0] / white[1], c[1] / white[1], c[2] / white[1]];
        let w = [white[0] / white[1], 1.0, white[2] / white[1]];
        apply(&xyz_to_srgb(), apply(&bradford(w, D65), norm))
    }
}

/// A light source behind the film.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    /// A white LED with a high colour rendering index: a blue pump and broad phosphors.
    HighCriLed,
    /// A halogen lamp, a black body at 3200 K.
    Halogen,
    /// Daylight-like, a black body at 5500 K.
    Daylight,
    /// Three narrow red, green and blue LEDs, the light of a dedicated film scanner.
    RgbLed,
}

impl Light {
    pub const ALL: [Light; 4] = [Light::HighCriLed, Light::Halogen, Light::Daylight, Light::RgbLed];

    pub fn spectrum(self) -> Spectrum {
        match self {
            Light::HighCriLed => bands(&[(0.55, 450.0, 10.0), (1.0, 565.0, 55.0), (0.45, 640.0, 30.0)]),
            Light::Halogen => planck(3200.0),
            Light::Daylight => planck(5500.0),
            Light::RgbLed => bands(&[(1.0, 450.0, 9.0), (1.0, 525.0, 13.0), (1.0, 630.0, 9.0)]),
        }
    }
}

/// A camera (or a scanner's sensor): three channel sensitivities and a profile fitted the way a
/// raw developer's is, on reflective colours under daylight, white balanced on the backlight.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub sensitivity: [Spectrum; 3],
    /// Camera RGB (white balanced) to XYZ (D65), fitted on the ColorChecker under D65-like light.
    pub to_xyz: Mat,
}

impl Camera {
    /// A camera with the given channel sensitivities (`(weight, mu, sigma)` bands per channel).
    pub fn new(r: &[(f64, f64, f64)], g: &[(f64, f64, f64)], b: &[(f64, f64, f64)]) -> Self {
        let sensitivity = [bands(r), bands(g), bands(b)];
        let mut cam = Self { sensitivity, to_xyz: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
        cam.to_xyz = cam.profile();
        cam
    }

    /// Three cameras with different channel overlaps: a typical one, a broad one and a narrow one.
    pub fn variants() -> [Camera; 3] {
        [
            Camera::new(&[(1.0, 600.0, 38.0), (0.08, 450.0, 25.0)], &[(1.0, 535.0, 40.0)], &[(1.0, 460.0, 28.0)]),
            Camera::new(&[(1.0, 592.0, 45.0), (0.12, 455.0, 30.0)], &[(1.0, 530.0, 46.0)], &[(1.0, 455.0, 32.0)]),
            Camera::new(&[(1.0, 610.0, 30.0)], &[(1.0, 540.0, 33.0)], &[(1.0, 462.0, 24.0)]),
        ]
    }

    /// Raw camera values of a stimulus.
    pub fn raw(&self, stimulus: &Spectrum) -> [f64; 3] {
        [dot(&self.sensitivity[0], stimulus), dot(&self.sensitivity[1], stimulus), dot(&self.sensitivity[2], stimulus)]
    }

    /// A least-squares camera matrix from white-balanced raw values to XYZ (D65), fitted on the
    /// ColorChecker under D65-like light, with the white held exact: the kind of profile a raw
    /// developer has for this camera.
    fn profile(&self) -> Mat {
        let light = planck(6504.0);
        let white_raw = self.raw(&light);
        let mut rows: Vec<([f64; 3], [f64; 3], f64)> = Vec::new();
        for p in COLOR_CHECKER {
            let Some(r) = Reflectance::fit(srgb8_linear(p), &light) else { continue };
            let s = r.spectrum();
            let raw = self.raw(&mul(&s, &light));
            let cam = [raw[0] / white_raw[0], raw[1] / white_raw[1], raw[2] / white_raw[2]];
            rows.push((cam, apply(&SRGB_TO_XYZ, Scene::colour_under(&s, &light)), 1.0));
        }
        rows.push(([1.0; 3], D65, 1000.0));
        least_squares(&rows)
    }

    /// The camera's own channels of what it sees through `transmittance` lit by `light`, white
    /// balanced on the bare light, with no colour matrix: a flat, linear capture.
    pub fn native(&self, light: &Spectrum, transmittance: &Spectrum) -> [f64; 3] {
        let w = self.raw(light);
        let r = self.raw(&mul(light, transmittance));
        [r[0] / w[0], r[1] / w[1], r[2] / w[2]]
    }

    /// Colorimetric linear sRGB (D65) of what the camera sees through `transmittance` lit by
    /// `light`, white balanced on the bare light: what a raw developer delivers for the scan,
    /// before anything clips it.
    pub fn scan(&self, light: &Spectrum, transmittance: &Spectrum) -> [f64; 3] {
        let w = self.raw(light);
        let r = self.raw(&mul(light, transmittance));
        let cam = [r[0] / w[0], r[1] / w[1], r[2] / w[2]];
        apply(&xyz_to_srgb(), apply(&self.to_xyz, cam))
    }
}

/// Weighted least squares for `m` in `m · x ≈ y`: rows of `(x, y, weight)`.
pub fn least_squares(rows: &[([f64; 3], [f64; 3], f64)]) -> Mat {
    let mut xtx = [[0.0; 3]; 3];
    let mut xty = [[0.0; 3]; 3];
    for (x, y, w) in rows {
        for i in 0..3 {
            for j in 0..3 {
                xtx[i][j] += w * x[i] * x[j];
                xty[i][j] += w * x[i] * y[j];
            }
        }
    }
    let Some(inv) = invert(&xtx) else { return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
    // m^T = (X^T X)^-1 X^T Y
    let mt = matmul(&inv, &xty);
    core::array::from_fn(|r| core::array::from_fn(|c| mt[c][r]))
}

/// A chromogenic film: layer sensitivities, characteristic curve, dyes, masks and base.
#[derive(Clone, Debug, PartialEq)]
pub struct FilmModel {
    /// Spectral sensitivity of the red-, green- and blue-sensitive layers.
    pub sensitivity: [Spectrum; 3],
    /// Density per log10 exposure of each layer's dye in the straight part.
    pub gamma: [f64; 3],
    /// Width of the toe, in log10 exposure: how gradually density starts to grow.
    pub toe: f64,
    /// Log10 exposure of a scene 18 % grey above the toe (where density starts to rise).
    pub grey_above_toe: f64,
    /// Spectral density of a unit amount of each dye at its main band: cyan, magenta, yellow.
    pub dye: [Spectrum; 3],
    /// Unwanted (side) absorption of a unit amount of each dye.
    pub unwanted: [Spectrum; 3],
    /// Share of the unwanted absorption the coloured couplers compensate (1 = perfect masking,
    /// 0 = no mask).
    pub mask: f64,
    /// Dye amount at which the coloured couplers are used up.
    pub dye_max: f64,
    /// Base and fog: the spectral density of unexposed film without the masks.
    pub base: Spectrum,
}

impl FilmModel {
    /// A colour negative film in the textbook shape: blue, green and red layers peaking near
    /// 450, 545 and 645 nm; yellow, magenta and cyan dyes near 450, 545 and 680 nm, the magenta
    /// absorbing some blue and the cyan some green and blue; couplers masking most of that.
    pub fn colour_negative() -> Self {
        Self::build(0.0, 0.0, 0.88, [0.60, 0.62, 0.66])
    }

    /// Variants of [`FilmModel::colour_negative`]: shifted layer and dye bands, weaker or
    /// stronger masking, different contrast per layer. They stand for the spread between stocks,
    /// not for any one of them.
    pub fn variants() -> [FilmModel; 4] {
        [
            Self::colour_negative(),
            Self::build(8.0, -6.0, 0.80, [0.56, 0.58, 0.62]),
            Self::build(-8.0, 6.0, 0.95, [0.64, 0.66, 0.72]),
            Self::build(4.0, 10.0, 0.85, [0.58, 0.62, 0.70]),
        ]
    }

    /// `layer_shift` moves the layer sensitivities, `dye_shift` the dye bands (nm).
    fn build(layer_shift: f64, dye_shift: f64, mask: f64, gamma: [f64; 3]) -> Self {
        let (ls, ds) = (layer_shift, dye_shift);
        Self {
            sensitivity: [band(645.0 + ls, 22.0), band(545.0 + ls, 25.0), band(450.0 + ls, 22.0)],
            gamma,
            toe: 0.18,
            grey_above_toe: 1.0,
            dye: [band(680.0 + ds, 42.0), band(545.0 + ds, 30.0), band(448.0 + ds, 27.0)],
            unwanted: [
                bands(&[(0.20, 550.0 + ds, 40.0), (0.10, 450.0 + ds, 35.0)]),
                bands(&[(0.30, 440.0 + ds, 30.0), (0.05, 650.0 + ds, 40.0)]),
                bands(&[(0.08, 530.0 + ds, 35.0)]),
            ],
            mask,
            dye_max: 2.2,
            base: bands(&[(0.12, 555.0, 400.0), (0.08, 400.0, 30.0)]),
        }
    }

    /// Each layer's exposure, relative to a scene 18 % grey, of a reflectance under `scene_light`
    /// (the film is balanced for it: a grey gives the same exposure in every layer).
    pub fn exposure(&self, reflectance: &Spectrum, scene_light: &Spectrum) -> [f64; 3] {
        let lit = mul(reflectance, scene_light);
        [0, 1, 2].map(|k| dot(&self.sensitivity[k], &lit) / (0.18 * dot(&self.sensitivity[k], scene_light)))
    }

    /// Dye amount (analytic density above base and fog) for a relative exposure, through a
    /// characteristic curve that is straight at `gamma` with a smooth toe.
    pub fn dye_amount(&self, exposure: f64, layer: usize) -> f64 {
        let x = libm::log10(exposure.max(1e-9)) + self.grey_above_toe;
        // softplus in log10 units: ≈ x well above the toe, → 0 below it
        let toe = self.toe * libm::log10(1.0 + libm::pow(10.0, x / self.toe));
        self.gamma[layer] * toe
    }

    /// The spectral transmittance of the developed film for given dye amounts.
    pub fn transmittance(&self, dyes: [f64; 3]) -> Spectrum {
        core::array::from_fn(|i| {
            let mut d = self.base[i];
            for k in 0..3 {
                let a = dyes[k].clamp(0.0, self.dye_max);
                d += a * (self.dye[k][i] + self.unwanted[k][i]) + self.mask * (self.dye_max - a) * self.unwanted[k][i];
            }
            libm::pow(10.0, -d)
        })
    }

    /// The film transmittance of a scene reflectance.
    pub fn negative(&self, reflectance: &Spectrum, scene_light: &Spectrum, stops: f64) -> Spectrum {
        let e = self.exposure(reflectance, scene_light).map(|v| v * libm::exp2(stops));
        self.transmittance([0, 1, 2].map(|k| self.dye_amount(e[k], k)))
    }

    /// The unexposed film (base, fog and the full masks).
    pub fn unexposed(&self) -> Spectrum {
        self.transmittance([0.0; 3])
    }
}

/// A black-and-white film: a silver image of nearly neutral density, panchromatic sensitivity.
#[derive(Clone, Debug, PartialEq)]
pub struct MonochromeFilm {
    pub sensitivity: Spectrum,
    pub gamma: f64,
    pub toe: f64,
    pub grey_above_toe: f64,
    /// Base plus fog density.
    pub base: f64,
    /// Spectral shape of the silver's density (1 = neutral); a slight rise towards blue.
    pub silver: Spectrum,
}

impl MonochromeFilm {
    pub fn panchromatic() -> Self {
        Self {
            sensitivity: bands(&[(1.0, 540.0, 60.0), (0.6, 450.0, 30.0), (0.7, 630.0, 25.0)]),
            gamma: 0.65,
            toe: 0.2,
            grey_above_toe: 1.0,
            base: 0.25,
            silver: from_fn(|l| 1.0 + 0.06 * (560.0 - l) / 180.0),
        }
    }

    pub fn negative(&self, reflectance: &Spectrum, scene_light: &Spectrum) -> Spectrum {
        let h = dot(&self.sensitivity, &mul(reflectance, scene_light)) / (0.18 * dot(&self.sensitivity, scene_light));
        let x = libm::log10(h.max(1e-9)) + self.grey_above_toe;
        let d = self.gamma * self.toe * libm::log10(1.0 + libm::pow(10.0, x / self.toe));
        core::array::from_fn(|i| libm::pow(10.0, -(self.base + d * self.silver[i])))
    }

    pub fn unexposed(&self) -> Spectrum {
        core::array::from_fn(|_| libm::pow(10.0, -self.base))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_observer_fit_has_its_published_shape() {
        // ȳ peaks near 555 nm; equal-energy white has nearly equal X, Y, Z.
        let peak = (0..SAMPLES).max_by(|a, b| cmf(lambda(*a))[1].total_cmp(&cmf(lambda(*b))[1])).unwrap_or(0);
        assert!((lambda(peak) - 555.0).abs() <= 10.0, "{}", lambda(peak));
        let e = xyz(&[1.0; SAMPLES]);
        assert!((e[0] / e[1] - 1.0).abs() < 0.03 && (e[2] / e[1] - 1.0).abs() < 0.03, "{e:?}");
        // A black body at 6504 K sits close to D65.
        let w = xyz(&planck(6504.0));
        let (x, y) = (w[0] / (w[0] + w[1] + w[2]), w[1] / (w[0] + w[1] + w[2]));
        assert!((x - 0.3127).abs() < 0.01 && (y - 0.3290).abs() < 0.015, "{x} {y}");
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

    #[test]
    fn every_chart_patch_has_a_smooth_reflectance() {
        let light = planck(5500.0);
        for p in COLOR_CHECKER {
            let r = Reflectance::fit(srgb8_linear(p), &light);
            assert!(r.is_some(), "patch {p:?}");
            let s = r.map(|r| r.spectrum()).unwrap_or([0.0; SAMPLES]);
            assert!(s.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn a_camera_profile_reproduces_reflective_colours_closely() {
        // The profile is fitted on the same chart: a sanity check of the model, not of a camera.
        let light = planck(6504.0);
        for cam in Camera::variants() {
            let mut worst: f64 = 0.0;
            for p in COLOR_CHECKER {
                let s = Reflectance::fit(srgb8_linear(p), &light).map(|r| r.spectrum()).unwrap_or([0.0; SAMPLES]);
                let got = cam.scan(&light, &s);
                worst = worst.max(de2000(lab_of_srgb(got), lab_of_srgb(srgb8_linear(p))));
            }
            assert!(worst < 8.0, "worst {worst}");
        }
    }

    #[test]
    fn denser_dye_transmits_less_and_the_mask_is_orange() {
        let f = FilmModel::colour_negative();
        let base = f.unexposed();
        let cam = &Camera::variants()[0];
        let light = Light::HighCriLed.spectrum();
        let b = cam.scan(&light, &base);
        assert!(b[0] > b[1] && b[1] > b[2], "orange base {b:?}");
        let grey = f.negative(&[0.18; SAMPLES], &planck(5500.0), 0.0);
        let g = cam.scan(&light, &grey);
        assert!(g.iter().zip(b).all(|(g, b)| *g < b), "{g:?} {b:?}");
    }
}
