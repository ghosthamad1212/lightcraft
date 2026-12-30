//! A [`Converter`]'s numbers laid out for a compute shader: the GPU twin of the conversion
//! (`lightcraft-gpu`, `wgsl/film.wgsl`) reads them from a parameter buffer. The CPU path stays the
//! reference; every constant and offset the shader needs comes from here, so none is written twice.

use crate::{Analysis, Converter, Encoding, Params, Tone, film, frame, print, second, tone};

/// Named runs of 32-bit words. Every field is written for every converter (zeros when the
/// conversion lacks a stage), so the offsets are fixed.
#[derive(Default)]
pub(crate) struct Words {
    words: Vec<u32>,
    names: Vec<(&'static str, usize)>,
}

impl Words {
    pub(crate) fn put(&mut self, name: &'static str, v: &[f32]) {
        self.names.push((name, self.words.len()));
        self.words.extend(v.iter().map(|v| v.to_bits()));
    }

    pub(crate) fn flag(&mut self, name: &'static str, on: bool) {
        self.names.push((name, self.words.len()));
        self.words.push(u32::from(on));
    }
}

fn layout(c: &Converter) -> Words {
    let mut w = Words::default();
    w.put("LEV_FACTOR", &c.factor);
    w.put("LEV_EXPONENT", &c.exponent);
    w.put("LEV_SCALE", &[c.scale]);
    c.colour.shader_words(&mut w);
    w.flag("MONOCHROME", c.monochrome);
    w.put("WHITE_GAIN", &[c.white_gain]);
    w.put("BLACK_POINT", &[c.black_point]);
    w.put("POST_GAIN", &c.post_gain);
    w.put("GAMMA", &c.gamma);
    w.put("KNEE", &c.knee);
    w.put("CEILING", &[c.ceiling]);
    c.curve.shader_words(&mut w);
    c.toning.shader_words(&mut w);
    w.flag("AUTO_BALANCE", c.auto_balance);

    w.flag("HAS_FRAME", c.frame.is_some());
    let (curve, stops) = c.frame.unwrap_or_else(|| (frame::Curve::new(Default::default()), 1.0));
    curve.shader_words(&mut w);
    w.put("FR_STOPS", &[stops]);

    w.flag("HAS_PRINT", c.print.is_some());
    c.print.unwrap_or_else(|| print::Print::new(0.4, None, 0.0, 3.0, print::Surface::Glossy)).shader_words(&mut w);

    w.flag("HAS_SECOND", c.second.is_some());
    let (s, gain, brightness) = c.second.unwrap_or((second::Second::default(), [1.0; 3], 1.0));
    s.shader_words(&mut w);
    w.put("S_GAIN", &gain);
    w.put("S_BRIGHTNESS", &[brightness]);
    w
}

impl Converter {
    /// The parameter words of this conversion, or `None` for an encoding the shader does not read
    /// (it converts linear samples, what the develop pipeline hands over).
    pub fn shader_params(&self) -> Option<Vec<u32>> {
        (self.enc == Encoding::Linear).then(|| layout(self).words)
    }
}

/// WGSL constants: the offset (`F_name`) of every field of [`Converter::shader_params`] and the
/// conversion's fixed numbers.
pub fn shader_constants() -> String {
    let c = Converter::new(&Analysis::manual([0.5; 3]), &Params { tone: Tone::Linear, ..Params::default() }, Encoding::Linear, None);
    let mut s = String::new();
    for (name, at) in layout(&c).names {
        s += &format!("const F_{name}: u32 = {at}u;\n");
    }
    let fixed = [("MIN_T", film::MIN_TRANSMITTANCE), ("LEVELS_CAP", crate::LEVELS_CAP), ("SHADOW_WARMTH", crate::SHADOW_WARMTH)];
    for (name, v) in fixed.into_iter().chain(print::SHADER_CONSTANTS).chain(print::SHADER_CROSSTALK).chain(second::SHADER_CONSTANTS) {
        s += &format!("const {name}: f32 = {v:?};\n");
    }
    s += &format!("const MAX_STEEPNESS: f32 = {:?};\n", tone::MAX_STEEPNESS);
    s
}
