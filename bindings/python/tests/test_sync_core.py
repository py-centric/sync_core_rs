"""Tests for the Python ctypes bindings to libsync_core_ffi."""

from __future__ import annotations

from pathlib import Path

import pytest

from sync_core_rs import SyncCoreError, SyncEngine


def test_crdt_convergence_and_vault_snapshot() -> None:
    with (
        SyncEngine("py-node-a", "doc-py") as eng_a,
        SyncEngine("py-node-b", "doc-py") as eng_b,
    ):
        assert eng_a.version() == "0.1.0"

        eng_a.map_set("field", "value-a", 1_000)
        eng_b.map_set("field", "value-b", 1_005)
        eng_a.set_add("members", "alice", 1_010)
        eng_b.set_add("members", "bob", 1_012)

        snap_a = eng_a.export_vault_snapshot(1_020)
        eng_b.import_vault_snapshot(snap_a)
        eng_a.merge_state(eng_b.export_state())

        assert eng_a.state_digest() == eng_b.state_digest()
        state = eng_a.export_state()
        assert state["map"]["entries"]["field"]["value"] == "value-b"

        # Tampered snapshot must be rejected
        tampered = snap_a.replace("value-a", "corrupted")
        with pytest.raises(SyncCoreError, match="checksum mismatch"):
            eng_b.import_vault_snapshot(tampered)


def test_sqlite_wal_persistence_across_reopen(tmp_path: Path) -> None:
    db_file = tmp_path / "offline_sync.db"

    with SyncEngine("py-sqlite", "vault-db", db_path=db_file) as eng1:
        eng1.map_set("counter", 42, 2_000)
        eng1.set_add("flags", "resilient", 2_001)
        digest_before = eng1.state_digest()
        eng1.persist(2_002)

    with SyncEngine("py-sqlite", "vault-db", db_path=db_file) as eng2:
        assert eng2.state_digest() == digest_before
        state = eng2.export_state()
        assert state["map"]["entries"]["counter"]["value"] == 42
