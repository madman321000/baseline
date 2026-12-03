//! Adversarial tests for summarized sleep merging (duplicate nights, offsets, overlaps, caps, speed).
#![allow(clippy::unwrap_used)]
use baseline_connectors::hae::{parse_export, parse_export_with, ParseOptions};

fn night(start: &str, end: &str, h: f64, app: &str) -> String {
    format!(
        r#"{{"date":"2026-12-02 00:00:00 -0800","totalSleep":{h},"sleepStart":"{start}","sleepEnd":"{end}","source":"{app}"}}"#
    )
}
fn sleep_body(entries: &[String]) -> Vec<u8> {
    format!(
        r#"{{"data":{{"metrics":[{{"name":"sleep_analysis","units":"hr","data":[{}]}}]}}}}"#,
        entries.join(",")
    )
    .into_bytes()
}
fn sleep_vals(b: &[u8]) -> Vec<f64> {
    parse_export(b)
        .unwrap()
        .points
        .iter()
        .filter(|p| p.metric == "sleep_s")
        .map(|p| p.value / 3600.0)
        .collect()
}

#[test]
fn vf_same_night_twice_in_one_payload() {
    let n = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 06:30:00 -0800",
        7.0,
        "Apple Watch",
    );
    let v = sleep_vals(&sleep_body(&[n.clone(), n]));
    println!("DUP-NIGHT {v:?}");
    assert_eq!(
        v,
        vec![7.0],
        "an identical night listed twice is counted twice"
    );
}

#[test]
fn vf_same_night_two_offsets_in_one_payload() {
    let a = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 06:30:00 -0800",
        7.0,
        "Apple Watch",
    );
    let b = night(
        "2026-12-02 08:00:00 +0100",
        "2026-12-02 15:30:00 +0100",
        7.0,
        "Apple Watch",
    );
    println!("DUP-NIGHT-TZ {:?}", sleep_vals(&sleep_body(&[a, b])));
}

#[test]
fn vf_overlapping_entries_and_cap() {
    let a = night(
        "2026-12-01 20:00:00 -0800",
        "2026-12-02 09:00:00 -0800",
        13.0,
        "Apple Watch",
    );
    let b = night(
        "2026-12-01 21:00:00 -0800",
        "2026-12-02 10:00:00 -0800",
        13.0,
        "Apple Watch",
    );
    println!("OVERLAP-CAP {:?}", sleep_vals(&sleep_body(&[a, b])));
}

#[test]
fn vf_night_and_nap_still_add() {
    let a = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 06:30:00 -0800",
        7.0,
        "Apple Watch",
    );
    let b = night(
        "2026-12-02 13:00:00 -0800",
        "2026-12-02 14:10:00 -0800",
        1.0,
        "Apple Watch",
    );
    let c = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 06:30:00 -0800",
        6.5,
        "WHOOP",
    );
    println!("NIGHT+NAP {:?}", sleep_vals(&sleep_body(&[a, b, c])));
}

#[test]
fn vf_unsummarized_report() {
    let b = br#"{"data":{"metrics":[{"name":"step_count","units":"count","data":[{"date":"2026-12-01 08:00:00 -0800","qty":5,"source":"iPhone"}]},
      {"name":"sleep_analysis","units":"hr","data":[{"start":"2026-12-01 23:00:00 -0800","end":"2026-12-02 01:00:00 -0800","qty":2,"value":"Core","source":"Apple Watch"}]}]}}"#;
    println!(
        "UNSUM on={:?} off={:?}",
        parse_export(b).unwrap().unsummarized,
        parse_export_with(b, ParseOptions { summarized: false })
            .unwrap()
            .unsummarized
    );
}

#[test]
fn vf_perf_many_points_then_sleep() {
    const NIGHTS: u32 = 2000;
    let mut pts = Vec::new();
    for i in 0..300_000u32 {
        let (dd, s) = (1 + (i / 86_400) % 28, i % 86_400);
        pts.push(format!(
            r#"{{"date":"2026-11-{dd:02} {:02}:{:02}:{:02} -0800","qty":1,"source":"iPhone"}}"#,
            s / 3600,
            (s / 60) % 60,
            s % 60
        ));
    }
    let mut nights = Vec::new();
    for k in 0..NIGHTS {
        let day =
            chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap() + chrono::Days::new(k as u64);
        nights.push(format!(r#"{{"date":"{day} 00:00:00 -0800","totalSleep":7,"sleepEnd":"{day} 06:30:00 -0800","source":"Apple Watch"}}"#));
    }
    let body = format!(
        r#"{{"data":{{"metrics":[{{"name":"step_count","units":"count","data":[{}]}},{{"name":"sleep_analysis","units":"hr","data":[{}]}}]}}}}"#,
        pts.join(","),
        nights.join(",")
    );
    let t = std::time::Instant::now();
    let p = parse_export(body.as_bytes()).unwrap();
    println!(
        "PERF {} points, {:?} (body {} MB)",
        p.points.len(),
        t.elapsed(),
        body.len() / 1_000_000
    );
}

/// Verifier (M7): a whole-night entry that overlaps two earlier partial entries of the same night
/// replaces only the first one, so the second partial is still added on top.
#[test]
fn verify_m7_full_night_overlapping_two_partials() {
    let a = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 02:00:00 -0800",
        3.0,
        "Apple Watch",
    );
    let b = night(
        "2026-12-02 02:30:00 -0800",
        "2026-12-02 06:30:00 -0800",
        4.0,
        "Apple Watch",
    );
    let full = night(
        "2026-12-01 23:00:00 -0800",
        "2026-12-02 06:30:00 -0800",
        7.0,
        "Apple Watch",
    );
    assert_eq!(sleep_vals(&sleep_body(&[a, b, full])), vec![7.0]);
}
