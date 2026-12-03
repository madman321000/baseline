//! Secrets in the macOS Keychain (service `dev.baseline.desktop`): OAuth token sets (`<provider>.tokens`,
//! JSON), OAuth client secrets (`<provider>.client_secret`) and the HAE token (`hae.token`). Nothing
//! secret is ever written to the database, settings or logs.

use baseline_connectors::{ConnectorError, Result};
use baseline_service::secrets::Secrets;

pub const SERVICE: &str = "dev.baseline.desktop";

fn entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).map_err(|e| ConnectorError::TokenStore(e.to_string()))
}

/// [`Secrets`] backed by the Keychain.
#[derive(Clone, Copy, Default)]
pub struct Keychain;

impl Secrets for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>> {
        match entry(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(ConnectorError::TokenStore(e.to_string())),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<()> {
        entry(account)?
            .set_password(value)
            .map_err(|e| ConnectorError::TokenStore(e.to_string()))
    }

    fn delete(&self, account: &str) -> Result<()> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(ConnectorError::TokenStore(e.to_string())),
        }
    }
}
