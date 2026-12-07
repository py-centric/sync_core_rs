"""ctypes bridge to the Rust C-ABI shared library (libsync_core_ffi)."""

from __future__ import annotations

import ctypes
import json
import os
import sys
from pathlib import Path
from typing import Any


class SyncCoreError(RuntimeError):
    """Raised when a sync-core FFI operation fails."""


def _default_lib_filename() -> str:
    if sys.platform == "darwin":
        return "libsync_core_ffi.dylib"
    if sys.platform == "win32":
        return "sync_core_ffi.dll"
    return "libsync_core_ffi.so"


def find_library(explicit_path: str | Path | None = None) -> Path:
    """Locates libsync_core_ffi on disk."""
    if explicit_path is not None:
        p = Path(explicit_path)
        if p.is_file():
            return p
        raise SyncCoreError(f"library not found at {p}")

    env_path = os.environ.get("SYNC_CORE_LIB_PATH")
    if env_path:
        p = Path(env_path)
        if p.is_file():
            return p

    filename = _default_lib_filename()
    here = Path(__file__).resolve()
    repo_root = here.parents[4]
    candidates = [
        here.parent / filename,
        repo_root / "target" / "release" / filename,
        repo_root / "target" / "debug" / filename,
    ]
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise SyncCoreError(
        f"could not locate {filename}; build with `cargo build --release -p sync-core-ffi` "
        "or set SYNC_CORE_LIB_PATH"
    )


def _load_cdll(lib_path: Path) -> ctypes.CDLL:
    lib = ctypes.CDLL(str(lib_path))

    lib.sync_core_version.argtypes = []
    lib.sync_core_version.restype = ctypes.c_char_p

    lib.sync_engine_new.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
    lib.sync_engine_new.restype = ctypes.c_void_p

    lib.sync_engine_open_sqlite.argtypes = [
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
    ]
    lib.sync_engine_open_sqlite.restype = ctypes.c_void_p

    lib.sync_engine_free.argtypes = [ctypes.c_void_p]
    lib.sync_engine_free.restype = None

    lib.sync_string_free.argtypes = [ctypes.c_void_p]
    lib.sync_string_free.restype = None

    lib.sync_engine_map_set.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_uint64,
    ]
    lib.sync_engine_map_set.restype = ctypes.c_void_p

    lib.sync_engine_map_delete.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_uint64,
    ]
    lib.sync_engine_map_delete.restype = ctypes.c_void_p

    lib.sync_engine_set_add.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
        ctypes.c_uint64,
    ]
    lib.sync_engine_set_add.restype = ctypes.c_void_p

    lib.sync_engine_set_remove.argtypes = [
        ctypes.c_void_p,
        ctypes.c_char_p,
        ctypes.c_char_p,
    ]
    lib.sync_engine_set_remove.restype = ctypes.c_void_p

    lib.sync_engine_export_state_json.argtypes = [ctypes.c_void_p]
    lib.sync_engine_export_state_json.restype = ctypes.c_void_p

    lib.sync_engine_merge_state_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    lib.sync_engine_merge_state_json.restype = ctypes.c_void_p

    lib.sync_engine_apply_delta_json.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    lib.sync_engine_apply_delta_json.restype = ctypes.c_void_p

    lib.sync_engine_export_vault_snapshot.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
    lib.sync_engine_export_vault_snapshot.restype = ctypes.c_void_p

    lib.sync_engine_import_vault_snapshot.argtypes = [ctypes.c_void_p, ctypes.c_char_p]
    lib.sync_engine_import_vault_snapshot.restype = ctypes.c_void_p

    lib.sync_engine_state_digest.argtypes = [ctypes.c_void_p]
    lib.sync_engine_state_digest.restype = ctypes.c_void_p

    lib.sync_engine_persist.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
    lib.sync_engine_persist.restype = ctypes.c_void_p

    return lib


class SyncEngine:
    """Context-managed handle to a Rust `sync-core` CRDT engine."""

    def __init__(
        self,
        node_id: str,
        doc_id: str,
        *,
        db_path: str | Path | None = None,
        lib_path: str | Path | None = None,
    ) -> None:
        self._lib = _load_cdll(find_library(lib_path))
        if db_path is not None:
            handle = self._lib.sync_engine_open_sqlite(
                node_id.encode("utf-8"),
                doc_id.encode("utf-8"),
                str(db_path).encode("utf-8"),
            )
        else:
            handle = self._lib.sync_engine_new(
                node_id.encode("utf-8"),
                doc_id.encode("utf-8"),
            )
        if not handle:
            raise SyncCoreError("failed to initialize SyncEngineHandle")
        self._handle: int | None = int(handle)

    def __enter__(self) -> SyncEngine:
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def close(self) -> None:
        if self._handle is not None:
            self._lib.sync_engine_free(self._handle)
            self._handle = None

    def _require_handle(self) -> int:
        if self._handle is None:
            raise SyncCoreError("SyncEngine handle has already been closed")
        return self._handle

    def _consume_json(self, ptr: int | None) -> Any:
        if not ptr:
            raise SyncCoreError("FFI returned null pointer")
        try:
            raw = ctypes.string_at(ptr).decode("utf-8")
        finally:
            self._lib.sync_string_free(ptr)
        envelope = json.loads(raw)
        if not envelope.get("ok"):
            raise SyncCoreError(envelope.get("error", "unknown FFI error"))
        return envelope["data"]

    def version(self) -> str:
        raw = self._lib.sync_core_version()
        return raw.decode("utf-8")

    def map_set(self, key: str, value: Any, now_ms: int) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_map_set(
            h,
            key.encode("utf-8"),
            json.dumps(value).encode("utf-8"),
            now_ms,
        )
        return self._consume_json(ptr)

    def map_delete(self, key: str, now_ms: int) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_map_delete(h, key.encode("utf-8"), now_ms)
        return self._consume_json(ptr)

    def set_add(self, set_name: str, element: str, now_ms: int) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_set_add(
            h, set_name.encode("utf-8"), element.encode("utf-8"), now_ms
        )
        return self._consume_json(ptr)

    def set_remove(self, set_name: str, element: str) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_set_remove(
            h, set_name.encode("utf-8"), element.encode("utf-8")
        )
        return self._consume_json(ptr)

    def export_state(self) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_export_state_json(h)
        return self._consume_json(ptr)

    def merge_state(self, remote_state: dict[str, Any] | str) -> dict[str, Any]:
        h = self._require_handle()
        payload = (
            remote_state
            if isinstance(remote_state, str)
            else json.dumps(remote_state)
        )
        ptr = self._lib.sync_engine_merge_state_json(h, payload.encode("utf-8"))
        return self._consume_json(ptr)

    def apply_delta_json(self, delta_batch_json: str) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_apply_delta_json(
            h, delta_batch_json.encode("utf-8")
        )
        return self._consume_json(ptr)

    def export_vault_snapshot(self, now_ms: int) -> str:
        h = self._require_handle()
        ptr = self._lib.sync_engine_export_vault_snapshot(h, now_ms)
        data = self._consume_json(ptr)
        return str(data["snapshot_json"])

    def import_vault_snapshot(self, snapshot_json: str) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_import_vault_snapshot(
            h, snapshot_json.encode("utf-8")
        )
        return self._consume_json(ptr)

    def state_digest(self) -> str:
        h = self._require_handle()
        ptr = self._lib.sync_engine_state_digest(h)
        return str(self._consume_json(ptr)["digest"])

    def persist(self, now_ms: int) -> dict[str, Any]:
        h = self._require_handle()
        ptr = self._lib.sync_engine_persist(h, now_ms)
        return self._consume_json(ptr)
