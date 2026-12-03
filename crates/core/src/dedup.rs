//! Duplicate-activity merging: one canonical activity per real-world session (see docs/dedup.md).
//!
//! Pure and deterministic: the result depends only on the *set* of candidates, not their order.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use crate::aggregate::{day_agg, DayAgg};
use crate::model::{metric, DailyMetric, HrDetail, RawActivity, Source, SportFamily, ZoneTime};

/// Max start difference for two records of one session.
pub const MAX_START_DIFF_S: i64 = 15 * 60;
/// Min overlap as a fraction of the shorter record.
pub const MIN_OVERLAP: f64 = 0.6;

/// A raw activity and its database id.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub raw_id: i64,
    pub raw: RawActivity,
}

/// Field precedence (plan §5). Earlier = preferred.
pub struct Precedence;

impl Precedence {
    /// Distance / pace / GPS.
    pub const DISTANCE: [Source; 3] = [Source::Strava, Source::AppleHealth, Source::Whoop];
    /// Energy.
    pub const KJ: [Source; 3] = [Source::Whoop, Source::AppleHealth, Source::Strava];
    /// HR ties (same detail level), and the canonical record's identity (start/end/sport).
    pub const PRIMARY: [Source; 3] = [Source::Strava, Source::AppleHealth, Source::Whoop];

    fn rank(order: &[Source; 3], s: Source) -> usize {
        order.iter().position(|x| *x == s).unwrap_or(order.len())
    }
}

/// Apple Health records written by Strava or WHOOP are copies of records we already get from those
/// APIs: they never become (or join) a canonical activity.
pub fn is_mirror(raw: &RawActivity) -> bool {
    raw.source == Source::AppleHealth && raw.source_app.as_deref().is_some_and(mirror_app)
}

/// Two records may be one session: compatible sport, starts within 15 min, overlap ≥ 60% of the shorter.
pub fn same_session(a: &RawActivity, b: &RawActivity) -> bool {
    let sport_ok = a.sport_family == b.sport_family
        || a.sport_family == SportFamily::Other
        || b.sport_family == SportFamily::Other;
    if !sport_ok || (a.start_utc - b.start_utc).num_seconds().abs() > MAX_START_DIFF_S {
        return false;
    }
    let (da, db) = (a.duration_s(), b.duration_s());
    let shorter = da.min(db);
    if shorter.is_nan() || shorter <= 0.0 {
        return false;
    }
    let overlap = (a.end_utc.min(b.end_utc) - a.start_utc.max(b.start_utc)).num_milliseconds()
        as f64
        / 1000.0;
    overlap / shorter >= MIN_OVERLAP
}

/// Records from the same feed are never merged with each other (Strava/WHOOP already deduplicate their
/// own; two Apple Health workouts from the same app are two sessions). Apple Health records from
/// different apps can be (e.g. Apple Watch + a gym app).
fn feed(raw: &RawActivity) -> (Source, String) {
    let app = match raw.source {
        Source::AppleHealth => raw
            .source_app
            .clone()
            .unwrap_or_default()
            .to_ascii_lowercase(),
        _ => String::new(),
    };
    (raw.source, app)
}

/// Canonical order of candidates, independent of input order.
fn sort_key(c: &Candidate) -> (DateTime<Utc>, Source, &str, i64) {
    (
        c.raw.start_utc,
        c.raw.source,
        c.raw.source_id.as_str(),
        c.raw_id,
    )
}

