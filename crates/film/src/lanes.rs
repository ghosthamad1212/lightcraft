//! The transcendental functions of the conversion over short arrays, bit for bit the numbers
//! [`libm`] gives one value at a time.
//!
//! These are the algorithms `libm` uses (FreeBSD's msun `e_powf.c`, `e_log2f.c`, `e_logf.c`,
//! `e_expf.c` and `s_cbrtf.c`), with their branches written as selects, so the compiler can run
//! a loop over them several values at a time on any target, with no `unsafe` and no per-target
//! code. Only the ordinary inputs are handled here; a value outside them (zero, subnormal,
//! infinite, a special exponent, an overflow) comes out as not a number, and
//! those few are handed to `libm` itself afterwards.
//!
//! ====================================================
//! Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//!
//! Developed at SunPro, a Sun Microsystems, Inc. business.
//! Permission to use, copy, modify, and distribute this
//! software is freely granted, provided that this notice
//! is preserved.
//! ====================================================

/// Pixels per call for a whole row: enough for the widest vectors, small enough to stay in the
/// first cache.
pub const LANES: usize = 32;

const SMALLEST: u32 = 0x0080_0000;
const INFINITE: u32 = 0x7f80_0000;
/// Clears the low 12 bits, which leaves room for an exact product.
const HIGH: u32 = 0xffff_f000;

#[inline(always)]
fn high(v: f32) -> f32 {
    f32::from_bits(v.to_bits() & HIGH)
}

#[inline(always)]
fn pick(c: bool, a: f32, b: f32) -> f32 {
    if c { a } else { b }
}

/// `2^n · z` for `z` near 1 and a result in the normal range.
#[inline(always)]
fn scaled(z: f32, n: i32) -> f32 {
    f32::from_bits((z.to_bits() as i32).wrapping_add(n << 23) as u32)
}

/// Whether `bits` are a positive number that is neither subnormal nor infinite.
#[inline(always)]
fn positive_normal(bits: u32) -> bool {
    bits.wrapping_sub(SMALLEST) < INFINITE - SMALLEST
}

/// `log2(x)` as `t1 + t2`, the first half of `x^y`, which is the same for every `y`. Not a number
/// for an `x` that is not ordinary, which makes every power of it not a number too.
#[inline(always)]
fn pow_log(x: f32) -> (f32, f32) {
    const L: [f32; 6] = [6.000_000_2e-1, 4.285_714_3e-1, 3.333_333_4e-1, 2.727_281_2e-1, 2.306_607_5e-1, 2.069_750_1e-1];
    let (cp, cp_h, cp_l) = (f32::from_bits(0x3f76_384f), f32::from_bits(0x3f76_4000), f32::from_bits(0xb8f6_23c6));
    let bits = x.to_bits();

    // about 1 or 1.5
    let j = bits & 0x007f_ffff;
    let (middle, upper) = ((j > 0x1c_c471) & (j < 0x5d_b3d7), j >= 0x5d_b3d7);
    let n = (bits >> 23) as i32 - 0x7f + i32::from(upper);
    let ix = (j | 0x3f80_0000).wrapping_sub(if upper { SMALLEST } else { 0 });
    let ax = f32::from_bits(ix);
    let bp = pick(middle, 1.5, 1.0);
    let dp_h = pick(middle, f32::from_bits(0x3f15_c000), 0.0);
    let dp_l = pick(middle, f32::from_bits(0x35d1_cfdc), 0.0);
    let u = ax - bp;
    let v = 1.0 / (ax + bp);
    let s = u * v;
    let s_h = high(s);
    let t_h = f32::from_bits((((ix >> 1) & HIGH) | 0x2000_0000).wrapping_add(0x0040_0000 + if middle { 1 << 21 } else { 0 }));
    let t_l = ax - (t_h - bp);
    let s_l = v * ((u - s_h * t_h) - s_h * t_l);
    let s2 = s * s;
    let r = s2 * s2 * (L[0] + s2 * (L[1] + s2 * (L[2] + s2 * (L[3] + s2 * (L[4] + s2 * L[5])))));
    let r = r + s_l * (s_h + s);
    let s2 = s_h * s_h;
    let t_h = high(3.0 + s2 + r);
    let t_l = r - ((t_h - 3.0) - s2);
    let u = s_h * t_h;
    let v = s_l * t_h + t_l * s;
    let p_h = high(u + v);
    let p_l = v - (p_h - u);
    let z_h = cp_h * p_h;
    let z_l = cp_l * p_h + p_l * cp + dp_l;
    let t = n as f32;
    let t1 = high(((z_h + z_l) + dp_h) + t);
    let t2 = z_l - (((t1 - t) - dp_h) - z_h);

    (pick(positive_normal(bits), t1, f32::NAN), t2)
}

