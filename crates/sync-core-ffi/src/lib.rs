//! C-ABI bindings for `sync-core`.
//!
//! All returned heap strings are UTF-8 JSON envelopes and must be freed via
//! `sync_string_free`. Handles must be freed via `sync_engine_free`.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;

use serde_json::{json, Value};
use sync_core::{
    export_vault_snapshot, import_vault_snapshot, HlcClock, SqliteSyncStore, SyncDeltaBatch,
    SyncDocument,
};

static VERSION_CSTR: &[u8] = b"0.1.0\0";

/// Opaque FFI handle wrapping a `SyncDocument`, `HlcClock`, and optional `SqliteSyncStore`.
pub struct SyncEngineHandle {
    clock: HlcClock,
    doc: SyncDocument,
    store: Option<SqliteSyncStore>,
}

fn cstr_to_str<'a>(ptr: *const c_char, field: &str) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err(format!("null pointer for {field}"));
    }
    // SAFETY: Caller guarantees `ptr` is a valid NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str()
        .map_err(|_| format!("invalid UTF-8 in {field}"))
}

fn json_to_c_char(val: Value) -> *mut c_char {
    let serialized = serde_json::to_string(&val)
        .unwrap_or_else(|_| "{\"ok\":false,\"error\":\"serialization failure\"}".to_string());
    match CString::new(serialized) {
        Ok(c) => c.into_raw(),
        Err(_) => {
            let fallback = CString::new("{\"ok\":false,\"error\":\"interior nul byte\"}")
                .unwrap_or_default();
            fallback.into_raw()
        }
    }
}

fn ok_json(data: Value) -> *mut c_char {
    json_to_c_char(json!({ "ok": true, "data": data }))
}

fn err_json(msg: impl Into<String>) -> *mut c_char {
    json_to_c_char(json!({ "ok": false, "error": msg.into() }))
}

/// Returns the static library version string. Do not free.
#[no_mangle]
pub extern "C" fn sync_core_version() -> *const c_char {
    VERSION_CSTR.as_ptr().cast::<c_char>()
}

/// Creates a new in-memory `SyncEngineHandle`.
///
/// # Safety
/// `node_id` and `doc_id` must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_new(
    node_id: *const c_char,
    doc_id: *const c_char,
) -> *mut SyncEngineHandle {
    let Ok(node_id) = cstr_to_str(node_id, "node_id") else {
        return std::ptr::null_mut();
    };
    let Ok(doc_id) = cstr_to_str(doc_id, "doc_id") else {
        return std::ptr::null_mut();
    };
    let Ok(clock) = HlcClock::new(node_id) else {
        return std::ptr::null_mut();
    };

    let handle = SyncEngineHandle {
        clock,
        doc: SyncDocument::new(doc_id),
        store: None,
    };
    Box::into_raw(Box::new(handle))
}

/// Opens a SQLite WAL-backed `SyncEngineHandle` and hydrates existing state.
///
/// # Safety
/// `node_id`, `doc_id`, and `db_path` must be valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_open_sqlite(
    node_id: *const c_char,
    doc_id: *const c_char,
    db_path: *const c_char,
) -> *mut SyncEngineHandle {
    let Ok(node_id) = cstr_to_str(node_id, "node_id") else {
        return std::ptr::null_mut();
    };
    let Ok(doc_id) = cstr_to_str(doc_id, "doc_id") else {
        return std::ptr::null_mut();
    };
    let Ok(db_path) = cstr_to_str(db_path, "db_path") else {
        return std::ptr::null_mut();
    };
    let Ok(clock) = HlcClock::new(node_id) else {
        return std::ptr::null_mut();
    };
    let Ok(store) = SqliteSyncStore::open(db_path) else {
        return std::ptr::null_mut();
    };
    let Ok(doc) = store.hydrate_document(doc_id) else {
        return std::ptr::null_mut();
    };

    let handle = SyncEngineHandle {
        clock,
        doc,
        store: Some(store),
    };
    Box::into_raw(Box::new(handle))
}

/// Frees a `SyncEngineHandle`.
///
/// # Safety
/// `handle` must be null or a pointer returned by `sync_engine_new` / `sync_engine_open_sqlite`.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_free(handle: *mut SyncEngineHandle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

/// Frees a UTF-8 C string returned by `sync_engine_*` functions.
///
/// # Safety
/// `ptr` must be null or a pointer returned by a `sync_engine_*` function.
#[no_mangle]
pub unsafe extern "C" fn sync_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

