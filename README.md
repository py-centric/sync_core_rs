# sync_core_rs

Pure FOSS (`Apache-2.0 OR MIT`) polyglot offline-first CRDT and local-first sync engine written in Rust with C-ABI (`cdylib` + `staticlib`) and first-class bindings for TypeScript/Bun, Python, Dart/Flutter, and Kotlin.

## Architecture

- **`crates/sync-core`** (`#![forbid(unsafe_code)]`, zero `unwrap`/`expect` in non-test code):
  - **Hybrid Logical Clock (`HlcTimestamp`, `HlcClock`)**: monotonic clock with deterministic total ordering `(physical_ms, logical, node_id)`.
  - **Deterministic CRDTs**: `LwwRegister<T>`, `LwwMap` (with causal tombstones), `OrSet` (add-wins Observed-Remove Set), and composite `SyncDocument`.
  - **Causal Delta Batches (`SyncDeltaBatch`)**: SHA-256 integrity-verified, idempotent delta application.
  - **Zero-Network Vault Snapshots (`VaultSnapshot`)**: JSON/OPFS export and import with dual SHA-256 verification (document state digest + envelope checksum) for strict `connect-src 'none'` vaults and load-shedding-resilient offline apps.
  - **Offline SQLite WAL Store (`SqliteSyncStore`)**: bundled `rusqlite` in WAL mode with snapshot storage, idempotent oplog append, document hydration, and atomic compaction.
- **`crates/sync-core-ffi`**:
  - Builds `libsync_core_ffi.so` (`cdylib`) and `libsync_core_ffi.a` (`staticlib`) with C header [`crates/sync-core-ffi/include/sync_core.h`](crates/sync-core-ffi/include/sync_core.h).
- **Polyglot Bindings**:
  - `bindings/ts`: Pure TypeScript CRDT + `bun:ffi` native bridge (`bun test`).
  - `bindings/python`: Zero-dependency `ctypes` wrapper (`pytest`).
  - `bindings/flutter`: `dart:ffi` native bridge + pure-Dart fallback (`dart test`).
  - `bindings/kotlin`: JNA `AutoCloseable` wrapper (`SyncCore.kt`, `build.gradle.kts`).

## Verification

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release -p sync-core-ffi

# TypeScript / Bun
(cd bindings/ts && bun test)

# Python
(cd bindings/python && uv run --with pytest pytest)

# Dart / Flutter
(cd bindings/flutter && dart pub get && dart test)
```

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.
