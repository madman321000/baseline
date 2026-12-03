//! Local HTTP server (axum), on two listeners:
//!
//! * **OAuth** on `127.0.0.1:{oauth_port}`: `GET /oauth/callback/{provider}`. It hands the code to whichever
//!   `connect()` flow registered that `state` ([`OAuthWaiters`]).
//! * **HAE** on `0.0.0.0:{hae_port}` (the iPhone must reach it over the LAN): `POST /hae/ingest`, which needs
//!   the `X-Baseline-Token` header. `GET /health` is unauthenticated, for "is the Mac reachable?" checks.

pub mod hae;
pub mod oauth;

use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

use baseline_store::Store;
use chrono::{DateTime, Utc};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

pub use oauth::{OAuthCallback, OAuthWaiters};

/// Header carrying the shared secret configured in Health Auto Export.
pub const TOKEN_HEADER: &str = "x-baseline-token";
/// Largest accepted HAE request (a full historical export without batching can be big).
pub const MAX_BODY_BYTES: usize = 128 * 1024 * 1024;

/// Something the app should react to (e.g. recompute merges for a time window).
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    HaeIngested {
        /// UTC window touched by workouts / daily metrics, if any.
        window: Option<(DateTime<Utc>, DateTime<Utc>)>,
        metrics: usize,
        workouts: usize,
    },
}

#[derive(Clone)]
pub struct ServerState {
    pub store: Store,
    /// Current HAE token (may be rotated from Settings without restarting).
    pub hae_token: Arc<RwLock<String>>,
    pub events: mpsc::Sender<ServerEvent>,
    pub oauth: OAuthWaiters,
}

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        source: std::io::Error,
    },
}

/// Handle to the running listeners. Dropping it does **not** stop them; call [`RunningServer::shutdown`].
pub struct RunningServer {
    pub oauth_addr: SocketAddr,
    pub hae_addr: SocketAddr,
    shutdown: watch::Sender<bool>,
}

impl RunningServer {
    pub fn shutdown(&self) {
        let _ = self.shutdown.send(true);
    }
}

pub fn oauth_router(state: ServerState) -> axum::Router {
    oauth::router(state)
}

pub fn hae_router(state: ServerState) -> axum::Router {
    hae::router(state)
}

async fn bind(addr: SocketAddr) -> Result<TcpListener, ServerError> {
    TcpListener::bind(addr)
        .await
        .map_err(|source| ServerError::Bind { addr, source })
}

/// Bind both listeners and serve them on the current tokio runtime.
pub async fn start(
    state: ServerState,
    oauth_port: u16,
    hae_port: u16,
) -> Result<RunningServer, ServerError> {
    let oauth_l = bind(SocketAddr::from(([127, 0, 0, 1], oauth_port))).await?;
    let hae_l = bind(SocketAddr::from(([0, 0, 0, 0], hae_port))).await?;
    let oauth_addr = oauth_l.local_addr().map_err(|source| ServerError::Bind {
        addr: SocketAddr::from(([127, 0, 0, 1], oauth_port)),
        source,
    })?;
    let hae_addr = hae_l.local_addr().map_err(|source| ServerError::Bind {
        addr: SocketAddr::from(([0, 0, 0, 0], hae_port)),
        source,
    })?;
    let (tx, rx) = watch::channel(false);
    for (listener, router, name) in [
        (oauth_l, oauth_router(state.clone()), "oauth"),
        (hae_l, hae_router(state.clone()), "hae"),
    ] {
        let mut rx = rx.clone();
        tokio::spawn(async move {
            let shutdown = async move {
                let _ = rx.wait_for(|stop| *stop).await;
            };
            if let Err(e) = axum::serve(listener, router)
                .with_graceful_shutdown(shutdown)
                .await
            {
                tracing::error!("{name} server stopped: {e}");
            }
        });
    }
    tracing::info!(%oauth_addr, %hae_addr, "local server listening");
    Ok(RunningServer {
        oauth_addr,
        hae_addr,
        shutdown: tx,
    })
}

/// Constant-time byte comparison (token check).
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
pub(crate) mod test_util {
    use super::*;

    pub async fn state(token: &str) -> (ServerState, mpsc::Receiver<ServerEvent>) {
        let store = Store::open_in_memory().await.unwrap();
        let (tx, rx) = mpsc::channel(16);
        let s = ServerState {
            store,
            hae_token: Arc::new(RwLock::new(token.to_string())),
            events: tx,
            oauth: OAuthWaiters::default(),
        };
        (s, rx)
    }

    pub async fn body_string(resp: axum::response::Response) -> String {
        use http_body_util::BodyExt;
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(ct_eq(b"", b""));
    }

    #[tokio::test]
    async fn starts_on_ephemeral_ports_and_serves_health() {
        let (state, _rx) = test_util::state("t").await;
        let srv = start(state, 0, 0).await.unwrap();
        assert_ne!(srv.hae_addr.port(), 0);
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", srv.hae_addr.port()))
            .await
            .unwrap();
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        s.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).await.unwrap();
        assert!(buf.starts_with("HTTP/1.1 200"), "{buf}");
        srv.shutdown();
    }
}
