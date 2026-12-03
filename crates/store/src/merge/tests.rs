use super::*;
use crate::test_util::{raw, t};
use baseline_core::model::{Source, TrimpSex};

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
