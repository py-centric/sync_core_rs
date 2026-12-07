#ifndef SYNC_CORE_H
#define SYNC_CORE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct SyncEngineHandle SyncEngineHandle;

/* Returns static UTF-8 library version string. Do not free. */
const char *sync_core_version(void);

/* Creates an in-memory sync engine handle. Free with sync_engine_free(). */
SyncEngineHandle *sync_engine_new(const char *node_id, const char *doc_id);

/* Opens a SQLite WAL-backed sync engine handle. Free with sync_engine_free(). */
SyncEngineHandle *sync_engine_open_sqlite(
    const char *node_id,
    const char *doc_id,
    const char *db_path
);

/* Frees a SyncEngineHandle created by sync_engine_new or sync_engine_open_sqlite. */
void sync_engine_free(SyncEngineHandle *handle);

/* Frees any heap-allocated UTF-8 JSON string returned by sync_engine_* APIs. */
void sync_string_free(char *ptr);

/* Sets a key in the document LWW-Map using a JSON value string. */
char *sync_engine_map_set(
    SyncEngineHandle *handle,
    const char *key,
    const char *value_json,
    uint64_t now_ms
);

/* Tombstones a key in the document LWW-Map. */
char *sync_engine_map_delete(
    SyncEngineHandle *handle,
    const char *key,
    uint64_t now_ms
);

/* Adds an element to a named OR-Set. */
char *sync_engine_set_add(
    SyncEngineHandle *handle,
    const char *set_name,
    const char *element,
    uint64_t now_ms
);

/* Removes all currently observed tags for an element in a named OR-Set. */
char *sync_engine_set_remove(
    SyncEngineHandle *handle,
    const char *set_name,
    const char *element
);

/* Exports the full CRDT SyncDocument state as JSON envelope. */
char *sync_engine_export_state_json(SyncEngineHandle *handle);

/* Merges a remote SyncDocument JSON payload into the local document. */
char *sync_engine_merge_state_json(
    SyncEngineHandle *handle,
    const char *remote_state_json
);

/* Applies a verified SyncDeltaBatch JSON payload into the local document. */
char *sync_engine_apply_delta_json(
    SyncEngineHandle *handle,
    const char *delta_batch_json
);

/* Exports a SHA-256 verified zero-network VaultSnapshot JSON string. */
char *sync_engine_export_vault_snapshot(
    SyncEngineHandle *handle,
    uint64_t now_ms
);

/* Imports and merges a SHA-256 verified zero-network VaultSnapshot JSON string. */
char *sync_engine_import_vault_snapshot(
    SyncEngineHandle *handle,
    const char *snapshot_json
);

/* Returns the current SHA-256 state digest in a JSON envelope. */
char *sync_engine_state_digest(SyncEngineHandle *handle);

/* Persists the current document snapshot to SQLite (when SQLite-backed). */
char *sync_engine_persist(SyncEngineHandle *handle, uint64_t now_ms);

#ifdef __cplusplus
}
#endif

#endif /* SYNC_CORE_H */
