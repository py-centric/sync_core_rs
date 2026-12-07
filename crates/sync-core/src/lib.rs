#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

//! Pure FOSS offline-first CRDT and local-first sync engine.
//!
//! Provides:
//! - Hybrid Logical Clock (`HlcTimestamp`, `HlcClock`) with deterministic total ordering
//! - Deterministic `LwwRegister`, `LwwMap`, `OrSet`, and `SyncDocument` CRDTs
//! - Causal delta batches (`SyncDeltaBatch`) and SHA-256 state digests
//! - Zero-network vault JSON/OPFS snapshots with SHA-256 checksum verification
//! - Offline SQLite WAL snapshot and oplog persistence (`SqliteSyncStore`)

pub mod crdt;
pub mod delta;
pub mod hlc;
pub mod snapshot;
pub mod store;

use thiserror::Error;

pub use crdt::{LwwMap, LwwRegister, OrSet, SyncDocument};
pub use delta::{SyncDeltaBatch, SyncOp};
pub use hlc::{HlcClock, HlcTimestamp};
pub use snapshot::{export_vault_snapshot, import_vault_snapshot, VaultSnapshot};
pub use store::{OplogRecord, SqliteSyncStore};

/// Unified error type for `sync-core`.
#[derive(Debug, Error)]
pub enum SyncError {
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("sqlite storage error: {0}")]
    Storage(#[from] rusqlite::Error),

    #[error("checksum mismatch: expected {expected}, actual {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("document id mismatch: expected {expected}, actual {actual}")]
    DocumentIdMismatch { expected: String, actual: String },

    #[error("unsupported snapshot format version: {0}")]
    UnsupportedFormatVersion(u32),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("clock drift overflow on logical counter")]
    ClockOverflow,
}

/// Convenience result alias for `sync-core`.
pub type Result<T> = std::result::Result<T, SyncError>;
