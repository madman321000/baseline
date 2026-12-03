//! Serde mirrors of WHOOP v2 responses. Lenient: unknown fields ignored, scores optional
//! (`score` is present only when `score_state == "SCORED"`).

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

/// Collection page: `{ records, next_token }`. Records stay JSON so each can be parsed (and kept) alone.
#[derive(Debug, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub records: Vec<Value>,
    pub next_token: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ZoneDurations {
    pub zone_zero_milli: Option<f64>,
    pub zone_one_milli: Option<f64>,
    pub zone_two_milli: Option<f64>,
    pub zone_three_milli: Option<f64>,
    pub zone_four_milli: Option<f64>,
    pub zone_five_milli: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkoutScore {
    pub strain: Option<f64>,
    pub average_heart_rate: Option<f64>,
    pub max_heart_rate: Option<f64>,
    pub kilojoule: Option<f64>,
    pub distance_meter: Option<f64>,
    pub zone_durations: Option<ZoneDurations>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Workout {
    pub id: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub timezone_offset: Option<String>,
    pub sport_name: Option<String>,
    pub score_state: Option<String>,
    pub score: Option<WorkoutScore>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StageSummary {
    pub total_in_bed_time_milli: Option<f64>,
    pub total_awake_time_milli: Option<f64>,
    pub total_light_sleep_time_milli: Option<f64>,
    pub total_slow_wave_sleep_time_milli: Option<f64>,
    pub total_rem_sleep_time_milli: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SleepScore {
    pub stage_summary: Option<StageSummary>,
    pub sleep_performance_percentage: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sleep {
    pub id: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub timezone_offset: Option<String>,
    #[serde(default)]
    pub nap: bool,
    pub score_state: Option<String>,
    pub score: Option<SleepScore>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecoveryScore {
    pub recovery_score: Option<f64>,
    pub resting_heart_rate: Option<f64>,
    pub hrv_rmssd_milli: Option<f64>,
    pub spo2_percentage: Option<f64>,
    pub skin_temp_celsius: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Recovery {
    pub sleep_id: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub score_state: Option<String>,
    pub score: Option<RecoveryScore>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BodyMeasurement {
    pub max_heart_rate: Option<f64>,
    pub weight_kilogram: Option<f64>,
}
