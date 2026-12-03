//! Secret storage behind a trait: the macOS Keychain in the app, memory in tests. Accounts:
//! `<provider>.tokens` (OAuth token set, JSON), `<provider>.client_secret`, `hae.token`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use baseline_connectors::oauth::{TokenSet, TokenStore};
use baseline_connectors::Result as CResult;

pub trait Secrets: Send + Sync {
    fn get(&self, account: &str) -> CResult<Option<String>>;
    fn set(&self, account: &str, value: &str) -> CResult<()>;
    fn delete(&self, account: &str) -> CResult<()>;
}

/// In-memory secrets (tests, dev sandbox).
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl MemorySecrets {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
}

impl Secrets for MemorySecrets {
    fn get(&self, account: &str) -> CResult<Option<String>> {
        Ok(self.lock().get(account).cloned())
    }
    fn set(&self, account: &str, value: &str) -> CResult<()> {
        self.lock().insert(account.into(), value.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> CResult<()> {
        self.lock().remove(account);
        Ok(())
    }
}

/// [`TokenStore`] over any [`Secrets`].
pub struct SecretTokens(pub Arc<dyn Secrets>);

impl TokenStore for SecretTokens {
    fn load(&self, provider: &str) -> CResult<Option<TokenSet>> {
        match self.0.get(&format!("{provider}.tokens"))? {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }
    fn save(&self, provider: &str, tokens: &TokenSet) -> CResult<()> {
        self.0.set(
            &format!("{provider}.tokens"),
            &serde_json::to_string(tokens)?,
        )
    }
    fn delete(&self, provider: &str) -> CResult<()> {
        self.0.delete(&format!("{provider}.tokens"))
    }
}

pub const HAE_TOKEN: &str = "hae.token";

/// The HAE shared secret, generated (32 alphanumerics) on first use.
pub fn hae_token(s: &dyn Secrets) -> CResult<String> {
    if let Some(t) = s.get(HAE_TOKEN)?.filter(|t| !t.is_empty()) {
        return Ok(t);
    }
    rotate_hae_token(s)
}

pub fn rotate_hae_token(s: &dyn Secrets) -> CResult<String> {
    use rand::distributions::{Alphanumeric, DistString};
    let t = Alphanumeric.sample_string(&mut rand::rngs::OsRng, 32);
    s.set(HAE_TOKEN, &t)?;
    Ok(t)
}

pub fn client_secret_account(provider: &str) -> String {
    format!("{provider}.client_secret")
}
