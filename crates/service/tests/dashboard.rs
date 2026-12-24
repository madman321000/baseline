//! Dashboard queries over a small hand-built store; expected values computed by hand (see comments).
#![allow(clippy::unwrap_used)]

use baseline_core::metrics::readiness::Arrow;
use baseline_core::metrics::AcwrBand;
use baseline_core::model::{
    metric, DailyMetric, HrDetail, RawActivity, Recovery, Source, SportFamily,
};
use baseline_service::dashboard;
use baseline_service::settings::Settings;
use baseline_store::{MergeSettings, Store};
use chrono::{DateTime, Duration, NaiveDate, Utc};

const EPS: f64 = 1e-6;

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}
fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn dm(date: &str, source: Source, m: &str, app: &str, v: f64) -> DailyMetric {
    DailyMetric {
        date_local: d(date),
        source,
        metric: m.into(),
        value: v,
        unit: String::new(),
        source_app: app.into(),
    }
}

fn settings() -> Settings {
    Settings {
        hr_max: Some(190.0),
        hr_rest: Some(50.0),
        ..Settings::default()
    }
}

async fn store() -> Store {
    let s = Store::open_in_memory().await.unwrap();
    let ah = Source::AppleHealth;
    let day = "2026-12-01";
    s.upsert_daily_metrics(&[
        dm(day, ah, metric::DIETARY_ENERGY_KCAL, "MacroFactor", 2500.0),
        dm(
            day,
            ah,
            metric::DIETARY_ENERGY_KCAL,
            "Other Food App",
            3000.0,
        ),
        dm(day, ah, metric::PROTEIN_G, "MacroFactor", 150.0),
        dm(day, ah, metric::ACTIVE_ENERGY_KCAL, "Apple Watch", 600.0),
        dm(day, ah, metric::ACTIVE_ENERGY_KCAL, "WHOOP", 900.0),
        dm(day, ah, metric::BASAL_ENERGY_KCAL, "Apple Watch", 1700.0),
        dm(day, ah, metric::WEIGHT_KG, "Withings", 80.0),
        dm(day, ah, metric::HRV_MS, "Apple Watch", 80.0),
    ])
    .await
    .unwrap();
    for (i, hrv) in [50.0, 52.0, 48.0, 50.0, 52.0, 48.0, 50.0, 53.0]
        .into_iter()
        .enumerate()
    {
        let date = d("2026-11-24") + Duration::days(i as i64);
        let r = Recovery {
            hrv_ms: Some(hrv),
            score: (date == d(day)).then_some(70.0),
            sleep_s: Some(27_000.0),
            ..Recovery::default()
        };
        s.upsert_recovery(date, Source::Whoop, &r).await.unwrap();
    }
    let run = RawActivity {
        source: Source::Strava,
        source_id: "1".into(),
        start_utc: t("2026-12-01T07:00:00Z"),
        end_utc: t("2026-12-01T07:30:00Z"),
        sport_raw: "Run".into(),
        sport_family: SportFamily::Run,
        distance_m: Some(6000.0),
        moving_s: Some(1800.0),
        elapsed_s: Some(1800.0),
        avg_hr: Some(150.0),
        max_hr: Some(170.0),
        kj: None,
        strain: None,
        zone_time: None,
        hr_detail: HrDetail::Summary,
        source_app: None,
    };
    s.upsert_raw_activity(&run, "{}").await.unwrap();
    let st = settings();
    let ms = MergeSettings {
        tz: st.tz(),
        hr: dashboard::hr_params(&s, &st, d(day)).await.unwrap(),
    };
    s.recompute_merges(run.start_utc, run.end_utc, &ms)
        .await
        .unwrap();
    s
}

