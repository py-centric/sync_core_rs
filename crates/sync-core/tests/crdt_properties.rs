use proptest::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use sync_core::{
    export_vault_snapshot, import_vault_snapshot, HlcClock, HlcTimestamp, LwwMap, LwwRegister,
    OrSet, SqliteSyncStore, SyncDeltaBatch, SyncDocument, SyncError, SyncOp,
};

fn arb_node_id() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("node-a".to_string()),
        Just("node-b".to_string()),
        Just("node-c".to_string()),
        Just("field-01".to_string()),
    ]
}

fn arb_hlc() -> impl Strategy<Value = HlcTimestamp> {
    (0u64..10_000, 0u32..32, arb_node_id())
        .prop_map(|(physical_ms, logical, node_id)| HlcTimestamp::new(physical_ms, logical, node_id))
}

fn arb_json_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i64>().prop_map(|n| json!(n)),
        "[a-z0-9_-]{0,12}".prop_map(|s| json!(s)),
        any::<bool>().prop_map(|b| json!(b)),
    ]
}

fn arb_lww_register() -> impl Strategy<Value = LwwRegister<Value>> {
    (arb_json_value(), arb_hlc()).prop_map(|(v, ts)| LwwRegister::new(v, ts))
}

fn arb_lww_map() -> impl Strategy<Value = LwwMap> {
    prop::collection::vec(
        (
            prop_oneof![
                Just("k1".to_string()),
                Just("k2".to_string()),
                Just("k3".to_string()),
                Just("k4".to_string()),
            ],
            prop::option::of(arb_json_value()),
            arb_hlc(),
        ),
        0..10,
    )
    .prop_map(|ops| {
        let mut map = LwwMap::new();
        for (k, v, ts) in ops {
            match v {
                Some(val) => map.set(k, val, ts),
                None => map.delete(k, ts),
            }
        }
        map
    })
}

fn arb_or_set() -> impl Strategy<Value = OrSet> {
    prop::collection::vec(
        (
            prop_oneof![
                Just("alpha".to_string()),
                Just("beta".to_string()),
                Just("gamma".to_string()),
            ],
            arb_hlc(),
            any::<bool>(),
        ),
        0..12,
    )
    .prop_map(|ops| {
        let mut set = OrSet::new();
        for (elem, ts, do_remove) in ops {
            set.add(elem.clone(), ts.to_dot_tag());
            if do_remove {
                let _ = set.remove(&elem);
            }
        }
        set
    })
}

fn arb_sync_doc() -> impl Strategy<Value = SyncDocument> {
    (arb_lww_map(), arb_or_set(), arb_or_set()).prop_map(|(map, tags, members)| {
        let mut doc = SyncDocument::new("doc-prop");
        doc.map = map;
        doc.sets.insert("tags".to_string(), tags);
        doc.sets.insert("members".to_string(), members);
        doc
    })
}

proptest! {
    #[test]
    fn lww_register_is_commutative_associative_idempotent(
        a in arb_lww_register(),
        b in arb_lww_register(),
        c in arb_lww_register(),
    ) {
        prop_assert_eq!(a.merged(&b), b.merged(&a));
        prop_assert_eq!(a.merged(&b).merged(&c), a.merged(&b.merged(&c)));
        prop_assert_eq!(a.merged(&a), a);
    }

    #[test]
    fn lww_map_is_commutative_associative_idempotent(
        a in arb_lww_map(),
        b in arb_lww_map(),
        c in arb_lww_map(),
    ) {
        prop_assert_eq!(a.merged(&b), b.merged(&a));
        prop_assert_eq!(a.merged(&b).merged(&c), a.merged(&b.merged(&c)));
        prop_assert_eq!(a.merged(&a), a);
    }

    #[test]
    fn or_set_is_commutative_associative_idempotent(
        a in arb_or_set(),
        b in arb_or_set(),
        c in arb_or_set(),
    ) {
        prop_assert_eq!(a.merged(&b), b.merged(&a));
        prop_assert_eq!(a.merged(&b).merged(&c), a.merged(&b.merged(&c)));
        prop_assert_eq!(a.merged(&a), a);
    }

    #[test]
    fn sync_document_is_commutative_associative_idempotent_with_matching_digest(
        a in arb_sync_doc(),
        b in arb_sync_doc(),
        c in arb_sync_doc(),
    ) {
        let ab = a.merged(&b);
        let ba = b.merged(&a);
        prop_assert_eq!(&ab, &ba);
        prop_assert_eq!(ab.state_digest().unwrap(), ba.state_digest().unwrap());

        let ab_c = ab.merged(&c);
        let a_bc = a.merged(&b.merged(&c));
        prop_assert_eq!(&ab_c, &a_bc);
        prop_assert_eq!(ab_c.state_digest().unwrap(), a_bc.state_digest().unwrap());

        prop_assert_eq!(a.merged(&a), a);
    }
}

#[test]
fn hlc_clock_monotonic_and_total_order() {
    let mut clock_a = HlcClock::new("node-a").unwrap();
    let mut clock_b = HlcClock::new("node-b").unwrap();

    let t1 = clock_a.tick(1_000).unwrap();
    let t2 = clock_a.tick(900).unwrap(); // wall clock skew backwards
    assert!(t2 > t1);
    assert_eq!(t2.physical_ms, 1_000);
    assert_eq!(t2.logical, 1);

    let t3 = clock_b.receive(&t2, 950).unwrap();
    assert!(t3 > t2);
    assert_eq!(t3.physical_ms, 1_000);
    assert_eq!(t3.logical, 2);
}

