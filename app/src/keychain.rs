//! Secrets in one macOS Keychain item (service `dev.baseline.desktop`, account `secrets`). Its value is a
//! JSON object of account name (`strava.tokens`, `strava.client_secret`, `whoop.tokens`,
//! `whoop.client_secret`, `hae.token`) to secret, so macOS asks for access once. Older installs kept one
//! item per account; the first read moves those into the combined item and deletes them. Nothing secret is
//! ever written to the database, settings or logs.

use std::collections::BTreeMap;
use std::sync::Mutex;

use baseline_connectors::{ConnectorError, Result};
use baseline_service::secrets::Secrets;

pub const SERVICE: &str = "dev.baseline.desktop";
const COMBINED_ACCOUNT: &str = "secrets";
const LEGACY_ACCOUNTS: [&str; 5] = [
    "strava.tokens",
    "strava.client_secret",
    "whoop.tokens",
    "whoop.client_secret",
    "hae.token",
];

type SecretMap = BTreeMap<String, String>;

fn store_error(message: impl ToString) -> ConnectorError {
    ConnectorError::TokenStore(message.to_string())
}

trait RawStore {
    fn read(&self, account: &str) -> Result<Option<String>>;
    fn write(&self, account: &str, value: &str) -> Result<()>;
    fn remove(&self, account: &str) -> Result<()>;
}

struct KeyringStore;

impl KeyringStore {
    fn entry(account: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, account).map_err(store_error)
    }
}

impl RawStore for KeyringStore {
    fn read(&self, account: &str) -> Result<Option<String>> {
        match Self::entry(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(store_error(e)),
        }
    }

    fn write(&self, account: &str, value: &str) -> Result<()> {
        Self::entry(account)?
            .set_password(value)
            .map_err(store_error)
    }

    fn remove(&self, account: &str) -> Result<()> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(store_error(e)),
        }
    }
}

struct CombinedSecrets<R> {
    raw: R,
    lock: Mutex<()>,
}

impl<R: RawStore> CombinedSecrets<R> {
    const fn new(raw: R) -> Self {
        Self {
            raw,
            lock: Mutex::new(()),
        }
    }

    fn load(&self) -> Result<SecretMap> {
        match self.raw.read(COMBINED_ACCOUNT)? {
            Some(json) => serde_json::from_str(&json).map_err(store_error),
            None => self.migrate_legacy(),
        }
    }

    fn save(&self, secrets: &SecretMap) -> Result<()> {
        let json = serde_json::to_string(secrets).map_err(store_error)?;
        self.raw.write(COMBINED_ACCOUNT, &json)
    }

    fn migrate_legacy(&self) -> Result<SecretMap> {
        let mut secrets = SecretMap::new();
        for account in LEGACY_ACCOUNTS {
            if let Some(value) = self.raw.read(account)? {
                secrets.insert(account.to_owned(), value);
            }
        }
        self.save(&secrets)?;
        for account in LEGACY_ACCOUNTS {
            self.raw.remove(account)?;
        }
        Ok(secrets)
    }

    fn get(&self, account: &str) -> Result<Option<String>> {
        let _guard = self.lock.lock().map_err(store_error)?;
        Ok(self.load()?.get(account).cloned())
    }

    fn set(&self, account: &str, value: &str) -> Result<()> {
        let _guard = self.lock.lock().map_err(store_error)?;
        let mut secrets = self.load()?;
        secrets.insert(account.to_owned(), value.to_owned());
        self.save(&secrets)
    }

    fn delete(&self, account: &str) -> Result<()> {
        let _guard = self.lock.lock().map_err(store_error)?;
        let mut secrets = self.load()?;
        if secrets.remove(account).is_some() {
            self.save(&secrets)?;
        }
        Ok(())
    }
}

static KEYCHAIN_SECRETS: CombinedSecrets<KeyringStore> = CombinedSecrets::new(KeyringStore);

/// [`Secrets`] backed by the Keychain.
#[derive(Clone, Copy, Default)]
pub struct Keychain;

