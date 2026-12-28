pub mod analyzer;
pub mod biquad;
pub mod convolver;
pub mod dynamics;
pub mod engine;
pub mod eq;
pub mod surround;

pub use analyzer::SpectrumAnalyzer;
pub use biquad::Biquad;
pub use convolver::PartitionedConvolver;
pub use dynamics::DynamicsProcessor;
pub use engine::{DspTelemetry, PrismDspEngine};
pub use eq::ParametricEq;
pub use surround::SurroundProcessor;

#[inline]
pub fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

#[inline]
pub fn linear_to_db(linear: f64) -> f64 {
    if linear <= 1e-12 {
        -120.0
    } else {
        20.0 * linear.log10()
    }
}
