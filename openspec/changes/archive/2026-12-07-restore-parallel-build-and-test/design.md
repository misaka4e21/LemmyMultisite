# Design

## Context

`scripts/test.sh` has two paths. The package path runs `cargo test -p <package>` with `full` features when the package declares them. The workspace path runs `cargo test --workspace --features full`. Both currently append `-- --test-threads=1`, and the workspace path also passes `--jobs 1`.

Cargo uses the host core count for `--jobs` by default, and the test harness uses one thread per test by default. Cargo runs test binaries one at a time, so `--test-threads` only controls tests inside a single binary.

The repository already has the mechanisms needed for shared-state tests. Tenant tests in `crates/api/api/src/site` use `#[serial]`. `crates/diesel_utils/src/schema_setup/mod.rs` takes `pg_advisory_lock(0)` before migrations, so concurrent test contexts do not race on schema setup. CI in `.woodpecker.yml` runs `cargo test --workspace` without either flag and retries once on failure.

The diesel feature list in `Cargo.toml` enables both `64-column-tables` and `128-column-tables`. Diesel documents `128-column-tables` as a significant compile-time increase. The `local_site` table in `crates/db_schema_file/src/schema.rs` has 66 columns, so the 128 tier is required. A workspace check without the tier fails at `local_site` before the downstream crates compile. Upstream `lemmy/main` has fewer `local_site` columns and compiles with `64-column-tables` alone.

`config/defaults.hjson` is generated from the doku annotations in `crates/utils/src/settings/structs.rs`. The checked-in file is stale: the S3 comments, the `setup.hostname` example, and the plugin URL differ from the structs. The `lemmy_utils` bin test compares the two and fails on the drift.

`crates/utils/tests/test_errors_used.rs` scans the workspace for references to every `LemmyErrorType` variant. It reports `PictrsPurgeResponseError` and `PictrsApiKeyNotProvided` as unused. Commit `c433c201c` replaced `purge_image_from_pictrs` with `delete_queued_image_alias`, which uses pictrs `internal/delete`, sends an empty token when the API key is absent, treats 404 as success, and does not parse a purge response body. The two variants lost their call sites in that refactor, and `error.rs` was not cleaned up.

## Goals / Non-Goals

**Goals:**

- Restore cargo's default build parallelism for local workspace test runs.
- Remove global test serialization while keeping the tests that need isolation.
- Record the `local_site` column count so a later cleanup does not retry the removal.
- Keep the package-level `full` feature detection.
- Restore the generated config defaults so the workspace suite can run.
- Remove the pictrs error variants left unused by the queued-deletion refactor.
- Fix the modlog fixture so its tests do not collide on `local_user_person_id_key`.

**Non-Goals:**

- Changing CI runner capacity, caching, or the retry policy.
- Changing the diesel feature list in `Cargo.toml`.
- Changing runtime default values. The regenerated file documents the existing struct defaults.
- Feature-gating `aws-sdk-s3` or changing file storage behavior.
- Excluding `lemmy_discourse_import` from `cargo test --workspace`.
- Changing the `jest -i` setting in `api_tests`.
- Adding sccache, mold, or nextest.

## Decisions

### Remove `--jobs 1` from the workspace test path

`--jobs` controls rustc process concurrency and does not affect test isolation. Removing it lets cargo use the host core count. If a host runs out of memory, `CARGO_BUILD_JOBS` gives the developer an explicit override. Hardcoding a low job count in the script imposes that choice on every host.

Alternative considered: replace `--jobs 1` with a fixed number such as `--jobs 8`. The script cannot know the memory and core budget of the machine, and the environment variable already covers the constrained case.

### Remove the global `--test-threads=1` argument

The flag removes parallelism inside each test binary and does nothing for cross-binary ordering, which cargo already serializes. Tests that create or modify shared state use `#[serial]`, and schema setup holds an advisory lock. A global flag hides missing annotations and slows unrelated crates.

Alternative considered: keep `--test-threads=1` for the workspace path and drop it only for package runs. That leaves the slow path in the command developers use for the full suite.

### Scope serial execution to the tests that need it

When a test fails without the global flag, add `#[serial]` to that test. If a package needs process-level serialization that cannot be expressed per test, pass `--test-threads=1` for that package and add a comment naming the reason. The archived `fix-bootstrap-person-presence` change already documents this fallback for `lemmy_routes`.

`lemmy_apub_send` needs a test-level lock. Its tests already use `#[serial]`, but the `test_context` attribute runs `Data::setup()` and `Data::teardown()` outside that lock. The teardown calls `Instance::delete_all`, which can remove another test's instances while that test is running. The full workspace run reproduced this with six failures in `lemmy_apub_send`. Each test context now holds one shared async mutex for its full lifetime, so setup, the test body, and teardown stay serialized while the workspace runs with parallel test threads.

The `inboxes` test that calls `build_db_pool_for_tests` also holds the same mutex. Concurrent schema setup attempts passed the early-return check before the advisory lock and then both ran the migrations, which produced a duplicate type error. Holding the lock across schema setup and the test avoids that race.

Alternative considered: keep every test serial and treat the slowdown as acceptable. The suite already has per-test serialization for the stateful cases, so the global flag is redundant.

### Keep `128-column-tables`

