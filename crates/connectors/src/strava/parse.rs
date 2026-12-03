//! Pure conversion of Strava payloads to core models.

use baseline_core::model::{HrDetail, RawActivity, Source, ZoneTime};
use baseline_core::sport::sport_family;
use baseline_core::zones::{zone_time_from_samples, HrSample, HrZones};
use chrono::Duration;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::{StreamSet, SummaryActivity, Zones};

const KCAL_TO_KJ: f64 = 4.184;

fn pos(x: Option<f64>) -> Option<f64> {
    x.filter(|v| v.is_finite() && *v >= 0.0)
}

/// One `/athlete/activities` item → `RawActivity` + the JSON we keep (the summary minus the GPS `map`).
/// `None` if the item lacks the fields every activity has (id, start_date).
pub fn parse_activity(v: &Value) -> Option<(RawActivity, String)> {
    let a: SummaryActivity = match serde_json::from_value(v.clone()) {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("skipping unparseable Strava activity: {e}");
            return None;
        }
    };
    let sport_raw = a.sport_type.or(a.legacy_type).unwrap_or_default();
    let elapsed = pos(a.elapsed_time);
    let moving = pos(a.moving_time);
    // A zero elapsed time (seen on manual entries) means unknown: fall back to moving time.
    let dur_s = elapsed.filter(|v| *v > 0.0).or(moving).unwrap_or(0.0);
    let hr = |x: Option<f64>| {
        if a.has_heartrate {
            x.filter(|v| v.is_finite() && *v > 0.0)
        } else {
            None
        }
    };
    let (avg_hr, max_hr) = (hr(a.average_heartrate), hr(a.max_heartrate));
    let raw = RawActivity {
        source: Source::Strava,
        source_id: a.id.to_string(),
        start_utc: a.start_date,
        end_utc: a.start_date + Duration::milliseconds((dur_s * 1000.0).round() as i64),
        sport_family: sport_family(Source::Strava, &sport_raw),
        sport_raw,
        distance_m: pos(a.distance).filter(|d| *d > 0.0),
        moving_s: moving,
        elapsed_s: elapsed,
        avg_hr,
        max_hr,
        // Strava's `kilojoules` is mechanical work (power meter). Baseline's `kj` is energy expended,
        // as Apple Health and WHOOP report it. With ~24% gross efficiency, 1 kJ of work ≈ 1 kcal
        // expended, so expended kJ ≈ work kJ × 4.184 (docs/dedup.md).
        kj: pos(a.kilojoules).map(|w| w * KCAL_TO_KJ),
        strain: None,
        zone_time: None,
        hr_detail: if avg_hr.is_some() {
            HrDetail::Summary
        } else {
            HrDetail::None
        },
        source_app: None,
    };
    let mut kept = v.clone();
    if let Some(o) = kept.as_object_mut() {
        o.remove("map");
        o.remove("start_latlng");
        o.remove("end_latlng");
    }
    Some((raw, kept.to_string()))
}

/// HR zones from `/athlete/zones`, if the athlete has five usable ranges.
pub fn parse_zones(z: &Zones) -> Option<HrZones> {
    let ranges: Vec<(f64, f64)> = z
        .heart_rate
        .as_ref()?
        .zones
        .iter()
        .map(|r| (r.min, r.max))
        .collect();
    HrZones::from_ranges(&ranges)
}

/// The stream columns we keep for an activity (stored gzip'd as the `streams` stream kind).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityStreams {
    /// Seconds since start.
    pub time: Vec<f64>,
    /// Cumulative metres (empty if none).
    pub distance: Vec<f64>,
    /// bpm (empty if no HR).
    pub heartrate: Vec<f64>,
    /// Moving flag (empty if unknown).
    pub moving: Vec<bool>,
}

pub const STREAM_KIND: &str = "streams";
/// Stream keys requested from Strava.
pub const STREAM_KEYS: &str = "time,distance,heartrate,moving";

fn nums(set: &StreamSet, key: &str) -> Vec<f64> {
    set.get(key)
        .map(|s| {
            s.data
                .iter()
                .map(|v| v.as_f64().unwrap_or(f64::NAN))
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_streams(set: &StreamSet) -> ActivityStreams {
    ActivityStreams {
        time: nums(set, "time"),
        distance: nums(set, "distance"),
        heartrate: nums(set, "heartrate"),
        moving: set
            .get("moving")
            .map(|s| s.data.iter().map(|v| v.as_bool().unwrap_or(true)).collect())
            .unwrap_or_default(),
    }
}

impl ActivityStreams {
    /// Time and distance in each HR zone. `None` without an HR stream aligned with time.
    pub fn zone_time(&self, zones: &HrZones) -> Option<ZoneTime> {
        if self.heartrate.is_empty() || self.heartrate.len() != self.time.len() {
            return None;
        }
        let samples: Vec<HrSample> = self
            .time
            .iter()
            .zip(&self.heartrate)
            .map(|(&t_s, &hr)| HrSample { t_s, hr })
            .collect();
        let moving = (self.moving.len() == self.time.len()).then_some(self.moving.as_slice());
        let dist = (self.distance.len() == self.time.len()).then_some(self.distance.as_slice());
        Some(zone_time_from_samples(&samples, zones, moving, dist))
    }

    /// Fastest 1 km (seconds) from the time/distance streams.
    pub fn best_km_s(&self) -> Option<f64> {
        baseline_core::metrics::running::best_effort_s(&self.time, &self.distance, 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn activity_without_hr_and_map_dropped() {
        let v = json!({
            "id": 42, "name": "Lunch Ride", "sport_type": "Ride", "type": "Ride",
            "start_date": "2026-11-30T12:00:00Z", "distance": 20000.0, "moving_time": 3000,
            "elapsed_time": 3600, "has_heartrate": false, "average_heartrate": 140.0,
            "map": {"summary_polyline": "abc"}, "start_latlng": [1.0, 2.0]
        });
        let (raw, kept) = parse_activity(&v).unwrap();
        assert_eq!(raw.source_id, "42");
        assert_eq!(raw.duration_s(), 3600.0);
        assert_eq!(raw.avg_hr, None, "has_heartrate=false wins");
        assert_eq!(raw.hr_detail, HrDetail::None);
        assert!(!kept.contains("polyline") && !kept.contains("latlng"));
        assert!(parse_activity(&json!({"id": "x"})).is_none());
    }

    #[test]
    fn streams_to_zone_time() {
        let set: StreamSet = serde_json::from_value(json!({
            "time": {"data": [0, 10, 20, 30]},
            "distance": {"data": [0.0, 30.0, 60.0, 100.0]},
            "heartrate": {"data": [100, 130, 150, 150]},
            "moving": {"data": [true, true, false, true]}
        }))
        .unwrap();
        let s = parse_streams(&set);
        let zones = HrZones {
            lower: [95.0, 120.0, 140.0, 160.0, 175.0],
        };
        let zt = s.zone_time(&zones).unwrap();
        // [0,10) hr100→Z1 10 s/30 m; [10,20) hr130→Z2 10 s/30 m; [20,30) not moving → skipped.
        assert_eq!(zt.seconds, [10.0, 10.0, 0.0, 0.0, 0.0]);
        assert_eq!(zt.meters, [30.0, 30.0, 0.0, 0.0, 0.0]);
        assert!(ActivityStreams::default().zone_time(&zones).is_none());
    }
}
