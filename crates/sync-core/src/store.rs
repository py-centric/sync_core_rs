use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::crdt::SyncDocument;
use crate::delta::SyncDeltaBatch;
use crate::{Result, SyncError};

/// Stored oplog entry retrieved from SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OplogRecord {
    pub seq: i64,
    pub batch: SyncDeltaBatch,
    pub created_at_ms: u64,
}

/// Offline-first SQLite WAL snapshot and causal oplog store.
pub struct SqliteSyncStore {
    conn: Connection,
}

impl SqliteSyncStore {
    /// Opens or creates a SQLite database at `path` in WAL mode.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.init_schema(true)?;
        Ok(store)
    }

    /// Opens an in-memory SQLite database for testing or ephemeral sessions.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.init_schema(false)?;
        Ok(store)
    }

    fn init_schema(&self, enable_wal: bool) -> Result<()> {
        if enable_wal {
            self.conn.pragma_update(None, "journal_mode", "WAL")?;
            self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        self.conn.pragma_update(None, "foreign_keys", "ON")?;

        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_snapshots (
                doc_id TEXT PRIMARY KEY NOT NULL,
                payload_json TEXT NOT NULL,
                state_digest TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sync_oplog (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                batch_id TEXT UNIQUE NOT NULL,
                doc_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                digest TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_sync_oplog_doc_seq
                ON sync_oplog (doc_id, seq);",
        )?;
        Ok(())
    }

    /// Returns the active SQLite journal mode (e.g. `"wal"` for file-backed stores).
    pub fn journal_mode(&self) -> Result<String> {
        let mode: String = self
            .conn
            .pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        Ok(mode)
    }

    /// Saves or replaces the materialized snapshot for `doc`.
    pub fn save_snapshot(&self, doc: &SyncDocument, updated_at_ms: u64) -> Result<String> {
        let payload_json = serde_json::to_string(doc)?;
        let state_digest = doc.state_digest()?;
        let updated_i64 = i64::try_from(updated_at_ms)
            .map_err(|_| SyncError::InvalidArgument("updated_at_ms out of i64 range".into()))?;

        self.conn.execute(
            "INSERT INTO sync_snapshots (doc_id, payload_json, state_digest, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(doc_id) DO UPDATE SET
                payload_json = excluded.payload_json,
                state_digest = excluded.state_digest,
                updated_at_ms = excluded.updated_at_ms",
            params![doc.doc_id, payload_json, state_digest, updated_i64],
        )?;
        Ok(state_digest)
    }

    /// Loads the latest materialized snapshot for `doc_id`, verifying its SHA-256 digest.
    pub fn load_snapshot(&self, doc_id: &str) -> Result<Option<SyncDocument>> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT payload_json, state_digest FROM sync_snapshots WHERE doc_id = ?1",
                params![doc_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        match row {
            None => Ok(None),
            Some((payload_json, stored_digest)) => {
                let doc: SyncDocument = serde_json::from_str(&payload_json)?;
                let actual_digest = doc.state_digest()?;
                if actual_digest != stored_digest {
                    return Err(SyncError::ChecksumMismatch {
                        expected: stored_digest,
                        actual: actual_digest,
                    });
                }
                Ok(Some(doc))
            }
        }
    }

    /// Appends a verified `SyncDeltaBatch` to the oplog.
    ///
    /// Duplicate `batch_id` inserts are ignored idempotently; returns `true` if
    /// the batch was newly inserted, or `false` if already present.
    pub fn append_delta_batch(&self, batch: &SyncDeltaBatch, created_at_ms: u64) -> Result<bool> {
        batch.verify_digest()?;
        let payload_json = serde_json::to_string(batch)?;
        let created_i64 = i64::try_from(created_at_ms)
            .map_err(|_| SyncError::InvalidArgument("created_at_ms out of i64 range".into()))?;

        let rows = self.conn.execute(
            "INSERT OR IGNORE INTO sync_oplog
                (batch_id, doc_id, node_id, payload_json, digest, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                batch.batch_id,
                batch.doc_id,
                batch.node_id,
                payload_json,
                batch.digest,
                created_i64
            ],
        )?;
        Ok(rows > 0)
    }

    /// Lists delta batches for `doc_id` with `seq > after_seq`, ordered by `seq ASC`.
    pub fn list_delta_batches(&self, doc_id: &str, after_seq: i64) -> Result<Vec<OplogRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, payload_json, digest, created_at_ms
             FROM sync_oplog
             WHERE doc_id = ?1 AND seq > ?2
             ORDER BY seq ASC",
        )?;

        let rows = stmt.query_map(params![doc_id, after_seq], |r| {
            let seq: i64 = r.get(0)?;
            let payload_json: String = r.get(1)?;
            let stored_digest: String = r.get(2)?;
            let created_i64: i64 = r.get(3)?;
            Ok((seq, payload_json, stored_digest, created_i64))
        })?;

        let mut records = Vec::new();
        for row in rows {
            let (seq, payload_json, stored_digest, created_i64) = row?;
            let batch: SyncDeltaBatch = serde_json::from_str(&payload_json)?;
            batch.verify_digest()?;
            if batch.digest != stored_digest {
                return Err(SyncError::ChecksumMismatch {
                    expected: stored_digest,
                    actual: batch.digest,
                });
            }
            let created_at_ms = u64::try_from(created_i64)
                .map_err(|_| SyncError::InvalidArgument("negative created_at_ms".into()))?;
            records.push(OplogRecord {
                seq,
                batch,
                created_at_ms,
            });
        }
        Ok(records)
    }

    /// Reconstructs a `SyncDocument` from its latest snapshot plus all queued oplog batches.
    pub fn hydrate_document(&self, doc_id: &str) -> Result<SyncDocument> {
        let mut doc = self
            .load_snapshot(doc_id)?
            .unwrap_or_else(|| SyncDocument::new(doc_id));

        for record in self.list_delta_batches(doc_id, 0)? {
            record.batch.apply_to(&mut doc)?;
        }
        Ok(doc)
    }

    /// Compacts a document by saving its hydrated snapshot and pruning applied oplog entries.
    pub fn compact_document(&mut self, doc_id: &str, compacted_at_ms: u64) -> Result<SyncDocument> {
        let doc = self.hydrate_document(doc_id)?;
        let payload_json = serde_json::to_string(&doc)?;
        let state_digest = doc.state_digest()?;
        let updated_i64 = i64::try_from(compacted_at_ms)
            .map_err(|_| SyncError::InvalidArgument("compacted_at_ms out of i64 range".into()))?;

        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO sync_snapshots (doc_id, payload_json, state_digest, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(doc_id) DO UPDATE SET
                payload_json = excluded.payload_json,
                state_digest = excluded.state_digest,
                updated_at_ms = excluded.updated_at_ms",
            params![doc.doc_id, payload_json, state_digest, updated_i64],
        )?;
        tx.execute("DELETE FROM sync_oplog WHERE doc_id = ?1", params![doc_id])?;
        tx.commit()?;

        Ok(doc)
    }
}
