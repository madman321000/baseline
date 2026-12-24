use chrono::{DateTime, Utc};

#[derive(Debug, thiserror::Error)]
pub enum ConnectorError {
    #[error("not connected")]
    NotConnected,
    /// The provider rejected our credentials even after a refresh; the user must reconnect.
    #[error("authorization was revoked or expired; reconnect")]
    Unauthorized,
    #[error("rate limited until {0}")]
    RateLimited(DateTime<Utc>),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("{provider} returned HTTP {status}: {body}")]
    Status {
        provider: &'static str,
        status: u16,
        body: String,
    },
    #[error("unexpected response: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Store(#[from] baseline_store::StoreError),
    #[error("token storage: {0}")]
    TokenStore(String),
    /// Paging did not end (a repeating `nextToken` cycle, or more pages than any real window has).
    #[error("{0}: pagination did not end")]
    Pagination(&'static str),
    #[error("unreadable export: {0}")]
    Format(String),
    #[error("bad URL: {0}")]
    Url(#[from] url::ParseError),
}

pub type Result<T> = std::result::Result<T, ConnectorError>;

/// Short, single-line, length-capped excerpt of an error body (never log a whole payload).
pub(crate) fn excerpt(body: &str) -> String {
    let one_line: String = body
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one_line.chars().take(200).collect()
}