/// `x^y` from `x`'s [`pow_log`].
#[inline(always)]
fn pow_exp((t1, t2): (f32, f32), y: f32) -> f32 {
    const P: [f32; 5] = [1.666_666_7e-1, -2.777_777_8e-3, 6.613_756e-5, -1.653_390_2e-6, 4.138_137e-8];
    let (lg2, lg2_h, lg2_l) = (f32::from_bits(0x3f31_7218), f32::from_bits(0x3f31_7200), f32::from_bits(0x35bf_be8c));
    let ay = y.to_bits() & 0x7fff_ffff;
    // (0, 1, 2 and a half have their own results; 2^27 is where another reduction starts)
    let ordinary = (ay <= 0x4d00_0000) & (ay != 0) & (y.abs() != 1.0) & (y != 2.0) & (y != 0.5);

    // y · log2(x) as p_h + p_l
    let y1 = high(y);
    let p_l = (y - y1) * t1 + y * t2;
    let p_h = y1 * t1;
    let z = p_l + p_h;
    let ordinary = ordinary & (z.abs() < 125.0);

    // 2^(p_h + p_l)
    let whole = pick(z.abs() > 0.5, z + f32::from_bits(0x3f00_0000 | (z.to_bits() & 0x8000_0000)), 0.0);
    let n = pick(ordinary, whole, 0.0) as i32;
    let p_h = p_h - n as f32;
    let t = f32::from_bits((p_l + p_h).to_bits() & 0xffff_8000);
    let u = t * lg2_h;
    let v = (p_l - (t - p_h)) * lg2 + t * lg2_l;
    let z = u + v;
    let w = v - (z - u);
    let t = z * z;
    let t1 = z - t * (P[0] + t * (P[1] + t * (P[2] + t * (P[3] + t * P[4]))));
    let r = (z * t1) / (t1 - 2.0) - (w + z * w);
    let z = 1.0 - (r - z);
    pick(ordinary, scaled(z, n), f32::NAN)
}

#[inline(always)]
fn pow_one(x: f32, y: f32) -> f32 {
    pow_exp(pow_log(x), y)
}

/// `x − 1` for `x = 2^k · (1 + f)` with `1 + f` in √½..√2, and `k`; what both logarithms start from.
#[inline(always)]
fn split(x: f32) -> (f32, f32, bool) {
    let bits = x.to_bits();
    let ordinary = positive_normal(bits);
    let ix = bits.wrapping_add(0x3f80_0000 - 0x3f35_04f3);
    let k = (ix >> 23) as i32 - 0x7f;
    (f32::from_bits((ix & 0x007f_ffff) + 0x3f35_04f3) - 1.0, k as f32, ordinary)
}

/// `log(1 + f)`'s correction terms: `s`, `f² / 2` and the polynomial.
#[inline(always)]
fn log_terms(f: f32) -> (f32, f32, f32) {
    let s = f / (2.0 + f);
    let z = s * s;
    let w = z * z;
    let t1 = w * (0.400_009_72 + w * 0.242_790_79);
    let t2 = z * (0.666_666_6 + w * 0.284_987_87);
    (s, 0.5 * f * f, t2 + t1)
}

#[inline(always)]
fn log2_one(x: f32) -> f32 {
    let (hi_c, lo_c) = (f32::from_bits(0x3fb8_b000), f32::from_bits(0xb938_9ad4));
    let (f, k, ordinary) = split(x);
    let (s, hfsq, r) = log_terms(f);
    let hi = high(f - hfsq);
    let lo = f - hi - hfsq + s * (hfsq + r);
    pick(ordinary, (lo + hi) * lo_c + lo * hi_c + hi * hi_c + k, f32::NAN)
}

