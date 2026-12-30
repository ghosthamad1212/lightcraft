//! Test prints: a converted negative printed a step lighter, darker, warmer, cooler, greener and
//! pinker (then, for the finish, duller and richer, its shadows and its highlights darker and lighter)
//! beside the way it prints now, as a darkroom printer lays out test prints to judge a balance by. Picking the one nearest to what the picture should be is easier than finding the
//! slider it lacks, and says about the picture what no measurement of the negative can.

use lightcraft_develop::{DevelopSettings, controls};
use serde_json::{Value, json};

use super::{CommandSpec, bad, cmd, has_active};
use crate::{Result, Session};
use lightcraft_catalog::Op;

const COMMAND: &str = "develop.negativeTestPrint";
const LABEL: &str = "Pick Test Print";

/// How far a test print is from the present one: far enough that neighbours can be told apart
/// small, and about what an automatic conversion is usually off by.
const EXPOSURE: f64 = 0.3;
const COLOR: f64 = 8.0;
/// The same for the finish, once brightness and colour are close.
const SATURATION: f64 = 12.0;
const SHADOWS: f64 = 5.0;
const HIGHLIGHTS: f64 = 8.0;
/// The part of a step a small step is: for a second pick, once the first came close.
const SMALL: f64 = 0.6;

/// A test print.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TestPrint {
    /// Its name in commands.
    pub name: &'static str,
    /// Its name to the user (English, the translation key).
    pub label: &'static str,
    control: &'static str,
    step: f64,
}

const fn print(name: &'static str, label: &'static str, control: &'static str, step: f64) -> TestPrint {
    TestPrint { name, label, control, step }
}

/// The test prints of brightness and colour, each two the opposite ways of one slider.
pub const TEST_PRINTS: [[TestPrint; 2]; 3] = [
    [print("darker", "Darker", "negative.exposure", -EXPOSURE), print("lighter", "Lighter", "negative.exposure", EXPOSURE)],
    [print("cooler", "Cooler", "negative.temp", -COLOR), print("warmer", "Warmer", "negative.temp", COLOR)],
    [print("greener", "Greener", "negative.tint", -COLOR), print("pinker", "Pinker", "negative.tint", COLOR)],
];

/// The test prints for the finish.
pub const TONE_PRINTS: [[TestPrint; 2]; 3] = [
    [print("duller", "Duller", "negative.saturation", -SATURATION), print("richer", "Richer", "negative.saturation", SATURATION)],
    [print("darkerShadows", "Shadows −", "negative.shadows", -SHADOWS), print("lighterShadows", "Shadows +", "negative.shadows", SHADOWS)],
    [
        print("darkerHighlights", "Highlights −", "negative.highlights", -HIGHLIGHTS),
        print("lighterHighlights", "Highlights +", "negative.highlights", HIGHLIGHTS),
    ],
];

fn all() -> impl Iterator<Item = &'static TestPrint> {
    TEST_PRINTS.iter().chain(&TONE_PRINTS).flatten()
}

impl TestPrint {
    /// Whether it is a print of colour, which a black-and-white film has none of.
    pub fn colors(&self) -> bool {
        matches!(self.control, "negative.temp" | "negative.tint" | "negative.saturation")
    }

    /// `d` printed this way, a `small` step or a whole one.
    pub fn of(&self, d: &DevelopSettings, small: bool) -> DevelopSettings {
        let mut out = d.clone();
        let step = if small { self.step * SMALL } else { self.step };
        // (whole hundredths of a stop and whole units of colour, as the sliders are set by hand)
        let grid = if self.control == "negative.exposure" { 100.0 } else { 1.0 };
        let v = ((controls::get(d, self.control).unwrap_or(0.0) + step) * grid).round() / grid;
        controls::set(&mut out, self.control, controls::find(self.control).map_or(v, |c| c.clamp(v)));
        // (the Simple mode leaves these two out)
        out.negative.advanced |= matches!(self.control, "negative.shadows" | "negative.highlights");
        out
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p.get("print").and_then(Value::as_str).unwrap_or_default();
    let Some(print) = all().find(|t| t.name == name) else {
        let names: Vec<_> = all().map(|t| t.name).collect();
        return Err(bad(COMMAND, format!("`print` must be one of {}", names.join(", "))));
    };
    let small = match p.get("small") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(COMMAND, "`small` must be true or false"))?,
    };
    let ids = match super::photo_ids(p, COMMAND)? {
        Some(ids) => ids,
        None => s.active().into_iter().collect(),
    };
    let (mut ops, mut frames) = (Vec::new(), Vec::new());
    for id in ids {
        let Some(d) = s.develop_of(id).filter(|d| lightcraft_pipeline::negative::enabled(d)) else { continue };
        let to = print.of(&d, small);
        frames.push(json!({"id": id.0, "control": print.control, "value": controls::get(&to, print.control)}));
        ops.extend(s.develop_op(id, to, LABEL));
    }
    if frames.is_empty() {
        return Err(bad(COMMAND, "convert the photo first: it is not a converted negative"));
    }
    let changed = ops.len();
    if changed > 0 {
        s.commit(LABEL, Op::Batch { ops })?;
    }
    Ok(json!({"changed": changed, "frames": frames}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "develop.negativeTestPrint",
        "Pick Test Print",
        [],
        None,
        "{print: lighter | darker | warmer | cooler | greener | pinker | duller | richer | darkerShadows | lighterShadows | darkerHighlights | lighterHighlights, small?: bool (default false: a whole step), ids?: photo ids (default the active photo)} — print a converted negative one step that way: its slider (Exposure, Temp, Tint, Saturation, Shadows or Highlights) moves from where it is, no further than its end; Shadows and Highlights switch the Advanced mode on; to choose, render the photo each way (undo in between), keep the one nearest to what it should be, then go on with `small`, brightness and colour before the rest; one undo step → {changed, frames: [{id, control, value}]}; photos that are not converted negatives are left out, and an error when none is",
        has_active,
        run
    )]
}
