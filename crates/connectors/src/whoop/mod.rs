//! WHOOP API v2. See docs/sources.md § WHOOP.

pub mod client;
pub mod model;
pub mod parse;
pub mod sync;

pub use client::{WhoopClient, API_BASE};
pub use sync::{sync, SyncOptions, SyncReport};

use crate::oauth::OAuthConfig;

pub const PROVIDER: &str = "whoop";
pub const AUTHORIZE_URL: &str = "https://api.prod.whoop.com/oauth/oauth2/auth";
pub const TOKEN_URL: &str = "https://api.prod.whoop.com/oauth/oauth2/token";
/// `offline` is required for a refresh token.
pub const SCOPES: [&str; 6] = [
    "read:recovery",
    "read:cycles",
    "read:workout",
    "read:sleep",
    "read:body_measurement",
    "offline",
];

pub fn oauth_config(client_id: &str, client_secret: &str, redirect_uri: &str) -> OAuthConfig {
    OAuthConfig {
        provider: PROVIDER,
        authorize_url: AUTHORIZE_URL.into(),
        token_url: TOKEN_URL.into(),
        client_id: client_id.into(),
        client_secret: client_secret.into(),
        redirect_uri: redirect_uri.into(),
        scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
        scope_sep: " ",
        extra_authorize_params: vec![],
    }
}
