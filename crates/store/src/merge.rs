//! Applying `core::dedup` to the database: automatic recompute over a window, manual merge/unmerge.

use std::collections::{BTreeMap, BTreeSet};

use baseline_core::dedup::{canonicalize, force_merge, is_mirror, near_locked, Candidate, Merged};
use baseline_core::metrics::trimp::{session_load, HrParams, LoadMethod};
use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;

use crate::canonical::NewActivity;
use crate::{Result, Store, StoreError};

/// What canonical activities need beyond their records.
#[derive(Debug, Clone, Copy)]
pub struct MergeSettings {
    /// The user's time zone, for each activity's local day.
    pub tz: Tz,
    pub hr: HrParams,
}

/// Records are re-matched this far either side of the window that changed.
pub const PAD: Duration = Duration::days(1);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MergeReport {
    pub records: usize,
    pub activities: usize,
    /// Records skipped because they belong to user-locked activities.
    pub locked_records: usize,
    /// Records held back (left unlinked) because they match a user-locked activity: the user decides
    /// whether to add them to it or keep them separate, so a curated session is never counted twice.
    pub held_records: usize,
}

fn load_method(m: LoadMethod) -> &'static str {
    match m {
        LoadMethod::Banister => "banister",
        LoadMethod::Edwards => "edwards",
        LoadMethod::NoHr => "no_hr",
    }
}

/// Canonical row for a merged session.
pub fn new_activity(m: &Merged, s: &MergeSettings, user_locked: bool) -> NewActivity {
    let duration_s = m
        .moving_s
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or_else(|| (m.end_utc - m.start_utc).num_milliseconds() as f64 / 1000.0);
    let load = session_load(duration_s, m.avg_hr, m.zone_time.as_ref(), &s.hr);
    NewActivity {
        start_utc: m.start_utc,
        end_utc: m.end_utc,
        date_local: m.start_utc.with_timezone(&s.tz).date_naive(),
        sport_family: m.sport_family,
        distance_m: m.distance_m,
        moving_s: m.moving_s,
        avg_hr: m.avg_hr,
        max_hr: m.max_hr,
        kj: m.kj,
        trimp: (load.method != LoadMethod::NoHr).then_some(load.trimp),
        load_method: Some(load_method(load.method).to_string()),
        strain: m.strain,
        zone_time: m.zone_time,
        primary_source: m.primary_source,
        user_locked,
        raw_ids: m.raw_ids.clone(),
    }
}

