use super::*;
use chrono::Duration;
use proptest::prelude::*;

fn t(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

fn rec(id: i64, source: Source, sport: SportFamily, start: &str, mins: i64) -> Candidate {
    let start_utc = t(start);
    Candidate {
        raw_id: id,
        raw: RawActivity {
            source,
            source_id: format!("{}-{id}", source.as_str()),
            start_utc,
            end_utc: start_utc + Duration::minutes(mins),
            sport_raw: sport.as_str().into(),
            sport_family: sport,
            distance_m: None,
            moving_s: None,
            elapsed_s: Some(mins as f64 * 60.0),
            avg_hr: None,
            max_hr: None,
            kj: None,
            strain: None,
            zone_time: None,
            hr_detail: HrDetail::None,
            source_app: (source == Source::AppleHealth).then(|| "Apple Watch".to_string()),
        },
    }
}

#[test]
fn three_sources_one_session_with_precedence() {
    let mut strava = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        50,
    );
    strava.raw.distance_m = Some(10_000.0);
    strava.raw.moving_s = Some(2900.0);
    strava.raw.kj = Some(3000.0);
    strava.raw.avg_hr = Some(150.0);
    strava.raw.hr_detail = HrDetail::Summary;
    let mut watch = rec(
        2,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:01:00Z",
        49,
    );
    watch.raw.distance_m = Some(10_100.0);
    watch.raw.kj = Some(2600.0);
    watch.raw.avg_hr = Some(149.0);
    watch.raw.hr_detail = HrDetail::Samples;
    let mut whoop = rec(
        3,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T06:58:00Z",
        55,
    );
    whoop.raw.kj = Some(2500.0);
    whoop.raw.strain = Some(11.4);
    whoop.raw.avg_hr = Some(151.0);
    whoop.raw.hr_detail = HrDetail::Zones;
    whoop.raw.zone_time = Some(ZoneTime {
        seconds: [60.0, 600.0, 1800.0, 600.0, 0.0],
        meters: [0.0; 5],
    });
    let out = canonicalize(&[whoop, watch, strava]);
    assert_eq!(out.len(), 1);
    let m = &out[0];
    assert_eq!(m.raw_ids, vec![3, 1, 2], "sorted by start");
    assert_eq!(m.primary_source, Source::Strava);
    assert_eq!(m.start_utc, t("2026-12-01T07:00:00Z"));
    assert_eq!(
        m.distance_m,
        Some(10_000.0),
        "Strava > Apple Health > WHOOP"
    );
    assert_eq!(m.moving_s, Some(2900.0));
    assert_eq!(m.kj, Some(2500.0), "WHOOP > Apple Health > Strava");
    assert_eq!(m.strain, Some(11.4));
    assert_eq!(
        m.avg_hr,
        Some(151.0),
        "HR from the most complete record (zones > samples > summary)"
    );
    assert_eq!(m.hr_detail, HrDetail::Zones);
    assert!(m.zone_time.is_some());
    assert_eq!(
        m.sources,
        vec![Source::Strava, Source::Whoop, Source::AppleHealth]
    );
}

#[test]
fn match_rule_boundaries() {
    let a = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        60,
    );
    // 15 min apart exactly: ok; overlap 45/45 → ok.
    let b = rec(
        2,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:15:00Z",
        45,
    );
    assert!(same_session(&a.raw, &b.raw));
    // 16 min apart: no.
    let c = rec(
        3,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:16:00Z",
        44,
    );
    assert!(!same_session(&a.raw, &c.raw));
    // Overlap 30 of shorter 60 = 0.5 < 0.6: no (starts 10 min apart, 40 min long vs a 60... use short records).
    let d = rec(
        4,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        20,
    );
    let e = rec(
        5,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:10:00Z",
        20,
    );
    assert!(!same_session(&d.raw, &e.raw), "overlap 10/20 = 0.5");
    let f = rec(
        6,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:08:00Z",
        20,
    );
    assert!(same_session(&d.raw, &f.raw), "overlap 12/20 = 0.6");
    // Different sports: no; Other matches anything.
    let g = rec(
        7,
        Source::Whoop,
        SportFamily::Ride,
        "2026-12-01T07:00:00Z",
        60,
    );
    assert!(!same_session(&a.raw, &g.raw));
    let h = rec(
        8,
        Source::Whoop,
        SportFamily::Other,
        "2026-12-01T07:00:00Z",
        60,
    );
    assert!(same_session(&a.raw, &h.raw));
    // Zero duration never matches.
    let z = rec(
        9,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        0,
    );
    assert!(!same_session(&a.raw, &z.raw));
}

