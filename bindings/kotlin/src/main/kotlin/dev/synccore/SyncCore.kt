package dev.synccore

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer

/**
 * JNA C-ABI binding to `libsync_core_ffi` (see `crates/sync-core-ffi/include/sync_core.h`).
 */
interface SyncCoreNative : Library {
    fun sync_core_version(): String
    fun sync_engine_new(nodeId: String, docId: String): Pointer?
    fun sync_engine_open_sqlite(nodeId: String, docId: String, dbPath: String): Pointer?
    fun sync_engine_free(handle: Pointer?)
    fun sync_string_free(ptr: Pointer?)

    fun sync_engine_map_set(handle: Pointer, key: String, valueJson: String, nowMs: Long): Pointer?
    fun sync_engine_map_delete(handle: Pointer, key: String, nowMs: Long): Pointer?
    fun sync_engine_set_add(handle: Pointer, setName: String, element: String, nowMs: Long): Pointer?
    fun sync_engine_set_remove(handle: Pointer, setName: String, element: String): Pointer?

    fun sync_engine_export_state_json(handle: Pointer): Pointer?
    fun sync_engine_merge_state_json(handle: Pointer, remoteStateJson: String): Pointer?
    fun sync_engine_apply_delta_json(handle: Pointer, deltaBatchJson: String): Pointer?
    fun sync_engine_export_vault_snapshot(handle: Pointer, nowMs: Long): Pointer?
    fun sync_engine_import_vault_snapshot(handle: Pointer, snapshotJson: String): Pointer?
    fun sync_engine_state_digest(handle: Pointer): Pointer?
    fun sync_engine_persist(handle: Pointer, nowMs: Long): Pointer?

    companion object {
        fun load(libraryNameOrPath: String = "sync_core_ffi"): SyncCoreNative =
            Native.load(libraryNameOrPath, SyncCoreNative::class.java)
    }
}

/**
 * Idiomatic Kotlin [AutoCloseable] wrapper around `SyncEngineHandle`.
 */
class SyncEngine private constructor(
    private val nativeLib: SyncCoreNative,
    private var handle: Pointer?
) : AutoCloseable {

    companion object {
        fun inMemory(
            nodeId: String,
            docId: String,
            libraryNameOrPath: String = "sync_core_ffi"
        ): SyncEngine {
            val lib = SyncCoreNative.load(libraryNameOrPath)
            val ptr = lib.sync_engine_new(nodeId, docId)
                ?: throw IllegalStateException("sync_engine_new returned null handle")
            return SyncEngine(lib, ptr)
        }

        fun openSqlite(
            nodeId: String,
            docId: String,
            dbPath: String,
            libraryNameOrPath: String = "sync_core_ffi"
        ): SyncEngine {
            val lib = SyncCoreNative.load(libraryNameOrPath)
            val ptr = lib.sync_engine_open_sqlite(nodeId, docId, dbPath)
                ?: throw IllegalStateException("sync_engine_open_sqlite returned null handle")
            return SyncEngine(lib, ptr)
        }
    }

    private fun requireHandle(): Pointer =
        handle ?: throw IllegalStateException("SyncEngine handle has been closed")

    private fun consumeCString(ptr: Pointer?): String {
        if (ptr == null) {
            throw IllegalStateException("FFI call returned null pointer")
        }
        return try {
            ptr.getString(0, "UTF-8")
        } finally {
            nativeLib.sync_string_free(ptr)
        }
    }

    fun version(): String = nativeLib.sync_core_version()

    fun mapSet(key: String, valueJson: String, nowMs: Long): String =
        consumeCString(nativeLib.sync_engine_map_set(requireHandle(), key, valueJson, nowMs))

    fun mapDelete(key: String, nowMs: Long): String =
        consumeCString(nativeLib.sync_engine_map_delete(requireHandle(), key, nowMs))

    fun setAdd(setName: String, element: String, nowMs: Long): String =
        consumeCString(nativeLib.sync_engine_set_add(requireHandle(), setName, element, nowMs))

    fun setRemove(setName: String, element: String): String =
        consumeCString(nativeLib.sync_engine_set_remove(requireHandle(), setName, element))

    fun exportStateJson(): String =
        consumeCString(nativeLib.sync_engine_export_state_json(requireHandle()))

    fun mergeStateJson(remoteStateJson: String): String =
        consumeCString(nativeLib.sync_engine_merge_state_json(requireHandle(), remoteStateJson))

    fun applyDeltaJson(deltaBatchJson: String): String =
        consumeCString(nativeLib.sync_engine_apply_delta_json(requireHandle(), deltaBatchJson))

    fun exportVaultSnapshot(nowMs: Long): String =
        consumeCString(nativeLib.sync_engine_export_vault_snapshot(requireHandle(), nowMs))

    fun importVaultSnapshot(snapshotJson: String): String =
        consumeCString(nativeLib.sync_engine_import_vault_snapshot(requireHandle(), snapshotJson))

    fun stateDigest(): String =
        consumeCString(nativeLib.sync_engine_state_digest(requireHandle()))

    fun persist(nowMs: Long): String =
        consumeCString(nativeLib.sync_engine_persist(requireHandle(), nowMs))

    override fun close() {
        val h = handle
        if (h != null) {
            nativeLib.sync_engine_free(h)
            handle = null
        }
    }
}