impl Store {
    async fn candidates(&self, ids: &BTreeSet<i64>) -> Result<Vec<Candidate>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(r) = self.raw_activity(*id).await? {
                out.push(Candidate {
                    raw_id: r.id,
                    raw: r.raw,
                });
            }
        }
        Ok(out)
    }

    /// Re-match every record in `[from − 1 day, to + 1 day)` (plus the other records of the automatic
    /// activities they are in) and replace those automatic activities. Records of user-locked activities
    /// are left alone; records matching one are held back unlinked ([`MergeReport::held_records`]).
    /// Idempotent. Not safe to run concurrently with itself or a manual edit: callers serialise them
    /// (the app's runtime holds one lock for all of them).
    pub async fn recompute_merges(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        s: &MergeSettings,
    ) -> Result<MergeReport> {
        let mut report = MergeReport::default();
        let window = self.raw_activities_between(from - PAD, to + PAD).await?;
        let mut ids: BTreeSet<i64> = BTreeSet::new();
        let mut locked: BTreeSet<i64> = BTreeSet::new();
        let mut cands: BTreeMap<i64, Candidate> = BTreeMap::new();
        for r in window {
            ids.insert(r.id);
            cands.insert(
                r.id,
                Candidate {
                    raw_id: r.id,
                    raw: r.raw,
                },
            );
        }
        // Close over current activities so none is rebuilt with only part of its records.
        let mut extra: BTreeSet<i64> = BTreeSet::new();
        let mut locked_groups: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        for id in &ids {
            if let Some((act, is_locked)) = self.activity_of_raw(*id).await? {
                let members = self.activity_raw_ids(act).await?;
                if is_locked {
                    locked.extend(members.iter().copied());
                    locked_groups.entry(act).or_insert(members);
                } else {
                    extra.extend(members.into_iter().filter(|m| !ids.contains(m)));
                }
            }
        }
        for c in self.candidates(&extra).await? {
            cands.insert(c.raw_id, c);
        }
        let mut locked_cands = Vec::with_capacity(locked_groups.len());
        for members in locked_groups.values() {
            let set: BTreeSet<i64> = members.iter().copied().collect();
            locked_cands.push(self.candidates(&set).await?);
        }
        let (free, held): (Vec<Candidate>, Vec<Candidate>) = cands
            .into_values()
            .filter(|c| !locked.contains(&c.raw_id))
            .partition(|c| !near_locked(c, &locked_cands));
        report.locked_records = locked.len();
        report.held_records = held.len();
        report.records = free.len();
        let merged = canonicalize(&free);
        let new: Vec<NewActivity> = merged.iter().map(|m| new_activity(m, s, false)).collect();
        report.activities = new.len();
        // Held records lose any automatic activity they were in (they are re-linked by the user).
        let raw_ids: Vec<i64> = free.iter().chain(&held).map(|c| c.raw_id).collect();
        self.replace_auto_activities(&raw_ids, &new).await?;
        Ok(report)
    }

    /// Merge canonical activities (and unlinked records, e.g. held-back ones) into one, by hand. The
    /// result is user-locked. One record alone gives it its own locked activity ("keep separate").
    /// Unknown activity ids or records are an error, never silently skipped. Returns the new id.
    pub async fn merge_activities(
        &self,
        activity_ids: &[i64],
        record_ids: &[i64],
        s: &MergeSettings,
    ) -> Result<i64> {
        let mut raw: BTreeSet<i64> = BTreeSet::new();
        for id in activity_ids {
            let members = self.activity_raw_ids(*id).await?;
            if members.is_empty() {
                return Err(StoreError::Invalid("unknown activity"));
            }
            raw.extend(members);
        }
        for id in record_ids {
            let Some(r) = self.raw_activity(*id).await? else {
                return Err(StoreError::Invalid("unknown record"));
            };
            if is_mirror(&r.raw) {
                return Err(StoreError::Invalid("record is a mirror of another source"));
            }
            // A record that belongs to another activity is merged by passing that activity's id.
            if let Some((owner, _)) = self.activity_of_raw(*id).await? {
                if !activity_ids.contains(&owner) {
                    return Err(StoreError::Invalid("record belongs to another activity"));
                }
            }
            raw.insert(*id);
        }
        let m = force_merge(&self.candidates(&raw).await?)
            .ok_or(StoreError::Invalid("nothing to merge"))?;
        let ids = self
            .replace_activities(activity_ids, &[new_activity(&m, s, true)])
            .await?;
        ids.first()
            .copied()
            .ok_or(StoreError::Invalid("nothing to merge"))
    }

    /// Split a canonical activity into one activity per record, by hand. The results are user-locked so
    /// automatic merging won't join them again. Returns the new ids.
    pub async fn unmerge_activity(&self, activity_id: i64, s: &MergeSettings) -> Result<Vec<i64>> {
        let raw: BTreeSet<i64> = self
            .activity_raw_ids(activity_id)
            .await?
            .into_iter()
            .collect();
        if raw.is_empty() {
            return Err(StoreError::Invalid("unknown activity"));
        }
        let new: Vec<NewActivity> = self
            .candidates(&raw)
            .await?
            .into_iter()
            .filter_map(|c| force_merge(std::slice::from_ref(&c)))
            .map(|m| new_activity(&m, s, true))
            .collect();
        if new.is_empty() {
            return Err(StoreError::Invalid("nothing to unmerge"));
        }
        self.replace_activities(&[activity_id], &new).await
    }

    /// Hand an activity back to automatic merging: delete it (locked or not) and re-match its span.
    /// Two steps, not one transaction: if the recompute fails its records stay unlinked until the next
    /// recompute over that span picks them up.
    pub async fn reset_activity(&self, activity_id: i64, s: &MergeSettings) -> Result<MergeReport> {
        let raw: BTreeSet<i64> = self
            .activity_raw_ids(activity_id)
            .await?
            .into_iter()
            .collect();
        let cands = self.candidates(&raw).await?;
        let (Some(from), Some(to)) = (
            cands.iter().map(|c| c.raw.start_utc).min(),
            cands.iter().map(|c| c.raw.end_utc).max(),
        ) else {
            return Err(StoreError::Invalid("activity has no records"));
        };
        self.delete_activity(activity_id).await?;
        self.recompute_merges(from, to, s).await
    }
}

#[cfg(test)]
mod tests;
