use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::crdt::SyncDocument;
use crate::{Result, SyncError};

/// Current schema version for zero-network vault JSON/OPFS snapshots.
pub const VAULT_SNAPSHOT_FORMAT_VERSION: u32 = 1;

/// Self-contained zero-network vault snapshot with dual SHA-256 verification.
///
/// Designed for strict `connect-src 'none'` vaults, OPFS persistence, and
/// load-shedding-resilient offline field applications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultSnapshot {
    pub format_version: u32,
    pub exported_at_ms: u64,
    pub doc_id: String,
    pub document: SyncDocument,
    pub state_digest: String,
    pub checksum_sha256: String,
}

#[derive(Serialize)]
struct SnapshotChecksumPayload<'a> {
    format_version: u32,
    exported_at_ms: u64,
    doc_id: &'a str,
    document: &'a SyncDocument,
    state_digest: &'a str,
}

/// Exports `doc` as a checksummed JSON string suitable for OPFS or file storage.
pub fn export_vault_snapshot(doc: &SyncDocument, exported_at_ms: u64) -> Result<String> {
    let state_digest = doc.state_digest()?;
    let checksum_sha256 = compute_snapshot_checksum(
        VAULT_SNAPSHOT_FORMAT_VERSION,
        exported_at_ms,
        &doc.doc_id,
        doc,
        &state_digest,
    )?;

    let snapshot = VaultSnapshot {
        format_version: VAULT_SNAPSHOT_FORMAT_VERSION,
        exported_at_ms,
        doc_id: doc.doc_id.clone(),
        document: doc.clone(),
        state_digest,
        checksum_sha256,
    };

    Ok(serde_json::to_string(&snapshot)?)
}

/// Imports and verifies a JSON vault snapshot.
///
/// Rejects unsupported format versions, document ID mismatches, tampered
/// envelope checksums, or corrupted CRDT state digests.
pub fn import_vault_snapshot(snapshot_json: &str) -> Result<VaultSnapshot> {
    let snapshot: VaultSnapshot = serde_json::from_str(snapshot_json)?;

    if snapshot.format_version != VAULT_SNAPSHOT_FORMAT_VERSION {
        return Err(SyncError::UnsupportedFormatVersion(snapshot.format_version));
    }

    if snapshot.doc_id != snapshot.document.doc_id {
        return Err(SyncError::DocumentIdMismatch {
            expected: snapshot.doc_id,
            actual: snapshot.document.doc_id,
        });
    }

    let expected_state_digest = snapshot.document.state_digest()?;
    if expected_state_digest != snapshot.state_digest {
        return Err(SyncError::ChecksumMismatch {
            expected: snapshot.state_digest,
            actual: expected_state_digest,
        });
    }

    let actual_checksum = compute_snapshot_checksum(
        snapshot.format_version,
        snapshot.exported_at_ms,
        &snapshot.doc_id,
        &snapshot.document,
        &snapshot.state_digest,
    )?;

    if actual_checksum != snapshot.checksum_sha256 {
        return Err(SyncError::ChecksumMismatch {
            expected: snapshot.checksum_sha256,
            actual: actual_checksum,
        });
    }

    Ok(snapshot)
}

fn compute_snapshot_checksum(
    format_version: u32,
    exported_at_ms: u64,
    doc_id: &str,
    document: &SyncDocument,
    state_digest: &str,
) -> Result<String> {
    let payload = SnapshotChecksumPayload {
        format_version,
        exported_at_ms,
        doc_id,
        document,
        state_digest,
    };
    let bytes = serde_json::to_vec(&payload)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}
