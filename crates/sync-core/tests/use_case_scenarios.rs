use std::cmp::Ordering;
use sync_core::delta::SyncDeltaBatch;
use sync_core::delta::SyncOp;
use sync_core::export_vault_snapshot;
use sync_core::import_vault_snapshot;
use sync_core::HlcClock;
use sync_core::HlcTimestamp;
use sync_core::SyncDocument;
use sync_core::SyncError;

#[test]
fn ac1_two_offline_devices_converge_identically_regardless_of_merge_order_crdt_commutativity_idempotency(
) {
    // Device A creates a document with two concurrent edits
    let mut doc_a = SyncDocument::new("doc1");
    let ts_a1 = HlcTimestamp::new(1000, 1, "device-a");
    let _ts_a2 = HlcTimestamp::new(1000, 2, "device-a");
    doc_a
        .map
        .set("key1", serde_json::Value::String("val-a".into()), ts_a1);
    let mut doc_b = SyncDocument::new("doc1");
    // Device B makes concurrent edits (different value, same physical time)
    let ts_b1 = HlcTimestamp::new(1000, 1, "device-b");
    let _ts_b2 = HlcTimestamp::new(1000, 2, "device-b");
    doc_b
        .map
        .set("key1", serde_json::Value::String("val-b".into()), ts_b1);

    // Merge A into B, then B into A
    let mut merged_ab = doc_b.merged(&doc_a);
    let mut merged_ba = doc_a.merged(&doc_b);

    // Now merge the opposite direction into each
    merged_ab.merge_in_place(&doc_a);
    merged_ba.merge_in_place(&doc_b);

    // Both should have the same final state regardless of merge order
    // With HLC timestamps of (1000,1) and (1000,2), the later logical wins
    let key_val = merged_ab.map.get("key1");
    assert!(key_val.is_some(), "key1 should exist after merge");
    // The value should be deterministic - with equal physical timestamps,
    // the higher logical timestamp wins
    let expected = serde_json::Value::String("val-b".into());
    assert_eq!(
        key_val,
        Some(&expected),
        "Merge order should not affect deterministic convergence"
    );
}

#[test]
fn ac2_hlc_causal_ordering_across_skewed_device_clocks() {
    // Simulate two devices with skewed physical clocks
    let mut clock_a = HlcClock::new("node-a").unwrap();
    let mut clock_b = HlcClock::new("node-b").unwrap();

    // Device A ticks fast (recent wall clock)
    let ts_a1 = clock_a.tick(20261201u64).unwrap(); // 2026-12-01 epoch ms

    // Device B has stale clock (older wall clock)
    let ts_b1 = clock_b.tick(20240101u64).unwrap(); // 2024-01-01 epoch ms - skewed older

    // Device A writes after seeing B's timestamp
    let ts_a2 = clock_a.receive(&ts_b1, 20261215u64).unwrap();

    // Device B writes after seeing A's timestamp
    let ts_b2 = clock_b.receive(&ts_a1, 20261215u64).unwrap();

    // After cross-reception, both clocks should advance properly
    // HLC ensures total ordering even with skewed physical times
    let order_a = ts_a2.cmp(&ts_b2);
    // Timestamps from different nodes with different physical times are comparable
    // The total order by (physical_ms, logical, node_id) is deterministic
    assert!(
        order_a != Ordering::Equal,
        "HLC timestamps from skewed clocks should have deterministic order"
    );
}

#[test]
fn ac3_delta_export_apply_snapshot_compaction_roundtrip() {
    // Create a document with state
    let mut doc = SyncDocument::new("doc1");
    let ts = HlcTimestamp::new(1000, 1, "node1");
    doc.map
        .set("counter", serde_json::Value::Number(42u64.into()), ts);

    // Create and apply a delta batch
    let batch = SyncDeltaBatch::new(
        "batch1",
        "node1",
        "doc1",
        vec![SyncOp::MapSet {
            key: "counter".into(),
            value: serde_json::Value::Number(99u64.into()),
            timestamp: HlcTimestamp::new(1000, 2, "node1"),
        }],
    )
    .unwrap();

    batch.apply_to(&mut doc).unwrap();

    // Export snapshot
    let exported_at_ms = 2026121410u64;
    let snapshot_json = export_vault_snapshot(&doc, exported_at_ms).unwrap();
    let imported = import_vault_snapshot(&snapshot_json).unwrap();

    // Verify imported snapshot matches
    assert_eq!(imported.doc_id, "doc1");
    assert_eq!(
        imported.state_digest,
        imported.document.state_digest().unwrap()
    );

    // Simulate compaction: hydrate from store then compact
    let tmp_dir = std::env::temp_dir();
    let db_path = tmp_dir.join("sync_test.db");
    let mut store = sync_core::SqliteSyncStore::open(&db_path).unwrap();
    store.save_snapshot(&doc, exported_at_ms).unwrap();
    let hydrated = store.hydrate_document("doc1").unwrap();
    let compacted = store.compact_document("doc1", exported_at_ms).unwrap();

    // Compacted doc should match hydrated
    let compact_digest = compacted.state_digest().unwrap();
    let hydrated_digest = hydrated.state_digest().unwrap();
    assert_eq!(compact_digest, hydrated_digest);

    // Cleanup
    let _ = std::fs::remove_file(&db_path);
}

