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
        .merge_activities(&[evening, whoop_act], &settings())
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
