use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::crdt::SyncDocument;
use crate::hlc::HlcTimestamp;
use crate::{Result, SyncError};

/// Individual causal CRDT mutation operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncOp {
    MapSet {
        key: String,
        value: Value,
        timestamp: HlcTimestamp,
    },
    MapDelete {
        key: String,
        timestamp: HlcTimestamp,
    },
    SetAdd {
        set_name: String,
        element: String,
        dot_tag: String,
        timestamp: HlcTimestamp,
    },
    SetRemove {
        set_name: String,
        element: String,
        removed_tags: BTreeSet<String>,
        timestamp: HlcTimestamp,
    },
}

impl SyncOp {
    /// Returns the HLC timestamp associated with this operation.
    pub fn timestamp(&self) -> &HlcTimestamp {
        match self {
            Self::MapSet { timestamp, .. }
            | Self::MapDelete { timestamp, .. }
            | Self::SetAdd { timestamp, .. }
            | Self::SetRemove { timestamp, .. } => timestamp,
        }
    }
}

/// Causal batch of CRDT delta operations with SHA-256 integrity digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDeltaBatch {
    pub batch_id: String,
    pub node_id: String,
    pub doc_id: String,
    pub ops: Vec<SyncOp>,
    pub hlc_max: HlcTimestamp,
    pub digest: String,
}

#[derive(Serialize)]
struct DeltaDigestPayload<'a> {
    batch_id: &'a str,
    node_id: &'a str,
    doc_id: &'a str,
    ops: &'a [SyncOp],
    hlc_max: &'a HlcTimestamp,
}

impl SyncDeltaBatch {
    /// Constructs a new `SyncDeltaBatch` and computes its SHA-256 digest.
    pub fn new(
        batch_id: impl Into<String>,
        node_id: impl Into<String>,
        doc_id: impl Into<String>,
        ops: Vec<SyncOp>,
    ) -> Result<Self> {
        let batch_id = batch_id.into();
        let node_id = node_id.into();
        let doc_id = doc_id.into();

        let hlc_max = ops
            .iter()
            .map(SyncOp::timestamp)
            .max()
            .cloned()
            .unwrap_or_else(|| HlcTimestamp::new(0, 0, node_id.clone()));

        let digest = compute_batch_digest(&batch_id, &node_id, &doc_id, &ops, &hlc_max)?;

        Ok(Self {
            batch_id,
            node_id,
            doc_id,
            ops,
            hlc_max,
            digest,
        })
    }

    /// Verifies that the stored SHA-256 digest matches the batch contents.
    pub fn verify_digest(&self) -> Result<()> {
        let actual = compute_batch_digest(
            &self.batch_id,
            &self.node_id,
            &self.doc_id,
            &self.ops,
            &self.hlc_max,
        )?;
        if actual != self.digest {
            return Err(SyncError::ChecksumMismatch {
                expected: self.digest.clone(),
                actual,
            });
        }
        Ok(())
    }

    /// Applies this delta batch to `doc` after verifying document id and digest.
    ///
    /// Applying the same batch multiple times is strictly idempotent.
    pub fn apply_to(&self, doc: &mut SyncDocument) -> Result<()> {
        if self.doc_id != doc.doc_id {
            return Err(SyncError::DocumentIdMismatch {
                expected: doc.doc_id.clone(),
                actual: self.doc_id.clone(),
            });
        }
        self.verify_digest()?;

        for op in &self.ops {
            match op {
                SyncOp::MapSet {
                    key,
                    value,
                    timestamp,
                } => {
                    doc.map.set(key.clone(), value.clone(), timestamp.clone());
                }
                SyncOp::MapDelete { key, timestamp } => {
                    doc.map.delete(key.clone(), timestamp.clone());
                }
                SyncOp::SetAdd {
                    set_name,
                    element,
                    dot_tag,
                    ..
                } => {
                    doc.set_mut(set_name.clone())
                        .add(element.clone(), dot_tag.clone());
                }
                SyncOp::SetRemove {
                    set_name,
                    removed_tags,
                    ..
                } => {
                    doc.set_mut(set_name.clone())
                        .apply_removed_tags(removed_tags.iter().cloned());
                }
            }
        }
        Ok(())
    }
}

fn compute_batch_digest(
    batch_id: &str,
    node_id: &str,
    doc_id: &str,
    ops: &[SyncOp],
    hlc_max: &HlcTimestamp,
) -> Result<String> {
    let payload = DeltaDigestPayload {
        batch_id,
        node_id,
        doc_id,
        ops,
        hlc_max,
    };
    let bytes = serde_json::to_vec(&payload)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}
