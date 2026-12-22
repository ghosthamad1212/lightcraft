//! Print density: the positive the way colour paper renders the negative.
//!
//! In an optical print the paper is exposed through the negative, so the log exposure each paper
//! layer receives falls in a straight line with the negative's density in that channel; the
//! paper's own characteristic curve (a toe out of paper white, a straight part steepest in the
//! mid-tones, a shoulder into its maximum density) turns it into print density, and the print is
//! seen as reflectance `10^−(density − paper white)`. That curve is where a film's intended
//! contrast and colour come from: the negative is made to be printed, not looked at.
//!
//! [`Print`] works on the levelled positive of the converter ([`crate::Converter`]), whose log
//! is the negative's density between the black and white points, per channel (the printer's
//! filtration). Three things set it apart from levels and a tone curve:
//!
//! - **Exposure from the meter, not from the white point.** A printer reads the frame's
//!   centre-weighted mean density (the key, [`crate::Measurement::key`]) and exposes the paper
//!   so that it prints as a mid-tone. Highlights land where they fall and roll into paper white;
//!   a lamp does not set the brightness of a face.
//! - **No clip before the curve.** The paper's toe flattens highlights into white and its
//!   shoulder flattens shadows into its black, so channels converge at both ends on their own
//!   and the glow round a light keeps its gradient. Black is the paper's maximum density, not 0.
//! - **Tone and colour apart.** The neutral (the mean of the channels) gets the contrast that
//!   places the key and fills the paper; the channels' differences from it get a fixed gain, so
//!   a dark frame printed harder does not print more saturated. Paper contrast is fixed; it does
//!   not chase a frame's exposure.
//!
//! The curve is a generic chromogenic paper from textbook shapes (paper white density 0.08, a
//! maximum about 2.9 above it on a glossy surface and less on a lustre one, a mid-tone slope of
//! 2.2 per decade of exposure, a longer toe than shoulder), not any product's curve or table.
//!
//! On this fork the constants below (paper maximum, black and white exposures, the low key, the
//! colour gain, the highlight roll-off and the highlight tint) were tuned by comparing whole-roll renders with the
//! repository owner's own scanner-software exports of the same frames, at the owner's request.
//! That is outside the clean-room standard (`standards/clean-room.md` §2.3), so this tuning must
//! not be proposed upstream until a decision there allows it.

use crate::lanes;

/// The most a levelled positive counts below the black point, as a share of the exposure there.
const BELOW_BLACK: f32 = 0.3;
/// Density of the paper white.
const DMIN: f32 = 0.08;

/// The paper's surface, which sets how deep its black goes: a glossy surface reflects little
/// stray light from its blacks, a lustre (pearl) surface scatters some, so its blacks are softer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    #[default]
    Glossy,
    Lustre,
}

