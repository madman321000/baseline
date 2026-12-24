//! Training metrics. Each submodule is a pure function set with hand-computed unit tests and a
//! matching section in `docs/metrics.md`.

pub mod fuel;
pub mod load;
pub mod readiness;
pub mod running;
pub mod stats;
pub mod strength;
pub mod trimp;
pub mod weekly_zones;
pub mod weight_goal;

pub use load::{acwr, acwr_band, daily_load, pmc, AcwrBand, LoadPoint};
pub use readiness::{trend_arrow, Arrow};
pub use trimp::{session_load, HrParams, SessionLoad};
