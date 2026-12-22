//! Linear colour NR with a fixed, denoised joint guide, backed by `craft_develop::nrc_joint`.

pub use crate::nrc_noise::{noise_from_samples, noise_of_tiles};
pub use craft_develop::nrc_joint::{JointNoise, NoiseSample, SpeckBrake, noise_sample_stride, scale_plan, speck_brake, strength, tolerance};

/// Tile windows covering `(full_w, full_h)` for [`noise_of_tiles`].
pub fn tiles(full_w: usize, full_h: usize) -> Vec<crate::PixelWindow> {
    craft_develop::nrc_joint::tiles(full_w, full_h).into_iter().map(|w| crate::PixelWindow { x: w.x, y: w.y, w: w.w, h: w.h }).collect()
}