/// Sets a key in the document LWW-Map.
///
/// # Safety
/// `handle`, `key`, and `value_json` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_map_set(
    handle: *mut SyncEngineHandle,
    key: *const c_char,
    value_json: *const c_char,
    now_ms: u64,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let key = match cstr_to_str(key, "key") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let value_str = match cstr_to_str(value_json, "value_json") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let value: Value = match serde_json::from_str(value_str) {
        Ok(v) => v,
        Err(e) => return err_json(format!("invalid value_json: {e}")),
    };
    let ts = match engine.clock.tick(now_ms) {
        Ok(t) => t,
        Err(e) => return err_json(e.to_string()),
    };

    engine.doc.map.set(key, value, ts.clone());
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "hlc": ts, "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Tombstones a key in the document LWW-Map.
///
/// # Safety
/// `handle` and `key` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_map_delete(
    handle: *mut SyncEngineHandle,
    key: *const c_char,
    now_ms: u64,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let key = match cstr_to_str(key, "key") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let ts = match engine.clock.tick(now_ms) {
        Ok(t) => t,
        Err(e) => return err_json(e.to_string()),
    };

    engine.doc.map.delete(key, ts.clone());
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "hlc": ts, "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Adds an element to a named OR-Set.
///
/// # Safety
/// `handle`, `set_name`, and `element` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_set_add(
    handle: *mut SyncEngineHandle,
    set_name: *const c_char,
    element: *const c_char,
    now_ms: u64,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let set_name = match cstr_to_str(set_name, "set_name") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let element = match cstr_to_str(element, "element") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let ts = match engine.clock.tick(now_ms) {
        Ok(t) => t,
        Err(e) => return err_json(e.to_string()),
    };
    let dot_tag = ts.to_dot_tag();
    engine.doc.set_mut(set_name).add(element, dot_tag.clone());
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "hlc": ts, "dot_tag": dot_tag, "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Removes an element from a named OR-Set by tombstoning its observed tags.
///
/// # Safety
/// `handle`, `set_name`, and `element` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_set_remove(
    handle: *mut SyncEngineHandle,
    set_name: *const c_char,
    element: *const c_char,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let set_name = match cstr_to_str(set_name, "set_name") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let element = match cstr_to_str(element, "element") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let removed_tags = engine.doc.set_mut(set_name).remove(element);
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "removed_tags": removed_tags, "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Exports the full `SyncDocument` JSON state.
///
/// # Safety
/// `handle` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_export_state_json(
    handle: *mut SyncEngineHandle,
) -> *mut c_char {
    let Some(engine) = handle.as_ref() else {
        return err_json("null handle");
    };
    match serde_json::to_value(&engine.doc) {
        Ok(val) => ok_json(val),
        Err(e) => err_json(e.to_string()),
    }
}

