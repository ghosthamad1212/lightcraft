// Convert Negative on the device: the twin of `lightcraft_film::Converter` (linear samples) inside
// `negative::Stage`. The CPU path is the reference; keep them in step (tests/it/equivalence.rs).
// Bindings: a (scan, linear Rec.2020), b, c, dst. P[0] = pixel count; P[1..10] into the scan space,
// P[10..19] back; then `Converter::shader_params` (offsets F_*, from `lightcraft_film::shader`).

const BASE: u32 = 19u;

fn w(at: u32) -> f32 {
    return bitcast<f32>(P[BASE + at]);
}

fn w3(at: u32) -> vec3<f32> {
    return vec3<f32>(w(at), w(at + 1u), w(at + 2u));
}

fn on(at: u32) -> bool {
    return P[BASE + at] != 0u;
}

fn mat(at: u32) -> array<vec3<f32>, 3> {
    return array<vec3<f32>, 3>(
        vec3<f32>(pf(at), pf(at + 1u), pf(at + 2u)),
        vec3<f32>(pf(at + 3u), pf(at + 4u), pf(at + 5u)),
        vec3<f32>(pf(at + 6u), pf(at + 7u), pf(at + 8u)),
    );
}

// `x^y` for x ≥ 0 (0 stays 0: the callers' exponents are positive).
fn pw(x: f32, y: f32) -> f32 {
    if (x <= 0.0) {
        return 0.0;
    }
    return pow(x, y);
}

fn pw3(x: vec3<f32>, y: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(pw(x.x, y.x), pw(x.y, y.y), pw(x.z, y.z));
}

// A sample inside 0..1 (not a number: 0).
fn unit(v: f32) -> f32 {
    if ((bitcast<u32>(v) & 0x7f800000u) == 0x7f800000u) {
        return 0.0;
    }
    return clamp(v, 0.0, 1.0);
}

fn mean3(v: vec3<f32>) -> f32 {
    return (v.x + v.y + v.z) / 3.0;
}

fn lum709(c: vec3<f32>) -> f32 {
    return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
}

