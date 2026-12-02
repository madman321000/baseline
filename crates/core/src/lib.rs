//! Pure domain logic for Baseline. No I/O, no async, no platform code.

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