/// Merges a remote `SyncDocument` JSON string into the local document.
///
/// # Safety
/// `handle` and `remote_state_json` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_merge_state_json(
    handle: *mut SyncEngineHandle,
    remote_state_json: *const c_char,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let remote_str = match cstr_to_str(remote_state_json, "remote_state_json") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let remote_doc: SyncDocument = match serde_json::from_str(remote_str) {
        Ok(d) => d,
        Err(e) => return err_json(format!("invalid remote_state_json: {e}")),
    };
    if remote_doc.doc_id != engine.doc.doc_id {
        return err_json(format!(
            "document id mismatch: expected {}, actual {}",
            engine.doc.doc_id, remote_doc.doc_id
        ));
    }

    engine.doc.merge_in_place(&remote_doc);
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Applies a verified `SyncDeltaBatch` JSON payload into the local document.
///
/// # Safety
/// `handle` and `delta_batch_json` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_apply_delta_json(
    handle: *mut SyncEngineHandle,
    delta_batch_json: *const c_char,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let batch_str = match cstr_to_str(delta_batch_json, "delta_batch_json") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let batch: SyncDeltaBatch = match serde_json::from_str(batch_str) {
        Ok(b) => b,
        Err(e) => return err_json(format!("invalid delta_batch_json: {e}")),
    };
    if let Err(e) = batch.apply_to(&mut engine.doc) {
        return err_json(e.to_string());
    }
    if let Some(store) = &engine.store {
        if let Err(e) = store.append_delta_batch(&batch, batch.hlc_max.physical_ms) {
            return err_json(e.to_string());
        }
    }
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "batch_id": batch.batch_id, "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Exports a SHA-256 verified zero-network `VaultSnapshot` JSON string.
///
/// # Safety
/// `handle` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_export_vault_snapshot(
    handle: *mut SyncEngineHandle,
    now_ms: u64,
) -> *mut c_char {
    let Some(engine) = handle.as_ref() else {
        return err_json("null handle");
    };
    match export_vault_snapshot(&engine.doc, now_ms) {
        Ok(snapshot_json) => ok_json(json!({ "snapshot_json": snapshot_json })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Imports and merges a SHA-256 verified zero-network `VaultSnapshot` JSON string.
///
/// # Safety
/// `handle` and `snapshot_json` must be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_import_vault_snapshot(
    handle: *mut SyncEngineHandle,
    snapshot_json: *const c_char,
) -> *mut c_char {
    let Some(engine) = handle.as_mut() else {
        return err_json("null handle");
    };
    let raw = match cstr_to_str(snapshot_json, "snapshot_json") {
        Ok(s) => s,
        Err(e) => return err_json(e),
    };
    let snapshot = match import_vault_snapshot(raw) {
        Ok(s) => s,
        Err(e) => return err_json(e.to_string()),
    };
    if snapshot.doc_id != engine.doc.doc_id {
        return err_json(format!(
            "document id mismatch: expected {}, actual {}",
            engine.doc.doc_id, snapshot.doc_id
        ));
    }

    engine.doc.merge_in_place(&snapshot.document);
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({
            "imported_checksum": snapshot.checksum_sha256,
            "digest": digest
        })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Returns the current SHA-256 state digest in a JSON envelope.
///
/// # Safety
/// `handle` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_state_digest(handle: *mut SyncEngineHandle) -> *mut c_char {
    let Some(engine) = handle.as_ref() else {
        return err_json("null handle");
    };
    match engine.doc.state_digest() {
        Ok(digest) => ok_json(json!({ "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

/// Persists the current document snapshot to SQLite (when SQLite-backed).
///
/// # Safety
/// `handle` must be a valid pointer.
#[no_mangle]
pub unsafe extern "C" fn sync_engine_persist(
    handle: *mut SyncEngineHandle,
    now_ms: u64,
) -> *mut c_char {
    let Some(engine) = handle.as_ref() else {
        return err_json("null handle");
    };
    let Some(store) = &engine.store else {
        return err_json("engine is not backed by SQLite");
    };
    match store.save_snapshot(&engine.doc, now_ms) {
        Ok(digest) => ok_json(json!({ "digest": digest })),
        Err(e) => err_json(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take_json(ptr: *mut c_char) -> Value {
        assert!(!ptr.is_null());
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_str()
            .expect("valid utf8")
            .to_string();
        unsafe { sync_string_free(ptr) };
        serde_json::from_str(&text).expect("valid json")
    }

    #[test]
    fn ffi_roundtrip_merge_and_vault_snapshot() {
        let node_a = CString::new("node-a").unwrap();
        let node_b = CString::new("node-b").unwrap();
        let doc_id = CString::new("doc-ffi").unwrap();
        let key = CString::new("greeting").unwrap();
        let val = CString::new("\"hello\"").unwrap();
        let set_name = CString::new("tags").unwrap();
        let elem = CString::new("offline").unwrap();

        unsafe {
            let a = sync_engine_new(node_a.as_ptr(), doc_id.as_ptr());
            let b = sync_engine_new(node_b.as_ptr(), doc_id.as_ptr());
            assert!(!a.is_null());
            assert!(!b.is_null());

            let set_res = take_json(sync_engine_map_set(a, key.as_ptr(), val.as_ptr(), 1000));
            assert_eq!(set_res["ok"], true);

            let add_res = take_json(sync_engine_set_add(
                a,
                set_name.as_ptr(),
                elem.as_ptr(),
                1001,
            ));
            assert_eq!(add_res["ok"], true);

            let exported = take_json(sync_engine_export_vault_snapshot(a, 1002));
            assert_eq!(exported["ok"], true);
            let snap_str = exported["data"]["snapshot_json"].as_str().unwrap();
            let snap_c = CString::new(snap_str).unwrap();

            let imported = take_json(sync_engine_import_vault_snapshot(b, snap_c.as_ptr()));
            assert_eq!(imported["ok"], true);

            let digest_a = take_json(sync_engine_state_digest(a))["data"]["digest"]
                .as_str()
                .unwrap()
                .to_string();
            let digest_b = take_json(sync_engine_state_digest(b))["data"]["digest"]
                .as_str()
                .unwrap()
                .to_string();
            assert_eq!(digest_a, digest_b);

            sync_engine_free(a);
            sync_engine_free(b);
        }
    }
}
