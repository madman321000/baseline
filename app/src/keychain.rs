//! Secrets in the macOS Keychain (service `dev.baseline.desktop`). OAuth token sets are stored as JSON
//! under `<provider>.tokens`; OAuth client secrets under `<provider>.client_secret`. Nothing secret is
//! ever written to the database, settings or logs.

use baseline_connectors::oauth::{TokenSet, TokenStore};
use baseline_connectors::{ConnectorError, Result};

pub const SERVICE: &str = "dev.baseline.desktop";

fn entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).map_err(|e| ConnectorError::TokenStore(e.to_string()))
}

fn get(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(s) => Ok(Some(s)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(ConnectorError::TokenStore(e.to_string())),
    }
}

fn set(account: &str, value: &str) -> Result<()> {
    entry(account)?
        .set_password(value)
        .map_err(|e| ConnectorError::TokenStore(e.to_string()))
}

fn delete(account: &str) -> Result<()> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(ConnectorError::TokenStore(e.to_string())),
    }
}

/// [`TokenStore`] backed by the Keychain.
#[derive(Clone, Copy, Default)]
pub struct KeychainTokens;

impl TokenStore for KeychainTokens {
    fn load(&self, provider: &str) -> Result<Option<TokenSet>> {
        match get(&format!("{provider}.tokens"))? {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }
    fn save(&self, provider: &str, tokens: &TokenSet) -> Result<()> {
        set(
            &format!("{provider}.tokens"),
            &serde_json::to_string(tokens)?,
        )
    }
    fn delete(&self, provider: &str) -> Result<()> {
        delete(&format!("{provider}.tokens"))
    }
}

/// The OAuth client secret the user pasted for `provider` (their own API application).
pub fn client_secret(provider: &str) -> Result<Option<String>> {
    get(&format!("{provider}.client_secret"))
}

pub fn set_client_secret(provider: &str, secret: &str) -> Result<()> {
    set(&format!("{provider}.client_secret"), secret)
}

pub fn delete_client_secret(provider: &str) -> Result<()> {
    delete(&format!("{provider}.client_secret"))
}
