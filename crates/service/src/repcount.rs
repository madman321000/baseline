//! RepCount CSV import: one file handed over by the UI, or every new or changed `.csv` in the
//! watched folder. Imports are idempotent, so a changed file only adds the sets it gained.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::UNIX_EPOCH;

use baseline_connectors::repcount::{parse_csv_in, store_export};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::runtime::Runtime;
use crate::{Result, ServiceError};

const LAST_IMPORT_KEY: &str = "repcount.last_import";
const FILES_KEY: &str = "repcount.files";
const SCAN_ERROR_KEY: &str = "repcount.scan_error";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RepCountCounts {
    pub new: u32,
    pub existing: u32,
    pub bad: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RepCountImport {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub at: DateTime<Utc>,
    pub counts: RepCountCounts,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
pub struct RepCountStatus {
    pub folder: String,
    pub last_import: Option<RepCountImport>,
    pub error: Option<String>,
}

type Fingerprints = BTreeMap<String, (u64, u64)>;

fn fingerprint(path: &Path) -> Option<(u64, u64)> {
    let meta = path.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), modified.as_secs()))
}

fn expand_home(folder: &str, home: Option<&str>) -> String {
    match (folder.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{}{rest}", home.trim_end_matches('/'))
        }
        _ => folder.into(),
    }
}

fn is_bad_file(error: &ServiceError) -> bool {
    matches!(
        error,
        ServiceError::Connector(baseline_connectors::ConnectorError::Format(_))
    )
}

fn is_csv(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
}

impl Runtime {
    async fn load_json<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let raw = self.store.get_setting(key).await?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub async fn repcount_status(&self) -> Result<RepCountStatus> {
        Ok(RepCountStatus {
            folder: self.settings().repcount_folder,
            last_import: self.load_json(LAST_IMPORT_KEY).await?,
            error: self
                .store
                .get_setting(SCAN_ERROR_KEY)
                .await?
                .filter(|e| !e.is_empty()),
        })
    }

    async fn import_text(&self, name: &str, text: &str) -> Result<RepCountCounts> {
        let export = parse_csv_in(text, &self.settings().tz())?;
        let counts = store_export(&self.store, &export, name, text.len()).await?;
        Ok(RepCountCounts {
            new: counts.new,
            existing: counts.existing,
            bad: counts.bad,
        })
    }

    async fn record_import(&self, counts: RepCountCounts, now: DateTime<Utc>) -> Result<()> {
        let last = RepCountImport { at: now, counts };
        self.store
            .set_setting(LAST_IMPORT_KEY, &serde_json::to_string(&last)?)
            .await?;
        Ok(())
    }

    /// Import one CSV chosen by the user. A file that is not a RepCount export is an error.
    pub async fn import_repcount_csv(
        &self,
        name: &str,
        text: &str,
        now: DateTime<Utc>,
    ) -> Result<RepCountCounts> {
        let _g = self.work.lock().await;
        let counts = self.import_text(name, text).await?;
        self.record_import(counts, now).await?;
        Ok(counts)
    }

    /// Import the new or changed `.csv` files of the watched folder. `Ok(None)` when no folder is
    /// set or nothing changed. A file that cannot be read or parsed counts as one bad row.
    pub async fn scan_repcount_folder(&self, now: DateTime<Utc>) -> Result<Option<RepCountCounts>> {
        let result = self.scan_folder(now).await;
        let message = result
            .as_ref()
            .err()
            .map_or_else(String::new, ToString::to_string);
        self.store.set_setting(SCAN_ERROR_KEY, &message).await?;
        result
    }