fn smooth01(x: f32) -> f32 {
    let t = clamp(x, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn srgb_enc(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    if (x <= 0.0031308) {
        return x * 12.92;
    }
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}

fn srgb_dec(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    if (x <= 0.04045) {
        return x / 12.92;
    }
    return pow((x + 0.055) / 1.055, 2.4);
}

// The relative exposure behind a scan value, before its floor at 1.
fn exposure_raw(t: vec3<f32>) -> vec3<f32> {
    let x = max(t, vec3<f32>(MIN_T));
    return w3(F_LEV_FACTOR) * vec3<f32>(
        pow(x.x, -w(F_LEV_EXPONENT)),
        pow(x.y, -w(F_LEV_EXPONENT + 1u)),
        pow(x.z, -w(F_LEV_EXPONENT + 2u)),
    );
}

// `Colour::apply`.
fn colour(v: vec3<f32>) -> vec3<f32> {
    if (on(F_K_IDENTITY)) {
        return v;
    }
    var p = v * w3(F_K_GAINS);
    if (on(F_K_MIXES)) {
        p = vec3<f32>(
            dot(w3(F_K_MATRIX), p),
            dot(w3(F_K_MATRIX + 3u), p),
            dot(w3(F_K_MATRIX + 6u), p),
        );
    }
    let y = max(lum709(p), 0.0);
    var x = vec3<f32>(y) + (p - vec3<f32>(y)) * w(F_K_PRESAT);
    if (on(F_K_WEIGHTED)) {
        let yl = sqrt(y);
        let cy = clamp(yl, 0.0, 1.0);
        let w_mid = 4.0 * cy * (1.0 - cy);
        let w_low = smooth01((0.35 - yl) / 0.35);
        x *= vec3<f32>(1.0) + (w3(F_K_MIDS) - vec3<f32>(1.0)) * w_mid;
        x *= vec3<f32>(1.0) + (w3(F_K_TINT) - vec3<f32>(1.0)) * w_low;
    }
    return max(x, vec3<f32>(0.0));
}

// `Converter::graded`: colour, monochrome, the white and black points.
fn graded(v: vec3<f32>) -> vec3<f32> {
    var p = colour(v);
    if (on(F_MONOCHROME)) {
        p = vec3<f32>(max(lum709(p), 0.0));
    }
    var x = p * w(F_WHITE_GAIN);
    let b = w(F_BLACK_POINT);
    if (b > 0.0) {
        x = vec3<f32>(b) + x * (1.0 - b);
    } else if (b < 0.0) {
        x = (x + vec3<f32>(b)) / (1.0 + b);
    }
    let top = vec3<f32>(w(F_CEILING));
    x = clamp(x, vec3<f32>(0.0), top);
    return clamp(x * w3(F_POST_GAIN), vec3<f32>(0.0), top);
}

fn sigmoid(x: f32) -> f32 {
    return 1.0 / (1.0 + exp(-x));
}

fn s_curve(y: f32, k: f32) -> f32 {
    if (k > 1e-6) {
        let half_k = sigmoid(k * 0.5) - 0.5;
        return clamp(0.5 + 0.5 * (sigmoid(k * (y - 0.5)) - 0.5) / half_k, 0.0, 1.0);
    }
    if (k < -1e-6) {
        return y + (0.5 - y) * (-k / MAX_STEEPNESS);
    }
    return y;
}

fn compress_top(t: f32, a: f32) -> f32 {
    return t * (1.0 + a) / (1.0 + a * t);
}

fn compress_bottom(t: f32, a: f32) -> f32 {
    return 1.0 - compress_top(1.0 - t, a);
}

// `tone::Curve::apply`.
fn tone_curve(v: f32) -> f32 {
    let x = clamp(v, 0.0, 1.0);
    if (on(F_C_IDENTITY)) {
        return x;
    }
    let k_lo = w(F_C_K_LO);
    let k_hi = w(F_C_K_HI);
    var y = s_curve(x, k_lo);
    if (abs(k_lo - k_hi) > 1e-6) {
        let s = smooth01((x - 0.3) / 0.4);
        y = y * (1.0 - s) + s_curve(x, k_hi) * s;
    }
    y += w(F_C_DARKS) * 3.0 * y * (1.0 - y) * (1.0 - y);
    y += w(F_C_LIGHTS) * 3.0 * y * y * (1.0 - y);
    y = clamp(y, 0.0, 1.0);
    let expand_lows = w(F_C_EXPAND_LOWS);
    if (expand_lows > 0.0 && y > 0.0 && y < 0.5) {
        y = compress_top(y / 0.5, expand_lows) * 0.5;
    }
    let expand_highs = w(F_C_EXPAND_HIGHS);
    if (expand_highs > 0.0 && y > 0.5 && y < 1.0) {
        y = 0.5 + compress_bottom((y - 0.5) / 0.5, expand_highs) * 0.5;
    }
    let glow = w(F_C_GLOW);
    if (glow > 0.0 && y > 0.5 && y < 1.0) {
        y = 0.5 + compress_top((y - 0.5) / 0.5, glow) * 0.5;
    }
    let soft_lows = w(F_C_SOFT_LOWS);
    if (soft_lows > 0.0 && y > 0.0 && y < 0.3) {
        y = compress_bottom(y / 0.3, soft_lows) * 0.3;
    }
    let soft_highs = w(F_C_SOFT_HIGHS);
    if (soft_highs > 0.0 && y > 0.7 && y < 1.0) {
        y = 0.7 + compress_top((y - 0.7) / (1.0 - 0.7), soft_highs) * (1.0 - 0.7);
    }
    let lift = w(F_C_LIFT);
    let ceiling = w(F_C_CEILING);
    if (lift > 0.0 || ceiling < 1.0) {
        y = lift + y * (ceiling - lift);
    }
    return clamp(y, 0.0, 1.0);
}

// `frame::Curve::apply`.
fn frame_curve(v: f32) -> f32 {
    let u = clamp(v, 0.0, 1.0);
    var i = 0u;
    for (var k = 1u; k < 4u; k++) {
        if (u > w(F_FR_X + k)) {
            i += 1u;
        }
    }
    let h = w(F_FR_X + i + 1u) - w(F_FR_X + i);
    let t = (u - w(F_FR_X + i)) / h;
    let t2 = t * t;
    let t3 = t * t * t;
    let y = (2.0 * t3 - 3.0 * t2 + 1.0) * w(F_FR_Y + i)
        + (t3 - 2.0 * t2 + t) * h * w(F_FR_SLOPE + i)
        + (-2.0 * t3 + 3.0 * t2) * w(F_FR_Y + i + 1u)
        + (t3 - t2) * h * w(F_FR_SLOPE + i + 1u);
    return clamp(y, 0.0, 1.0);
}

// `Toning::apply`.
fn toning(c: vec3<f32>) -> vec3<f32> {
    if (on(F_T_IDENTITY)) {
        return c;
    }
    let y = mean3(c);
    let hi_reach = clamp(w(F_T_HIGHS_REACH), 0.05, 1.0);
    let lo_reach = clamp(w(F_T_LOWS_REACH), 0.05, 1.0);
    let w_hi = smooth01((y - (1.0 - hi_reach)) / hi_reach);
    let w_lo = smooth01((lo_reach - y) / lo_reach);
    let v = vec3<f32>(y) + (c - vec3<f32>(y)) * w(F_T_SATURATION);
    return clamp(v + w3(F_T_HIGHS) * w_hi + w3(F_T_LOWS) * w_lo, vec3<f32>(0.0), vec3<f32>(1.0));
}

// `Print::density` of one channel.
fn density1(q: f32) -> f32 {
    let span = w(F_PR_SPAN);
    let x = max(q, -BELOW_BLACK / span);
    return log2(1.0 + x * span) / w(F_PR_STOPS);
}

fn density(q: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(density1(q.x), density1(q.y), density1(q.z));
}

fn depth_below_key(m: f32) -> f32 {
    let key = w(F_PR_KEY);
    return clamp((key - m) / key, 0.0, 1.0);
}

// `Print::apply`.
fn print_apply(dens: vec3<f32>) -> vec3<f32> {
    let key = w(F_PR_KEY);
    let top = w(F_PR_TOP);
    let lift = w(F_PR_LIFT);
    let x_mid = w(F_PR_X_MID);
    let contrast = w(F_PR_CONTRAST);
    let dmax = w(F_PR_DMAX);
    let dark = clamp((THIN_KEY - key) / THIN_SPAN, 0.0, 1.0);
    let short_of = max(X_DEEPEST - (x_mid - lift + contrast * key), 0.0);
    let d = dens + w3(F_PR_FILTRATION);
    let m = mean3(d);
    let h = clamp((m - key) / top, 0.0, 1.0);
    let fade = clamp(m / SHADOW, 0.0, 1.0) * (1.0 - HIGHLIGHT_COLOUR * h);
    let depth = depth_below_key(m);
    let shadow = 1.0 + SHADOW_COLOUR * depth * depth * clamp(m / SHADOW_COLOUR_FLOOR, 0.0, 1.0);
    let gain = w(F_PR_COLOUR) * fade * shadow;
    let deepest = clamp((DEEPEST_HI - m) / (DEEPEST_HI + DEEPEST_LO), 0.0, 1.0);
    let deepen = short_of * deepest * deepest;
    var rolled = 1.0;
    if (m - key > 0.0) {
        rolled = (m - key) / top;
    }
    // `crosstalk`
    let rg = (d.x - d.y) * RED_GREEN;
    let yb0 = (d.x + d.y) / 2.0 - d.z;
    var extra = -rg * CROSSTALK_COOL;
    if (rg > 0.0) {
        extra = rg * (CROSSTALK_WARM + DARK_WARM_YELLOW * dark * w(F_PR_WARM));
    }
    let yb = yb0 * (YELLOW_BLUE + DARK_YB * dark) + extra;
    let u = vec3<f32>(m + yb / 3.0 + rg / 2.0, m + yb / 3.0 - rg / 2.0, m - 2.0 * yb / 3.0);

    rolled = pw(rolled, SHOULDER);
    let dm = m - key;
    var tone = contrast * dm;
    if (dm > 0.0) {
        tone = w(F_PR_HIGHLIGHTS) * rolled * top;
    }
    let x = -w(F_PR_STEEP) * (vec3<f32>(x_mid + deepen - lift - tone) - gain * (u - vec3<f32>(m)));
    let e = exp(clamp(x, vec3<f32>(-80.0), vec3<f32>(80.0)));
    let above = -(vec3<f32>(DMIN) + vec3<f32>(dmax - DMIN) / (vec3<f32>(1.0) + e) - vec3<f32>(DMIN));
    return clamp(pow(vec3<f32>(10.0), above), vec3<f32>(0.0), vec3<f32>(1.0));
}

// `Second::apply`.
fn second_print(scan: vec3<f32>) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        let v = dot(w3(F_S_UNMIX + 3u * ch), scan);
        light[ch] = log2(select(SECOND_FLOOR, v, v > SECOND_FLOOR));
    }
    var c = vec3<f32>(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        let u = (-light[ch] - w(F_S_THIN + ch)) * w(F_S_SCALE + ch);
        let x = clamp((u - CURVE_FROM) / (CURVE_TO - CURVE_FROM) * 12.0, 0.0, 12.0);
        let i = min(u32(x), 11u);
        let lo = w(F_S_CURVE + 13u * ch + i);
        let hi = w(F_S_CURVE + 13u * ch + i + 1u);
        c[ch] = lo + (hi - lo) * (x - f32(i));
    }
    var out = vec3<f32>(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        let v = clamp(dot(w3(F_S_MIX + 3u * ch), c), 0.0, 1.0);
        out[ch] = v * v * v;
    }
    return out;
}