impl Surface {
    pub const ALL: [(Surface, &'static str); 2] = [(Surface::Glossy, "glossy"), (Surface::Lustre, "lustre")];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, name)| *name == s).map(|(t, _)| *t)
    }

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _)| *t == self).map_or("glossy", |(_, name)| name)
    }

    /// The paper's maximum density.
    fn dmax(self) -> f32 {
        match self {
            Self::Glossy => 3.0,
            Self::Lustre => 2.4,
        }
    }
}
/// Print density per decade of paper exposure at the middle of the curve.
const SLOPE: f32 = 2.1;
/// The print density a metered key prints at: about 12% of paper white. A frame's mean density
/// is a mean of logs, so it sits below the 18% of an arithmetic mean; printing it at 18% leaves
/// ordinary frames too light.
const GREY: f32 = 1.0;
/// Paper exposure (log10, relative to the curve's centre) the film base must reach at least: the
/// deepest shadows print near the paper's black, not as a grey.
const X_BLACK: f32 = 0.55;
/// Paper exposure (log10) the thinnest film prints at, at least: a print's black is the paper's own,
/// whatever the frame. [`X_BLACK`] alone does not see to it: the contrast is chosen for the roll's
/// grade and the frame is placed by its own key, so a thin frame's black point lands short of it by
/// a different amount on every frame, and its blacks print as a grey.
const X_DEEPEST: f32 = 0.9;
/// Levelled density over which the print falls to [`X_DEEPEST`]: from this far above the black point
/// to this far below it. Film thinner than the black point (the last of the shadows, nearly clear
/// film) keeps its steps down to there. Narrow, so the shadows above keep their brightness.
const DEEPEST: (f32, f32) = (0.05, 0.03);
/// Paper exposure the frame's white point must reach at most: highlights come close to paper
/// white, in the paper's toe, where lamps keep a little density and so their colour.
const X_WHITE: f32 = -1.1;
/// The thinnest key the meter places at the mid-tone, in levelled density. A thinner frame is a
/// dark scene (night, a dim room), not an underexposed day: a printer's correction is limited, so
/// it prints dark, with light only where the lamps are.
const LOW_KEY: f32 = 0.35;
/// Levelled density over which the colour differences fade out toward the black point: the three
/// layers of a print converge into the paper's black, which is neutral.
const SHADOW: f32 = 0.03;
/// The most gain the channels' differences from their mean get, per unit of levelled density:
/// a little more than a normally exposed frame's neutral gets. Up to it the colour follows the
/// neutral, as on paper of one contrast; a thin frame printed harder keeps this, so it does not
/// print more saturated.
const COLOUR_MAX: f32 = 1.6;
/// Bounds on the neutral contrast, per unit of levelled density.
const CONTRAST: (f32, f32) = (1.0, 6.0);
/// The neutral's contrast above the key, as a share of its contrast below: highlights roll off
/// more gently than shadows deepen, as on paper whose toe is long, so lamps and bright walls keep
/// tone and colour instead of burning to white.
const HIGHLIGHTS: f32 = 0.4;

/// How the highlight contrast grows toward the white point: above 1 the tones just above the key
/// stay close to it and the white point is reached late, so bright walls and skin hold tone.
const SHOULDER: f32 = 1.6;
/// The densest key the meter brings down to the mid-tone, in levelled density. A denser frame is a
/// light scene (white clothes, a sunlit wall filling the frame): a printer's correction is limited,
/// so it prints lighter than mid-grey instead of turning the whites grey.
const HIGH_KEY: f32 = 0.55;
/// How much darker than mid-grey a key thinner than [`LOW_KEY`] prints, per unit it falls short:
/// night frames stay night. On a roll the limit itself is where a dark scene is placed: its frames'
/// points already follow their own exposure, and a further step apart prints them unevenly.
const DARK_SCENE: f32 = 0.3;
/// On a roll, paper exposure (log10) by which a frame prints lighter per unit its metered key lies
/// above [`LOW_KEY`]: a lab's meter evens a roll's scenes out only in part, so a light scene (white
/// walls, a bright hall) still prints somewhat lighter than an ordinary one. Below the dark-scene
/// limit the frame is left to [`DARK_SCENE`].
const KEY_FOLLOW: f32 = 0.3;
/// On a roll, the thinnest key that is not a dark scene is at most this many times the roll's
/// key ([`LOW_KEY`] otherwise).
const ROLL_NIGHT: f32 = 1.6;
/// How much denser than its roll (stops of density, mean of the channels) a frame's metered key is
/// when the dark-scene limit begins to give way, and when it is gone. Such a negative got more light
/// than the roll's frames, so it is no night scene, however thin its key reads between the black and
/// white points: ceiling lamps or a window in the picture stretch that range and push an ordinary
/// room's key down it.
const OVER_EXPOSED: (f32, f32) = (0.1, 0.3);
/// Share of the colour gain lost between the key and the white point: highlights desaturate on
/// their way to paper white.
const HIGHLIGHT_COLOUR: f32 = 0.8;
/// Extra colour gain in the shadows, at most this much at the black point: in this model the paper's
/// shoulder squeezes the layers' differences as density rises, so shadows lose most of their colour,
/// while the reference renderings keep shadow colour about as strong as the mid-tones' (1.3–3× ours
/// on every roll). The gain grows with the square of the depth below the key, so mid-tones and the
/// chart's patches hardly move.
const SHADOW_COLOUR: f32 = 2.0;
/// Levelled density below which [`SHADOW_COLOUR`] gives way again: right on the film base the three
/// layers still converge into the paper's neutral black.
const SHADOW_COLOUR_FLOOR: f32 = 0.06;
/// Paper exposure (log10) taken off the yellow (red and green layers against blue) and off the
/// green (green against red) at the white point, growing with the square of the way from the key
/// up to it. The colour fade into paper white leaves highlights a little magenta and blue against
/// the mid-tones; the reference renderings print white walls, shirts and skies clean or slightly
/// warm, so the last stretch toward paper white leans toward green-yellow instead. Roll
/// conversions only (where it was measured), like [`KEY_FOLLOW`]: a single frame keeps neutral
/// whites.
const HIGHLIGHT_TINT: (f32, f32) = (0.025, 0.02);
/// Gain on the yellow–blue difference (the blue layer against the other two) relative to the
/// red–green one: a colour negative's blue layer spans more density than the others, so leaving
/// both at one gain over-saturates yellows and blues.
const YELLOW_BLUE: f32 = 0.7;
/// More yellow–blue separation for a thin frame, at most this much extra at the thinnest: a thin
/// negative is printed with more colour in its warm and cool tones, as a printer's hard grade does.
const DARK_YB: f32 = 0.2;
/// The key above which a frame is not thin, and the span below it over which it becomes fully thin.
const THIN_KEY: f32 = 0.4;
const THIN_SPAN: f32 = 0.2;
/// Gain on the red–green difference: below 1, so reds, skin and warm light do not print hotter
/// than the scene.
const RED_GREEN: f32 = 0.82;
/// Extra yellow per unit of warm red–green difference on a thin frame lit by warm light, at most
/// (fully thin, fully warm): a thin negative shot under tungsten is printed with its warm tones
/// toward yellow rather than magenta, as a printer keeps a lamp-lit room golden. A single frame
/// only: on a roll it made the measured frames worse, on rolls left out of the choice too.
const DARK_WARM_YELLOW: f32 = 0.5;
/// The light's warmth (red minus blue of the automatic balance's gammas) above which a frame
/// counts as warm-lit, and the span over which it becomes fully warm.
const WARM_CAST: f32 = 0.12;
const WARM_SPAN: f32 = 0.06;
/// Yellow added per unit of red–green difference, on the warm and the cool side: the unwanted
/// absorptions of the dyes, which pull reds and oranges toward magenta and cyans toward blue
/// unless the print corrects them. Zero on a grey, so greys stay grey.
const CROSSTALK: (f32, f32) = (0.3, 0.0);