#[test]
fn or_set_add_wins_over_concurrent_remove() {
    let mut replica_a = OrSet::new();
    let mut replica_b = OrSet::new();

    replica_a.add("item-1", "a:100:0");
    replica_b.merge_in_place(&replica_a);

    // Concurrent remove on A and re-add on B
    let _ = replica_a.remove("item-1");
    replica_b.add("item-1", "b:101:0");

    let merged_ab = replica_a.merged(&replica_b);
    let merged_ba = replica_b.merged(&replica_a);
    assert_eq!(merged_ab, merged_ba);
    assert!(merged_ab.contains("item-1"));
}

#[test]
fn delta_batch_apply_is_idempotent_and_detects_tampering() {
    let mut clock = HlcClock::new("edge-1").unwrap();
    let ts1 = clock.tick(1_700_000_000_000).unwrap();
    let ts2 = clock.tick(1_700_000_000_001).unwrap();

    let batch = SyncDeltaBatch::new(
        "batch-001",
        "edge-1",
        "vault-1",
        vec![
            SyncOp::MapSet {
                key: "title".into(),
                value: json!("Offline Field Report"),
                timestamp: ts1,
            },
            SyncOp::SetAdd {
                set_name: "labels".into(),
                element: "load-shedding-safe".into(),
                dot_tag: ts2.to_dot_tag(),
                timestamp: ts2.clone(),
            },
        ],
    )
    .unwrap();

    let mut doc = SyncDocument::new("vault-1");
    batch.apply_to(&mut doc).unwrap();
    let digest_once = doc.state_digest().unwrap();

    // Replay same batch -> idempotent
    batch.apply_to(&mut doc).unwrap();
    let digest_twice = doc.state_digest().unwrap();
    assert_eq!(digest_once, digest_twice);
    assert_eq!(doc.map.get("title"), Some(&json!("Offline Field Report")));
    assert!(doc.sets.get("labels").unwrap().contains("load-shedding-safe"));

    // Tampered batch rejected
    let mut tampered = batch.clone();
    tampered.ops.push(SyncOp::SetRemove {
        set_name: "labels".into(),
        element: "load-shedding-safe".into(),
        removed_tags: BTreeSet::from([ts2.to_dot_tag()]),
        timestamp: ts2,
    });
    let err = tampered.apply_to(&mut doc).unwrap_err();
    assert!(matches!(err, SyncError::ChecksumMismatch { .. }));
}

#[test]
fn vault_snapshot_export_import_and_tamper_detection() {
    let mut clock = HlcClock::new("vault-node").unwrap();
    let ts = clock.tick(1_700_000_000_500).unwrap();

    let mut doc = SyncDocument::new("local-vault");
    doc.map.set("owner", json!("zero-network"), ts.clone());
    doc.set_mut("tags").add("opfs", ts.to_dot_tag());

    let exported = export_vault_snapshot(&doc, 1_700_000_000_999).unwrap();
    let imported = import_vault_snapshot(&exported).unwrap();
    assert_eq!(imported.document, doc);
    assert_eq!(imported.state_digest, doc.state_digest().unwrap());

    // Tamper payload -> must fail checksum
    let tampered = exported.replace("zero-network", "tampered-net");
    let err = import_vault_snapshot(&tampered).unwrap_err();
    assert!(matches!(err, SyncError::ChecksumMismatch { .. }));
}

#[test]
fn sqlite_wal_store_persists_hydrates_and_compacts() {
    let tmp_dir = std::env::temp_dir();
    let db_path = tmp_dir.join(format!("sync_core_test_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);

    let mut store = SqliteSyncStore::open(&db_path).unwrap();
    assert_eq!(store.journal_mode().unwrap().to_lowercase(), "wal");

    let mut clock = HlcClock::new("field-node").unwrap();
    let ts1 = clock.tick(10_000).unwrap();
    let ts2 = clock.tick(10_005).unwrap();

    let mut doc = SyncDocument::new("survey-42");
    doc.map.set("status", json!("draft"), ts1);
    store.save_snapshot(&doc, 10_001).unwrap();

    let batch = SyncDeltaBatch::new(
        "b-1",
        "field-node",
        "survey-42",
        vec![SyncOp::MapSet {
            key: "status".into(),
            value: json!("submitted"),
            timestamp: ts2,
        }],
    )
    .unwrap();

    assert!(store.append_delta_batch(&batch, 10_006).unwrap());
    // Duplicate batch_id is idempotent
    assert!(!store.append_delta_batch(&batch, 10_007).unwrap());

    let hydrated = store.hydrate_document("survey-42").unwrap();
    assert_eq!(hydrated.map.get("status"), Some(&json!("submitted")));

    let compacted = store.compact_document("survey-42", 10_010).unwrap();
    assert_eq!(compacted, hydrated);
    assert!(store.list_delta_batches("survey-42", 0).unwrap().is_empty());

    drop(store);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
}
