//! What of a camera scan is not film: the holder around it, the light table beside it, the light
//! through its sprocket holes. A scan framed close to the picture shows a sliver of these inside
//! the strip a measurement leaves out anyway ([`crate::MeasureOptions::border`]); one framed
//! wider shows more, and there a black holder would pass for the scene's brightest white and the
//! bare light for the film base.

/// Cells along the longer side of the scan.
const CELLS: usize = 160;
/// The bare light's cells are at least this share of the brightest (a light table is not even).
const LIGHT_EVEN: f32 = 0.7;
/// The share of cells the bare light must cover to be worth telling from hot pixels and dust.
const LIGHT_SHARE: f32 = 0.002;
/// How much bluer against red the bare light is than colour film, whose mask is orange, at least.
const LIGHT_BLUER: f32 = 1.3;
/// The least blue against red the bare light has: near white under any balance a scan is taken
/// with, where clear colour film stays at about half.
const LIGHT_BLUE: f32 = 0.75;
/// The holder's cells are at most this share of the film's median: well over four stops darker.
const DARK: f32 = 0.04;
/// A line of cells with at least this share off the film lies outside the picture.
const LINE_OFF: f32 = 0.2;
/// The same for a line that lies wholly beside the film.
const LINE_BESIDE: f32 = 0.8;
/// How deep from each edge a line of sprocket holes is looked for.
const HOLES_DEPTH: f32 = 0.35;
/// A surround up to this share of the side is a normal close framing: positions stay relative to
/// the scan, not the film.
const CLOSE: f32 = 0.05;
/// A surround past this share of a side leaves room for the film beside the picture.
const WIDE: f32 = 0.10;
/// How far inside the last line off the film the picture is taken to start, as a share of the
/// film's side: past a thin rebate, the blur of the holder's edge and light leaks, and as far in as
/// the default border reaches on a scan framed at the limit of [`CLOSE`].
const INSET: f32 = 0.10;

/// How near the film base a line between two frames reads, per channel.
const GAP_EVEN: f32 = 0.05;
/// The share of such a line that does.
const GAP_LINE: f32 = 0.9;
/// How far inside a line between two frames the picture is taken to start.
const GAP_INSET: f32 = 0.02;

/// `[x0, x1, y0, y1]`, ends excluded.
type Rect = [usize; 4];

/// Where the film lies on a scan.
#[derive(Clone, Debug)]
pub(crate) struct Surround {
    cell: usize,
    cols: usize,
    rows: usize,
    mean: Vec<[f32; 3]>,
    /// A side is framed so wide that the frames beside this one may show.
    wide: bool,
    /// Cells off the film, grown by one cell (their edges are blurred); the bare light alone.
    off: Vec<bool>,
    light: Vec<bool>,
    /// The film, in pixels: the whole scan on a side framed close.
    pub film: Rect,
    /// The film inside any sprocket holes, and that less [`INSET`]: the picture. In pixels, the
    /// whole scan on a side framed close.
    pub clear: Rect,
    pub picture: Rect,
}