/// The channels after the dye-crosstalk correction, around their mean `m`:
/// red–green scaled by [`RED_GREEN`], yellow–blue scaled by [`YELLOW_BLUE`] (plus [`DARK_YB`] times `dark`, 0 for an
/// ordinary frame to 1 for a thin one) and pushed toward yellow by [`CROSSTALK`] (plus
/// [`DARK_WARM_YELLOW`] times `dark · warm` on the warm side).
fn crosstalk(u: [f32; 3], m: f32, dark: f32, warm: f32) -> [f32; 3] {
    let rg = (u[0] - u[1]) * RED_GREEN;
    let yb = (u[0] + u[1]) / 2.0 - u[2];
    let yb = yb * (YELLOW_BLUE + DARK_YB * dark) + if rg > 0.0 { rg * (CROSSTALK.0 + DARK_WARM_YELLOW * dark * warm) } else { -rg * CROSSTALK.1 };
    [m + yb / 3.0 + rg / 2.0, m + yb / 3.0 - rg / 2.0, m - 2.0 * yb / 3.0]
}

/// The logistic's steepness that gives [`SLOPE`] at the centre on a paper of maximum `dmax`.
fn steepness(dmax: f32) -> f32 {
    4.0 * SLOPE / (dmax - DMIN)
}

/// The paper exposure at which the curve gives [`GREY`].
fn x_grey(dmax: f32) -> f32 {
    let f = (GREY - DMIN) / (dmax - DMIN);
    libm::logf(f / (1.0 - f)) / steepness(dmax)
}

