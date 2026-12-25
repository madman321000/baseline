//! User settings, stored as one JSON document under the `app.settings` key. Nothing secret lives here.

use baseline_core::lifts::{default_main_lifts, default_tracked_lifts, LiftCatalog, LiftMerge};
use baseline_core::metrics::trimp::DEFAULT_HR_MAX;
use baseline_core::model::TrimpSex;
use baseline_store::Store;
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{Result, ServiceError};

pub const KEY: &str = "app.settings";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Units {
    #[default]
    Metric,
    Imperial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum StrengthUnit {
    Kg,
    #[default]
    Lb,
}

pub const LB_PER_KG: f64 = 2.204_622_621_85;

impl StrengthUnit {
    pub fn from_kg(self, kg: f64) -> f64 {
        match self {
            StrengthUnit::Kg => kg,
            StrengthUnit::Lb => kg * LB_PER_KG,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[serde(default)]
pub struct Settings {
    /// IANA time zone used for "day" bucketing, e.g. `Europe/London`.
    pub timezone: String,
    pub units: Units,
    /// Unit for lift loads and volume; values are kg internally.
    pub strength_unit: StrengthUnit,
    /// Overrides for TRIMP; `None` = derived (see docs/metrics.md, HR settings defaults).
    pub hr_max: Option<f64>,
    pub hr_rest: Option<f64>,
    pub sex: TrimpSex,
    pub protein_g_per_kg: f64,
    /// Target body weight in kg (stored in SI whatever the display units).
    pub weight_goal_kg: Option<f64>,
    /// How far back the first Strava/WHOOP sync goes.
    pub backfill_days: u32,
    pub sync_minutes: u32,
    pub launch_at_login: bool,
    /// Mirrors Health Auto Export's "Summarize Data" toggle (decides how metric points are read).
    pub hae_summarize: bool,
    pub hae_port: u16,
    pub oauth_port: u16,
    /// OAuth client IDs of the user's own API applications (not secret; secrets are in the Keychain).
    pub strava_client_id: String,
    pub whoop_client_id: String,
    /// Folder watched for RepCount CSV exports (empty = none).
    pub repcount_folder: String,
    /// Extra exercise-name merges on top of the built-in ones (`from` is matched case-insensitively).
    pub lift_merges: Vec<LiftMerge>,
    /// Lifts used for relative strength.
    pub main_lifts: Vec<String>,
    /// Lifts with a 1RM series, in addition to the main lifts.
    pub tracked_lifts: Vec<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            timezone: "UTC".into(),
            units: Units::Metric,
            strength_unit: StrengthUnit::Lb,
            hr_max: None,
            hr_rest: None,
            sex: TrimpSex::Male,
            protein_g_per_kg: baseline_core::metrics::fuel::DEFAULT_PROTEIN_G_PER_KG,
            weight_goal_kg: None,
            backfill_days: 365,
            sync_minutes: 30,
            launch_at_login: false,
            hae_summarize: true,
            hae_port: 8765,
            oauth_port: 8766,
            strava_client_id: String::new(),
            whoop_client_id: String::new(),
            repcount_folder: String::new(),
            lift_merges: Vec::new(),
            main_lifts: default_main_lifts(),
            tracked_lifts: default_tracked_lifts(),
        }
    }
}

impl Settings {
    pub fn tz(&self) -> Tz {
        self.timezone.parse().unwrap_or(Tz::UTC)
    }

    pub fn lift_catalog(&self) -> LiftCatalog {
        LiftCatalog::new(&self.lift_merges, &self.main_lifts, &self.tracked_lifts)
    }

    /// Reject values that would break sync or metrics. Trims client IDs.
    pub fn validate(mut self) -> Result<Settings> {
        let bad = |m: &str| Err(ServiceError::InvalidSetting(m.into()));
        if self.timezone.parse::<Tz>().is_err() {
            return bad("timezone is not an IANA zone name");
        }
        let ok_hr = |v: Option<f64>, lo: f64, hi: f64| {
            v.is_none_or(|x| x.is_finite() && (lo..=hi).contains(&x))
        };
        if !ok_hr(self.hr_max, 100.0, 240.0) {
            return bad("max HR must be 100–240");
        }
        if !ok_hr(self.hr_rest, 25.0, 120.0) {
            return bad("resting HR must be 25–120");
        }
        if self.hr_rest.unwrap_or(0.0) >= self.hr_max.unwrap_or(DEFAULT_HR_MAX).max(100.0) {
            return bad("resting HR must be below max HR");
        }
        if !(self.protein_g_per_kg.is_finite() && (0.5..=4.0).contains(&self.protein_g_per_kg)) {
            return bad("protein target must be 0.5–4 g/kg");
        }
        if !self
            .weight_goal_kg
            .is_none_or(|g| g.is_finite() && (20.0..=500.0).contains(&g))
        {
            return bad("weight goal must be 20–500 kg");
        }
        if !(1..=3650).contains(&self.backfill_days) {
            return bad("backfill must be 1–3650 days");
        }
        if !(5..=1440).contains(&self.sync_minutes) {
            return bad("sync interval must be 5–1440 minutes");
        }
        if self.hae_port < 1024 || self.oauth_port < 1024 || self.hae_port == self.oauth_port {
            return bad("ports must be ≥ 1024 and different");
        }
        self.lift_merges = self
            .lift_merges
            .into_iter()
            .map(|m| LiftMerge {
                from: m.from.trim().into(),
                to: m.to.trim().into(),
            })
            .collect();
        if self
            .lift_merges
            .iter()
            .any(|m| m.from.is_empty() || m.to.is_empty())
        {
            return bad("lift merges need both an exercise name and a lift");
        }
        let mut merge_sources = std::collections::HashSet::new();
        if !self
            .lift_merges
            .iter()
            .all(|m| merge_sources.insert(m.from.to_lowercase()))
        {
            return bad("each exercise name can be merged only once");
        }
        self.main_lifts = clean_names(self.main_lifts);
        self.tracked_lifts = clean_names(self.tracked_lifts);
        self.strava_client_id = self.strava_client_id.trim().into();
        self.whoop_client_id = self.whoop_client_id.trim().into();
        self.repcount_folder = self.repcount_folder.trim().into();
        Ok(self)
    }
}

fn clean_names(names: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    names
        .into_iter()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && seen.insert(n.to_lowercase()))
        .collect()
}

pub async fn load(store: &Store) -> Result<Settings> {
    match store.get_setting(KEY).await? {
        Some(s) => match serde_json::from_str::<Settings>(&s) {
            Ok(v) => Ok(v),
            Err(e) => {
                tracing::warn!("settings unreadable, using defaults: {e}");
                Ok(Settings::default())
            }
        },
        None => Ok(Settings::default()),
    }
}

pub async fn save(store: &Store, s: &Settings) -> Result<()> {
    store.set_setting(KEY, &serde_json::to_string(s)?).await?;
    // The HAE receiver reads this key directly.
    store
        .set_setting(
            baseline_server::hae::SUMMARIZE_SETTING,
            if s.hae_summarize { "on" } else { "off" },
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[tokio::test]
    async fn roundtrip_defaults_and_validation() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(load(&store).await.unwrap(), Settings::default());
        let s = Settings {
            timezone: "America/Los_Angeles".into(),
            strava_client_id: " 123 ".into(),
            ..Settings::default()
        }
        .validate()
        .unwrap();
        assert_eq!(s.strava_client_id, "123");
        save(&store, &s).await.unwrap();
        assert_eq!(load(&store).await.unwrap(), s);
        assert_eq!(s.tz(), chrono_tz::America::Los_Angeles);
        let goal = Settings {
            weight_goal_kg: Some(75.0),
            ..Settings::default()
        };
        assert_eq!(goal.validate().unwrap().weight_goal_kg, Some(75.0));

        for bad in [
            Settings {
                timezone: "Mars/Base".into(),
                ..Settings::default()
            },
            Settings {
                hr_max: Some(f64::NAN),
                ..Settings::default()
            },
            Settings {
                hr_rest: Some(80.0),
                hr_max: Some(150.0),
                ..Settings::default()
            }
            .with_rest(160.0),
            Settings {
                hae_port: 8766,
                ..Settings::default()
            },
            Settings {
                protein_g_per_kg: 0.0,
                ..Settings::default()
            },
            Settings {
                weight_goal_kg: Some(5.0),
                ..Settings::default()
            },
            Settings {
                weight_goal_kg: Some(f64::NAN),
                ..Settings::default()
            },
        ] {
            assert!(bad.validate().is_err());
        }
    }

    #[test]
    fn lift_overrides_are_cleaned_and_validated() {
        let s = Settings {
            lift_merges: vec![LiftMerge {
                from: " Rows ".into(),
                to: " Cable Row ".into(),
            }],
            main_lifts: vec![" Squat ".into(), "squat".into(), "".into()],
            tracked_lifts: vec!["Cable Row".into()],
            ..Settings::default()
        }
        .validate()
        .unwrap();
        assert_eq!(s.lift_merges[0].from, "Rows");
        assert_eq!(s.lift_merges[0].to, "Cable Row");
        assert_eq!(s.main_lifts, ["Squat"]);
        let catalog = s.lift_catalog();
        assert_eq!(catalog.canonical("rows"), "Cable Row");
        assert!(catalog.is_main("squat"));

        let blank = Settings {
            lift_merges: vec![LiftMerge {
                from: "  ".into(),
                to: "Squat".into(),
            }],
            ..Settings::default()
        };
        assert!(blank.validate().is_err());

        let duplicate = Settings {
            lift_merges: vec![
                LiftMerge {
                    from: "Rows".into(),
                    to: "Cable Row".into(),
                },
                LiftMerge {
                    from: " rows".into(),
                    to: "Barbell Row".into(),
                },
            ],
            ..Settings::default()
        };
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn strength_unit_defaults_to_lb_and_converts_from_kg() {
        assert_eq!(Settings::default().strength_unit, StrengthUnit::Lb);
        assert_eq!(StrengthUnit::Kg.from_kg(100.0), 100.0);
        assert!((StrengthUnit::Lb.from_kg(100.0) - 220.462_262_185).abs() < 1e-9);
        let s: Settings = serde_json::from_str(r#"{"strength_unit":"kg"}"#).unwrap();
        assert_eq!(s.strength_unit, StrengthUnit::Kg);
    }

    #[test]
    fn default_settings_use_default_lift_lists() {
        let s = Settings::default();
        assert!(s.lift_merges.is_empty());
        assert_eq!(s.main_lifts, default_main_lifts());
        assert_eq!(s.lift_catalog(), LiftCatalog::default());
    }

    #[tokio::test]
    async fn partial_or_corrupt_json_falls_back() {
        let store = Store::open_in_memory().await.unwrap();
        store
            .set_setting(KEY, r#"{"timezone":"Europe/Paris"}"#)
            .await
            .unwrap();
        let s = load(&store).await.unwrap();
        assert_eq!(s.timezone, "Europe/Paris");
        assert_eq!(s.hae_port, 8765);
        store.set_setting(KEY, "not json").await.unwrap();
        assert_eq!(load(&store).await.unwrap(), Settings::default());
    }

    impl Settings {
        fn with_rest(mut self, r: f64) -> Settings {
            self.hr_rest = Some(r);
            self.hr_max = Some(150.0);
            self
        }
    }
}
