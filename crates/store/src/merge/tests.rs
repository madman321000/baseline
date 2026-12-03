use super::*;
use crate::test_util::{raw, t};
use baseline_core::dedup::Candidate;
use baseline_core::model::{Source, TrimpSex};
use chrono::Duration;

fn settings() -> MergeSettings {
    MergeSettings {
        tz: chrono_tz::America::Los_Angeles,
        hr: HrParams {
            hr_max: 190.0,
            hr_rest: 60.0,
            sex: TrimpSex::Male,
        },
    }
}

async fn seed(s: &Store) -> (i64, i64, i64) {
    let strava = s
        .upsert_raw_activity(
            &raw(
                Source::Strava,
                "1",
                "2026-12-01T07:00:00Z",
                "2026-12-01T07:30:00Z",
            ),
            "{}",
        )
        .await
        .unwrap();
    let mut w = raw(
        Source::Whoop,
        "w1",
        "2026-12-01T06:59:00Z",
        "2026-12-01T07:31:00Z",
    );
    w.strain = Some(9.0);
    let whoop = s.upsert_raw_activity(&w, "{}").await.unwrap();
    // A different session the same evening.
    let later = s
        .upsert_raw_activity(
            &raw(
                Source::Strava,
                "2",
                "2026-12-01T18:00:00Z",
                "2026-12-01T18:40:00Z",
            ),
            "{}",
        )
        .await
        .unwrap();
    (strava, whoop, later)
}

async fn all(s: &Store) -> Vec<crate::ActivityRow> {
    s.activities_between(t("2026-11-01T00:00:00Z"), t("2027-01-01T00:00:00Z"))
        .await
        .unwrap()
}

