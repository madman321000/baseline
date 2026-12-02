//! Serde mirror of the HAE JSON export (format docs: help.healthyapps.dev → Export Format).
//! Deliberately lenient: unknown fields are ignored, every optional field is `Option`.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub data: ExportData,
}

#[derive(Debug, Default, Deserialize)]
pub struct ExportData {
    #[serde(default)]
    pub metrics: Vec<Metric>,
    #[serde(default)]
    /// Kept as raw JSON so each workout's original payload can be stored with its raw row.
    pub workouts: Vec<Value>,
}

#[derive(Debug, Deserialize)]
pub struct Metric {
    pub name: String,
    #[serde(default)]
    pub units: String,
    /// Shapes vary per metric (qty / Min-Avg-Max / sleep fields), so points stay as JSON objects.
    #[serde(default)]
    pub data: Vec<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Qty {
    pub qty: f64,
    #[serde(default)]
    pub units: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HrSummary {
    pub min: Option<Qty>,
    pub avg: Option<Qty>,
    pub max: Option<Qty>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HrPoint {
    pub date: String,
    #[serde(rename = "Avg")]
    pub avg: Option<f64>,
    #[serde(rename = "Min")]
    pub min: Option<f64>,
    #[serde(rename = "Max")]
    pub max: Option<f64>,
    /// Some exports use `qty` for single readings.
    pub qty: Option<f64>,
}

/// Workout, export version 2 (version 1 fields are accepted where they overlap).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workout {
    pub id: String,
    pub name: String,
    pub start: String,
    pub end: String,
    /// Seconds.
    pub duration: Option<f64>,
    /// v2: `{ name, identifier }`; tolerate a bare string too.
    pub source: Option<Value>,
    pub active_energy_burned: Option<Qty>,
    pub total_energy: Option<Qty>,
    pub distance: Option<Qty>,
    pub heart_rate: Option<HrSummary>,
    pub avg_heart_rate: Option<Qty>,
    pub max_heart_rate: Option<Qty>,
    #[serde(default)]
    pub heart_rate_data: Vec<HrPoint>,
    pub is_indoor: Option<bool>,
}
