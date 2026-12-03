//! Health Auto Export (iOS) JSON payloads → core models. See docs/sources.md § Health Auto Export.

pub mod model;
pub mod parse;

pub use parse::{parse_export, parse_export_with, HaeParsed, ParseOptions, ParsedWorkout};
