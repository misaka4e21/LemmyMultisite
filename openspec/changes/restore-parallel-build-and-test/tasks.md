# Tasks

## 1. Restore cargo defaults in the test script

- [ ] 1.1 Remove `--jobs 1` from the workspace branch of `scripts/test.sh`. Verify `rg -- '--jobs' scripts/test.sh` returns no matches and `bash -n scripts/test.sh` exits 0.
- [ ] 1.2 Remove both `--test-threads=1` arguments from `scripts/test.sh`. Verify `rg -- '--test-threads' scripts/test.sh` returns no matches and `bash -n scripts/test.sh` exits 0.
- [ ] 1.3 Add a comment above the workspace command noting that cargo uses the host job count and `CARGO_BUILD_JOBS` can limit memory. Verify the comment names the variable and `bash -n scripts/test.sh` exits 0.
- [ ] 1.4 Run `scripts/test.sh lemmy_utils` and confirm the package test run exits 0 with the default job count and parallel test threads.

## 2. Remove the unused diesel feature tier

- [ ] 2.1 Remove `128-column-tables` from the diesel feature list in `Cargo.toml` while keeping `64-column-tables`. Verify `rg -- 'column-tables' Cargo.toml` lists only `64-column-tables` and `cargo check --workspace --all-features` exits 0.
- [ ] 2.2 Run `cargo test -p lemmy_db_schema --features full` and confirm the diesel-backed tests pass without the 128 tier.

## 3. Verify parallel test isolation

- [ ] 3.1 Run `scripts/test.sh` with no arguments and confirm the workspace suite exits 0 with parallel test threads. If a test fails, add `#[serial]` to the test and rerun until the suite passes.
- [ ] 3.2 If a package keeps a local `--test-threads=1` because of process-level shared state, add a comment beside the flag naming the package and the reason. Verify `rg -- '--test-threads' scripts/test.sh` shows the flag only in that package branch with the comment.
- [ ] 3.3 Run the complete local entry point once more after any test annotation and confirm it starts the database, runs the workspace suite, and exits 0.
