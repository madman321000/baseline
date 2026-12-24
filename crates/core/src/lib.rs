//! Pure domain logic for Baseline. No I/O, no async, no platform code.
//!
//! Everything here is a function over plain structs so it can be unit- and property-tested
//! without a database or network. See `docs/metrics.md` and `docs/dedup.md`.

pub mod aggregate;
pub mod dedup;
pub mod lifts;
pub mod metrics;
pub mod model;
pub mod sport;
pub mod zones;

/// Crate version, surfaced in the UI "about" line.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert!(!super::version().is_empty());
    }
}