fn cbrt3(v: vec3<f32>) -> vec3<f32> {
    let x = max(v, vec3<f32>(0.0));
    return vec3<f32>(pw(x.x, 1.0 / 3.0), pw(x.y, 1.0 / 3.0), pw(x.z, 1.0 / 3.0));
}

// `second::mixed`.
fn mixed(first: vec3<f32>, other: vec3<f32>) -> vec3<f32> {
    let f = cbrt3(first);
    let s = cbrt3(other);
    let t = clamp(mean3(f) / SECOND_DARK, 0.0, 1.0);
    let share = (1.0 - FIRST_SHARE) * t * t * (3.0 - 2.0 * t);
    let v = f + (s - f) * share;
    return v * v * v;
}

// `Converter::printed`.
fn printed(p: vec3<f32>, neg: vec3<f32>) -> vec3<f32> {
    let gamma = w3(F_GAMMA);
    let positive = max(p, vec3<f32>(0.0));
    var d = density(pw3(positive, gamma));
    if (on(F_AUTO_BALANCE)) {
        let g0 = cbrt(gamma.x * gamma.y * gamma.z);
        let dg = vec3<f32>(log(gamma.x / g0), log(gamma.y / g0), log(gamma.z / g0));
        let most = max((dg.x + dg.y) / 2.0 - dg.z, 0.0) * SHADOW_WARMTH;
        let warm = most * depth_below_key(mean3(d));
        if (warm > 0.0) {
            let ease = dg - vec3<f32>(warm / 3.0, warm / 3.0, -2.0 * warm / 3.0);
            d = density(pw3(positive, g0 * exp(ease)));
        }
    }
    // film thinner than the black point: the levels clip it to 0, the paper still tells it apart
    if (any(p <= vec3<f32>(0.0))) {
        let raw = exposure_raw(neg);
        let thin = density(min((raw - vec3<f32>(1.0)) * w(F_LEV_SCALE), vec3<f32>(0.0)));
        d = select(d, thin, p <= vec3<f32>(0.0));
    }
    var y = print_apply(d);
    if (on(F_HAS_SECOND)) {
        var s = graded(second_print(neg) * w3(F_S_GAIN));
        let b = w(F_S_BRIGHTNESS);
        if (b != 1.0) {
            s = pw3(s, vec3<f32>(b));
        }
        y = mixed(y, s);
    }
    var out = vec3<f32>(tone_curve(srgb_enc(y.x)), tone_curve(srgb_enc(y.y)), tone_curve(srgb_enc(y.z)));
    out = toning(out);
    return vec3<f32>(srgb_dec(out.x), srgb_dec(out.y), srgb_dec(out.z));
}

