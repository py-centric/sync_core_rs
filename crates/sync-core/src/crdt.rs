use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::hlc::HlcTimestamp;
use crate::Result;

/// Deterministic Last-Write-Wins Register.
///
/// Concurrent writes are resolved by `HlcTimestamp` total order. If two replicas
/// ever produce identical timestamps with distinct payloads, a deterministic
/// canonical JSON tie-breaker ensures strict commutativity, associativity, and
/// idempotency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwRegister<T> {
    pub value: T,
    pub timestamp: HlcTimestamp,
}

impl<T: Clone + Serialize + PartialEq> LwwRegister<T> {
    /// Creates a new register holding `value` at `timestamp`.
    pub fn new(value: T, timestamp: HlcTimestamp) -> Self {
        Self { value, timestamp }
    }

    /// Updates the register if `candidate` wins the deterministic ordering.
    pub fn merge_in_place(&mut self, other: &Self) {
        if Self::should_replace(self, other) {
            self.value = other.value.clone();
            self.timestamp = other.timestamp.clone();
        }
    }

    /// Returns a new merged register without mutating either input.
    pub fn merged(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.merge_in_place(other);
        out
    }

    fn should_replace(current: &Self, candidate: &Self) -> bool {
        match candidate.timestamp.cmp(&current.timestamp) {
            Ordering::Greater => true,
            Ordering::Less => false,
            Ordering::Equal => {
                if candidate.value == current.value {
                    return false;
                }
                let cur_json = serde_json::to_string(&current.value).unwrap_or_default();
                let cand_json = serde_json::to_string(&candidate.value).unwrap_or_default();
                cand_json > cur_json
            }
        }
    }
}

/// Deterministic Last-Write-Wins Map with causal tombstones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwMap {
    entries: BTreeMap<String, LwwRegister<Option<Value>>>,
}

impl LwwMap {
    /// Creates an empty `LwwMap`.
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Sets `key` to `value` at `timestamp`.
    pub fn set(&mut self, key: impl Into<String>, value: Value, timestamp: HlcTimestamp) {
        let key = key.into();
        let incoming = LwwRegister::new(Some(value), timestamp);
        match self.entries.get_mut(&key) {
            Some(existing) => existing.merge_in_place(&incoming),
            None => {
                self.entries.insert(key, incoming);
            }
        }
    }

    /// Tombstones `key` at `timestamp`.
    pub fn delete(&mut self, key: impl Into<String>, timestamp: HlcTimestamp) {
        let key = key.into();
        let incoming = LwwRegister::new(None, timestamp);
        match self.entries.get_mut(&key) {
            Some(existing) => existing.merge_in_place(&incoming),
            None => {
                self.entries.insert(key, incoming);
            }
        }
    }

    /// Returns the active value for `key`, or `None` if absent or tombstoned.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(key).and_then(|reg| reg.value.as_ref())
    }

    /// Returns all active (non-tombstoned) key/value pairs in sorted key order.
    pub fn active_entries(&self) -> BTreeMap<String, Value> {
        self.entries
            .iter()
            .filter_map(|(k, reg)| reg.value.as_ref().map(|v| (k.clone(), v.clone())))
            .collect()
    }

    /// Returns the raw register map including tombstones.
    pub fn raw_entries(&self) -> &BTreeMap<String, LwwRegister<Option<Value>>> {
        &self.entries
    }

    /// Merges another `LwwMap` into `self`.
    pub fn merge_in_place(&mut self, other: &Self) {
        for (k, other_reg) in &other.entries {
            match self.entries.get_mut(k) {
                Some(existing) => existing.merge_in_place(other_reg),
                None => {
                    self.entries.insert(k.clone(), other_reg.clone());
                }
            }
        }
    }

    /// Returns a merged copy of `self` and `other`.
    pub fn merged(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.merge_in_place(other);
        out
    }
}

