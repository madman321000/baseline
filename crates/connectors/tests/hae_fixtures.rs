//! Snapshot tests of the HAE parser over fixtures in `fixtures/hae/`.

use baseline_connectors::hae::parse_export;

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/hae")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

#[test]
fn metrics_fixture() {
    let p = parse_export(&fixture("metrics.synthetic.json")).unwrap();
    // Per-day values this payload implies, plus what was skipped (points themselves are covered by
    // the per-day view and the parser unit tests).
    insta::assert_json_snapshot!(serde_json::json!({
        "daily": p.daily(),
        "points": p.points.len(),
        "skipped_metrics": p.skipped_metrics,
        "bad_points": p.bad_points,
    }));
}

#[test]
fn workouts_fixture() {
    let p = parse_export(&fixture("workouts.synthetic.json")).unwrap();
    assert_eq!(
        p.bad_points, 1,
        "the 'broken' workout is counted, not fatal"
    );
    insta::assert_json_snapshot!(p, { ".workouts[].hr_samples" => insta::dynamic_redaction(|v, _| {
        // keep snapshots small: only the sample count
        format!("{} samples", v.as_slice().map(|s| s.len()).unwrap_or(0))
    })});
}