// `Converter::encoded` of one channel.
fn encoded(p: f32, ch: u32) -> f32 {
    let g = w(F_GAMMA + ch);
    var x = 0.0;
    if (on(F_HAS_FRAME)) {
        let stops = w(F_FR_STOPS);
        let q = pw(max(p, 0.0), g);
        x = frame_curve(log2(1.0 + q * (exp2(stops) - 1.0)) / stops);
    } else {
        let v = clamp(p, 0.0, 1.0);
        if (v <= w(F_KNEE + ch)) {
            x = 12.92 * pw(v, g);
        } else {
            x = 1.055 * pw(v, g / 2.4) - 0.055;
        }
    }
    return tone_curve(x);
}

// `Converter::convert` of one linear scan sample.
fn convert(neg: vec3<f32>) -> vec3<f32> {
    let e = max(exposure_raw(neg), vec3<f32>(1.0));
    let levelled = clamp((e - vec3<f32>(1.0)) * w(F_LEV_SCALE), vec3<f32>(0.0), vec3<f32>(LEVELS_CAP));
    let p = graded(levelled);
    if (on(F_HAS_PRINT)) {
        return printed(p, neg);
    }
    if (!on(F_HAS_FRAME) && on(F_C_IDENTITY) && on(F_T_IDENTITY)) {
        return pw3(p, w3(F_GAMMA));
    }
    let out = toning(vec3<f32>(encoded(p.x, 0u), encoded(p.y, 1u), encoded(p.z, 2u)));
    return vec3<f32>(srgb_dec(out.x), srgb_dec(out.y), srgb_dec(out.z));
}

