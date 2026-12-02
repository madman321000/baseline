//! Connectors for external data sources. Each source has `model.rs` (serde mirror of the API),
//! `parse.rs` (pure conversion to core models, snapshot-tested) and, for API sources, `client.rs`.

pub mod hae;