/// A print of one frame: where its key sits and how hard it is printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
    /// Levelled stops ([`Converter`](crate::Converter)'s display range) of the positive.
    stops: f32,
    /// `2^stops − 1`.
    span: f32,
    /// The key in levelled density (0 = the black point, 1 = the white point).
    key: f32,
    /// Neutral contrast: paper exposure per unit of levelled density.
    contrast: f32,
    /// Neutral contrast above the key.
    highlights: f32,
    /// Gain on the channels' differences from their mean.
    colour: f32,
    x_mid: f32,
    dmax: f32,
    /// Per-channel offset in levelled density: the printer's colour filtration.
    filtration: [f32; 3],
    /// Levelled density from the key to the white point (where the highlight contrast is set).
    top: f32,
    /// How warm the frame's light is, 0 (neutral or cool, or a frame of a roll) to 1.
    warm: f32,
    /// Paper exposure taken off every tone ([`KEY_FOLLOW`]): positive prints lighter.
    lift: f32,
    /// Share of [`HIGHLIGHT_TINT`] the print gets: all of it on a roll, none on a single frame.
    tint: f32,
}

impl Print {
    /// A print whose key (levelled density, 0..1 between the black and white points) prints as a
    /// mid-tone. `stops` is the levels' display range. The contrast is the least that takes the black point into the
    /// paper's black and the white point into paper white, within bounds.
    ///
    /// `grade` is the key that says when the frame is a dark scene, and that the contrast is chosen
    /// for: on a roll one between the roll's and the frame's own; `None` for a single frame.
    pub fn new(key: f32, grade: Option<f32>, shadow: f32, stops: f32, surface: Surface) -> Self {
        Self::new_exposed(key, grade, shadow, stops, surface, 0.0)
    }

    /// [`Print::new`] for a frame of a roll whose metered key is `over` stops of density denser
    /// than the roll's (negative: thinner). A denser one is not held down as a dark scene
    /// ([`OVER_EXPOSED`]). A single frame (`grade` `None`) takes no notice.
    pub fn new_exposed(key: f32, grade: Option<f32>, shadow: f32, stops: f32, surface: Surface, over: f32) -> Self {
        let dmax = surface.dmax();
        let stops = if stops.is_finite() { stops.clamp(1.0, 10.0) } else { crate::DISPLAY_STOPS };
        // A key thinner than LOW_KEY is a dark scene: it prints darker than mid-grey, more so the
        // thinner it is, instead of being lifted to it.
        // On a roll, a frame is a dark scene only against its own film: a roll shot in dim light
        // (every frame thin) prints its frames as ordinary exposures.
        let low = match grade {
            Some(g) if g.is_finite() => LOW_KEY.min(ROLL_NIGHT * g.max(0.0)),
            _ => LOW_KEY,
        };
        // A key denser than HIGH_KEY is a light scene: it is placed no further down than HIGH_KEY, so
        // it prints lighter than mid-grey.
        let grade_given = matches!(grade, Some(g) if g.is_finite());
        let dark = if grade_given { 0.0 } else { DARK_SCENE };
        let held = |k: f32, low: f32| if k < low { low + dark * (low - k) } else { k.min(HIGH_KEY) };
        // a frame exposed more than its roll: the limit gives way for its key, toward the key itself
        let release =
            if grade_given && over.is_finite() { ((over - OVER_EXPOSED.0) / (OVER_EXPOSED.1 - OVER_EXPOSED.0)).clamp(0.0, 1.0) } else { 0.0 };
        let key_low = if key < low { low - release * (low - key) } else { low };
        let lift = match grade {
            Some(g) if g.is_finite() && key.is_finite() => KEY_FOLLOW * (key.clamp(0.05, 0.95).max(key_low) - LOW_KEY),
            _ => 0.0,
        };
        let key = if key.is_finite() { held(key, key_low).clamp(0.05, 0.95) } else { 0.4 };
        let grade = match grade {
            Some(g) if g.is_finite() => held(g, low).clamp(0.05, 0.95),
            _ => key,
        };
        // the picture's deep shadows, below the key
        let shadow = if shadow.is_finite() { shadow.clamp(0.0, 0.5 * grade) } else { 0.0 };
        let x_mid = x_grey(dmax);
        let contrast = ((X_BLACK - x_mid) / (grade - shadow)).clamp(CONTRAST.0, CONTRAST.1);
        // the white point still reaches paper white, however gently the highlights roll off
        let highlights = (HIGHLIGHTS * contrast).max((x_mid - X_WHITE) / (1.0 - grade));
        Self {
            stops,
            span: libm::exp2f(stops) - 1.0,
            key,
            contrast,
            highlights,
            colour: contrast.min(COLOUR_MAX),
            x_mid,
            dmax,
            filtration: [0.0; 3],
            top: 1.0 - grade,
            warm: 0.0,
            lift,
            tint: if grade_given { 1.0 } else { 0.0 },
        }
    }