#[tokio::test]
async fn today_hand_computed() {
    let s = store().await;
    let td = dashboard::today(&s, &settings(), d("2026-12-01"))
        .await
        .unwrap();

    assert_eq!(td.recovery_score, Some(70.0));
    // WHOOP HRV wins over Apple Health's 80. Previous 7 days 50,52,48,50,52,48,50: mean 50,
    // sample sd = sqrt(16/6) = 1.632993; z = (53 − 50)/1.632993 = 1.837117 → StrongUp.
    let hrv = td.hrv.unwrap();
    assert_eq!(hrv.source, Source::Whoop);
    assert!((hrv.compare.value - 53.0).abs() < EPS);
    assert!((hrv.compare.z7.unwrap() - 1.837117).abs() < EPS);
    assert_eq!(hrv.arrow, Some(Arrow::StrongUp));
    assert!(td.rhr.is_none());
    assert_eq!(td.sleep_s, Some(27_000.0));

    // Fuel: in = MacroFactor 2500 (not the other app); out = Watch 600 + 1700 (WHOOP's copy dropped).
    let f = td.fuel;
    assert_eq!(f.energy_in_kcal, Some(2500.0));
    assert_eq!(f.energy_out_kcal, Some(2300.0));
    assert_eq!(f.balance_kcal, Some(200.0));
    // Trend starts at the only weigh-in: 80 kg. 150 / 80 = 1.875 g/kg; target 80 × 1.8 = 144 g.
    assert!((f.protein_g_per_kg.unwrap() - 1.875).abs() < EPS);
    assert!((f.protein_target_g.unwrap() - 144.0).abs() < EPS);
    assert_eq!(td.weight_trend_kg, Some(80.0));

    // TRIMP (Banister, male): HRr = (150−50)/(190−50) = 0.714286;
    // 30 × 0.714286 × 0.64 × e^(1.92 × 0.714286) = 54.047680.
    assert_eq!(td.activities.len(), 1);
    let trimp = td.activities[0].trimp.unwrap();
    assert!((trimp - 54.047680).abs() < EPS, "{trimp}");
    // First load ever: ATL = L·(1 − e^(−1/7)) = 7.194941, CTL = L·(1 − e^(−1/42)) = 1.271651, TSB = 0.
    let p = td.load.unwrap();
    assert!((p.atl - 7.194941).abs() < EPS && (p.ctl - 1.271651).abs() < EPS && p.tsb.abs() < EPS);
    // ACWR = 7.194941 / 1.271651 = 5.66 → high risk.
    assert_eq!(td.acwr_band, Some(AcwrBand::HighRisk));
    assert_eq!((td.hr.hr_max, td.hr.hr_rest), (190.0, 50.0));
}

#[tokio::test]
async fn load_running_recovery_series() {
    let s = store().await;
    let st = settings();
    let l = dashboard::training_load(&s, &st, d("2026-12-03"), 14)
        .await
        .unwrap();
    assert_eq!(l.points.len(), 14);
    assert_eq!(l.points[0].date, d("2026-11-20"));
    let on = |x: &str| *l.points.iter().find(|p| p.date == d(x)).unwrap();
    assert!((on("2026-12-01").load - 54.047680).abs() < EPS);
    assert_eq!(on("2026-12-02").load, 0.0);
    // Day after: ATL decays by e^(−1/7): 7.194941 × 0.866878 = 6.237143; TSB = CTL − ATL of the day before.
    assert!((on("2026-12-02").atl - 6.237143).abs() < 1e-5);
    assert!((on("2026-12-02").tsb - (1.271651 - 7.194941)).abs() < 1e-5);
    // 2026-12-01 is a Tuesday in the ISO week of 11-30.
    let cell = l.weeks.iter().find(|c| c.load > 0.0).unwrap();
    assert_eq!((cell.week_start, cell.weekday), (d("2026-11-30"), 1));

    let r = dashboard::running(&s, &st, d("2026-12-03"), 4)
        .await
        .unwrap();
    assert_eq!(r.runs.len(), 1);
    // 1800 s / 6000 m = 300 s/km.
    assert!((r.runs[0].pace_s_per_km - 300.0).abs() < EPS);
    let w = r.weeks.iter().find(|w| w.run_count > 0).unwrap();
    assert_eq!((w.week_start, w.distance_m), (d("2026-11-30"), 6000.0));

    let rec = dashboard::recovery(&s, &st, d("2026-12-02"), 7)
        .await
        .unwrap();
    assert_eq!(rec.len(), 7);
    let dec2 = rec.iter().find(|r| r.date == d("2026-12-02")).unwrap();
    assert!((dec2.prev_load - 54.047680).abs() < EPS);
    let dec1 = rec.iter().find(|r| r.date == d("2026-12-01")).unwrap();
    assert_eq!((dec1.score, dec1.hrv_ms), (Some(70.0), Some(53.0)));
}