#[inline(always)]
fn ln_one(x: f32) -> f32 {
    let (hi_c, lo_c) = (f32::from_bits(0x3f31_7180), f32::from_bits(0x3717_f7d1));
    let (f, k, ordinary) = split(x);
    let (s, hfsq, r) = log_terms(f);
    pick(ordinary, s * (hfsq + r) + k * lo_c - hfsq + f + k * hi_c, f32::NAN)
}

#[inline(always)]
fn exp_one(x: f32) -> f32 {
    let (ln2_hi, ln2_lo, inv_ln2) = (f32::from_bits(0x3f31_7200), f32::from_bits(0x35bf_be8e), f32::from_bits(0x3fb8_aa3b));
    let size = x.to_bits() & 0x7fff_ffff;
    let ordinary = size < 0x42ae_ac50;
    let sign = f32::from_bits(0x3f80_0000 | (x.to_bits() & 0x8000_0000));
    let steps = pick(size > 0x3f85_1592, inv_ln2 * x + 0.5 * sign, sign);
    let k = pick(ordinary & (size > 0x3eb1_7218), steps, 0.0) as i32;
    let kf = k as f32;
    let hi = x - kf * ln2_hi;
    let lo = kf * ln2_lo;
    let r = hi - lo;
    let rr = r * r;
    let c = r - rr * (1.666_662_5e-1 + rr * -2.766_733_3e-3);
    let y = scaled(1.0 + (r * c / (2.0 - c) - lo + hi), k);
    pick(ordinary, pick(size > 0x3900_0000, y, 1.0 + x), f32::NAN)
}

#[inline(always)]
fn cbrt_one(x: f32) -> f32 {
    let bits = x.to_bits();
    let ordinary = positive_normal(bits);
    let wide = f64::from(x);
    let t = f64::from(f32::from_bits(bits / 3 + 709_958_130));
    let r = t * t * t;
    let t = t * (wide + wide + r) / (wide + r + r);
    let r = t * t * t;
    let t = t * (wide + wide + r) / (wide + r + r);
    pick(ordinary, t as f32, f32::NAN)
}

/// `$fast` for every lane, then `$exact` for the values it leaves out. (A macro, because the
/// compiler only runs the loop several lanes at a time when `$fast` is certain to be inlined in it,
/// which a closure is not.)
macro_rules! each_lane {
    ($x:ident, |$v:ident| $fast:expr, $exact:expr) => {{
        let mut out = [0.0; N];
        for i in 0..N {
            let $v = $x[i];
            out[i] = $fast;
        }
        let mut left = false;
        for v in &out {
            left |= v.is_nan();
        }
        if left {
            for i in 0..N {
                if out[i].is_nan() {
                    let $v = $x[i];
                    out[i] = $exact;
                }
            }
        }
        out
    }};
}

/// `x^y` per lane, one exponent for all.
pub fn powf<const N: usize>(x: &[f32; N], y: f32) -> [f32; N] {
    // (`x^1` is `x`, which the lanes would leave to `libm` one at a time)
    if y == 1.0 && x.iter().all(|v| !v.is_nan()) {
        return *x;
    }
    each_lane!(x, |v| pow_one(v, y), if v == 0.0 && y > 0.0 { 0.0 } else { libm::powf(v, y) })
}

/// Lanes whose logarithms are taken once, for more than one power of them.
pub struct Powers<const N: usize> {
    x: [f32; N],
    t1: [f32; N],
    t2: [f32; N],
}

impl<const N: usize> Powers<N> {
    pub fn of(x: &[f32; N]) -> Self {
        let (mut t1, mut t2) = ([0.0; N], [0.0; N]);
        for i in 0..N {
            (t1[i], t2[i]) = pow_log(x[i]);
        }
        Self { x: *x, t1, t2 }
    }

    /// [`powf`].
    pub fn powf(&self, y: f32) -> [f32; N] {
        if y == 1.0 && self.x.iter().all(|v| !v.is_nan()) {
            return self.x;
        }
        let mut out = [0.0; N];
        for i in 0..N {
            out[i] = pow_exp((self.t1[i], self.t2[i]), y);
        }
        for i in 0..N {
            if out[i].is_nan() {
                let v = self.x[i];
                out[i] = if v == 0.0 && y > 0.0 { 0.0 } else { libm::powf(v, y) };
            }
        }
        out
    }

