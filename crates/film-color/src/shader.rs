//! The pipeline as a WGSL compute shader, a twin of [`crate::Compiled::apply`].
//!
//! Bindings: 0 the uniform block from [`crate::Compiled::uniforms`], 1 input pixels (`vec4`,
//! alpha passed through), 2 output pixels, 3 the look table from
//! [`crate::Compiled::look_data`] (one zero entry when there is none: WGSL needs a non-empty
//! buffer). The CPU code is the reference; the shader is checked to compile (naga), not yet run
//! on a GPU against it.

pub const WGSL: &str = r#"
struct Params {
    misc: vec4<f32>,      // transfer kind, transfer gamma, toe, presat
    inv_base: vec4<f32>,
    unmix0: vec4<f32>,
    unmix1: vec4<f32>,
    unmix2: vec4<f32>,
    gamma: vec4<f32>,
    stretch: vec4<f32>,
    offset: vec4<f32>,
    work0: vec4<f32>,
    work1: vec4<f32>,
    work2: vec4<f32>,
    tone: vec4<f32>,      // kind, contrast, k, has look
    look: vec4<f32>,      // hues, sats
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> look: array<vec2<f32>>;

const LN10: f32 = 2.302585093;
const X_MIN: f32 = -8.0;
const MIN_T: f32 = 1e-5;

fn log10f(x: f32) -> f32 { return log(x) / LN10; }
fn exp10f(x: f32) -> f32 { return exp(x * LN10); }

fn decode(v: f32) -> f32 {
    let a = abs(v);
    var l = a;
    if (p.misc.x == 1.0) {
        if (a <= 0.04045) { l = a / 12.92; } else { l = pow((a + 0.055) / 1.055, 2.4); }
    } else if (p.misc.x == 2.0) {
        l = pow(a, p.misc.y);
    }
    return select(l, -l, v < 0.0);
}

fn layer_exposure(d: f32, g: f32, toe: f32) -> f32 {
    let gg = max(g, 1e-3);
    if (toe <= 0.0) { return max(d / gg, X_MIN); }
    let v = d / (gg * toe);
    if (v <= 0.0) { return X_MIN; }
    var x: f32;
    if (v > 1.0) { x = toe * (v + log10f(1.0 - exp10f(-v))); } else { x = toe * log10f(exp10f(v) - 1.0); }
    return max(x, X_MIN);
}

fn hsv(c: vec3<f32>) -> vec3<f32> {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let d = mx - mn;
    if (mx <= 0.0 || d <= 0.0) { return vec3<f32>(0.0, 0.0, mx); }
    var h: f32;
    if (mx == c.r) { h = 60.0 * ((c.g - c.b) / d); }
    else if (mx == c.g) { h = 60.0 * ((c.b - c.r) / d + 2.0); }
    else { h = 60.0 * ((c.r - c.g) / d + 4.0); }
    h = h - 360.0 * floor(h / 360.0);
    return vec3<f32>(h, d / mx, mx);
}

fn rgb_of_hsv(h: f32, s: f32, v: f32) -> vec3<f32> {
    let hh = h - 360.0 * floor(h / 360.0);
    let h6 = hh / 60.0;
    let sector = floor(h6);
    let f = h6 - sector;
    let pp = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let k = u32(sector);
    if (k == 0u) { return vec3<f32>(v, t, pp); }
    if (k == 1u) { return vec3<f32>(q, v, pp); }
    if (k == 2u) { return vec3<f32>(pp, v, t); }
    if (k == 3u) { return vec3<f32>(pp, q, v); }
    if (k == 4u) { return vec3<f32>(t, pp, v); }
    return vec3<f32>(v, pp, q);
}

fn look_at(i: u32, j: u32) -> vec2<f32> {
    return look[i * u32(p.look.y) + j];
}

fn apply_look(c: vec3<f32>) -> vec3<f32> {
    let q = hsv(c);
    if (q.z <= 0.0 || q.y <= 0.0) { return c; }
    let hues = u32(p.look.x);
    let sats = u32(p.look.y);
    let hf = (q.x / 360.0) * f32(hues);
    let i0 = u32(floor(hf)) % hues;
    let i1 = (i0 + 1u) % hues;
    let fh = hf - floor(hf);
    let sf = clamp(q.y, 0.0, 1.0) * f32(sats - 1u);
    let j0 = min(u32(floor(sf)), sats - 1u);
    let j1 = min(j0 + 1u, sats - 1u);
    let fs = sf - f32(j0);
    let e = mix(mix(look_at(i0, j0), look_at(i0, j1), fs), mix(look_at(i1, j0), look_at(i1, j1), fs), fh);
    return rgb_of_hsv(q.x + e.x, max(q.y * e.y, 0.0), q.z);
}

fn print_curve(v: f32, c: f32, k: f32) -> f32 {
    if (v <= 0.0) { return 0.0; }
    return 1.0 / (1.0 + pow(k / v, c));
}

fn apply_tone(rgb: vec3<f32>) -> vec3<f32> {
    if (p.tone.x == 0.0) { return rgb; }
    let q = max(rgb, vec3<f32>(0.0));
    let mx = max(q.r, max(q.g, q.b));
    let mn = min(q.r, min(q.g, q.b));
    let tmax = print_curve(mx, p.tone.y, p.tone.z);
    let tmin = print_curve(mn, p.tone.y, p.tone.z);
    if (mx - mn <= 1e-12) { return vec3<f32>(tmax); }
    return vec3<f32>(tmin) + (tmax - tmin) * (q - vec3<f32>(mn)) / (mx - mn);
}

fn convert(px: vec3<f32>) -> vec3<f32> {
    let s = vec3<f32>(decode(px.r), decode(px.g), decode(px.b)) * p.inv_base.xyz;
    let d = -vec3<f32>(log10f(max(s.r, MIN_T)), log10f(max(s.g, MIN_T)), log10f(max(s.b, MIN_T)));
    let a = vec3<f32>(dot(p.unmix0.xyz, d), dot(p.unmix1.xyz, d), dot(p.unmix2.xyz, d));
    let toe = p.misc.z;
    let x = vec3<f32>(layer_exposure(a.r, p.gamma.r, toe), layer_exposure(a.g, p.gamma.g, toe), layer_exposure(a.b, p.gamma.b, toe));
    let y = p.stretch.xyz * x + p.offset.xyz;
    let m = (y.r + y.g + y.b) / 3.0;
    let ys = vec3<f32>(m) + p.misc.w * (y - vec3<f32>(m));
    let e = vec3<f32>(exp10f(ys.r), exp10f(ys.g), exp10f(ys.b));
    var w = vec3<f32>(dot(p.work0.xyz, e), dot(p.work1.xyz, e), dot(p.work2.xyz, e));
    if (p.tone.w != 0.0) { w = apply_look(w); }
    return apply_tone(w);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= arrayLength(&src)) { return; }
    let px = src[i];
    dst[i] = vec4<f32>(convert(px.rgb), px.a);
}
"#;