impl Surround {
    pub(crate) fn find(pixels: &[[f32; 3]], w: usize, h: usize) -> Option<Self> {
        let cell = w.max(h).div_ceil(CELLS).max(1);
        let (cols, rows) = (w / cell, h / cell);
        if cols < 8 || rows < 8 {
            return None;
        }
        let mean: Vec<[f32; 3]> = (0..cols * rows).map(|i| cell_mean(pixels, w, (i % cols) * cell, (i / cols) * cell, cell)).collect();
        let light = light(&mean, cols);
        let off = off_film(&mean, &light, cols, rows);
        if !off.iter().any(|o| *o) {
            return None;
        }
        // what lies around a film leaves the middle of the scan to it: an even, thin subject there
        // is as bright beside the rest as a light table
        let middle = |i: &usize| (cols / 4..cols - cols / 4).contains(&(i % cols)) && (rows / 4..rows - rows / 4).contains(&(i / cols));
        let (of, hidden) = off.iter().enumerate().filter(|(i, _)| middle(i)).fold((0, 0), |(n, k), (_, o)| (n + 1, k + usize::from(*o)));
        if hidden * 2 > of {
            return None;
        }
        // the share of a line off the film, over its middle half: the ends cross what lies beside
        // the other two sides
        let side = |r: Rect, along_x: bool, i: usize| {
            let (lo, hi) = if along_x { (r[2], r[3]) } else { (r[0], r[1]) };
            let quarter = (hi - lo) / 4;
            let line = lo + quarter..hi - quarter;
            let n = line.len().max(1);
            line.filter(|j| off[if along_x { j * cols + i } else { i * cols + j }]).count() as f32 / n as f32
        };
        // the lines wholly beside the film, peeled off each side until none is left: a side's
        // lines count only over the film the other sides leave
        let mut film = [0, cols, 0, rows];
        loop {
            let before = film;
            for s in 0..4 {
                let (lo, hi) = (film[s & 2], film[(s & 2) + 1]);
                if hi - lo < 4 {
                    return None;
                }
                let line = if s & 1 == 0 { lo } else { hi - 1 };
                if side(film, s < 2, line) >= LINE_BESIDE {
                    film[s] = if s & 1 == 0 { lo + 1 } else { hi - 1 };
                }
            }
            if film == before {
                break;
            }
        }
        // then to the innermost line that crosses sprocket holes or a tilted edge
        let mut picture = film;
        for s in 0..4 {
            let (lo, hi) = (film[s & 2], film[(s & 2) + 1]);
            let depth = ((hi - lo) as f32 * HOLES_DEPTH) as usize;
            if s & 1 == 0 {
                if let Some(last) = (lo..lo + depth).rev().find(|i| side(film, s < 2, *i) >= LINE_OFF) {
                    picture[s] = last + 1;
                }
            } else if let Some(first) = (hi - depth..hi).find(|i| side(film, s < 2, *i) >= LINE_OFF) {
                picture[s] = first;
            }
        }
        let whole = [0, w, 0, h];
        let mut out = Self {
            mean,
            wide: false,
            cell,
            cols,
            rows,
            off: grown(&off, cols, rows),
            light: grown(&light, cols, rows),
            film: whole,
            clear: whole,
            picture: whole,
        };
        for s in 0..4 {
            let size = whole[(s & 2) + 1];
            let inset = |r: Rect| ((r[(s & 2) + 1] - r[s & 2]) * cell) as f32 * INSET;
            let gap = |i: usize| if s & 1 == 0 { i * cell } else { size.saturating_sub(i * cell) };
            let close = |g: usize| g as f32 <= size as f32 * CLOSE;
            let place = |g: usize| if s & 1 == 0 { g } else { size - g };
            if !close(gap(film[s])) {
                out.film[s] = place(gap(film[s]));
            }
            if !close(gap(picture[s])) {
                out.wide |= gap(picture[s]) as f32 > size as f32 * WIDE;
                out.clear[s] = place(gap(picture[s]));
                out.picture[s] = place((gap(picture[s]) + inset(picture) as usize).min(size / 2));
            }
        }
        Some(out)
    }

    /// Moves the picture's sides past the bare film (it reads `base`) between it and the frames
    /// beside it, or a blank end of the film. Only on a wide framing: closer in, a line of bare
    /// film is the picture's own black. Whether anything moved.
    pub(crate) fn leave_out_gaps(&mut self, base: [f32; 3]) -> bool {
        if !self.wide {
            return false;
        }
        let bare = |p: &[f32; 3]| p.iter().zip(base).all(|(v, b)| (v / b.max(1e-6) - 1.0).abs() < GAP_EVEN);
        let cells = self.clear.map(|v| v / self.cell);
        let mut moved = false;
        for s in 0..4 {
            let (lo, hi) = (cells[s & 2], cells[(s & 2) + 1]);
            let across = if s < 2 { cells[2]..cells[3] } else { cells[0]..cells[1] };
            let line = |i: usize| {
                let at = |j: usize| if s < 2 { j * self.cols + i } else { i * self.cols + j };
                let n = across.clone().filter(|j| self.mean.get(at(*j)).is_some_and(bare)).count();
                n as f32 >= across.len() as f32 * GAP_LINE
            };
            let depth = ((hi - lo) as f32 * HOLES_DEPTH) as usize;
            let inset = ((hi - lo) as f32 * GAP_INSET) as usize + 1;
            if s & 1 == 0 {
                if let Some(last) = (lo..lo + depth).rev().find(|i| line(*i)) {
                    let to = (last + 1 + inset) * self.cell;
                    moved |= to > self.picture[s];
                    self.picture[s] = self.picture[s].max(to);
                }
            } else if let Some(first) = (hi - depth..hi).find(|i| line(*i)) {
                let to = first.saturating_sub(inset) * self.cell;
                moved |= to < self.picture[s];
                self.picture[s] = self.picture[s].min(to);
            }
        }
        moved
    }

    fn at(&self, mask: &[bool], x: usize, y: usize) -> bool {
        // the pixels past the last whole cell belong to it
        let (c, r) = ((x / self.cell).min(self.cols - 1), (y / self.cell).min(self.rows - 1));
        mask.get(r * self.cols + c).copied().unwrap_or(false)
    }

    /// Whether the pixel shows the holder or the bare light, or lies at their edge.
    pub(crate) fn off(&self, x: usize, y: usize) -> bool {
        self.at(&self.off, x, y)
    }

    /// Whether the pixel shows the bare light, or lies at its edge.
    pub(crate) fn light(&self, x: usize, y: usize) -> bool {
        self.at(&self.light, x, y)
    }
}

fn cell_mean(pixels: &[[f32; 3]], w: usize, x0: usize, y0: usize, cell: usize) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    for y in y0..y0 + cell {
        for p in pixels.get(y * w + x0..y * w + x0 + cell).unwrap_or_default() {
            for (s, v) in sum.iter_mut().zip(p) {
                *s += if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
            }
        }
    }
    sum.map(|s| s / (cell * cell) as f32)
}