    /// The same print for a frame `denser` (levelled density, negative for a thinner one) than its
    /// scene is on the roll: the tones that print at the key's brightness lie that much denser.
    pub fn placed(self, denser: f32) -> Self {
        Self { key: if denser.is_finite() { (self.key + denser).clamp(0.05, 0.95) } else { self.key }, ..self }
    }

    /// The same print for a frame whose light has warmth `cast`: the red gamma minus the blue
    /// gamma of the frame's automatic balance (0 for a neutral light). Nothing changes on a roll.
    pub fn lit(self, cast: f32) -> Self {
        let warm = if cast.is_finite() { ((cast - WARM_CAST) / WARM_SPAN).clamp(0.0, 1.0) } else { 0.0 };
        Self { warm: warm * (1.0 - self.tint), ..self }
    }

    /// The same print without a colour of its own (no filtration, no highlight tint): equal
    /// channels print grey at every tone.
    pub fn grey(self) -> Self {
        Self { filtration: [0.0; 3], tint: 0.0, ..self }
    }

    /// The same print with a colour filtration: per channel, levelled density added before the
    /// paper (positive prints that channel lighter).
    pub fn filtered(self, filtration: [f32; 3]) -> Self {
        Self { filtration: filtration.map(|f| if f.is_finite() { f.clamp(-0.3, 0.3) } else { 0.0 }), ..self }
    }

    /// How far a mean levelled density `m` lies below the key: 0 at the key and above, 1 at the
    /// black point.
    pub fn depth_below_key(&self, m: f32) -> f32 {
        ((self.key - m) / self.key).clamp(0.0, 1.0)
    }

    /// Levelled density (0 at the black point, 1 at the white point, more past it) of a levelled
    /// linear positive `q` (1 = the white point): the inverse of the levels' `(2^(u·stops) − 1) /
    /// (2^stops − 1)`. A little below 0 for film thinner than the black point (`q` below 0).
    pub fn density<const N: usize>(&self, q: &[f32; N]) -> [f32; N] {
        let light = lanes::map(q, |q| {
            let q = if q.is_finite() { q.max(-BELOW_BLACK / self.span) } else { 0.0 };
            1.0 + q * self.span
        });
        lanes::map(&lanes::log2f(&light), |l| l / self.stops)
    }

