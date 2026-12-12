//! Stage 10: the film look table, a stock's colour rendition beyond what a 3×3 can do.
//!
//! Like the hue/saturation tables of DNG camera profiles, it is indexed by hue and saturation
//! of linear RGB in HSV form and gives a hue shift and a saturation scale. Value (the largest
//! channel) is kept, so exposure is untouched, and a grey (saturation 0) cannot move. Hue wraps;
//! saturation is clamped to the table's range; entries are blended bilinearly.

/// One table entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookEntry {
    /// Degrees added to the hue.
    pub hue_shift: f32,
    /// Factor on the saturation.
    pub sat_scale: f32,
}

impl LookEntry {
    pub const IDENTITY: LookEntry = LookEntry { hue_shift: 0.0, sat_scale: 1.0 };
}

/// A table of `hues × sats` entries, row-major by hue. Hue `i` sits at `360·i/hues` degrees;
/// saturation `j` at `j/(sats−1)` (saturation 0 to 1).
#[derive(Clone, Debug, PartialEq)]
pub struct LookTable {
    pub hues: usize,
    pub sats: usize,
    pub entries: Vec<LookEntry>,
}

impl LookTable {
    /// The table that changes nothing.
    pub fn identity(hues: usize, sats: usize) -> Self {
        let (hues, sats) = (hues.max(1), sats.max(2));
        Self { hues, sats, entries: vec![LookEntry::IDENTITY; hues * sats] }
    }

    /// A table from a function of (hue in degrees, saturation 0..1).
    pub fn from_fn(hues: usize, sats: usize, f: impl Fn(f32, f32) -> LookEntry) -> Self {
        let (hues, sats) = (hues.max(1), sats.max(2));
        let mut entries = Vec::with_capacity(hues * sats);
        for i in 0..hues {
            for j in 0..sats {
                entries.push(f(360.0 * i as f32 / hues as f32, j as f32 / (sats - 1) as f32));
            }
        }
        Self { hues, sats, entries }
    }

    fn at(&self, i: usize, j: usize) -> LookEntry {
        self.entries.get(i * self.sats + j).copied().unwrap_or(LookEntry::IDENTITY)
    }

    /// The entry at hue `h` (degrees) and saturation `s`.
    pub fn lookup(&self, h: f32, s: f32) -> LookEntry {
        let hf = (h.rem_euclid(360.0) / 360.0) * self.hues as f32;
        let i0 = (hf.floor() as usize) % self.hues;
        let i1 = (i0 + 1) % self.hues;
        let fh = hf - hf.floor();
        let sf = s.clamp(0.0, 1.0) * (self.sats - 1) as f32;
        let j0 = (sf.floor() as usize).min(self.sats - 1);
        let j1 = (j0 + 1).min(self.sats - 1);
        let fs = sf - j0 as f32;
        let lerp = |a: LookEntry, b: LookEntry, t: f32| LookEntry {
            hue_shift: a.hue_shift + (b.hue_shift - a.hue_shift) * t,
            sat_scale: a.sat_scale + (b.sat_scale - a.sat_scale) * t,
        };
        lerp(lerp(self.at(i0, j0), self.at(i0, j1), fs), lerp(self.at(i1, j0), self.at(i1, j1), fs), fh)
    }

    /// Apply to linear RGB. Pixels with no positive channel or no saturation pass unchanged.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [h, s, v] = hsv(rgb);
        if v <= 0.0 || s <= 0.0 {
            return rgb;
        }
        let e = self.lookup(h, s);
        rgb_of_hsv(h + e.hue_shift, (s * e.sat_scale).max(0.0), v)
    }
}

/// Hue (degrees), saturation and value of linear RGB. Saturation can exceed 1 when a channel is
/// negative (outside the gamut); the inverse gives that colour back.
pub fn hsv(c: [f32; 3]) -> [f32; 3] {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let d = max - min;
    if max <= 0.0 || d <= 0.0 {
        return [0.0, 0.0, max];
    }
    let h = if max == c[0] {
        60.0 * ((c[1] - c[2]) / d)
    } else if max == c[1] {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    [h.rem_euclid(360.0), d / max, max]
}

/// Linear RGB of hue (degrees), saturation and value.
pub fn rgb_of_hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(360.0) / 60.0;
    let sector = h6.floor();
    let f = h6 - sector;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match sector as u32 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}
