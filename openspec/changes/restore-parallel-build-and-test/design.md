# Design

## Context

`scripts/test.sh` has two paths. The package path runs `cargo test -p <package>` with `full` features when the package declares them. The workspace path runs `cargo test --workspace --features full`. Both currently append `-- --test-threads=1`, and the workspace path also passes `--jobs 1`.

Cargo uses the host core count for `--jobs` by default, and the test harness uses one thread per test by default. Cargo runs test binaries one at a time, so `--test-threads` only controls tests inside a single binary.

The repository already has the mechanisms needed for shared-state tests. Tenant tests in `crates/api/api/src/site` use `#[serial]`. `crates/diesel_utils/src/schema_setup/mod.rs` takes `pg_advisory_lock(0)` before migrations, so concurrent test contexts do not race on schema setup. CI in `.woodpecker.yml` runs `cargo test --workspace` without either flag and retries once on failure.

The diesel feature list in `Cargo.toml` enables both `64-column-tables` and `128-column-tables`. Diesel documents `128-column-tables` as a significant compile-time increase and raises its recursion limit to 256. The largest table in `crates/db_schema_file/src/schema.rs` is `post` with 40 columns. The largest manual `.select((...))` tuple in `crates` has 8 elements. Upstream `lemmy/main` enables only `64-column-tables`.

## Goals / Non-Goals

**Goals:**

- Restore cargo's default build parallelism for local workspace test runs.
- Remove global test serialization while keeping the tests that need isolation.
- Drop the diesel feature tier that no current query uses.
- Keep the package-level `full` feature detection.

**Non-Goals:**

- Changing CI runner capacity, caching, or the retry policy.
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

Alternative considered: keep every test serial and treat the slowdown as acceptable. The suite already has per-test serialization for the stateful cases, so the global flag is redundant.

### Remove `128-column-tables` and keep `64-column-tables`

`64-column-tables` covers the widest table and the widest manual select tuple. `128-column-tables` adds a feature tier that changes diesel's macro expansion and recursion limit. The upstream configuration compiles the same view code with `64-column-tables`.

Alternative considered: keep both features because they are harmless. Diesel's own documentation calls out the compile-time cost, and the feature has no current consumer.

### Leave `api_tests` unchanged

`api_tests/package.json` uses `jest -i`, and that matches `lemmy/main`. The setting affects the TypeScript test process and is outside this Rust build change.

## Risks / Trade-offs

Parallel tests expose shared-state coupling. Run the full workspace suite, add `#[serial]` to the failing tests, or fall back to a package-specific `--test-threads=1` with a comment.

Removing `128-column-tables` breaks a query that needs more than 64 columns. Run `cargo check --workspace --all-features`. If a query fails, restore the feature and record the query that needs it.

Build parallelism raises peak memory. Keep `CARGO_BUILD_JOBS` available as an override and do not hardcode a job count in the script.

Timings vary by host and target cache. Check that the build starts several rustc processes and that tests run in parallel. Use a warm-target comparison for any timing note, and avoid a fixed budget in the acceptance criteria.

## Migration Plan

Apply the script and manifest edits in one commit. No database or API migration is involved. Rollback restores `--jobs 1`, `--test-threads=1`, and `128-column-tables`.

## Open Questions

None.
