//! Connectors for external data sources. Each source has `model.rs` (serde mirror of the API),
//! `parse.rs` (pure conversion to core models, snapshot-tested) and, for API sources, `client.rs`
//! and `sync.rs`.

pub mod error;
pub mod hae;
pub mod oauth;
pub mod repcount;
pub mod strava;
pub mod whoop;

pub use error::{ConnectorError, Result};