#[tokio::test]
async fn weight_goal_progress_needs_a_goal_and_uses_weigh_ins() {
    let s = store().await;
    let day = d("2026-12-01");
    assert_eq!(
        dashboard::weight_goal_progress(&s, &settings(), day)
            .await
            .unwrap(),
        None
    );
    let with_goal = Settings {
        weight_goal_kg: Some(75.0),
        ..settings()
    };
    let g = dashboard::weight_goal_progress(&s, &with_goal, day)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(g.goal_kg, 75.0);
    assert_eq!(g.current_kg, Some(80.0));
    assert_eq!(g.avg_7d_kg, Some(80.0));
    assert_eq!(g.avg_30d_kg, Some(80.0));
    assert_eq!(g.remaining_kg, Some(-5.0));
    assert_eq!(g.eta, None);
}

#[tokio::test]
async fn empty_store_is_all_none() {
    let s = Store::open_in_memory().await.unwrap();
    let td = dashboard::today(&s, &Settings::default(), d("2026-12-01"))
        .await
        .unwrap();
    assert!(td.hrv.is_none() && td.recovery_score.is_none() && td.activities.is_empty());
    assert_eq!(td.fuel.energy_in_kcal, None);
    // Defaults with nothing known: HRmax 190, HRrest 60.
    assert_eq!((td.hr.hr_max, td.hr.hr_rest), (190.0, 60.0));
    assert!(
        dashboard::running(&s, &Settings::default(), d("2026-12-01"), 12)
            .await
            .unwrap()
            .runs
            .is_empty()
    );
}

#[tokio::test]
async fn unlinked_records_lists_held_records_but_not_mirrors() {
    let s = store().await;
    let st = settings();
    let ms = MergeSettings {
        tz: st.tz(),
        hr: dashboard::hr_params(&s, &st, d("2026-12-01"))
            .await
            .unwrap(),
    };
    // Lock the Strava run, then a Watch record of the same session arrives: held back.
    let acts = dashboard::activities(&s, &st, d("2026-12-01"), d("2026-12-01"))
        .await
        .unwrap();
    s.merge_activities(&[acts[0].activity.id], &[], &ms)
        .await
        .unwrap();
    let watch = |id: &str, app: &str| RawActivity {
        source: Source::AppleHealth,
        source_id: id.into(),
        start_utc: t("2026-12-01T07:01:00Z"),
        end_utc: t("2026-12-01T07:29:00Z"),
        sport_raw: "Running".into(),
        sport_family: SportFamily::Run,
        distance_m: Some(5900.0),
        moving_s: Some(1680.0),
        elapsed_s: Some(1680.0),
        avg_hr: Some(149.0),
        max_hr: None,
        kj: None,
        strain: None,
        zone_time: None,
        hr_detail: HrDetail::Summary,
        source_app: Some(app.into()),
    };
    let held = s
        .upsert_raw_activity(&watch("w1", "Apple Watch"), "{}")
        .await
        .unwrap();
    s.upsert_raw_activity(&watch("m1", "Strava"), "{}")
        .await
        .unwrap();
    let r = s
        .recompute_merges(t("2026-12-01T07:00:00Z"), t("2026-12-01T07:30:00Z"), &ms)
        .await
        .unwrap();
    assert_eq!(r.held_records, 1);
    let un = dashboard::unlinked_records(&s, &st, d("2026-12-01"), d("2026-12-01"))
        .await
        .unwrap();
    assert_eq!(un.iter().map(|x| x.id).collect::<Vec<_>>(), vec![held]);
    // Outside the range: nothing.
    assert!(
        dashboard::unlinked_records(&s, &st, d("2026-12-02"), d("2026-12-03"))
            .await
            .unwrap()
            .is_empty()
    );
}
