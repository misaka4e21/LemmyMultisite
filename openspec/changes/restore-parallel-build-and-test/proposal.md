# Proposal

## Why

`scripts/test.sh` runs the workspace suite with `--jobs 1` and `--test-threads=1`. The first flag makes cargo compile the workspace with one job, so a 64-core host builds like a single-core host. The second flag also serializes the tests inside every test binary. Commit `572bfddeb` added both flags alongside the site-scoped admin tests, and `lemmy/main` uses neither.

The fork also enables diesel's `128-column-tables` feature while `lemmy/main` enables only `64-column-tables`. The widest generated table in `crates/db_schema_file/src/schema.rs` is `post` with 40 columns, and the widest manual `.select((...))` tuple has 8 elements. The extra tier adds macro expansion work without covering a current query.

## What Changes

- Remove `--jobs 1` from the workspace branch of `scripts/test.sh`.
- Remove the global `--test-threads=1` argument from both branches. Use `#[serial]` or a package-specific flag when a test depends on shared global state.
- Remove `128-column-tables` from the diesel feature list in `Cargo.toml` and keep `64-column-tables`, matching `lemmy/main`.
- Keep the existing per-package `full` feature detection in `scripts/test.sh`.

## Capabilities

### New Capabilities

None. This change updates build and test tooling, and no product requirement changes.

### Modified Capabilities

None.

## Impact

- `scripts/test.sh`
- `Cargo.toml`
- Local `cargo test --workspace` runs and any workflow that calls `scripts/test.sh`
- No API, schema, or runtime behavior changes
