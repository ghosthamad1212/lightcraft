//! A colour balance fitted to the pixels that are probably grey, instead of to the whole scene.
//!
//! Work in *levelled density*: 0 at a channel's black point, 1 at its white point, linear in the
//! film's density. A grey has the same value in all three channels of a balanced scan; a cast
//! that differs from shadows to highlights (crossover) shows as red and blue following
//! `green + offset + slope · (green − middle)`. That line is fitted by iteratively reweighted
//! least squares, pixels far from it (coloured subjects) losing their weight as the fit narrows,
//! so a large green or orange area is not read as a cast the way an average or a median reads it.
//! The idea of a grey line fitted through low-saturation samples is old minilab practice
//! (US 5959720, Kodak, expired); the weighting and the priors here are this project's own.

/// Widths of the weighting around the current line, in levelled density, coarse to fine.
const WIDTHS: [f32; 6] = [0.20, 0.14, 0.10, 0.07, 0.05, 0.04];
/// The largest offset and slope believed to be a cast rather than the scene's colour.
const MAX_OFFSET: f32 = 0.15;
const MAX_SLOPE: f32 = 0.25;
/// Variance of the grey samples' own density, in units of which the slope is pulled to zero:
/// greys that all sit at one density say nothing about crossover.
const SLOPE_PRIOR: f32 = 0.01;
/// Share of the samples the final line must hold for it to be believed at all.
const MIN_SUPPORT: f32 = 0.02;

/// Red's and blue's departure from green along the grey axis: `offset` at `middle`, changing by
/// `slope` per unit of green.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Line {
    offset: f32,
    slope: f32,
}

impl Line {
    fn at(self, x: f32) -> f32 {
        self.offset + self.slope * x
    }
}

/// The levelled densities that stand for black (0) and white (1) once the grey axis is neutral,
/// per channel: `[at, span]` pairs, so that `(u − at) / span` is the corrected value. `None` when
/// too few samples are near any line, and the caller keeps what it had.
pub(crate) fn fit(samples: &[[f32; 3]]) -> Option<[[f32; 2]; 3]> {
    if samples.len() < 16 {
        return None;
    }
    const MIDDLE: f32 = 0.5;
    let (mut red, mut blue) = (Line::default(), Line::default());
    let mut support = 0.0;
    for width in WIDTHS {
        // Weighted sums of 1, x, x², and of each channel's difference and its product with x.
        let (mut n, mut sx, mut sxx) = (0.0f64, 0.0f64, 0.0f64);
        let mut sd = [0.0f64; 2];
        let mut sxd = [0.0f64; 2];
        for s in samples {
            let x = s[1] - MIDDLE;
            let d = [s[0] - s[1], s[2] - s[1]];
            let (er, eb) = (d[0] - red.at(x), d[1] - blue.at(x));
            let w = f64::from(libm::expf(-(er * er + eb * eb) / (width * width)));
            let x = f64::from(x);
            n += w;
            sx += w * x;
            sxx += w * x * x;
            for k in 0..2 {
                sd[k] += w * f64::from(d[k]);
                sxd[k] += w * x * f64::from(d[k]);
            }
        }
        if n <= 1e-9 {
            return None;
        }
        support = n / samples.len() as f64;
        let mean = sx / n;
        let var = (sxx / n - mean * mean).max(0.0);
        for (k, line) in [&mut red, &mut blue].into_iter().enumerate() {
            let cov = sxd[k] / n - mean * sd[k] / n;
            let slope = ((cov / (var + f64::from(SLOPE_PRIOR))) as f32).clamp(-MAX_SLOPE, MAX_SLOPE);
            let offset = ((sd[k] / n - f64::from(slope) * mean) as f32).clamp(-MAX_OFFSET, MAX_OFFSET);
            *line = Line { offset, slope };
        }
    }
    if support < f64::from(MIN_SUPPORT) {
        return None;
    }
    // u_c = green + offset + slope·(green − ½): at green 0 and 1 the channel reads these.
    let channel = |l: Line| [l.at(-MIDDLE), 1.0 + l.slope];
    Some([channel(red), [0.0, 1.0], channel(blue)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_a_crossed_grey_axis_among_coloured_pixels() {
        // Greys with red lifted and growing, blue lowered; twice as many saturated greens.
        let mut s = Vec::new();
        for i in 0..100 {
            let g = i as f32 / 99.0;
            s.push([g + 0.05 + 0.1 * (g - 0.5), g, g - 0.04]);
            s.push([g - 0.3, g, g - 0.25]);
            s.push([g - 0.28, g, g - 0.3]);
        }
        let c = fit(&s).unwrap();
        for g in [0.1f32, 0.5, 0.9] {
            let red = (g + 0.05 + 0.1 * (g - 0.5) - c[0][0]) / c[0][1];
            let blue = (g - 0.04 - c[2][0]) / c[2][1];
            assert!((red - g).abs() < 0.015 && (blue - g).abs() < 0.015, "{g}: {red} {blue} {c:?}");
        }
    }

    #[test]
    fn no_grey_near_the_axis_is_no_answer() {
        assert_eq!(fit(&[]), None);
        assert_eq!(fit(&[[0.9, 0.1, 0.1]; 100]), None, "nothing within reach of neutral");
    }
}