impl Secrets for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>> {
        KEYCHAIN_SECRETS.get(account)
    }

    fn set(&self, account: &str, value: &str) -> Result<()> {
        KEYCHAIN_SECRETS.set(account, value)
    }

    fn delete(&self, account: &str) -> Result<()> {
        KEYCHAIN_SECRETS.delete(account)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[derive(Default)]
    struct FakeStore {
        items: Mutex<HashMap<String, String>>,
        fail_writes: AtomicBool,
    }

    impl FakeStore {
        fn with_legacy() -> Self {
            let store = Self::default();
            for account in LEGACY_ACCOUNTS {
                store.put(account, &format!("value-of-{account}"));
            }
            store
        }

        fn put(&self, account: &str, value: &str) {
            self.items
                .lock()
                .unwrap()
                .insert(account.to_owned(), value.to_owned());
        }

        fn has(&self, account: &str) -> bool {
            self.items.lock().unwrap().contains_key(account)
        }
    }

    impl RawStore for FakeStore {
        fn read(&self, account: &str) -> Result<Option<String>> {
            Ok(self.items.lock().unwrap().get(account).cloned())
        }

        fn write(&self, account: &str, value: &str) -> Result<()> {
            if self.fail_writes.load(Ordering::SeqCst) {
                return Err(store_error("write refused"));
            }
            self.put(account, value);
            Ok(())
        }

        fn remove(&self, account: &str) -> Result<()> {
            self.items.lock().unwrap().remove(account);
            Ok(())
        }
    }

    fn empty_secrets() -> CombinedSecrets<FakeStore> {
        CombinedSecrets::new(FakeStore::default())
    }

    #[test]
    fn get_set_delete_round_trip() {
        let secrets = empty_secrets();
        assert_eq!(secrets.get("hae.token").unwrap(), None);
        secrets.set("hae.token", "abc").unwrap();
        assert_eq!(secrets.get("hae.token").unwrap().as_deref(), Some("abc"));
        secrets.delete("hae.token").unwrap();
        assert_eq!(secrets.get("hae.token").unwrap(), None);
        secrets.delete("hae.token").unwrap();
    }

    #[test]
    fn set_keeps_other_accounts() {
        let secrets = empty_secrets();
        secrets.set("strava.tokens", "one").unwrap();
        secrets.set("whoop.tokens", "two").unwrap();
        secrets.set("strava.tokens", "three").unwrap();
        assert_eq!(
            secrets.get("strava.tokens").unwrap().as_deref(),
            Some("three")
        );
        assert_eq!(secrets.get("whoop.tokens").unwrap().as_deref(), Some("two"));
    }

    #[test]
    fn everything_lives_in_one_item() {
        let secrets = empty_secrets();
        secrets.set("strava.tokens", "one").unwrap();
        secrets.set("hae.token", "two").unwrap();
        let items = secrets.raw.items.lock().unwrap();
        assert_eq!(items.len(), 1);
        assert!(items.contains_key(COMBINED_ACCOUNT));
    }

    #[test]
    fn migration_copies_legacy_secrets_and_deletes_them() {
        let secrets = CombinedSecrets::new(FakeStore::with_legacy());
        for account in LEGACY_ACCOUNTS {
            assert_eq!(
                secrets.get(account).unwrap(),
                Some(format!("value-of-{account}"))
            );
            assert!(!secrets.raw.has(account));
        }
        assert!(secrets.raw.has(COMBINED_ACCOUNT));
    }

    #[test]
    fn migration_runs_only_once() {
        let secrets = CombinedSecrets::new(FakeStore::with_legacy());
        secrets.get("hae.token").unwrap();
        secrets.raw.put("hae.token", "late legacy");
        assert_eq!(
            secrets.get("hae.token").unwrap().as_deref(),
            Some("value-of-hae.token")
        );
        assert!(secrets.raw.has("hae.token"));
    }

    #[test]
    fn migration_with_no_legacy_items_still_runs_once() {
        let secrets = empty_secrets();
        assert_eq!(secrets.get("hae.token").unwrap(), None);
        secrets.raw.put("hae.token", "late legacy");
        assert_eq!(secrets.get("hae.token").unwrap(), None);
    }

    #[test]
    fn failed_combined_write_keeps_legacy_items() {
        let store = FakeStore::with_legacy();
        store.fail_writes.store(true, Ordering::SeqCst);
        let secrets = CombinedSecrets::new(store);
        assert!(secrets.get("hae.token").is_err());
        for account in LEGACY_ACCOUNTS {
            assert!(secrets.raw.has(account));
        }
        assert!(!secrets.raw.has(COMBINED_ACCOUNT));
    }
}
