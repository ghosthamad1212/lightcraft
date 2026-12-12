//! The pipeline: [`Settings`] (one frame's stored edit) and a [`FilmProfile`] compile into
//! [`Compiled`], which converts pixels with no further decisions.

use crate::look::LookTable;
use crate::profile::{FilmProfile, xyz_d50_to_working};
use crate::source::{ScanSource, Transfer};
use crate::tone::{self, Tone};
use crate::{M3, MIN_TRANSMITTANCE, curve, exp10, mul3};

/// log10 of 2: one stop in log10 exposure.
pub const STOP: f32 = core::f32::consts::LOG10_2;

/// One frame's conversion settings. The analysis fills `base`, `balance`, `exposure` and (in
/// per-frame levels mode) `stretch` and `pivot`; the user's controls are `exposure_stops`,
/// `presat`, `scene_kelvin` and `tone`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub source: ScanSource,
    /// Linear scan value of the bare film base (after stage 0).
    pub base: [f32; 3],
    /// Per-channel log10 offsets that make a neutral equal in all three channels (stage 5).
    pub balance: [f32; 3],
    /// Common log10 offset that puts the frame's typical tone at mid-grey (stage 5).
    pub exposure: f32,
    /// The user's exposure, in stops.
    pub exposure_stops: f32,
    /// Per-channel stretch of log exposure around `pivot` (1: the profile's gammas as they are).
    pub stretch: [f32; 3],
    pub pivot: [f32; 3],
    /// Pre-saturation (stage 6): 1 is none, 0 grey, above 1 more colour.
    pub presat: f32,
    /// Colour temperature of the light the scene was shot in, for the forward matrix.
    pub scene_kelvin: f64,
    pub tone: Tone,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: ScanSource::Camera,
            base: [1.0; 3],
            balance: [0.0; 3],
            exposure: 0.0,
            exposure_stops: 0.0,
            stretch: [1.0; 3],
            pivot: [0.0; 3],
            presat: 1.0,
            scene_kelvin: 5500.0,
            tone: Tone::SceneLinear,
        }
    }
}

/// Stages 0 to 4: scan values to each layer's log10 exposure. This is what analysis measures on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    pub transfer: Transfer,
    pub inv_base: [f32; 3],
    pub unmix: M3,
    pub gamma: [f32; 3],
    pub toe: f32,
}

impl Front {
    pub fn new(profile: &FilmProfile, source: ScanSource, base: [f32; 3]) -> Self {
        Self {
            transfer: source.transfer(),
            inv_base: base.map(|b| 1.0 / b.max(MIN_TRANSMITTANCE)),
            unmix: profile.unmix.to_f32(),
            gamma: profile.gamma,
            toe: profile.toe,
        }
    }

    /// Integral density above base (stages 0 to 2).
    pub fn density(&self, px: [f32; 3]) -> [f32; 3] {
        core::array::from_fn(|c| {
            let t = self.transfer.decode(px[c]) * self.inv_base[c];
            -libm::log10f(t.max(MIN_TRANSMITTANCE))
        })
    }

    /// Log10 exposure of each layer (stages 0 to 4).
    pub fn log_exposure(&self, px: [f32; 3]) -> [f32; 3] {
        let a = mul3(&self.unmix, self.density(px));
        core::array::from_fn(|c| curve::exposure(a[c], self.gamma[c], self.toe))
    }
}

/// The whole pipeline, compiled: plain numbers and an optional table.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    pub front: Front,
    pub stretch: [f32; 3],
    /// Everything stage 5 adds: `pivot·(1 − stretch) + balance + exposure + stops·log10 2`.
    pub offset: [f32; 3],
    pub presat: f32,
    /// Stages 8 and 9: film RGB → XYZ D50 → linear Rec.2020 D65.
    pub to_working: M3,
    pub look: Option<LookTable>,
    pub tone: (u32, f32, f32),
}

impl Compiled {
    pub fn new(profile: &FilmProfile, s: &Settings) -> Self {
        let common = s.exposure + s.exposure_stops * STOP;
        let offset = core::array::from_fn(|c| s.pivot[c] * (1.0 - s.stretch[c]) + s.balance[c] + common);
        let to_working = xyz_d50_to_working().mul(&profile.forward_for(s.scene_kelvin)).to_f32();
        Self {
            front: Front::new(profile, s.source, s.base),
            stretch: s.stretch,
            offset,
            presat: s.presat.max(0.0),
            to_working,
            look: profile.look.clone(),
            tone: s.tone.params(),
        }
    }

    /// Stages 0 to 7: scene-linear film RGB, before any colour matrix (mid-grey 0.18). This is
    /// what [`crate::calibrate`] fits a forward matrix to.
    pub fn film_rgb(&self, px: [f32; 3]) -> [f32; 3] {
        let x = self.front.log_exposure(px);
        let y: [f32; 3] = core::array::from_fn(|c| self.stretch[c] * x[c] + self.offset[c]);
        let m = (y[0] + y[1] + y[2]) / 3.0;
        y.map(|v| exp10(m + self.presat * (v - m)))
    }

    /// The positive in linear Rec.2020 D65 (stages 0 to 11).
    pub fn apply(&self, px: [f32; 3]) -> [f32; 3] {
        let w = mul3(&self.to_working, self.film_rgb(px));
        let w = match &self.look {
            Some(t) => t.apply(w),
            None => w,
        };
        tone::apply(self.tone.0, self.tone.1, self.tone.2, w)
    }

    /// Convert a buffer in place.
    pub fn apply_all(&self, pixels: &mut [[f32; 3]]) {
        for p in pixels {
            *p = self.apply(*p);
        }
    }

    /// The uniform block the shader ([`crate::shader::WGSL`]) reads, [`UNIFORM_FLOATS`] long:
    /// vec4 rows `(transfer, transfer gamma, toe, presat)`, `inv_base`, three `unmix` rows,
    /// `gamma`, `stretch`, `offset`, three `to_working` rows, `(tone kind, contrast, k, has
    /// look)` and `(look hues, look sats, 0, 0)`. Kinds are stored as floats.
    pub fn uniforms(&self) -> [f32; UNIFORM_FLOATS] {
        let (tk, tg) = self.front.transfer.code();
        let v3 = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        let (hues, sats) = self.look.as_ref().map_or((0.0, 0.0), |t| (t.hues as f32, t.sats as f32));
        let rows: [[f32; 4]; 13] = [
            [tk as f32, tg, self.front.toe, self.presat],
            v3(self.front.inv_base),
            v3(self.front.unmix[0]),
            v3(self.front.unmix[1]),
            v3(self.front.unmix[2]),
            v3(self.front.gamma),
            v3(self.stretch),
            v3(self.offset),
            v3(self.to_working[0]),
            v3(self.to_working[1]),
            v3(self.to_working[2]),
            [self.tone.0 as f32, self.tone.1, self.tone.2, if self.look.is_some() { 1.0 } else { 0.0 }],
            [hues, sats, 0.0, 0.0],
        ];
        let mut out = [0.0; UNIFORM_FLOATS];
        for (i, r) in rows.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(r);
        }
        out
    }

    /// The look table as `(hue_shift, sat_scale)` pairs for the shader's storage buffer (empty
    /// without a table).
    pub fn look_data(&self) -> Vec<[f32; 2]> {
        self.look.as_ref().map_or_else(Vec::new, |t| t.entries.iter().map(|e| [e.hue_shift, e.sat_scale]).collect())
    }
}

/// Length of [`Compiled::uniforms`].
pub const UNIFORM_FLOATS: usize = 52;