    /// The print of levelled densities ([`Print::density`], per channel, unclipped) as linear
    /// reflectance, 1 = paper white.
    pub fn apply<const N: usize>(&self, density: &[[f32; N]; 3]) -> [[f32; N]; 3] {
        // the highlight tint, as paper exposure taken off each channel (red, green, blue)
        let (yellow, green) = HIGHLIGHT_TINT;
        let tint = [yellow / 3.0 - green / 2.0, yellow / 3.0 + green / 2.0, -2.0 * yellow / 3.0].map(|t| t * self.tint);
        let dark = ((THIN_KEY - self.key) / THIN_SPAN).clamp(0.0, 1.0);
        // the last stretch to the paper's black, by how far the black point itself falls short of it
        let short = (X_DEEPEST - (self.x_mid - self.lift + self.contrast * self.key)).max(0.0);
        let (mut mean, mut high, mut colour, mut rolled, mut deepen) = ([0.0; N], [0.0; N], [0.0; N], [0.0; N], [0.0; N]);
        let mut u = [[0.0; N]; 3];
        for i in 0..N {
            let d = [0, 1, 2].map(|ch| density[ch][i] + self.filtration[ch]);
            let m = (d[0] + d[1] + d[2]) / 3.0;
            // colour fades into the paper's black and, partly, into its white
            let h = ((m - self.key) / self.top).clamp(0.0, 1.0);
            let fade = (m / SHADOW).clamp(0.0, 1.0) * (1.0 - HIGHLIGHT_COLOUR * h);
            let depth = self.depth_below_key(m);
            let shadow = 1.0 + SHADOW_COLOUR * depth * depth * (m / SHADOW_COLOUR_FLOOR).clamp(0.0, 1.0);
            (mean[i], high[i], colour[i]) = (m, h, self.colour * fade * shadow);
            let deepest = ((DEEPEST.0 - m) / (DEEPEST.0 + DEEPEST.1)).clamp(0.0, 1.0);
            deepen[i] = short * deepest * deepest;
            // how far up to the white point; 1 below the key, where the shoulder has no part
            rolled[i] = if m - self.key > 0.0 { (m - self.key) / self.top } else { 1.0 };
            let c = crosstalk(d, m, dark, self.warm);
            for ch in 0..3 {
                u[ch][i] = c[ch];
            }
        }
        let rolled = lanes::powf(&rolled, SHOULDER);
        let steep = -steepness(self.dmax);
        [0, 1, 2].map(|ch| {
            let mut x = [0.0; N];
            for i in 0..N {
                let dm = mean[i] - self.key;
                x[i] = steep
                    * (self.x_mid + deepen[i]
                        - self.lift
                        - if dm > 0.0 { self.highlights * rolled[i] * self.top } else { self.contrast * dm }
                        - colour[i] * (u[ch][i] - mean[i])
                        - tint[ch] * high[i] * high[i]);
            }
            let above = lanes::map(&lanes::expf(&x), |e| -(DMIN + (self.dmax - DMIN) / (1.0 + e) - DMIN));
            lanes::map(&lanes::pow_of(10.0, &above), |v| v.clamp(0.0, 1.0))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Print {
        /// The print of one levelled linear positive.
        fn one(&self, q: [f32; 3]) -> [f32; 3] {
            self.apply(&q.map(|v| self.density(&[v]))).map(|[v]| v)
        }
    }

    fn lum(v: [f32; 3]) -> f32 {
        v[0] * 0.2126 + v[1] * 0.7152 + v[2] * 0.0722
    }

    #[test]
    fn the_key_prints_as_a_mid_grey_while_dark_and_light_scenes_keep_their_brightness() {
        let at = |key: f32| {
            let p = Print::new(key, None, 0.0, 3.0, Surface::Glossy);
            p.one([(libm::exp2f(key * 3.0) - 1.0) / 7.0; 3])[1]
        };
        for key in [0.4f32, 0.5] {
            assert!(at(key) > 0.08 && at(key) < 0.2, "{key}: {}", at(key));
        }
        // a night frame (its mean far below the middle of its range) is not lifted to mid-grey
        assert!(at(0.08) < 0.5 * at(0.4), "{} {}", at(0.08), at(0.4));
        // a light scene (its mean far above the middle) is not brought down to mid-grey, and
        // still is not burnt to paper white
        assert!(at(0.85) > 1.5 * at(0.4) && at(0.85) < 0.8, "{} {}", at(0.85), at(0.4));
    }

    #[test]
    fn on_a_roll_a_light_scene_prints_lighter_than_an_ordinary_one_metered_alone() {
        let q = |key: f32| [(libm::exp2f(key * 3.0) - 1.0) / 7.0; 3];
        // a light scene's key (below the light-scene limit, so only the meter's part-correction acts)
        let key = 0.5;
        let alone = Print::new(key, None, 0.0, 3.0, Surface::Glossy).one(q(key))[1];
        let on_roll = Print::new(key, Some(key), 0.0, 3.0, Surface::Glossy).one(q(key))[1];
        assert!(on_roll > 1.1 * alone, "{on_roll} {alone}");
        // a frame at the dark-scene limit is not moved
        let low = Print::new(LOW_KEY, Some(LOW_KEY), 0.0, 3.0, Surface::Glossy).one(q(LOW_KEY))[1];
        let low_alone = Print::new(LOW_KEY, None, 0.0, 3.0, Surface::Glossy).one(q(LOW_KEY))[1];
        assert!((low - low_alone).abs() < 1e-4 * low_alone.max(1e-3) + 1e-6, "{low} {low_alone}");
    }

    #[test]
    fn every_frame_of_a_roll_reaches_the_papers_black() {
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        // a frame thinner than its roll's grade, one denser, and one placed below its scene
        let grade = Some(0.5);
        let frames = [0.3f32, 0.6].map(|key| Print::new(key, grade, 0.0, 3.0, Surface::Glossy));
        for p in [frames[0], frames[1], frames[0].placed(-0.1)] {
            // near the 0.2 % the paper's black reflects, not a grey several times that
            let black = p.one([q(-0.05); 3])[1];
            assert!(black < 0.005, "{black}");
            // film thinner than the black point still has steps, and tones keep their order
            let tones: Vec<f32> = (-4..40).map(|i| p.one([q(i as f32 * 0.01); 3])[1]).collect();
            assert!(tones.windows(2).all(|t| t[1] > t[0]), "{tones:?}");
        }
    }

    #[test]
    fn the_deepest_shadows_print_neutral_while_mid_tones_keep_their_colour() {
        let p = Print::new(0.4, None, 0.0, 3.0, Surface::Glossy);
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let chroma = |u: f32| {
            let y = p.one([q(u + 0.01), q(u), q(u - 0.01)]);
            (y[0] - y[2]) / lum(y)
        };
        // the three layers converge into the paper's black, close to the base
        assert!(chroma(0.01) < 0.5 * chroma(0.4), "{} {}", chroma(0.01), chroma(0.4));
    }

    #[test]
    fn shadows_below_the_key_keep_their_colour() {
        // the same density difference between the layers, in the shadows and at the key
        let p = Print::new(0.4, None, 0.0, 3.0, Surface::Glossy);
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let chroma = |u: f32| {
            let y = p.one([q(u + 0.01), q(u), q(u - 0.01)]);
            (y[0] - y[2]) / lum(y)
        };
        // relative to their brightness, shadows carry more colour than the key: the paper's shoulder
        // alone would leave them at about the key's (measured 1.03×, and 1.8× with the shadow gain)
        assert!(chroma(0.15) > 1.4 * chroma(0.4), "{} {}", chroma(0.15), chroma(0.4));
    }

    #[test]
    fn on_a_roll_whites_lean_green_yellow_while_the_key_and_a_single_frame_stay_grey() {
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let roll = Print::new(0.4, Some(0.4), 0.0, 3.0, Surface::Glossy);
        let white = roll.one([q(0.95); 3]);
        // yellow: blue below red and green; green: green above red
        assert!(white[2] < white[0] && white[1] > white[0], "{white:?}");
        let key = roll.one([q(0.4); 3]);
        assert!((key[0] - key[2]).abs() < 1e-6 && (key[0] - key[1]).abs() < 1e-6, "{key:?}");
        let single = Print::new(0.4, None, 0.0, 3.0, Surface::Glossy).one([q(0.95); 3]);
        assert!((single[0] - single[2]).abs() < 1e-6 && (single[0] - single[1]).abs() < 1e-6, "{single:?}");
    }

    #[test]
    fn grey_stays_grey_and_tones_run_from_paper_black_into_white_without_a_clip() {
        let p = Print::new(0.3, None, 0.0, 3.0, Surface::Glossy);
        let mut last = -1.0;
        let mut steps = Vec::new();
        for i in 0..=60 {
            // a ramp past the white point (lamps, their glow)
            let u = i as f32 / 40.0;
            let q = (libm::exp2f(u * 3.0) - 1.0) / 7.0;
            let y = p.one([q; 3]);
            assert!((y[0] - y[1]).abs() < 1e-6 && (y[1] - y[2]).abs() < 1e-6, "grey");
            assert!(y[1] >= last, "monotonic");
            steps.push(y[1] - last.max(0.0));
            last = y[1];
        }
        // the base prints near the paper's black, but not at 0: paper has a maximum density
        let black = p.one([0.0; 3])[1];
        assert!(black > 0.0 && black < 0.03, "{black}");
        // past the white point the print still rises (no hard clip) and stays under paper white
        let at_white = p.one([1.0; 3])[1];
        let past = p.one([3.0; 3])[1];
        assert!(past > at_white && past <= 1.0, "{at_white} {past}");
        // steepest in the mid-tones, flat at both ends
        let mid = steps[10..30].iter().cloned().fold(0.0, f32::max);
        assert!(mid > 4.0 * steps[1] && mid > 4.0 * steps[59], "{steps:?}");
    }

    #[test]
    fn a_thin_frame_on_a_thin_roll_is_not_printed_as_a_night_scene() {
        // a café portrait on a roll shot in dim light: its key is thin, but so is the roll's
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let alone = Print::new(0.12, None, 0.0, 3.0, Surface::Glossy).one([q(0.12); 3])[1];
        let on_roll = Print::new(0.12, Some(0.12), 0.0, 3.0, Surface::Glossy).one([q(0.12); 3])[1];
        assert!(on_roll > 2.0 * alone, "{alone} {on_roll}");
        // a night frame on an ordinary roll stays dark
        let night = Print::new(0.12, Some(0.3), 0.0, 3.0, Surface::Glossy).one([q(0.12); 3])[1];
        assert!(night < 0.5 * on_roll, "{night} {on_roll}");
    }

    #[test]
    fn a_frame_denser_than_its_roll_is_not_printed_as_a_night_scene() {
        // a lit room with ceiling lamps: the lamps stretch the range, so the key reads thin
        // although the negative got more light than the roll's frames
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let at = |grade: Option<f32>, over: f32| Print::new_exposed(0.2, grade, 0.0, 3.0, Surface::Glossy, over).one([q(0.2); 3])[1];
        let night = at(Some(0.25), 0.0);
        assert!(at(Some(0.25), 0.4) > 1.2 * night, "{night} {}", at(Some(0.25), 0.4));
        // a frame thinner than its roll stays as dark as before
        assert_eq!(at(Some(0.25), -0.4), night);
        // a single frame has no roll to be denser than
        assert_eq!(at(None, 0.4), at(None, 0.0));
    }

    #[test]
    fn a_picture_whose_shadows_sit_above_the_base_still_prints_them_near_black() {
        // a hazy frame: nothing in it is as thin as the base, its darkest 2% at 0.2
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let (plain, anchored) = (Print::new(0.5, None, 0.0, 3.0, Surface::Glossy), Print::new(0.5, None, 0.2, 3.0, Surface::Glossy));
        let (a, b) = (plain.one([q(0.2); 3])[1], anchored.one([q(0.2); 3])[1]);
        assert!(b < 0.5 * a, "{a} {b}");
        // the key still prints as the same mid-grey
        assert!((plain.one([q(0.5); 3])[1] - anchored.one([q(0.5); 3])[1]).abs() < 1e-6);
    }

    #[test]
    fn a_dark_frame_printed_harder_is_not_printed_more_saturated() {
        // the same colour difference around each frame's key: the thin frame needs more contrast
        let (thin, dense) = (Print::new(0.36, None, 0.0, 3.0, Surface::Glossy), Print::new(0.4, None, 0.0, 3.0, Surface::Glossy));
        assert!(thin.contrast > dense.contrast);
        let chroma = |p: &Print, key: f32| {
            let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
            let y = p.one([q(key + 0.03), q(key), q(key - 0.03)]);
            (y[0] - y[2]) / lum(y)
        };
        let (a, b) = (chroma(&thin, 0.36), chroma(&dense, 0.4));
        assert!(a < 1.3 * b, "{a} {b}");
    }

    #[test]
    fn a_thin_frame_under_warm_light_prints_its_warm_tones_more_yellow_and_greys_stay_grey() {
        let q = |u: f32| (libm::exp2f(u * 3.0) - 1.0) / 7.0;
        let warm_tone = |p: &Print| {
            let y = p.one([q(0.24), q(0.2), q(0.2)]);
            (y[0] + y[1]) / 2.0 - y[2]
        };
        let thin = Print::new(0.2, None, 0.0, 3.0, Surface::Glossy);
        let (w, n) = (warm_tone(&thin.lit(0.3)), warm_tone(&thin.lit(0.0)));
        assert!(w > 1.01 * n, "{w} {n}");
        // a neutral light, or an ordinary exposure, prints as before
        assert_eq!(thin.lit(0.05).one([q(0.24), q(0.2), q(0.2)]), thin.one([q(0.24), q(0.2), q(0.2)]));
        let normal = Print::new(0.45, None, 0.0, 3.0, Surface::Glossy);
        assert_eq!(normal.lit(0.3).one([q(0.5), q(0.45), q(0.45)]), normal.one([q(0.5), q(0.45), q(0.45)]));
        // grey stays grey
        let g = thin.lit(0.3).one([q(0.2); 3]);
        assert!((g[0] - g[2]).abs() < 1e-6 && (g[0] - g[1]).abs() < 1e-6);
    }
}