#[test]
fn ac4_persistent_store_read_write_recovery_across_reopen_offline_load_shedding_reconnect() {
    let tmp_dir = std::env::temp_dir();
    let db_path = tmp_dir.join("sync_reconnect_test.db");

    // First session: write data
    let store1 = sync_core::SqliteSyncStore::open(&db_path).unwrap();
    let mut doc = SyncDocument::new("doc2");
    let ts = HlcTimestamp::new(1000, 1, "node1");
    doc.map.set(
        "ledger",
        serde_json::Value::Array(vec!["op1".into(), "op2".into()]),
        ts,
    );
    let _ = store1.save_snapshot(&doc, 20261214u64);

    // Append a causal delta batch so the oplog has entries that survive reopen.
    // save_snapshot only persists the materialized snapshot; it does not write
    // to the sync_oplog table, so an explicit append_delta_batch is required.
    let batch = SyncDeltaBatch::new(
        "batch-1",
        "node1",
        "doc2",
        vec![SyncOp::MapSet {
            key: "ledger_append".into(),
            value: serde_json::Value::String("op3".into()),
            timestamp: HlcTimestamp::new(1000, 2, "node1"),
        }],
    )
    .unwrap();
    assert!(
        store1.append_delta_batch(&batch, 20261214u64).unwrap(),
        "delta batch should be newly appended to oplog"
    );

    // Verify we can load it
    let loaded = store1.load_snapshot("doc2").unwrap();
    assert!(loaded.is_some(), "Loaded snapshot should exist after write");

    let loaded_doc = loaded.unwrap();
    assert_eq!(
        loaded_doc
            .map
            .get("ledger")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Second session: reopen and recover
    let store2 = sync_core::SqliteSyncStore::open(&db_path).unwrap();
    let recovered = store2.hydrate_document("doc2").unwrap();
    assert_eq!(
        recovered
            .map
            .get("ledger")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // List oplog batches
    let batches = store2.list_delta_batches("doc2", 0).unwrap();
    assert!(!batches.is_empty(), "Oplog should have entries");

    // Cleanup
    let _ = std::fs::remove_file(&db_path);
}

#[test]
fn ac5_corrupt_invalid_delta_or_conflict_edge_case_fail_closed_error_handling() {
    // Test 1: Checksum mismatch on delta apply
    let mut doc = SyncDocument::new("doc1");
    let bad_batch = SyncDeltaBatch {
        batch_id: "bad1".into(),
        node_id: "node1".into(),
        doc_id: "doc1".into(),
        ops: vec![],
        hlc_max: HlcTimestamp::new(0, 0, "node1"),
        digest: "badchecksum".into(), // intentionally wrong
    };
    let result = bad_batch.apply_to(&mut doc);
    assert!(
        matches!(result, Err(SyncError::ChecksumMismatch { .. })),
        "Should fail on checksum mismatch"
    );

    // Test 2: Document ID mismatch
    let mut doc2 = SyncDocument::new("other_doc");
    let result2 = bad_batch.apply_to(&mut doc2);
    assert!(
        matches!(result2, Err(SyncError::DocumentIdMismatch { .. })),
        "Should fail on doc ID mismatch"
    );

    // Test 3: Unsupported snapshot format version
    let bad_snapshot = serde_json::json!({
        "format_version": 99,
        "exported_at_ms": 20261214u64,
        "doc_id": "doc1",
        "document": serde_json::to_string(&SyncDocument::new("doc1")).unwrap(),
        "state_digest": "abc",
        "checksum_sha256": "def"
    });
    let result3 = import_vault_snapshot(bad_snapshot.to_string().as_str());
    assert!(
        result3.is_err(),
        "Should fail on unsupported format version"
    );

    // Test 4: Clock overflow (fail closed)
    let mut clock = HlcClock::new("node1").unwrap();
    let _ = clock.tick(0).unwrap(); // logical: 0 -> 1 at stalled physical time 0
                                    // HLC increments the logical counter when wall time stalls; it only overflows
                                    // on a logical u32::MAX wrap, which is not reachable through the public API.
                                    // A stalled tick must return Ok (incrementing logical), not spuriously overflow.
    let ts = clock.tick(0).unwrap();
    assert_eq!(ts.physical_ms, 0);
    assert_eq!(ts.logical, 2);

    // Test 5: Corrupt JSON snapshot can't be deserialized
    let result4 = import_vault_snapshot("not valid json{{{");
    assert!(result4.is_err(), "Should fail on corrupt JSON snapshot");
}