#[tokio::test]
async fn recompute_is_idempotent_and_merges() {
    let s = Store::open_in_memory().await.unwrap();
    let (strava, whoop, later) = seed(&s).await;
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    let r = s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    assert_eq!((r.records, r.activities), (3, 2));
    for _ in 0..2 {
        s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    }
    let acts = all(&s).await;
    assert_eq!(acts.len(), 2);
    let merged = acts.iter().find(|a| a.raw_ids.len() == 2).unwrap();
    assert_eq!(merged.raw_ids, vec![strava, whoop]);
    assert_eq!(merged.activity.strain, Some(9.0));
    assert_eq!(merged.activity.primary_source, Source::Strava);
    // 07:00Z is 23:00 the previous day in Los Angeles.
    assert_eq!(
        merged.activity.date_local,
        chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap()
    );
    assert_eq!(merged.load_method.as_deref(), Some("banister"));
    assert!(merged.activity.trimp.unwrap() > 0.0);
    assert!(acts.iter().any(|a| a.raw_ids == vec![later]));
    assert!(s.unlinked_raw_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn window_edge_activity_is_rebuilt_whole() {
    // A recompute whose padded window only reaches one record of a merged activity keeps the other.
    let s = Store::open_in_memory().await.unwrap();
    let (strava, whoop, _) = seed(&s).await;
    s.recompute_merges(
        t("2026-12-01T00:00:00Z"),
        t("2026-12-02T00:00:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    // Window [07:30:30 − 1 d …] reaches both anyway; use a narrow one with no padding effect on membership:
    // move WHOOP's record far away in the DB by editing it to start the next day — then recompute only
    // around the Strava record; the old activity's other member must come along and be re-matched.
    let mut w = raw(
        Source::Whoop,
        "w1",
        "2026-12-05T06:59:00Z",
        "2026-12-05T07:31:00Z",
    );
    w.strain = Some(9.0);
    s.upsert_raw_activity(&w, "{}").await.unwrap();
    s.recompute_merges(
        t("2026-12-01T07:00:00Z"),
        t("2026-12-01T07:30:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    let acts = all(&s).await;
    assert!(acts.iter().any(|a| a.raw_ids == vec![strava]));
    assert!(
        acts.iter().any(|a| a.raw_ids == vec![whoop]),
        "WHOOP record not left unlinked: {acts:?}"
    );
    assert!(s.unlinked_raw_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn manual_unmerge_merge_and_reset() {
    let s = Store::open_in_memory().await.unwrap();
    let (strava, whoop, later) = seed(&s).await;
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let merged = all(&s)
        .await
        .into_iter()
        .find(|a| a.raw_ids.len() == 2)
        .unwrap();

    // Unmerge: two locked singles; recompute leaves them apart.
    let split = s
        .unmerge_activity(merged.activity.id, &settings())
        .await
        .unwrap();
    assert_eq!(split.len(), 2);
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let acts = all(&s).await;
    assert_eq!(acts.len(), 3);
    assert!(acts.iter().filter(|a| a.activity.user_locked).count() == 2);

    // Manual merge of the morning WHOOP record with the evening run (rules don't apply): locked.
    let evening = acts
        .iter()
        .find(|a| a.raw_ids == vec![later])
        .unwrap()
        .activity
        .id;
    let whoop_act = acts
        .iter()
        .find(|a| a.raw_ids == vec![whoop])
        .unwrap()
        .activity
        .id;
    let id = s
        .merge_activities(&[evening, whoop_act], &[], &settings())
        .await
        .unwrap();
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let acts = all(&s).await;
    let m = acts.iter().find(|a| a.activity.id == id).unwrap();
    assert_eq!(m.raw_ids, vec![whoop, later]);
    assert!(m.activity.user_locked);

    // Reset: back to automatic matching.
    s.reset_activity(id, &settings()).await.unwrap();
    let strava_act = all(&s)
        .await
        .into_iter()
        .find(|a| a.raw_ids == vec![strava])
        .unwrap()
        .activity
        .id;
    s.reset_activity(strava_act, &settings()).await.unwrap();
    let acts = all(&s).await;
    assert!(
        acts.iter()
            .any(|a| a.raw_ids == vec![strava, whoop] && !a.activity.user_locked),
        "{acts:?}"
    );
    assert!(acts.iter().any(|a| a.raw_ids == vec![later]));
    assert!(s.unlinked_raw_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn late_record_next_to_locked_activity_is_held_not_duplicated() {
    let s = Store::open_in_memory().await.unwrap();
    let (strava, whoop, _) = seed(&s).await;
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let pair = all(&s)
        .await
        .into_iter()
        .find(|a| a.raw_ids.len() == 2)
        .unwrap();
    let locked = s
        .merge_activities(&[pair.activity.id], &[], &settings())
        .await
        .unwrap();

    // The Apple Watch workout for the same run arrives later.
    let mut ah = raw(
        Source::AppleHealth,
        "ah1",
        "2026-12-01T07:01:00Z",
        "2026-12-01T07:29:00Z",
    );
    ah.source_app = Some("Apple Watch".into());
    let ah = s.upsert_raw_activity(&ah, "{}").await.unwrap();
    let r = s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    assert_eq!(r.held_records, 1);
    let acts = all(&s).await;
    assert_eq!(acts.len(), 2, "the session is not counted twice: {acts:?}");
    assert_eq!(s.unlinked_raw_ids().await.unwrap(), vec![ah]);

    // The user adds it to the locked activity.
    let id = s
        .merge_activities(&[locked], &[ah], &settings())
        .await
        .unwrap();
    let m = all(&s)
        .await
        .into_iter()
        .find(|a| a.activity.id == id)
        .unwrap();
    assert_eq!(m.raw_ids, vec![strava, whoop, ah]);
    assert!(s.unlinked_raw_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn manual_edits_reject_unknown_ids() {
    let s = Store::open_in_memory().await.unwrap();
    seed(&s).await;
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let a = all(&s).await[0].activity.id;
    assert!(s
        .merge_activities(&[a, 987_654], &[], &settings())
        .await
        .is_err());
    assert!(s
        .merge_activities(&[a], &[987_654], &settings())
        .await
        .is_err());
    assert!(s.unmerge_activity(987_654, &settings()).await.is_err());
    assert!(
        !all(&s).await.iter().any(|x| x.activity.user_locked),
        "nothing locked by a failed edit"
    );
}

#[tokio::test]
async fn recompute_keeps_activity_ids() {
    let s = Store::open_in_memory().await.unwrap();
    seed(&s).await;
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let ids = |v: Vec<crate::ActivityRow>| {
        let mut x: Vec<(Vec<i64>, i64)> =
            v.into_iter().map(|a| (a.raw_ids, a.activity.id)).collect();
        x.sort();
        x
    };
    let before = ids(all(&s).await);
    // An unrelated activity next day, then recompute both days.
    s.upsert_raw_activity(
        &raw(
            Source::Strava,
            "9",
            "2026-12-02T07:00:00Z",
            "2026-12-02T07:30:00Z",
        ),
        "{}",
    )
    .await
    .unwrap();
    s.recompute_merges(w.0, t("2026-12-03T00:00:00Z"), &settings())
        .await
        .unwrap();
    let after = ids(all(&s).await);
    for b in &before {
        assert!(after.contains(b), "{b:?} changed id: {after:?}");
    }
}

#[tokio::test]
async fn malformed_interval_record_is_readable_and_never_lost() {
    let s = Store::open_in_memory().await.unwrap();
    let bad = s
        .upsert_raw_activity(
            &raw(
                Source::Strava,
                "x",
                "2026-12-01T08:00:00Z",
                "2026-12-01T07:00:00Z",
            ),
            "{}",
        )
        .await
        .unwrap();
    assert!(s.raw_activity(bad).await.unwrap().is_some());
}

// ---------------- verifier round 2 ----------------

async fn up(s: &Store, src: Source, id: &str, a: &str, b: &str) -> i64 {
    s.upsert_raw_activity(&raw(src, id, a, b), "{}")
        .await
        .unwrap()
}

/// Id reuse vs SQLite rowid allocation: a fresh activity inserted (by start order) before a reused one
/// takes max(rowid)+1, which can be exactly the id the later activity wants back -> PK conflict.
#[tokio::test]
async fn verify2_id_reuse_collides_with_fresh_rowid() {
    let s = Store::open_in_memory().await.unwrap();
    // Evening run first -> it gets activity id 1.
    up(
        &s,
        Source::Strava,
        "eve",
        "2026-12-01T18:00:00Z",
        "2026-12-01T18:40:00Z",
    )
    .await;
    s.recompute_merges(
        t("2026-12-01T18:00:00Z"),
        t("2026-12-01T18:40:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    // Morning run next -> id 2 (evening rebuilt with the same records keeps id 1).
    up(
        &s,
        Source::Strava,
        "morn",
        "2026-12-01T07:00:00Z",
        "2026-12-01T07:30:00Z",
    )
    .await;
    s.recompute_merges(
        t("2026-12-01T07:00:00Z"),
        t("2026-12-01T07:30:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    // WHOOP for the morning run: new group {morn, whoop} is fresh and inserted first.
    up(
        &s,
        Source::Whoop,
        "w",
        "2026-12-01T07:01:00Z",
        "2026-12-01T07:31:00Z",
    )
    .await;
    let r = s
        .recompute_merges(
            t("2026-12-01T07:01:00Z"),
            t("2026-12-01T07:31:00Z"),
            &settings(),
        )
        .await;
    assert!(r.is_ok(), "recompute failed: {r:?}");
}

/// `record_ids` accepts a record that belongs to another activity; the link is moved and the other
/// activity is left with zero records (a ghost activity still listed and counted).
#[tokio::test]
async fn verify2_merge_record_of_other_activity_leaves_ghost() {
    let s = Store::open_in_memory().await.unwrap();
    let (_, _, later) = seed(&s).await;
    s.recompute_merges(
        t("2026-12-01T00:00:00Z"),
        t("2026-12-02T00:00:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    let acts = all(&s).await;
    let morning = acts
        .iter()
        .find(|a| a.raw_ids.len() == 2)
        .unwrap()
        .activity
        .id;
    let r = s.merge_activities(&[morning], &[later], &settings()).await;
    let ghosts: Vec<i64> = all(&s)
        .await
        .iter()
        .filter(|a| a.raw_ids.is_empty())
        .map(|a| a.activity.id)
        .collect();
    assert!(
        r.is_err() || ghosts.is_empty(),
        "merge ok={r:?}, zero-link activities {ghosts:?}"
    );
}

/// near_locked ignores the same-feed rule: a second Apple Watch workout overlapping a locked Apple
/// Watch workout is held back, though the same feed never merges automatically.
#[tokio::test]
async fn verify2_same_feed_record_is_not_held() {
    let s = Store::open_in_memory().await.unwrap();
    let mut a = raw(
        Source::AppleHealth,
        "aw1",
        "2026-12-01T07:00:00Z",
        "2026-12-01T08:00:00Z",
    );
    a.source_app = Some("Apple Watch".into());
    let a = s.upsert_raw_activity(&a, "{}").await.unwrap();
    s.merge_activities(&[], &[a], &settings()).await.unwrap(); // keep separate -> locked
    let mut b = raw(
        Source::AppleHealth,
        "aw2",
        "2026-12-01T07:10:00Z",
        "2026-12-01T07:50:00Z",
    );
    b.source_app = Some("Apple Watch".into());
    s.upsert_raw_activity(&b, "{}").await.unwrap();
    let r = s
        .recompute_merges(
            t("2026-12-01T00:00:00Z"),
            t("2026-12-02T00:00:00Z"),
            &settings(),
        )
        .await
        .unwrap();
    assert_eq!(r.held_records, 0, "same-feed record held back: {r:?}");
}

/// Random ingest+recompute sequences end in the same grouping as canonicalize(all) (no locks).
#[tokio::test]
async fn verify2_incremental_equals_global() {
    use baseline_core::dedup::canonicalize;
    use baseline_core::model::SportFamily;
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut rnd = move |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    for round in 0..60 {
        let s = Store::open_in_memory().await.unwrap();
        let base = t("2026-12-01T06:00:00Z");
        for k in 0..12 {
            let src = [Source::Strava, Source::Whoop, Source::AppleHealth][rnd(3) as usize];
            let start = base + Duration::minutes(rnd(240) as i64) + Duration::days(rnd(3) as i64);
            let mut r = raw(
                src,
                &format!("{round}-{k}"),
                "2026-12-01T00:00:00Z",
                "2026-12-01T00:00:00Z",
            );
            r.start_utc = start;
            r.end_utc = start + Duration::minutes(10 + rnd(80) as i64);
            r.sport_family =
                [SportFamily::Run, SportFamily::Other, SportFamily::Strength][rnd(3) as usize];
            if src == Source::AppleHealth {
                r.source_app = Some(["Apple Watch", "Gym App", "Strava"][rnd(3) as usize].into());
            }
            s.upsert_raw_activity(&r, "{}").await.unwrap();
            s.recompute_merges(r.start_utc, r.end_utc, &settings())
                .await
                .unwrap_or_else(|e| panic!("round {round} rec {k}: {e:?}"));
        }
        let cands: Vec<Candidate> = s
            .raw_activities_between(t("2026-11-01T00:00:00Z"), t("2027-01-01T00:00:00Z"))
            .await
            .unwrap()
            .into_iter()
            .map(|r| Candidate {
                raw_id: r.id,
                raw: r.raw,
            })
            .collect();
        let mut want: Vec<Vec<i64>> = canonicalize(&cands)
            .into_iter()
            .map(|m| {
                let mut v = m.raw_ids;
                v.sort();
                v
            })
            .collect();
        want.sort();
        let mut got: Vec<Vec<i64>> = all(&s).await.into_iter().map(|a| a.raw_ids).collect();
        got.sort();
        assert_eq!(got, want, "round {round}");
    }
}

// ---------------- verifier round 3 ----------------

fn aw(id: &str, a: &str, b: &str, app: &str) -> baseline_core::model::RawActivity {
    let mut r = raw(Source::AppleHealth, id, a, b);
    r.source_app = Some(app.into());
    r
}

/// Many reused + fresh ids interleaved in start order, ids created in reverse start order.
#[tokio::test]
async fn verify3_reuse_order_many() {
    let s = Store::open_in_memory().await.unwrap();
    let w = (t("2026-12-01T00:00:00Z"), t("2026-12-02T00:00:00Z"));
    // Eight Strava sessions, ingested newest first, each recomputed -> ids descend with start.
    for h in (0..8).rev() {
        let st = format!("2026-12-01T{:02}:00:00Z", 6 + 2 * h);
        let en = format!("2026-12-01T{:02}:40:00Z", 6 + 2 * h);
        up(&s, Source::Strava, &format!("s{h}"), &st, &en).await;
        s.recompute_merges(t(&st), t(&en), &settings())
            .await
            .unwrap();
    }
    let before: std::collections::BTreeMap<Vec<i64>, i64> = all(&s)
        .await
        .into_iter()
        .map(|a| (a.raw_ids, a.activity.id))
        .collect();
    // WHOOP for every other session: fresh groups interleave with reused ones.
    for h in (0..8).step_by(2) {
        let st = format!("2026-12-01T{:02}:01:00Z", 6 + 2 * h);
        let en = format!("2026-12-01T{:02}:41:00Z", 6 + 2 * h);
        up(&s, Source::Whoop, &format!("w{h}"), &st, &en).await;
    }
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let acts = all(&s).await;
    assert_eq!(acts.len(), 8);
    let ids: std::collections::BTreeSet<i64> = acts.iter().map(|a| a.activity.id).collect();
    assert_eq!(ids.len(), 8);
    for a in &acts {
        if let Some(old) = before.get(&a.raw_ids) {
            assert_eq!(*old, a.activity.id, "unchanged group lost its id");
        } else {
            if before.values().any(|v| *v == a.activity.id) {
                eprintln!(
                    "ALIAS: fresh activity {:?} took stale id {}",
                    a.raw_ids, a.activity.id
                );
            }
        }
    }
    // Run again: all ids stable.
    s.recompute_merges(w.0, w.1, &settings()).await.unwrap();
    let again: Vec<(Vec<i64>, i64)> = all(&s)
        .await
        .into_iter()
        .map(|a| (a.raw_ids, a.activity.id))
        .collect();
    let first: Vec<(Vec<i64>, i64)> = acts
        .into_iter()
        .map(|a| (a.raw_ids, a.activity.id))
        .collect();
    assert_eq!(first, again);
}

/// Merge passing a record that belongs to an activity also passed in ids: accepted, no ghost.
#[tokio::test]
async fn verify3_merge_record_of_passed_activity() {
    let s = Store::open_in_memory().await.unwrap();
    let (strava, _, later) = seed(&s).await;
    s.recompute_merges(
        t("2026-12-01T00:00:00Z"),
        t("2026-12-02T00:00:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    let acts = all(&s).await;
    let morning = acts
        .iter()
        .find(|a| a.raw_ids.contains(&strava))
        .unwrap()
        .activity
        .id;
    let evening = acts
        .iter()
        .find(|a| a.raw_ids == vec![later])
        .unwrap()
        .activity
        .id;
    let id = s
        .merge_activities(&[morning, evening], &[later, strava], &settings())
        .await
        .unwrap();
    let acts = all(&s).await;
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(acts[0].activity.id, id);
    assert_eq!(acts[0].raw_ids.len(), 3);
    // Mirror record rejected; locked-owned record not in ids rejected.
    let m = s
        .upsert_raw_activity(
            &aw(
                "m",
                "2026-12-01T07:00:00Z",
                "2026-12-01T07:30:00Z",
                "Strava",
            ),
            "{}",
        )
        .await
        .unwrap();
    assert!(s.merge_activities(&[], &[m], &settings()).await.is_err());
    let lone = up(
        &s,
        Source::Strava,
        "x",
        "2026-12-03T07:00:00Z",
        "2026-12-03T07:30:00Z",
    )
    .await;
    assert!(s
        .merge_activities(&[], &[later, lone], &settings())
        .await
        .is_err());
    assert!(all(&s).await.iter().all(|a| !a.raw_ids.is_empty()));
}

/// Locked {Apple Watch A, Strava S}. A second Apple Watch workout B overlaps both: it can never join
/// that group (same feed as A) but near_locked holds it because it matches S.
#[tokio::test]
async fn verify3_same_feed_as_any_locked_member_not_held() {
    let s = Store::open_in_memory().await.unwrap();
    let a = s
        .upsert_raw_activity(
            &aw(
                "a",
                "2026-12-01T07:00:00Z",
                "2026-12-01T08:00:00Z",
                "Apple Watch",
            ),
            "{}",
        )
        .await
        .unwrap();
    let st = up(
        &s,
        Source::Strava,
        "s",
        "2026-12-01T07:00:00Z",
        "2026-12-01T08:00:00Z",
    )
    .await;
    s.merge_activities(&[], &[a, st], &settings())
        .await
        .unwrap();
    s.upsert_raw_activity(
        &aw(
            "b",
            "2026-12-01T07:10:00Z",
            "2026-12-01T07:50:00Z",
            "Apple Watch",
        ),
        "{}",
    )
    .await
    .unwrap();
    let r = s
        .recompute_merges(
            t("2026-12-01T00:00:00Z"),
            t("2026-12-02T00:00:00Z"),
            &settings(),
        )
        .await
        .unwrap();
    assert_eq!(r.held_records, 0, "{r:?}");
}

/// Locked {WHOOP Other, Strava Run}. An Apple Watch Strength session matching the WHOOP Other record
/// is held, though grouping would never join Strength to a Run group.
#[tokio::test]
async fn verify3_other_sport_locked_not_held() {
    use baseline_core::model::SportFamily;
    let s = Store::open_in_memory().await.unwrap();
    let mut w = raw(
        Source::Whoop,
        "w",
        "2026-12-01T07:00:00Z",
        "2026-12-01T08:00:00Z",
    );
    w.sport_family = SportFamily::Other;
    let w = s.upsert_raw_activity(&w, "{}").await.unwrap();
    let st = up(
        &s,
        Source::Strava,
        "s",
        "2026-12-01T07:00:00Z",
        "2026-12-01T07:40:00Z",
    )
    .await;
    s.merge_activities(&[], &[w, st], &settings())
        .await
        .unwrap();
    let mut g = aw(
        "g",
        "2026-12-01T07:15:00Z",
        "2026-12-01T07:55:00Z",
        "Apple Watch",
    );
    g.sport_family = SportFamily::Strength;
    s.upsert_raw_activity(&g, "{}").await.unwrap();
    let r = s
        .recompute_merges(
            t("2026-12-01T00:00:00Z"),
            t("2026-12-02T00:00:00Z"),
            &settings(),
        )
        .await
        .unwrap();
    assert_eq!(r.held_records, 0, "{r:?}");
}

/// Freed ids are handed to different activities (no AUTOINCREMENT): a stale UI id silently aliases.
#[tokio::test]
async fn verify3_freed_id_not_aliased() {
    let s = Store::open_in_memory().await.unwrap();
    let a = up(
        &s,
        Source::Strava,
        "a",
        "2026-12-01T07:00:00Z",
        "2026-12-01T07:30:00Z",
    )
    .await;
    s.merge_activities(&[], &[a], &settings()).await.unwrap(); // locked id 1
    let b = up(
        &s,
        Source::Whoop,
        "b",
        "2026-12-05T07:00:00Z",
        "2026-12-05T07:30:00Z",
    )
    .await;
    s.recompute_merges(
        t("2026-12-05T07:00:00Z"),
        t("2026-12-05T07:30:00Z"),
        &settings(),
    )
    .await
    .unwrap();
    let old_b = s.activity_of_raw(b).await.unwrap().unwrap().0;
    s.unmerge_activity(old_b, &settings()).await.unwrap(); // deletes old_b, inserts a locked one
    let new_b = s.activity_of_raw(b).await.unwrap().unwrap().0;
    assert_ne!(
        old_b, new_b,
        "deleted id {old_b} reused for a different (locked) activity"
    );
}
