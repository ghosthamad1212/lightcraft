//! Making a film profile from a chart.
//!
//! The recipe for a stock: shoot a ColorChecker on it in daylight (and, for a second
//! calibration, under tungsten), scan it, measure the base, run stages 0 to 7 with the balance
//! picked on a mid grey patch ([`crate::Compiled::film_rgb`]), and fit the forward matrix to
//! the chart's published values ([`fit_forward`]). The dye unmix ([`fit_unmix`]) needs each
//! layer's own density, which a chart alone does not give; it comes from a model, from
//! separation exposures, or from a stock's published printing-density data, so that stage 3
//! turns the scanner's channels into densities as print material sees them.

use lightcraft_color::Mat3;

use crate::profile::d50_white;

/// A forward matrix (film RGB → XYZ D50) from patches, with `(1,1,1)` held exactly at the D50
/// white. Least squares per XYZ row, each patch weighted by 1 / max(Y, 0.03) so that dark
/// patches count as much as light ones in relative terms. `None` with fewer than three patches
/// or a degenerate set.
pub fn fit_forward(film_rgb: &[[f32; 3]], xyz_d50: &[[f64; 3]]) -> Option<Mat3> {
    let n = film_rgb.len().min(xyz_d50.len());
    if n < 3 {
        return None;
    }
    let w = d50_white();
    // F·e = c1·e1 + c2·e2 + (w − c1 − c2)·e3 for each row: y − w·e3 = c1·(e1 − e3) + c2·(e2 − e3)
    let mut m = [[0.0; 3]; 3];
    for (r, row) in m.iter_mut().enumerate() {
        let (mut s11, mut s12, mut s22, mut t1, mut t2) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for i in 0..n {
            let e = film_rgb[i].map(f64::from);
            let y = xyz_d50[i];
            let wt = 1.0 / y[1].max(0.03);
            let (u, v) = (e[0] - e[2], e[1] - e[2]);
            let t = y[r] - w[r] * e[2];
            s11 += wt * u * u;
            s12 += wt * u * v;
            s22 += wt * v * v;
            t1 += wt * u * t;
            t2 += wt * v * t;
        }
        let det = s11 * s22 - s12 * s12;
        if det.abs() < 1e-12 {
            return None;
        }
        let c1 = (t1 * s22 - t2 * s12) / det;
        let c2 = (s11 * t2 - s12 * t1) / det;
        *row = [c1, c2, w[r] - c1 - c2];
    }
    Some(Mat3(m))
}

/// A dye unmix (integral density → analytic density) by least squares, `analytic ≈ U·integral`.
/// `None` with fewer than three samples or a degenerate set.
pub fn fit_unmix(integral: &[[f32; 3]], analytic: &[[f32; 3]]) -> Option<Mat3> {
    let n = integral.len().min(analytic.len());
    if n < 3 {
        return None;
    }
    let mut xtx = [[0.0f64; 3]; 3];
    let mut xty = [[0.0f64; 3]; 3];
    for k in 0..n {
        let (x, y) = (integral[k].map(f64::from), analytic[k].map(f64::from));
        for i in 0..3 {
            for j in 0..3 {
                xtx[i][j] += x[i] * x[j];
                xty[i][j] += x[i] * y[j];
            }
        }
    }
    let inv = Mat3(xtx).inverse()?;
    // U^T = (X^T X)^-1 X^T Y
    Some(inv.mul(&Mat3(xty)).transpose())
}

/// `settings` with the balance and exposure set from one grey patch of a chart: the patch's
/// scan values come out grey, at linear value `target_y` (its reference luminance).
pub fn balance_on_grey(profile: &crate::FilmProfile, settings: &crate::Settings, grey_scan: [f32; 3], target_y: f32) -> crate::Settings {
    let x = crate::Front::new(profile, settings.source, settings.base).log_exposure(grey_scan);
    let m = (x[0] + x[1] + x[2]) / 3.0;
    crate::Settings {
        balance: x.map(|v| m - v),
        stretch: [1.0; 3],
        pivot: [0.0; 3],
        exposure: libm::log10f(target_y.max(1e-6)) - m,
        exposure_stops: 0.0,
        ..*settings
    }
}

/// `settings` with balance, stretch and exposure fitted to a chart's grey row (two or more
/// greys): per channel, a straight line in log exposure through the patches' reference
/// luminances. Unlike [`balance_on_grey`] this also corrects each channel's slope, the
/// tone-dependent cast (crossover) a single grey cannot see. Slopes are held to 0.5..2.
pub fn balance_on_greys(profile: &crate::FilmProfile, settings: &crate::Settings, grey_scans: &[[f32; 3]], target_y: &[f32]) -> crate::Settings {
    let front = crate::Front::new(profile, settings.source, settings.base);
    let xs: Vec<[f32; 3]> = grey_scans.iter().map(|p| front.log_exposure(*p)).collect();
    let ts: Vec<f64> = target_y.iter().map(|y| f64::from(libm::log10f(y.max(1e-6)))).collect();
    let n = xs.len().min(ts.len());
    if n < 2 {
        return grey_scans.first().zip(target_y.first()).map_or(*settings, |(g, y)| balance_on_grey(profile, settings, *g, *y));
    }
    let mut stretch = [1.0f32; 3];
    let mut balance = [0.0f32; 3];
    for c in 0..3 {
        let x: Vec<f64> = xs[..n].iter().map(|v| f64::from(v[c])).collect();
        let mx = x.iter().sum::<f64>() / n as f64;
        let mt = ts[..n].iter().sum::<f64>() / n as f64;
        let sxx: f64 = x.iter().map(|v| (v - mx) * (v - mx)).sum();
        let sxt: f64 = x.iter().zip(&ts[..n]).map(|(v, t)| (v - mx) * (t - mt)).sum();
        let k = if sxx > 1e-12 { (sxt / sxx).clamp(0.5, 2.0) } else { 1.0 };
        stretch[c] = k as f32;
        balance[c] = (mt - k * mx) as f32;
    }
    crate::Settings { balance, stretch, pivot: [0.0; 3], exposure: 0.0, exposure_stops: 0.0, ..*settings }
}