#[test]
fn other_takes_the_specific_sport() {
    let a = rec(
        1,
        Source::Strava,
        SportFamily::Other,
        "2026-12-01T07:00:00Z",
        60,
    );
    let b = rec(
        2,
        Source::Whoop,
        SportFamily::Strength,
        "2026-12-01T07:02:00Z",
        58,
    );
    let out = canonicalize(&[a, b]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].sport_family, SportFamily::Strength);
    assert_eq!(out[0].primary_source, Source::Strava);
}

#[test]
fn mirrors_are_dropped() {
    let strava = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        50,
    );
    let mut mirror = rec(
        2,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        50,
    );
    mirror.raw.source_app = Some("Strava".into());
    let mut whoop_mirror = rec(
        3,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-03T07:00:00Z",
        50,
    );
    whoop_mirror.raw.source_app = Some("WHOOP|Jane's iPhone".into());
    assert!(is_mirror(&mirror.raw) && is_mirror(&whoop_mirror.raw));
    let out = canonicalize(&[strava, mirror, whoop_mirror]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].raw_ids, vec![1]);
}

#[test]
fn same_feed_never_merges_but_other_apps_do() {
    let a = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        50,
    );
    let b = rec(
        2,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:05:00Z",
        45,
    );
    assert_eq!(canonicalize(&[a.clone(), b]).len(), 2);
    let watch = rec(
        3,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        50,
    );
    let mut gym = rec(
        4,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:01:00Z",
        49,
    );
    gym.raw.source_app = Some("Gym App".into());
    assert_eq!(canonicalize(&[watch.clone(), gym]).len(), 1);
    let mut watch2 = rec(
        5,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:02:00Z",
        48,
    );
    watch2.raw.source_app = Some("apple watch".into());
    assert_eq!(
        canonicalize(&[watch, watch2]).len(),
        2,
        "feed app match is case-insensitive"
    );
}

#[test]
fn chain_with_conflicting_feeds_splits_deterministically() {
    // Two Strava records (a 07:00, c 07:08) both match one WHOOP record (b 07:03): WHOOP joins the
    // closer start (a: 3 min vs c: 5 min); c stays alone.
    let a = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        40,
    );
    let b = rec(
        2,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T07:03:00Z",
        40,
    );
    let c = rec(
        3,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:08:00Z",
        40,
    );
    let out = canonicalize(&[c, b, a]);
    let ids: Vec<Vec<i64>> = out.iter().map(|m| m.raw_ids.clone()).collect();
    assert_eq!(ids, vec![vec![1, 2], vec![3]]);
}

#[test]
fn force_merge_ignores_rules() {
    let a = rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        30,
    );
    let b = rec(
        2,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T09:00:00Z",
        30,
    );
    let m = force_merge(&[b, a]).unwrap();
    assert_eq!(m.raw_ids, vec![1, 2]);
    assert!(force_merge(&[]).is_none());
}

fn arb_candidates() -> impl Strategy<Value = Vec<Candidate>> {
    let one = (
        0usize..3,
        0usize..6,
        0i64..240,
        1i64..120,
        0usize..3,
        proptest::option::of(0.0f64..20_000.0),
    );
    proptest::collection::vec(one, 0..14).prop_map(|v| {
        v.into_iter()
            .enumerate()
            .map(|(i, (src, sport, start_min, dur, app, dist))| {
                let source = Source::ALL[src];
                let start = t("2026-12-01T06:00:00Z") + Duration::minutes(start_min);
                let mut c = rec(
                    i as i64 + 1,
                    source,
                    SportFamily::ALL[sport],
                    "2026-12-01T00:00:00Z",
                    0,
                );
                c.raw.start_utc = start;
                c.raw.end_utc = start + Duration::minutes(dur);
                c.raw.distance_m = dist;
                if source == Source::AppleHealth {
                    c.raw.source_app = Some(["Apple Watch", "Gym", "Strava"][app].into());
                }
                c
            })
            .collect()
    })
}