/// Group candidates into sessions (indices into `cands`). Mirrors are left out entirely.
///
/// Union-find over matching pairs, taken closest-start first; a union is skipped if it would put two
/// records of the same feed in one session, or two different sports (other than `Other`) — an `Other`
/// record matching a run and a strength session must not bridge them. Chains can still put members
/// more than 15 min apart (A~B~C) when every link matches. Groups are returned sorted by start.
pub fn group(cands: &[Candidate]) -> Vec<Vec<usize>> {
    let mut idx: Vec<usize> = (0..cands.len())
        .filter(|&i| !is_mirror(&cands[i].raw))
        .collect();
    idx.sort_by(|&a, &b| sort_key(&cands[a]).cmp(&sort_key(&cands[b])));
    let n = idx.len();
    // Candidate pairs, deterministic order: smallest |Δstart|, then canonical positions.
    let mut pairs: Vec<(i64, usize, usize)> = Vec::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let (a, b) = (&cands[idx[i]].raw, &cands[idx[j]].raw);
            if (b.start_utc - a.start_utc).num_seconds() > MAX_START_DIFF_S {
                break; // sorted by start: no later j can match
            }
            if same_session(a, b) {
                pairs.push(((a.start_utc - b.start_utc).num_seconds().abs(), i, j));
            }
        }
    }
    pairs.sort();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut feeds: Vec<Vec<(Source, String)>> =
        (0..n).map(|i| vec![feed(&cands[idx[i]].raw)]).collect();
    // The one sport (other than Other) each group has, if any.
    let mut sport: Vec<Option<SportFamily>> = (0..n)
        .map(|i| Some(cands[idx[i]].raw.sport_family).filter(|f| *f != SportFamily::Other))
        .collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for (_, i, j) in pairs {
        let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
        if ri == rj || feeds[ri].iter().any(|f| feeds[rj].contains(f)) {
            continue;
        }
        if matches!((sport[ri], sport[rj]), (Some(a), Some(b)) if a != b) {
            continue;
        }
        let (root, child) = if ri < rj { (ri, rj) } else { (rj, ri) };
        parent[child] = root;
        sport[root] = sport[root].or(sport[child]);
        let moved = std::mem::take(&mut feeds[child]);
        feeds[root].extend(moved);
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, &cand) in idx.iter().enumerate() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(cand);
    }
    groups.into_values().collect()
}

/// A canonical activity's fields, merged from its records by precedence.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    pub raw_ids: Vec<i64>,
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    pub sport_family: SportFamily,
    pub distance_m: Option<f64>,
    pub moving_s: Option<f64>,
    pub avg_hr: Option<f64>,
    pub max_hr: Option<f64>,
    pub kj: Option<f64>,
    pub strain: Option<f64>,
    pub zone_time: Option<ZoneTime>,
    pub hr_detail: HrDetail,
    pub primary_source: Source,
    pub sources: Vec<Source>,
}

fn first<T: Copy>(
    recs: &[&RawActivity],
    order: &[Source; 3],
    f: impl Fn(&RawActivity) -> Option<T>,
) -> Option<T> {
    let mut v: Vec<&&RawActivity> = recs.iter().collect();
    v.sort_by_key(|r| Precedence::rank(order, r.source));
    v.into_iter().find_map(|r| f(r))
}

/// Merge one session's records (non-empty) by field precedence. Mirrors must not be passed.
pub fn merge(group: &[&Candidate]) -> Option<Merged> {
    let mut g: Vec<&Candidate> = group.to_vec();
    g.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    let recs: Vec<&RawActivity> = g.iter().map(|c| &c.raw).collect();
    let primary = *recs.iter().min_by_key(|r| {
        (
            Precedence::rank(&Precedence::PRIMARY, r.source),
            r.start_utc,
        )
    })?;
    let sport_family = if primary.sport_family != SportFamily::Other {
        primary.sport_family
    } else {
        first(&recs, &Precedence::PRIMARY, |r| {
            (r.sport_family != SportFamily::Other).then_some(r.sport_family)
        })
        .unwrap_or(SportFamily::Other)
    };
    // HR: the most complete record (highest detail), ties by primary precedence.
    let mut by_detail = recs.clone();
    by_detail.sort_by_key(|r| {
        (
            std::cmp::Reverse(r.hr_detail),
            Precedence::rank(&Precedence::PRIMARY, r.source),
        )
    });
    let hr_from = |f: fn(&RawActivity) -> Option<f64>| by_detail.iter().find_map(|r| f(r));
    let zone_time = by_detail
        .iter()
        .find_map(|r| r.zone_time.filter(|z| !z.is_empty()));
    let mut sources: Vec<Source> = recs.iter().map(|r| r.source).collect();
    sources.sort();
    sources.dedup();
    Some(Merged {
        raw_ids: g.iter().map(|c| c.raw_id).collect(),
        start_utc: primary.start_utc,
        end_utc: primary.end_utc,
        sport_family,
        distance_m: first(&recs, &Precedence::DISTANCE, |r| r.distance_m),
        moving_s: first(&recs, &Precedence::DISTANCE, |r| r.moving_s),
        avg_hr: hr_from(|r| r.avg_hr),
        max_hr: hr_from(|r| r.max_hr),
        kj: first(&recs, &Precedence::KJ, |r| r.kj),
        strain: recs
            .iter()
            .find(|r| r.source == Source::Whoop)
            .and_then(|r| r.strain),
        zone_time,
        hr_detail: by_detail
            .first()
            .map(|r| r.hr_detail)
            .unwrap_or(HrDetail::None),
        primary_source: primary.source,
        sources,
    })
}

