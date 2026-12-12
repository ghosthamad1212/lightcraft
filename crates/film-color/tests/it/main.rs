//! Integration tests for the film colour engine. `synth` builds negatives from known exposures
//! with the engine's own model inverted (round trips); `spectral` uses the spectral film model
//! of `lightcraft-film`, which shares none of the engine's assumptions.

mod chart;
mod metrics;
mod pipeline;
mod roll;
mod shader;
mod spectral;
mod synth;
