//! Cost estimation for adaptive storage decisions.

mod estimate;
mod model;

pub use estimate::{CostEstimate, RelocationCost};
pub use model::{CostModel, CostWeights};