proptest! {
    #[test]
    fn order_independent(cands in arb_candidates(), seed in any::<u64>()) {
        let mut shuffled = cands.clone();
        // Deterministic shuffle from the seed.
        let mut s = seed;
        for i in (1..shuffled.len()).rev() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            shuffled.swap(i, (s >> 33) as usize % (i + 1));
        }
        prop_assert_eq!(canonicalize(&cands), canonicalize(&shuffled));
    }

    #[test]
    fn idempotent_and_partitioning(cands in arb_candidates()) {
        let out = canonicalize(&cands);
        // Every non-mirror record is in exactly one session; mirrors in none.
        let mut seen: Vec<i64> = out.iter().flat_map(|m| m.raw_ids.clone()).collect();
        seen.sort();
        let mut expected: Vec<i64> = cands.iter().filter(|c| !is_mirror(&c.raw)).map(|c| c.raw_id).collect();
        expected.sort();
        prop_assert_eq!(seen, expected);
        // Re-canonicalizing one session's records gives back that session.
        for m in &out {
            let members: Vec<Candidate> = cands.iter().filter(|c| m.raw_ids.contains(&c.raw_id)).cloned().collect();
            prop_assert_eq!(canonicalize(&members), vec![m.clone()]);
            // No session holds two records of one feed.
            let mut feeds: Vec<_> = members.iter().map(|c| feed(&c.raw)).collect();
            let n = feeds.len();
            feeds.sort();
            feeds.dedup();
            prop_assert_eq!(feeds.len(), n);
        }
    }
}

fn dm(metric: &str, app: &str, value: f64) -> DailyMetric {
    DailyMetric {
        date_local: chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        source: Source::AppleHealth,
        metric: metric.into(),
        value,
        unit: String::new(),
        source_app: app.into(),
    }
}

#[test]
fn daily_picks_one_source_never_sums() {
    let rows = vec![
        dm(metric::PROTEIN_G, "Other Food App", 150.0),
        dm(metric::PROTEIN_G, "MacroFactor", 120.0),
        dm(metric::STEPS, "iPhone", 8000.0),
        dm(metric::STEPS, "Apple Watch", 9500.0),
        dm(metric::ACTIVE_ENERGY_KCAL, "WHOOP", 900.0),
        dm(metric::ACTIVE_ENERGY_KCAL, "Apple Watch", 600.0),
        dm(metric::RESTING_HR, "iPhone", 60.0),
        dm(metric::RESTING_HR, "Jane's Apple Watch", 52.0),
        dm(metric::WEIGHT_KG, "Withings", 75.0),
        dm(metric::WEIGHT_KG, "iPhone", 76.0),
        dm(metric::CARBS_G, "Other Food App", 200.0),
        dm(metric::CARBS_G, "Another", f64::NAN),
    ];
    let mut shuffled = rows.clone();
    shuffled.reverse();
    let got = pick_daily(&rows);
    assert_eq!(got, pick_daily(&shuffled));
    let v = |m: &str| {
        got.iter()
            .find(|r| r.metric == m)
            .map(|r| (r.source_app.as_str(), r.value))
    };
    assert_eq!(v(metric::PROTEIN_G), Some(("MacroFactor", 120.0)));
    assert_eq!(v(metric::STEPS), Some(("Apple Watch", 9500.0)));
    assert_eq!(
        v(metric::ACTIVE_ENERGY_KCAL),
        Some(("Apple Watch", 600.0)),
        "WHOOP copy dropped"
    );
    assert_eq!(v(metric::RESTING_HR), Some(("Jane's Apple Watch", 52.0)));
    assert_eq!(v(metric::WEIGHT_KG), Some(("Withings", 75.0)));
    assert_eq!(v(metric::CARBS_G), Some(("Other Food App", 200.0)));
    assert_eq!(got.len(), 6);
}

