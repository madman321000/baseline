//! Core data model shared by every crate. Units: metres, seconds, kJ, bpm, kg. Times are UTC.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

/// Where a record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Strava,
    Whoop,
    /// Apple Health, received via Health Auto Export.
    AppleHealth,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Strava, Source::Whoop, Source::AppleHealth];

    pub fn as_str(self) -> &'static str {
        match self {
            Source::Strava => "strava",
            Source::Whoop => "whoop",
            Source::AppleHealth => "apple_health",
        }
    }

    pub fn parse(s: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// Normalised sport family used for matching and analysis. Serialised as its display name ("Run").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub enum SportFamily {
    Run,
    Ride,
    Walk,
    Strength,
    Swim,
    Other,
}

impl SportFamily {
    pub const ALL: [SportFamily; 6] = [
        SportFamily::Run,
        SportFamily::Ride,
        SportFamily::Walk,
        SportFamily::Strength,
        SportFamily::Swim,
        SportFamily::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SportFamily::Run => "Run",
            SportFamily::Ride => "Ride",
            SportFamily::Walk => "Walk",
            SportFamily::Strength => "Strength",
            SportFamily::Swim => "Swim",
            SportFamily::Other => "Other",
        }
    }

    pub fn parse(s: &str) -> Option<SportFamily> {
        SportFamily::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// Seconds spent (and metres covered) in each of the five HR zones, Z1..Z5.
/// Time below Z1 is not counted.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct ZoneTime {
    pub seconds: [f64; 5],
    /// Distance covered while in each zone (only known from streams; zeros otherwise).
    pub meters: [f64; 5],
}

impl ZoneTime {
    pub fn total_seconds(&self) -> f64 {
        self.seconds.iter().sum()
    }
    /// True unless there is a positive, finite amount of zone time.
    pub fn is_empty(&self) -> bool {
        !self.seconds.iter().any(|s| s.is_finite() && *s > 0.0)
    }
    pub fn add(&mut self, other: &ZoneTime) {
        for i in 0..5 {
            self.seconds[i] += other.seconds[i];
            self.meters[i] += other.meters[i];
        }
    }
}

/// How complete a record's heart-rate data is. Higher is better; used for HR field precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum HrDetail {
    None = 0,
    /// avg/max only
    Summary = 1,
    /// coarse samples (e.g. Apple Health per-minute HR during a workout)
    Samples = 2,
    /// per-zone durations (WHOOP)
    Zones = 3,
    /// full second-by-second stream (Strava)
    Stream = 4,
}

/// One activity exactly as one source reported it. Never deleted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawActivity {
    pub source: Source,
    /// The source's own id (Strava activity id, WHOOP workout UUID, HAE workout id).
    pub source_id: String,
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    /// The source's own sport string, as given.
    pub sport_raw: String,
    pub sport_family: SportFamily,
    pub distance_m: Option<f64>,
    pub moving_s: Option<f64>,
    pub elapsed_s: Option<f64>,
    pub avg_hr: Option<f64>,
    pub max_hr: Option<f64>,
    pub kj: Option<f64>,
    /// WHOOP strain (0–21). WHOOP only.
    pub strain: Option<f64>,
    pub zone_time: Option<ZoneTime>,
    pub hr_detail: HrDetail,
    /// For Apple Health records: the app that wrote the record into Health (e.g. "Strava", "WHOOP", "Apple Watch").
    pub source_app: Option<String>,
}

impl RawActivity {
    pub fn duration_s(&self) -> f64 {
        (self.end_utc - self.start_utc).num_milliseconds() as f64 / 1000.0
    }
}

/// A canonical (merged) activity — one per real-world session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct Activity {
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub start_utc: DateTime<Utc>,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub end_utc: DateTime<Utc>,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub date_local: NaiveDate,
    pub sport_family: SportFamily,
    pub distance_m: Option<f64>,
    pub moving_s: Option<f64>,
    pub avg_hr: Option<f64>,
    pub max_hr: Option<f64>,
    pub kj: Option<f64>,
    pub trimp: Option<f64>,
    pub strain: Option<f64>,
    pub zone_time: Option<ZoneTime>,
    pub primary_source: Source,
    pub sources: Vec<Source>,
    pub user_locked: bool,
}

/// Biological sex used only to choose TRIMP coefficients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum TrimpSex {
    #[default]
    Male,
    Female,
}

/// Canonical metric keys for `daily_metric.metric`.
pub mod metric {
    pub const ACTIVE_ENERGY_KCAL: &str = "active_energy_kcal";
    pub const BASAL_ENERGY_KCAL: &str = "basal_energy_kcal";
    pub const STEPS: &str = "steps";
    pub const RESTING_HR: &str = "resting_hr";
    pub const HRV_MS: &str = "hrv_ms";
    pub const VO2_MAX: &str = "vo2_max";
    pub const WEIGHT_KG: &str = "weight_kg";
    pub const BODY_FAT_PCT: &str = "body_fat_pct";
    pub const SLEEP_S: &str = "sleep_s";
    pub const DIETARY_ENERGY_KCAL: &str = "dietary_energy_kcal";
    pub const PROTEIN_G: &str = "protein_g";
    pub const CARBS_G: &str = "carbs_g";
    pub const FAT_G: &str = "fat_g";
    pub const FIBER_G: &str = "fiber_g";
    pub const WATER_ML: &str = "water_ml";
}

/// One daily value of one metric from one source (and the app that wrote it, for Apple Health).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyMetric {
    pub date_local: NaiveDate,
    pub source: Source,
    /// One of [`metric`]'s keys.
    pub metric: String,
    pub value: f64,
    pub unit: String,
    /// Writing app for Apple Health samples (e.g. "MacroFactor"); empty for API sources.
    pub source_app: String,
}

/// One sample of a daily metric, kept individually so a day can be recomputed when more samples arrive
/// (see [`crate::aggregate`]). Identified by `(source, metric, source_app, start_utc, end_utc)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricPoint {
    pub source: Source,
    pub metric: String,
    pub source_app: String,
    /// The local day this sample counts towards.
    pub date_local: NaiveDate,
    pub start_utc: DateTime<Utc>,
    /// For interval samples (sleep segments); `None` for instants and daily summaries.
    pub end_utc: Option<DateTime<Utc>>,
    pub value: f64,
    pub unit: String,
    /// A whole-day summary rather than an individual reading. For one (source, metric, app, day) the
    /// store keeps only the kind received last.
    pub summary: bool,
}

/// One night's recovery/sleep summary from one source.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Recovery {
    pub score: Option<f64>,
    pub hrv_ms: Option<f64>,
    pub rhr: Option<f64>,
    pub spo2: Option<f64>,
    pub skin_temp_c: Option<f64>,
    pub sleep_s: Option<f64>,
    pub sleep_perf: Option<f64>,
}
