use thiserror::Error;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error(transparent)]
    Store(#[from] baseline_store::StoreError),
    #[error(transparent)]
    Connector(#[from] baseline_connectors::ConnectorError),
    #[error("invalid setting: {0}")]
    InvalidSetting(String),
    #[error("{0} is not set up: enter the client ID and secret of your API application first")]
    NotConfigured(&'static str),
    #[error("{0}: {1}")]
    Connect(&'static str, String),
    #[error("cannot read the RepCount folder {0}: {1}")]
    Folder(String, String),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T, E = ServiceError> = std::result::Result<T, E>;
