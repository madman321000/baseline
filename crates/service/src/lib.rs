//! App-facing service layer, kept free of Tauri so it can be tested: settings, dashboard queries
//! (store rows + `core` metrics → DTOs) and sync orchestration.

pub mod dashboard;
pub mod error;
pub mod repcount;
pub mod runtime;
pub mod scheduler;
pub mod secrets;
pub mod settings;

pub use error::{Result, ServiceError};
pub use runtime::{Connection, Endpoints, Provider, Runtime, SyncStatus};
