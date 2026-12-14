use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::{Result, SyncError};

/// Hybrid Logical Clock timestamp with deterministic total ordering.
///
/// Ordering is lexicographical by `(physical_ms, logical, node_id)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HlcTimestamp {
    pub physical_ms: u64,
    pub logical: u32,
    pub node_id: String,
}

impl HlcTimestamp {
    /// Creates a new HLC timestamp.
    pub fn new(physical_ms: u64, logical: u32, node_id: impl Into<String>) -> Self {
        Self {
            physical_ms,
            logical,
            node_id: node_id.into(),
        }
    }

    /// Formats the timestamp as a canonical dot tag (`node_id:physical_ms:logical`).
    pub fn to_dot_tag(&self) -> String {
        format!("{}:{}:{}", self.node_id, self.physical_ms, self.logical)
    }
}

impl Ord for HlcTimestamp {
    fn cmp(&self, other: &Self) -> Ordering {
        self.physical_ms
            .cmp(&other.physical_ms)
            .then_with(|| self.logical.cmp(&other.logical))
            .then_with(|| self.node_id.cmp(&other.node_id))
    }
}

impl PartialOrd for HlcTimestamp {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Monotonic Hybrid Logical Clock generator for a single replica node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlcClock {
    node_id: String,
    last_physical_ms: u64,
    last_logical: u32,
}

impl HlcClock {
    /// Creates a new HLC clock for `node_id`.
    pub fn new(node_id: impl Into<String>) -> Result<Self> {
        let node_id = node_id.into();
        if node_id.trim().is_empty() {
            return Err(SyncError::InvalidArgument(
                "node_id must not be empty".to_string(),
            ));
        }
        Ok(Self {
            node_id,
            last_physical_ms: 0,
            last_logical: 0,
        })
    }

    /// Returns the node identifier for this clock.
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// Returns the most recently observed or generated timestamp.
    pub fn current(&self) -> HlcTimestamp {
        HlcTimestamp::new(
            self.last_physical_ms,
            self.last_logical,
            self.node_id.clone(),
        )
    }

    /// Advances the local clock for a local write event using wall time `now_ms`.
    pub fn tick(&mut self, now_ms: u64) -> Result<HlcTimestamp> {
        if now_ms > self.last_physical_ms {
            self.last_physical_ms = now_ms;
            self.last_logical = 0;
        } else {
            self.last_logical = self
                .last_logical
                .checked_add(1)
                .ok_or(SyncError::ClockOverflow)?;
        }
        Ok(self.current())
    }

    /// Merges a remote timestamp into the local clock using wall time `now_ms`.
    pub fn receive(&mut self, remote: &HlcTimestamp, now_ms: u64) -> Result<HlcTimestamp> {
        let max_phys = now_ms.max(self.last_physical_ms).max(remote.physical_ms);

        let next_logical = if max_phys == self.last_physical_ms && max_phys == remote.physical_ms {
            self.last_logical
                .max(remote.logical)
                .checked_add(1)
                .ok_or(SyncError::ClockOverflow)?
        } else if max_phys == self.last_physical_ms {
            self.last_logical
                .checked_add(1)
                .ok_or(SyncError::ClockOverflow)?
        } else if max_phys == remote.physical_ms {
            remote
                .logical
                .checked_add(1)
                .ok_or(SyncError::ClockOverflow)?
        } else {
            0
        };

        self.last_physical_ms = max_phys;
        self.last_logical = next_logical;
        Ok(self.current())
    }
}
