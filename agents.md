# Agent Governance Contract (`sync_core_rs`)

- **Layer**: `L1_core_platform` (Pure FOSS, `Apache-2.0 OR MIT`)
- **Primary Crate**: `sync-core`
- **Invariants**: `[INV-ZAR-CENTS]`, `[INV-PII-FERNET]`, `[INV-LICENSE-OSI]`, `[INV-STDOUT-JSON]`, `[INV-TYPOGRAPHY]` (zero Unicode em-dashes or en-dashes).
- **Mandatory Local Checks**:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `task audit` (zero-dash check)