@compute @workgroup_size(256)
fn film_k(@builtin(global_invocation_id) g: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>) {
    let i = lin_index(g, nw);
    if (i >= pu(0u)) {
        return;
    }
    let src = vec3<f32>(a[3u * i], a[3u * i + 1u], a[3u * i + 2u]);
    let scan = mul3(mat(1u), src);
    let neg = vec3<f32>(unit(scan.x), unit(scan.y), unit(scan.z));
    let out = mul3(mat(10u), convert(neg));
    dst[3u * i] = out.x;
    dst[3u * i + 1u] = out.y;
    dst[3u * i + 2u] = out.z;
}

fn not_finite(c: vec3<f32>) -> bool {
    return any((bitcast<vec3<u32>>(c) & vec3<u32>(0x7f800000u)) == vec3<u32>(0x7f800000u));
}

// `negative::warmed`.
fn warmed(c: vec3<f32>, gain: f32) -> vec3<f32> {
    let weights = vec3<f32>(0.2627, 0.678, 0.0593);
    let out = vec3<f32>(c.x, c.y, c.z * gain);
    let before = dot(weights, c);
    let after = dot(weights, out);
    if (before > 0.0 && after > 0.0) {
        return out * before / after;
    }
    return out;
}

// `negative::toward_frame`: a (the paper print) drawn toward b (the frame read by itself).
// P[1] = how far in lightness, P[2] = in colour, P[3] = how strong b's colour, P[4] = the warmth.
@compute @workgroup_size(256)
fn film_frame_k(@builtin(global_invocation_id) g: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>) {
    let i = lin_index(g, nw);
    if (i >= pu(0u)) {
        return;
    }
    let own = vec3<f32>(a[3u * i], a[3u * i + 1u], a[3u * i + 2u]);
    let other = vec3<f32>(b[3u * i], b[3u * i + 1u], b[3u * i + 2u]);
    let p = oklab(own);
    let f = oklab(other);
    let l = p.x + pf(1u) * (f.x - p.x);
    let kp = (1.0 - pf(2u)) * clamp(l / max(p.x, 0.05), 0.0, 1.5);
    let kf = pf(2u) * pf(3u) * clamp(l / max(f.x, 0.05), 0.0, 1.5);
    var out = oklab_inv(vec3<f32>(l, kp * p.y + kf * f.y, kp * p.z + kf * f.z));
    if (not_finite(out)) {
        out = own;
    }
    out = warmed(out, pf(4u));
    dst[3u * i] = out.x;
    dst[3u * i + 1u] = out.y;
    dst[3u * i + 2u] = out.z;
}

// `negative::with_colour_of`: a (own) with its colour drawn toward b's (the paper print's).
// P[1] = how far, P[2] = how strong, P[3] = the warmth.
@compute @workgroup_size(256)
fn film_colour_k(@builtin(global_invocation_id) g: vec3<u32>, @builtin(num_workgroups) nw: vec3<u32>) {
    let i = lin_index(g, nw);
    if (i >= pu(0u)) {
        return;
    }
    let own = vec3<f32>(a[3u * i], a[3u * i + 1u], a[3u * i + 2u]);
    let other = vec3<f32>(b[3u * i], b[3u * i + 1u], b[3u * i + 2u]);
    let o = oklab(own);
    let t = oklab(other);
    let k = pf(2u) * clamp(o.x / max(t.x, 0.05), 0.0, 1.5);
    var out = oklab_inv(vec3<f32>(o.x, o.y + pf(1u) * (k * t.y - o.y), o.z + pf(1u) * (k * t.z - o.z)));
    if (not_finite(out)) {
        out = own;
    }
    out = warmed(out, pf(3u));
    dst[3u * i] = out.x;
    dst[3u * i + 1u] = out.y;
    dst[3u * i + 2u] = out.z;
}
