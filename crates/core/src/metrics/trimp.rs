//! Session training load: Banister TRIMP, falling back to Edwards TRIMP.

use serde::{Deserialize, Serialize};

use crate::model::{TrimpSex, ZoneTime};

/// Athlete HR parameters used by TRIMP.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct HrParams {
    pub hr_max: f64,
    pub hr_rest: f64,
    pub sex: TrimpSex,
}

/// How a session's load was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum LoadMethod {
    Banister,
    Edwards,
    /// No usable HR: load is 0 and the session is flagged.
    NoHr,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct SessionLoad {
    pub trimp: f64,
    pub method: LoadMethod,
}

/// (k, b) coefficients for Banister TRIMP.
fn coefficients(sex: TrimpSex) -> (f64, f64) {
    match sex {
        TrimpSex::Male => (0.64, 1.92),
        TrimpSex::Female => (0.86, 1.67),
    }
}

/// Banister TRIMP: `T_min × HRr × k × e^(b·HRr)` with `HRr = (HRavg − HRrest)/(HRmax − HRrest)`,
/// HRr clamped to [0, 1]. Returns `None` if the parameters are unusable.
pub fn banister(duration_min: f64, hr_avg: f64, p: &HrParams) -> Option<f64> {
    let range = p.hr_max - p.hr_rest;
    if !(duration_min > 0.0 && range > 0.0 && hr_avg > 0.0) {
        return None;
    }
    let hrr = ((hr_avg - p.hr_rest) / range).clamp(0.0, 1.0);
    let (k, b) = coefficients(p.sex);
    Some(duration_min * hrr * k * (b * hrr).exp())
}

/// Edwards TRIMP: `Σ zone_minutes × zone_index` with zone_index 1..5.
pub fn edwards(zt: &ZoneTime) -> f64 {
    zt.seconds
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_finite() && **s > 0.0)
        .map(|(i, s)| (s / 60.0) * (i as f64 + 1.0))
        .sum()
}

/// Load for one session: Banister if avg HR is known, else Edwards if zone times exist, else 0 / NoHr.
/// `duration_s` is whatever duration the caller deems right; callers pass moving time when known,
/// else elapsed time (see docs/metrics.md).
pub fn session_load(
    duration_s: f64,
    avg_hr: Option<f64>,
    zone_time: Option<&ZoneTime>,
    p: &HrParams,
) -> SessionLoad {
    if let Some(t) = avg_hr.and_then(|hr| banister(duration_s / 60.0, hr, p)) {
        return SessionLoad {
            trimp: t,
            method: LoadMethod::Banister,
        };
    }
    match zone_time {
        Some(zt) if !zt.is_empty() => SessionLoad {
            trimp: edwards(zt),
            method: LoadMethod::Edwards,
        },
        _ => SessionLoad {
            trimp: 0.0,
            method: LoadMethod::NoHr,
        },
    }
}

/// Fallbacks when nothing better is known.
pub const DEFAULT_HR_MAX: f64 = 190.0;
pub const DEFAULT_HR_REST: f64 = 60.0;

