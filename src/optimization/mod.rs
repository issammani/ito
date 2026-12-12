//! Policy and estimation for adaptive storage optimization.

mod estimate;
mod history;
mod policy;
mod report;

pub use estimate::RepresentationEstimate;
pub use history::AccessHistory;
pub use policy::{OptimizationDecision, OptimizationPolicy};
pub use report::OptimizationReport;