    /// `x^y` per lane, each with its own exponent.
    pub fn powf_each(&self, y: &[f32; N]) -> [f32; N] {
        let mut out = [0.0; N];
        for i in 0..N {
            out[i] = pow_exp((self.t1[i], self.t2[i]), y[i]);
        }
        for i in 0..N {
            if out[i].is_nan() {
                out[i] = libm::powf(self.x[i], y[i]);
            }
        }
        out
    }
}

/// `b^x` per lane.
pub fn pow_of<const N: usize>(b: f32, x: &[f32; N]) -> [f32; N] {
    each_lane!(x, |v| pow_one(b, v), libm::powf(b, v))
}

pub fn log2f<const N: usize>(x: &[f32; N]) -> [f32; N] {
    each_lane!(x, |v| log2_one(v), libm::log2f(v))
}

pub fn logf<const N: usize>(x: &[f32; N]) -> [f32; N] {
    each_lane!(x, |v| ln_one(v), libm::logf(v))
}

pub fn expf<const N: usize>(x: &[f32; N]) -> [f32; N] {
    each_lane!(x, |v| exp_one(v), libm::expf(v))
}

pub fn cbrtf<const N: usize>(x: &[f32; N]) -> [f32; N] {
    each_lane!(x, |v| cbrt_one(v), libm::cbrtf(v))
}

/// `f` of every lane.
#[inline(always)]
pub fn map<const N: usize>(x: &[f32; N], f: impl Fn(f32) -> f32) -> [f32; N] {
    let mut out = [0.0; N];
    for (o, v) in out.iter_mut().zip(x) {
        *o = f(*v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    type Lane = [f32; LANES];

    /// Every `step`-th float (all signs, sizes, infinities and NaNs) through `lanes` and `one`.
    fn same(step: usize, lanes: impl Fn(&Lane) -> Lane, one: impl Fn(f32) -> f32) {
        let mut bits = (0..=u32::MAX).step_by(step);
        loop {
            let mut x = [1.0; LANES];
            let mut n = 0;
            for (v, b) in x.iter_mut().zip(&mut bits) {
                *v = f32::from_bits(b);
                n += 1;
            }
            for (v, got) in x.iter().zip(lanes(&x)).take(n) {
                let want = one(*v);
                assert!(got.to_bits() == want.to_bits() || (got.is_nan() && want.is_nan()), "{v:e}: {got:e}, not {want:e}");
            }
            if n < LANES {
                return;
            }
        }
    }

    /// Coprime to the powers of two, so the samples cover every exponent and all low bits.
    const STEP: usize = 4099;

    #[test]
    fn lanes_give_the_bits_libm_gives() {
        same(STEP, log2f, libm::log2f);
        same(STEP, logf, libm::logf);
        same(STEP, expf, libm::expf);
        same(STEP, cbrtf, libm::cbrtf);
        same(STEP, |x| pow_of(10.0, x), |v| libm::powf(10.0, v));
        for y in [0.0, 0.5, 1.0, 2.0, -1.0, 1.0 / 2.4, 2.4, 1.6, 0.87, 1.13, -2.3, 3.0, -0.01, 40.0, 1e9, f32::NAN, f32::INFINITY] {
            same(STEP * 16, |x| powf(x, y), |v| libm::powf(v, y));
            same(STEP * 16, |x| Powers::of(x).powf(y), |v| libm::powf(v, y));
            same(STEP * 16, |x| Powers::of(x).powf_each(&[y; LANES]), |v| libm::powf(v, y));
        }
    }

    #[test]
    #[ignore = "every float there is: minutes"]
    fn lanes_give_the_bits_libm_gives_for_every_float() {
        same(1, log2f, libm::log2f);
        same(1, logf, libm::logf);
        same(1, expf, libm::expf);
        same(1, cbrtf, libm::cbrtf);
        same(1, |x| pow_of(10.0, x), |v| libm::powf(10.0, v));
        for y in [1.0 / 2.4, 2.4, 1.6, 0.87] {
            same(1, |x| powf(x, y), |v| libm::powf(v, y));
        }
    }
}