The `local_site` table has 66 columns, and diesel's 64-column limit rejects it. A workspace check without `128-column-tables` fails at `crates/db_schema_file/src/schema.rs:445` before any downstream crate compiles. The tier stays.

Alternative considered: remove the tier. The check failed, and splitting `local_site` is a schema change outside this tooling change.

### Regenerate the stale config defaults

`scripts/update_config_defaults.sh` writes the output of `Settings::default()` into `config/defaults.hjson`. The settings structs are the source of truth, and the checked-in file is behind them. The plugin example URL in `structs.rs` points to `lemmy-plugins`, while `config/defaults.hjson` and `docker/federation/lemmy_epsilon.hjson` point to `LemmyMultisite-plugins`. The struct example moves to `LemmyMultisite-plugins`, then the generator updates the file.

The `setup.hostname` entry keeps its runtime default of `unset`. The generated file uses the doku example `example.com`, which documents the first-start value rather than changing the default.

Alternative considered: hand-edit `config/defaults.hjson`. The next generator run would reintroduce the drift, so the source struct and the generated file both need to agree.

### Remove the unused pictrs error variants

`purge_image_from_pictrs` now delegates to `delete_queued_image_alias`. The new path uses `internal/delete`, so it no longer needs a dedicated missing-API-key error or a purge-message error. Neither variant has a reference outside `error.rs`, and `test_errors_used` rejects that state.

Alternative considered: keep the variants as deprecated members of the public enum. No code path can emit them, and keeping them would require weakening the usage test. Removal reflects the current behavior.

### Fix the modlog test fixture

`init_data` created a local user for `timmy`, then the loop created another local user for `timmy` and one for `jessica`. The second `timmy` insert hit `local_user_person_id_key`, so every modlog test failed before reaching its assertions. The fixture now creates one local user per person and keeps `timmy_local_user` for the existing assertions.

Alternative considered: delete the second insert in the loop and keep the first. The first insert lacked `local_site_id`, which the multisite tests need. Creating both users with the site id is the correct form.

### Fix the home-hidden test viewer

`post_listings_home_hidden_visibility` checked the denial path with `tegan`, who is a site admin. `PostView::read` keeps the existing admin bypass for home-hidden content, so the read succeeded and the assertion failed. The test now uses the non-admin bot account for the pre-follow denial check.

### Fix the paged registration application queries

The registration application test set `local_site_id` on the first list query but not on the two paged follow-up queries. `RegistrationApplicationQuery` defaults that field to site 0, so the paged queries returned empty results. Both paged queries now pass the test site id.

### Fix the invalid historical down migrations

`migrations/2024-03-06-104706_local_image_user_opt/down.sql` used `ADD CONSTRAINT ... NOT NULL column`, which is not valid PostgreSQL syntax. The schema setup test runs every migration up and down, so it failed applying this down script with a syntax error at `NOT`. The down script now uses `ALTER COLUMN local_user_id SET NOT NULL`.

`migrations/2025-08-01-000012_no-individual-inboxes/down.sql` renamed and dropped NOT NULL constraints by names that PostgreSQL changes when the column is renamed. The down script now relies on column nullability instead of those generated names.

`migrations/2025-08-01-000016_smoosh-tables-together/down.sql` used the same invalid `CONSTRAINT ... NOT NULL column` syntax in several table definitions, dropped constraints that did not exist, and renamed constraints and indexes by names that the up migration had changed. The down script now marks columns directly, uses `IF EXISTS` for drops, and uses small helper functions to skip renames that are already in the target state.

`migrations/2025-08-01-000034_no-image-token/down.sql` also used `ADD CONSTRAINT ... NOT NULL column`. The down script now marks the added column directly and sets the restored column's nullability with `ALTER COLUMN ... SET NOT NULL`.

### Add missing foreign key indexes

The schema setup test requires an index on every foreign key. Four keys had no index with the key column as the leading column: `report_site.resolver_id`, `report_activity.report_combined_id`, `site_configuration_migration_map.local_site_id`, and `file_reference.owner_person_id`. A new migration adds those indexes and drops them on rollback.

### Leave `api_tests` unchanged

`api_tests/package.json` uses `jest -i`, and that matches `lemmy/main`. The setting affects the TypeScript test process and is outside this Rust build change.

## Risks / Trade-offs

Parallel tests expose shared-state coupling. Run the full workspace suite, add `#[serial]` to the failing tests, or fall back to a package-specific `--test-threads=1` with a comment.

Removing `128-column-tables` looked safe but failed the workspace check. The tier stays, and the design records the 66-column `local_site` table so a later attempt starts from the actual constraint.

Build parallelism raises peak memory. Keep `CARGO_BUILD_JOBS` available as an override and do not hardcode a job count in the script.

Timings vary by host and target cache. Check that the build starts several rustc processes and that tests run in parallel. Use a warm-target comparison for any timing note, and avoid a fixed budget in the acceptance criteria.

The defaults generator rewrites the whole file. Review the diff for unexpected settings changes and keep the file generated from the structs.

## Migration Plan

Apply the script, config-defaults, error-enum, test-isolation, and modlog-fixture edits in one commit. No database or API migration is involved. Rollback restores `--jobs 1` and `--test-threads=1`, the previous `config/defaults.hjson` and plugin example URL, the two error variants, and the original modlog fixture.

## Open Questions

None.
