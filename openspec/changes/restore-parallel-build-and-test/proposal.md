# Proposal

## Why

`scripts/test.sh` runs the workspace suite with `--jobs 1` and `--test-threads=1`. The first flag makes cargo compile the workspace with one job, so a 64-core host builds like a single-core host. The second flag also serializes the tests inside every test binary. Commit `572bfddeb` added both flags alongside the site-scoped admin tests, and `lemmy/main` uses neither.

The fork also enables diesel's `128-column-tables` feature. That feature stays. `crates/db_schema_file/src/schema.rs` defines `local_site` with 66 columns, which exceeds the 64-column limit, so removing the tier fails the workspace build.

`config/defaults.hjson` is stale relative to the settings structs. The `lemmy_utils` bin test fails on the drift, which blocks the workspace suite used to verify parallel tests.

`crates/utils/tests/test_errors_used.rs` also flags two pictrs error variants that lost their call sites when the purge path moved to the queued-deletion helper.

## What Changes

- Remove `--jobs 1` from the workspace branch of `scripts/test.sh`.
- Remove the global `--test-threads=1` argument from both branches. Use `#[serial]` or a package-specific flag when a test depends on shared global state.
- Keep `128-column-tables` and `64-column-tables` in `Cargo.toml`. `local_site` requires the 128 tier.
- Keep the existing per-package `full` feature detection in `scripts/test.sh`.
- Regenerate `config/defaults.hjson` from the settings structs and align the plugin example URL to `LemmyMultisite-plugins`.
- Remove `PictrsPurgeResponseError` and `PictrsApiKeyNotProvided` from `LemmyErrorType`.
- Serialize `lemmy_apub_send` test contexts with a shared async mutex. Its `test_context` setup and teardown share a mock inbox server and database across tests, and the teardown runs outside the `#[serial]` lock.
- Fix the modlog test fixture so `timmy` gets one local user instead of two.
- Use a non-admin viewer in the home-hidden read test, which previously used an admin and expected a denial.
- Add the test site id to the paged registration application queries, which defaulted to site 0 and returned empty pages.
- Fix the invalid down migrations for `local_image_user_opt`, `no-individual-inboxes`, `smoosh-tables-together`, and `no-image-token`.
- Add indexes for the four foreign keys reported by the schema setup test.

## Capabilities

### New Capabilities

None. This change updates build and test tooling, and no product requirement changes.

### Modified Capabilities

None.

## Impact

- `scripts/test.sh`
- `config/defaults.hjson`
- `crates/utils/src/settings/structs.rs`
- `crates/utils/src/error.rs`
- `crates/db_views/modlog/src/impls.rs`
- Local `cargo test --workspace` runs and any workflow that calls `scripts/test.sh`
- No API, schema, or runtime behavior changes
