//! Serde mirrors of the Strava responses we use. Lenient: unknown fields are ignored, most are optional.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct SummaryActivity {
    pub id: i64,
    pub sport_type: Option<String>,
    #[serde(rename = "type")]
    pub legacy_type: Option<String>,
    pub start_date: DateTime<Utc>,
    pub distance: Option<f64>,
    pub moving_time: Option<f64>,
    pub elapsed_time: Option<f64>,
    #[serde(default)]
    pub has_heartrate: bool,
    pub average_heartrate: Option<f64>,
    pub max_heartrate: Option<f64>,
    pub kilojoules: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ZoneRange {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HeartRateZoneRanges {
    #[serde(default)]
    pub custom_zones: bool,
    #[serde(default)]
    pub zones: Vec<ZoneRange>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Zones {
    pub heart_rate: Option<HeartRateZoneRanges>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Stream {
    #[serde(default)]
    pub data: Vec<serde_json::Value>,
}

/// `GET /activities/{id}/streams?key_by_type=true` → object keyed by stream type.
pub type StreamSet = HashMap<String, Stream>;
