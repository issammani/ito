//! Policy and estimation for adaptive storage optimization.

mod estimate;
mod policy;

pub use estimate::RepresentationEstimate;
pub use policy::{OptimizationDecision, OptimizationPolicy};