/// Group and merge. Result sorted by start; deterministic for any order of `cands`.
pub fn canonicalize(cands: &[Candidate]) -> Vec<Merged> {
    group(cands)
        .iter()
        .filter_map(|g| merge(&g.iter().map(|&i| &cands[i]).collect::<Vec<_>>()))
        .collect()
}

/// Merge records into one session regardless of the match rule (manual merge). Mirrors are ignored.
pub fn force_merge(cands: &[Candidate]) -> Option<Merged> {
    merge(
        &cands
            .iter()
            .filter(|c| !is_mirror(&c.raw))
            .collect::<Vec<_>>(),
    )
}

/// True if `c` is the same session as any of `locked` (records of user-locked activities). Such a
/// record is held back from automatic merging rather than made into a second activity for a session
/// the user already curated; the user attaches it or keeps it separate.
pub fn near_locked(c: &Candidate, locked: &[Vec<Candidate>]) -> bool {
    // Judged per locked activity, as automatic grouping would: never with a feed it already has, never
    // across two different (non-Other) sports, otherwise when it matches any member.
    if is_mirror(&c.raw) {
        return false;
    }
    let sport = Some(c.raw.sport_family).filter(|f| *f != SportFamily::Other);
    locked.iter().any(|group| {
        let feed_taken = group.iter().any(|l| feed(&l.raw) == feed(&c.raw));
        let group_sport = group
            .iter()
            .map(|l| l.raw.sport_family)
            .find(|f| *f != SportFamily::Other);
        let sport_clash = matches!((sport, group_sport), (Some(a), Some(b)) if a != b);
        !feed_taken && !sport_clash && group.iter().any(|l| same_session(&c.raw, &l.raw))
    })
}

/// True if an Apple Health app name is Strava or WHOOP writing into Health (a copy of API data).
fn mirror_app(app: &str) -> bool {
    app.to_ascii_lowercase().split('|').any(|p| {
        let p = p.trim();
        p.starts_with("strava") || p.starts_with("whoop")
    })
}

fn is_nutrition(m: &str) -> bool {
    [
        metric::DIETARY_ENERGY_KCAL,
        metric::PROTEIN_G,
        metric::CARBS_G,
        metric::FAT_G,
        metric::FIBER_G,
        metric::WATER_ML,
    ]
    .contains(&m)
}

/// Preference among Apple Health apps for measured (Mean/Last) metrics: the Watch, then other devices
/// and apps, then the phone.
fn app_rank(app: &str) -> u8 {
    let a = app.to_ascii_lowercase();
    if a.contains("watch") {
        0
    } else if a.contains("iphone") {
        2
    } else {
        1
    }
}

fn largest<'a>(v: &[&'a DailyMetric]) -> Option<&'a DailyMetric> {
    v.iter().copied().max_by(|a, b| a.value.total_cmp(&b.value))
}

/// One value per (date, metric): never a sum across sources or apps (plan §5).
///
/// - Apple Health rows written by Strava or WHOOP are dropped (copies).
/// - Nutrition: MacroFactor is the truth when present; otherwise the largest value (one app's full log).
/// - Totals (energy, steps, sleep): the largest value — devices record overlapping subsets of one day.
/// - Measurements (RHR, HRV, VO2max, weight, body fat): Watch > other apps > iPhone, then app name.
///
/// Ties fall back to source and app name, so the result doesn't depend on input order.
pub fn pick_daily(rows: &[DailyMetric]) -> Vec<DailyMetric> {
    let mut by: BTreeMap<(chrono::NaiveDate, &str), Vec<&DailyMetric>> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.value.is_finite()) {
        if r.source == Source::AppleHealth && mirror_app(&r.source_app) {
            continue;
        }
        by.entry((r.date_local, r.metric.as_str()))
            .or_default()
            .push(r);
    }
    by.into_iter()
        .filter_map(|((_, m), mut v)| {
            v.sort_by(|a, b| (a.source, &a.source_app).cmp(&(b.source, &b.source_app)));
            let pick = if is_nutrition(m) {
                v.iter()
                    .copied()
                    .find(|r| r.source_app.to_ascii_lowercase().contains("macrofactor"))
                    .or_else(|| largest(&v))
            } else if day_agg(m) == DayAgg::Sum {
                largest(&v)
            } else {
                v.iter().copied().min_by_key(|r| app_rank(&r.source_app))
            };
            pick.cloned()
        })
        .collect()
}

#[cfg(test)]
mod tests;
