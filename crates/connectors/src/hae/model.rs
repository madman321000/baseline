//! Serde mirror of the HAE JSON export, version 2 (format docs: help.healthyapps.dev → Export Format).
//! Deliberately lenient: unknown fields are ignored, metrics/workouts/points stay as JSON and are parsed
//! one by one, so one odd item never rejects a whole payload.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
pub struct Export {
    pub data: ExportData,
}

#[derive(Debug, Default, Deserialize)]
pub struct ExportData {
    /// Expected to be an array; anything else is counted as bad, not fatal.
    #[serde(default)]
    pub metrics: Value,
    /// Kept as raw JSON so each workout's original payload can be stored with its raw row.
    #[serde(default)]
    pub workouts: Value,
}

/// `{ qty, units }`. A missing or non-numeric `qty` reads as `None`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Qty {
    #[serde(default)]
    pub qty: Option<Value>,
    #[serde(default)]
    pub units: String,
}

impl Qty {
    pub fn value(&self) -> Option<f64> {
        self.qty
            .as_ref()
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HrSummary {
    pub min: Option<Qty>,
    pub avg: Option<Qty>,
    pub max: Option<Qty>,
}

/// Workout, export version 2. Version 1 workouts have no `id` and are reported as skipped.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workout {
    pub id: Option<String>,
    pub name: Option<String>,
    pub start: Option<String>,
    pub end: Option<String>,
    /// Seconds.
    pub duration: Option<Value>,
    /// v2: `{ name, identifier }`; tolerate a bare string too.
    pub source: Option<Value>,
    #[serde(default, deserialize_with = "lenient")]
    pub active_energy_burned: Option<Qty>,
    #[serde(default, deserialize_with = "lenient")]
    pub distance: Option<Qty>,
    #[serde(default, deserialize_with = "lenient")]
    pub heart_rate: Option<HrSummary>,
    #[serde(default, deserialize_with = "lenient")]
    pub avg_heart_rate: Option<Qty>,
    #[serde(default, deserialize_with = "lenient")]
    pub max_heart_rate: Option<Qty>,
    /// `[{date, Min, Avg, Max, units, source}]`, parsed point by point.
    #[serde(default)]
    pub heart_rate_data: Option<Value>,
}

/// Deserialize an optional field, treating any shape mismatch as absent.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}