/// Default HR parameters: HRmax from WHOOP's body measurement, else the max HR ever observed, else 190;
/// HRrest = median of the last 30 days of resting HR, else 60. Settings may override both.
pub fn default_hr(
    whoop_max_hr: Option<f64>,
    observed_max_hr: Option<f64>,
    rhr_last_30d: &[f64],
) -> (f64, f64) {
    let ok = |x: &f64| x.is_finite() && *x > 0.0;
    let max = whoop_max_hr
        .filter(ok)
        .or(observed_max_hr.filter(ok))
        .unwrap_or(DEFAULT_HR_MAX);
    let rest = super::stats::median(rhr_last_30d)
        .filter(ok)
        .unwrap_or(DEFAULT_HR_REST);
    (max, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;
    fn p(sex: TrimpSex) -> HrParams {
        HrParams {
            hr_max: 190.0,
            hr_rest: 50.0,
            sex,
        }
    }

    #[test]
    fn banister_male_hand_computed() {
        // HRr = (150−50)/(190−50) = 0.714285714
        // 60 × 0.714285714 × 0.64 × e^(1.92×0.714285714) = 27.428571 × e^1.371428571
        //   = 27.428571 × 3.941 … = 108.0953593
        let t = banister(60.0, 150.0, &p(TrimpSex::Male)).unwrap();
        assert!((t - 108.095_359_340_223_35).abs() < EPS, "{t}");
    }

    #[test]
    fn banister_female_hand_computed() {
        // 60 × 0.714285714 × 0.86 × e^(1.67×0.714285714) = 121.4990664
        let t = banister(60.0, 150.0, &p(TrimpSex::Female)).unwrap();
        assert!((t - 121.499_066_390_642_5).abs() < EPS, "{t}");
    }

    #[test]
    fn banister_clamps_and_rejects() {
        // HR below rest → HRr 0 → 0 load
        assert_eq!(banister(30.0, 40.0, &p(TrimpSex::Male)), Some(0.0));
        // HR above max → HRr clamped to 1: 10 × 1 × 0.64 × e^1.92
        let t = banister(10.0, 250.0, &p(TrimpSex::Male)).unwrap();
        assert!((t - 6.4 * 1.92f64.exp()).abs() < EPS);
        assert_eq!(banister(0.0, 150.0, &p(TrimpSex::Male)), None);
        let bad = HrParams {
            hr_max: 50.0,
            hr_rest: 50.0,
            sex: TrimpSex::Male,
        };
        assert_eq!(banister(10.0, 150.0, &bad), None);
    }

    #[test]
    fn edwards_hand_computed() {
        // minutes [10, 20, 15, 5, 0] → 10·1 + 20·2 + 15·3 + 5·4 + 0·5 = 115
        let zt = ZoneTime {
            seconds: [600.0, 1200.0, 900.0, 300.0, 0.0],
            meters: [0.0; 5],
        };
        assert!((edwards(&zt) - 115.0).abs() < EPS);
    }

    #[test]
    fn nan_inputs_do_not_leak() {
        let pm = p(TrimpSex::Male);
        let zt = ZoneTime {
            seconds: [f64::NAN, 600.0, -60.0, 0.0, 0.0],
            meters: [0.0; 5],
        };
        // NaN avg HR → Banister unusable → Edwards over finite, positive zone time only: 10 min × 2 = 20
        let l = session_load(3600.0, Some(f64::NAN), Some(&zt), &pm);
        assert_eq!(
            l,
            SessionLoad {
                trimp: 20.0,
                method: LoadMethod::Edwards
            }
        );
        let nan_only = ZoneTime {
            seconds: [f64::NAN; 5],
            meters: [0.0; 5],
        };
        assert_eq!(
            session_load(3600.0, None, Some(&nan_only), &pm).method,
            LoadMethod::NoHr
        );
    }

    #[test]
    fn hr_defaults() {
        assert_eq!(
            default_hr(Some(195.0), Some(201.0), &[50.0, 48.0, 52.0]),
            (195.0, 50.0)
        );
        assert_eq!(default_hr(None, Some(201.0), &[]), (201.0, DEFAULT_HR_REST));
        assert_eq!(
            default_hr(Some(f64::NAN), None, &[]),
            (DEFAULT_HR_MAX, DEFAULT_HR_REST)
        );
    }

    #[test]
    fn session_load_fallbacks() {
        let zt = ZoneTime {
            seconds: [600.0, 0.0, 0.0, 0.0, 0.0],
            meters: [0.0; 5],
        };
        let pm = p(TrimpSex::Male);
        let a = session_load(3600.0, Some(150.0), Some(&zt), &pm);
        assert_eq!(a.method, LoadMethod::Banister);
        let b = session_load(3600.0, None, Some(&zt), &pm);
        assert_eq!(
            b,
            SessionLoad {
                trimp: 10.0,
                method: LoadMethod::Edwards
            }
        );
        let c = session_load(3600.0, None, None, &pm);
        assert_eq!(
            c,
            SessionLoad {
                trimp: 0.0,
                method: LoadMethod::NoHr
            }
        );
        let d = session_load(3600.0, None, Some(&ZoneTime::default()), &pm);
        assert_eq!(d.method, LoadMethod::NoHr);
    }
}
