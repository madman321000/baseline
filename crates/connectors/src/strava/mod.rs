//! Strava API v3. See docs/sources.md § Strava.

pub mod client;
pub mod model;
pub mod parse;
pub mod rate;
pub mod sync;

pub use client::{StravaClient, API_BASE};
pub use sync::{sync, SyncOptions, SyncReport};

use crate::oauth::OAuthConfig;

pub const PROVIDER: &str = "strava";
pub const AUTHORIZE_URL: &str = "https://www.strava.com/oauth/authorize";
pub const TOKEN_URL: &str = "https://www.strava.com/oauth/token";
/// `activity:read_all` includes private activities; `profile:read_all` is needed for `/athlete/zones`.
pub const SCOPES: [&str; 3] = ["read", "activity:read_all", "profile:read_all"];

pub fn oauth_config(client_id: &str, client_secret: &str, redirect_uri: &str) -> OAuthConfig {
    OAuthConfig {
        provider: PROVIDER,
        authorize_url: AUTHORIZE_URL.into(),
        token_url: TOKEN_URL.into(),
        client_id: client_id.into(),
        client_secret: client_secret.into(),
        redirect_uri: redirect_uri.into(),
        scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
        scope_sep: ",",
        extra_authorize_params: vec![("approval_prompt".into(), "auto".into())],
    }
}