/// Deterministic Observed-Remove Set (OR-Set) using unique dot tags.
///
/// Add wins over concurrent remove: removing an element tombstones only the
/// dot tags currently observed for that element.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrSet {
    adds: BTreeMap<String, BTreeSet<String>>,
    removes: BTreeSet<String>,
}

impl OrSet {
    /// Creates an empty `OrSet`.
    pub fn new() -> Self {
        Self {
            adds: BTreeMap::new(),
            removes: BTreeSet::new(),
        }
    }

    /// Adds `element` with a unique `dot_tag` (for example `HlcTimestamp::to_dot_tag()`).
    pub fn add(&mut self, element: impl Into<String>, dot_tag: impl Into<String>) {
        self.adds
            .entry(element.into())
            .or_default()
            .insert(dot_tag.into());
    }

    /// Removes `element` by tombstoning all currently observed dot tags for it.
    /// Returns the set of tags tombstoned by this remove operation.
    pub fn remove(&mut self, element: &str) -> BTreeSet<String> {
        let mut removed_tags = BTreeSet::new();
        if let Some(tags) = self.adds.get(element) {
            for tag in tags {
                if self.removes.insert(tag.clone()) {
                    removed_tags.insert(tag.clone());
                }
            }
        }
        removed_tags
    }

    /// Applies an explicit set of removed dot tags (used during delta replay).
    pub fn apply_removed_tags(&mut self, tags: impl IntoIterator<Item = String>) {
        for tag in tags {
            self.removes.insert(tag);
        }
    }

    /// Returns `true` if `element` has at least one non-tombstoned dot tag.
    pub fn contains(&self, element: &str) -> bool {
        self.adds
            .get(element)
            .is_some_and(|tags| tags.iter().any(|tag| !self.removes.contains(tag)))
    }

    /// Returns all active elements in sorted order.
    pub fn elements(&self) -> Vec<String> {
        self.adds
            .iter()
            .filter_map(|(elem, tags)| {
                if tags.iter().any(|tag| !self.removes.contains(tag)) {
                    Some(elem.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Merges another `OrSet` into `self`.
    pub fn merge_in_place(&mut self, other: &Self) {
        for (elem, other_tags) in &other.adds {
            let entry = self.adds.entry(elem.clone()).or_default();
            for tag in other_tags {
                entry.insert(tag.clone());
            }
        }
        for tag in &other.removes {
            self.removes.insert(tag.clone());
        }
    }

    /// Returns a merged copy of `self` and `other`.
    pub fn merged(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.merge_in_place(other);
        out
    }
}

/// Composite CRDT document combining a `LwwMap` and named `OrSet` collections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncDocument {
    pub doc_id: String,
    pub map: LwwMap,
    pub sets: BTreeMap<String, OrSet>,
}

impl SyncDocument {
    /// Creates a new empty document for `doc_id`.
    pub fn new(doc_id: impl Into<String>) -> Self {
        Self {
            doc_id: doc_id.into(),
            map: LwwMap::new(),
            sets: BTreeMap::new(),
        }
    }

    /// Returns a mutable reference to a named `OrSet`, creating it if missing.
    pub fn set_mut(&mut self, set_name: impl Into<String>) -> &mut OrSet {
        self.sets.entry(set_name.into()).or_default()
    }

    /// Merges another `SyncDocument` into `self`.
    pub fn merge_in_place(&mut self, other: &Self) {
        self.map.merge_in_place(&other.map);
        for (name, other_set) in &other.sets {
            self.sets
                .entry(name.clone())
                .or_default()
                .merge_in_place(other_set);
        }
    }

    /// Returns a merged copy of `self` and `other`.
    pub fn merged(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.merge_in_place(other);
        out
    }

    /// Computes a deterministic SHA-256 hex digest of the canonical document state.
    pub fn state_digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(self)?;
        let digest = Sha256::digest(&bytes);
        Ok(hex::encode(digest))
    }
}