fn total(p: &[f32; 3]) -> f32 {
    p[0] + p[1] + p[2]
}

fn quantile(mut v: Vec<f32>, q: f32) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(((v.len() as f32 * q) as usize).min(v.len().saturating_sub(1))).copied()
}

/// The cells that show the light with no film before it: the brightest of the scan, when they are
/// told apart from clear film. Colour film's mask is orange, the light is not. Black-and-white
/// film is as colourless as the light, but even its clear parts hold back half of it or more, and
/// nothing on the scan lies between the two.
fn light(mean: &[[f32; 3]], cols: usize) -> Vec<bool> {
    let none = || vec![false; mean.len()];
    let Some(top) = quantile(mean.iter().map(total).collect(), 1.0 - LIGHT_SHARE) else { return none() };
    let blue = |p: &[f32; 3]| p[2] / p[0].max(1e-6);
    let bright: Vec<&[f32; 3]> = mean.iter().filter(|p| total(p) >= top * LIGHT_EVEN).collect();
    let film: Vec<&[f32; 3]> = mean.iter().filter(|p| (top * 0.1..top * LIGHT_EVEN).contains(&total(p))).collect();
    let of = |v: &[&[f32; 3]]| quantile(v.iter().map(|p| blue(p)).collect(), 0.5);
    let (Some(l), Some(f)) = (of(&bright), of(&film)) else { return none() };
    if l >= LIGHT_BLUE && l >= f * LIGHT_BLUER {
        let least = libm::sqrtf(l * f);
        return mean.iter().map(|p| total(p) >= top * LIGHT_EVEN && blue(p) >= least).collect();
    }
    // only cells as bright as the ones beside them: the edges of a hole pass through every level
    let flat = |i: usize| {
        let at = |j: Option<usize>| j.and_then(|j| mean.get(j)).map_or(0.0, total);
        let t = at(Some(i));
        [i.checked_sub(1), Some(i + 1), i.checked_sub(cols), Some(i + cols)].into_iter().all(|j| (at(j) / t.max(1e-6) - 1.0).abs() < 0.1)
    };
    let share = |from: f32, to: f32| mean.iter().enumerate().filter(|(i, p)| (top * from..top * to).contains(&total(p)) && flat(*i)).count() as f32;
    // clear film shows as one level that much of the scan has and hardly anything passes
    let clear = quantile(mean.iter().enumerate().filter(|(i, p)| total(p) < top * 0.62 && flat(*i)).map(|(_, p)| total(p)).collect(), 0.97)
        .map_or(0.0, |t| t / top);
    let grey = film.iter().filter(|p| (blue(p) / l - 1.0).abs() < 0.15).count() * 10 >= film.len() * 9;
    if grey && clear >= 0.3 && share(clear * 1.1, 0.85) < share(0.85, 10.0) * 0.02 && share(clear * 0.94, clear * 1.06) > share(0.0, 0.62) * 0.05 {
        return mean.iter().map(|p| total(p) >= top * LIGHT_EVEN).collect();
    }
    none()
}

/// The cells off the film: the bare light, and the dark cells joined to the scan's edge (a dense
/// lamp in the picture is as dark as a holder, but stands in the film).
fn off_film(mean: &[[f32; 3]], light: &[bool], cols: usize, rows: usize) -> Vec<bool> {
    let mut off = light.to_vec();
    let on: Vec<f32> = mean.iter().zip(light).filter(|(_, l)| !**l).map(|(p, _)| total(p)).collect();
    let Some(top) = quantile(on.clone(), 0.98) else { return off };
    let Some(median) = quantile(on.into_iter().filter(|t| *t > top * 0.05).collect(), 0.5) else { return off };
    let candidate = |i: usize| light.get(i) == Some(&true) || mean.get(i).is_some_and(|p| total(p) < median * DARK);
    let mut seen = vec![false; mean.len()];
    let mut stack: Vec<usize> = (0..mean.len()).filter(|i| i % cols == 0 || i % cols == cols - 1 || i / cols == 0 || i / cols == rows - 1).collect();
    while let Some(i) = stack.pop() {
        if seen[i] || !candidate(i) {
            continue;
        }
        seen[i] = true;
        off[i] = true;
        let (x, y) = (i % cols, i / cols);
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < cols {
            stack.push(i + 1);
        }
        if y > 0 {
            stack.push(i - cols);
        }
        if y + 1 < rows {
            stack.push(i + cols);
        }
    }
    off
}

/// `mask` with every cell next to a set one set too.
fn grown(mask: &[bool], cols: usize, rows: usize) -> Vec<bool> {
    (0..mask.len())
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            (y.saturating_sub(1)..(y + 2).min(rows)).any(|r| (x.saturating_sub(1)..(x + 2).min(cols)).any(|c| mask[r * cols + c]))
        })
        .collect()
}
