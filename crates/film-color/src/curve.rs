//! Stage 4: the film's characteristic curve, density against log exposure, and its inverse.
//!
//! The textbook shape of a negative's curve is a straight line of slope gamma (density per
//! log10 exposure) that bends into a toe where the film stops responding. Here that is
//! `D(x) = γ · τ · log10(1 + 10^(x/τ))`: for `x ≫ τ` it is `γ·x`, for `x ≪ 0` it falls to zero
//! (the base), and `τ` (log10 exposure) is the width of the bend. `τ = 0` is the straight line
//! `D = γ·x`. `x` is log10 exposure relative to the point where the straight part meets the
//! base; the balance stage moves it to scene exposure.

/// Lowest log10 exposure the inverse returns: far below anything a negative records.
pub const X_MIN: f32 = -8.0;

/// Density of log10 exposure `x` for slope `gamma` and toe width `toe`.
pub fn density(x: f32, gamma: f32, toe: f32) -> f32 {
    if toe <= 0.0 {
        return gamma * x;
    }
    // softplus in log10 units, written to stay finite for large |x / toe|
    let u = x / toe;
    let sp = if u > 0.0 { u + libm::log10f(1.0 + libm::exp10f(-u)) } else { libm::log10f(1.0 + libm::exp10f(u)) };
    gamma * toe * sp
}

/// Log10 exposure of density `d`: the inverse of [`density`]. Densities at or below the base
/// (zero or less) have no exposure on a curve with a toe and return [`X_MIN`].
pub fn exposure(d: f32, gamma: f32, toe: f32) -> f32 {
    let g = gamma.max(1e-3);
    if toe <= 0.0 {
        return (d / g).max(X_MIN);
    }
    let v = d / (g * toe);
    if v <= 0.0 {
        return X_MIN;
    }
    // x = τ·log10(10^v − 1) = τ·(v + log10(1 − 10^−v)), the second form for large v
    let x = if v > 1.0 { toe * (v + libm::log10f(1.0 - libm::exp10f(-v))) } else { toe * libm::log10f(libm::exp10f(v) - 1.0) };
    if x.is_finite() { x.max(X_MIN) } else { X_MIN }
}