    async fn scan_folder(&self, now: DateTime<Utc>) -> Result<Option<RepCountCounts>> {
        let typed = self.settings().repcount_folder;
        if typed.is_empty() {
            return Ok(None);
        }
        let folder = expand_home(&typed, std::env::var("HOME").ok().as_deref());
        let mut seen: Fingerprints = self.load_json(FILES_KEY).await?;
        let mut paths: Vec<_> = std::fs::read_dir(&folder)
            .map_err(|e| ServiceError::Folder(typed.clone(), e.to_string()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| is_csv(p))
            .collect();
        paths.sort();
        let _g = self.work.lock().await;
        let mut total = RepCountCounts::default();
        let mut imported = false;
        let mut failure = None;
        for path in paths {
            let key = path.to_string_lossy().into_owned();
            let Some(print) = fingerprint(&path) else {
                continue;
            };
            if seen.get(&key) == Some(&print) {
                continue;
            }
            let name = path
                .file_name()
                .map_or_else(|| key.clone(), |n| n.to_string_lossy().into_owned());
            let unreadable = RepCountCounts {
                bad: 1,
                ..RepCountCounts::default()
            };
            let counts = match std::fs::read_to_string(&path) {
                Ok(text) => match self.import_text(&name, &text).await {
                    Ok(counts) => counts,
                    Err(e) if is_bad_file(&e) => unreadable,
                    Err(e) => {
                        failure.get_or_insert(e);
                        continue;
                    }
                },
                Err(_) => unreadable,
            };
            total.new += counts.new;
            total.existing += counts.existing;
            total.bad += counts.bad;
            seen.insert(key, print);
            imported = true;
        }
        if imported {
            self.store
                .set_setting(FILES_KEY, &serde_json::to_string(&seen)?)
                .await?;
            self.record_import(total, now).await?;
        }
        match failure {
            Some(e) => Err(e),
            None => Ok(imported.then_some(total)),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::sync::Arc;

    use baseline_store::Store;

    use super::*;
    use crate::runtime::Endpoints;
    use crate::secrets::MemorySecrets;
    use crate::settings::Settings;

    const HEADER: &str = "Workout Start,Workout End,Exercise,Weight,Reps,Notes,Kcal,Distance,Duration,Category,Name,Bodyweight,Set type\n";
    const ROW1: &str = "\"2024-03-04 07:00\",\"2024-03-04 08:00\",\"Bench Press\",\"100\",\"5\",\"\",\"\",\"\",\"\",\"Chest\",\"Push A\",\"80\",\"normal\"\n";
    const ROW2: &str = "\"2024-03-06 18:00\",\"2024-03-06 19:00\",\"Squat\",\"140\",\"5\",\"\",\"\",\"\",\"\",\"Legs\",\"Legs\",\"80\",\"normal\"\n";

    fn csv(rows: &[&str]) -> String {
        format!("{HEADER}{}", rows.concat())
    }

    async fn runtime(folder: &str) -> Runtime {
        let store = Store::open_in_memory().await.unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let rt = Runtime::new(store, secrets, Endpoints::default())
            .await
            .unwrap();
        rt.save_settings(Settings {
            repcount_folder: folder.into(),
            ..Settings::default()
        })
        .await
        .unwrap();
        rt
    }

    fn temp_folder(tag: &str) -> std::path::PathBuf {
        let name = format!("baseline-repcount-{}-{tag}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn counts(new: u32, existing: u32, bad: u32) -> RepCountCounts {
        RepCountCounts { new, existing, bad }
    }

    #[tokio::test]
    async fn picked_file_imports_once_and_is_reported() {
        let rt = runtime("").await;
        let now = Utc::now();
        assert_eq!(rt.repcount_status().await.unwrap().last_import, None);
        let first = rt
            .import_repcount_csv("a.csv", &csv(&[ROW1]), now)
            .await
            .unwrap();
        assert_eq!(first, counts(1, 0, 0));
        let again = rt
            .import_repcount_csv("a.csv", &csv(&[ROW1, ROW2]), now)
            .await
            .unwrap();
        assert_eq!(again, counts(1, 1, 0));
        let status = rt.repcount_status().await.unwrap();
        assert_eq!(
            status.last_import,
            Some(RepCountImport {
                at: now,
                counts: counts(1, 1, 0)
            })
        );
    }

    #[tokio::test]
    async fn picked_file_that_is_not_a_repcount_export_is_an_error() {
        let rt = runtime("").await;
        assert!(rt
            .import_repcount_csv("a.csv", "a,b\n1,2\n", Utc::now())
            .await
            .is_err());
        assert_eq!(rt.repcount_status().await.unwrap().last_import, None);
    }

    #[tokio::test]
    async fn no_folder_means_nothing_to_scan() {
        let rt = runtime("").await;
        assert_eq!(rt.scan_repcount_folder(Utc::now()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn missing_folder_is_an_error() {
        let rt = runtime("/definitely/not/here").await;
        assert!(rt.scan_repcount_folder(Utc::now()).await.is_err());
    }

    #[test]
    fn leading_tilde_expands_to_the_home_folder() {
        let home = Some("/Users/me");
        assert_eq!(
            expand_home("~/Docs/RepCount", home),
            "/Users/me/Docs/RepCount"
        );
        assert_eq!(expand_home("~", home), "/Users/me");
        assert_eq!(expand_home("~other/x", home), "~other/x");
        assert_eq!(expand_home("/abs/~/x", home), "/abs/~/x");
        assert_eq!(expand_home("~/x", None), "~/x");
    }

    #[tokio::test]
    async fn scan_error_is_reported_until_a_scan_succeeds() {
        let rt = runtime("/definitely/not/here").await;
        assert!(rt.scan_repcount_folder(Utc::now()).await.is_err());
        let error = rt.repcount_status().await.unwrap().error.unwrap();
        assert!(error.contains("/definitely/not/here"));

        let dir = temp_folder("recover");
        rt.save_settings(Settings {
            repcount_folder: dir.to_str().unwrap().into(),
            ..Settings::default()
        })
        .await
        .unwrap();
        rt.scan_repcount_folder(Utc::now()).await.unwrap();
        assert_eq!(rt.repcount_status().await.unwrap().error, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn folder_scan_imports_new_and_changed_csv_files_only() {
        let dir = temp_folder("scan");
        let rt = runtime(dir.to_str().unwrap()).await;
        let now = Utc::now();
        std::fs::write(dir.join("export.csv"), csv(&[ROW1])).unwrap();
        std::fs::write(dir.join("notes.txt"), "ignore me").unwrap();
        std::fs::write(dir.join("junk.CSV"), "not,a,repcount,file").unwrap();

        let first = rt.scan_repcount_folder(now).await.unwrap();
        assert_eq!(first, Some(counts(1, 0, 1)));
        assert_eq!(rt.scan_repcount_folder(now).await.unwrap(), None);

        std::fs::write(dir.join("export.csv"), csv(&[ROW1, ROW2])).unwrap();
        let changed = rt.scan_repcount_folder(now).await.unwrap();
        assert_eq!(changed, Some(counts(1, 1, 0)));

        let status = rt.repcount_status().await.unwrap();
        assert_eq!(status.folder, dir.to_str().unwrap());
        assert_eq!(status.last_import.unwrap().counts, counts(1, 1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