#[test]
fn other_does_not_bridge_two_sports() {
    // WHOOP auto-detected Other 07:00–08:00; Strava run 07:00–07:40; Watch strength 07:15–07:55.
    let whoop = rec(
        1,
        Source::Whoop,
        SportFamily::Other,
        "2026-12-01T07:00:00Z",
        60,
    );
    let run = rec(
        2,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        40,
    );
    let lift = rec(
        3,
        Source::AppleHealth,
        SportFamily::Strength,
        "2026-12-01T07:15:00Z",
        40,
    );
    let cands = [whoop, run, lift];
    let mut g: Vec<Vec<i64>> = group(&cands)
        .into_iter()
        .map(|v| {
            let mut ids: Vec<i64> = v.iter().map(|&i| cands[i].raw_id).collect();
            ids.sort();
            ids
        })
        .collect();
    g.sort();
    // The run joins WHOOP's Other (Δstart 0 is taken first); the strength session stays apart.
    assert_eq!(g, vec![vec![1, 2], vec![3]]);
}

#[test]
fn near_locked_matches_sessions_not_mirrors() {
    let locked = [vec![rec(
        1,
        Source::Strava,
        SportFamily::Run,
        "2026-12-01T07:00:00Z",
        40,
    )]];
    let watch = rec(
        2,
        Source::AppleHealth,
        SportFamily::Run,
        "2026-12-01T07:01:00Z",
        39,
    );
    assert!(near_locked(&watch, &locked));
    let mut mirror = watch.clone();
    mirror.raw.source_app = Some("Strava".into());
    assert!(!near_locked(&mirror, &locked));
    let later = rec(
        3,
        Source::Whoop,
        SportFamily::Run,
        "2026-12-01T09:00:00Z",
        40,
    );
    assert!(!near_locked(&later, &locked));
}

// ---------------- verifier round 2 ----------------

#[test]
fn verify2_other_bridge_blocked_any_order() {
    let mk = || {
        vec![
            rec(
                1,
                Source::Whoop,
                SportFamily::Other,
                "2026-12-01T07:00:00Z",
                60,
            ),
            rec(
                2,
                Source::Strava,
                SportFamily::Run,
                "2026-12-01T07:00:00Z",
                40,
            ),
            rec(
                3,
                Source::AppleHealth,
                SportFamily::Strength,
                "2026-12-01T07:15:00Z",
                40,
            ),
        ]
    };
    let a = group(&mk());
    let mut v = mk();
    v.reverse();
    let b: Vec<Vec<i64>> = group(&v)
        .iter()
        .map(|g| {
            let mut x: Vec<i64> = g.iter().map(|&i| v[i].raw_id).collect();
            x.sort();
            x
        })
        .collect();
    let a: Vec<Vec<i64>> = a
        .iter()
        .map(|g| {
            let c = mk();
            let mut x: Vec<i64> = g.iter().map(|&i| c[i].raw_id).collect();
            x.sort();
            x
        })
        .collect();
    assert_eq!(a, b);
    assert!(
        a.iter().all(|g| !(g.contains(&2) && g.contains(&3))),
        "{a:?}"
    );
    // Other joins the closer start (Δ0 with the run), strength stands alone.
    assert!(a.contains(&vec![1, 2]) && a.contains(&vec![3]), "{a:?}");
}

/// Two Other records bridged by a Run, then a Strength joins via the second Other: blocked.
#[test]
fn verify2_bridge_through_two_others() {
    let c = vec![
        rec(
            1,
            Source::Strava,
            SportFamily::Run,
            "2026-12-01T07:00:00Z",
            60,
        ),
        rec(
            2,
            Source::Whoop,
            SportFamily::Other,
            "2026-12-01T07:05:00Z",
            50,
        ),
        rec(
            3,
            Source::AppleHealth,
            SportFamily::Other,
            "2026-12-01T07:14:00Z",
            46,
        ),
        rec(
            4,
            Source::AppleHealth,
            SportFamily::Strength,
            "2026-12-01T07:20:00Z",
            40,
        ),
    ];
    let mut c = c;
    c[3].raw.source_app = Some("Gym".into());
    let g = group(&c);
    assert!(
        g.iter().all(|grp| !(grp.contains(&0) && grp.contains(&3))),
        "{g:?}"
    );
}
