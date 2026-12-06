# Tasks

## 1. Restore cargo defaults in the test script

- [x] 1.1 Remove `--jobs 1` from the workspace branch of `scripts/test.sh`. Verify `rg -- '--jobs' scripts/test.sh` returns no matches and `bash -n scripts/test.sh` exits 0.
- [x] 1.2 Remove both `--test-threads=1` arguments from `scripts/test.sh`. Verify `rg -- '--test-threads' scripts/test.sh` returns no matches and `bash -n scripts/test.sh` exits 0.
- [x] 1.3 Add a comment above the workspace command noting that cargo uses the host job count and `CARGO_BUILD_JOBS` can limit memory. Verify the comment names the variable and `bash -n scripts/test.sh` exits 0.

## 2. Keep the required diesel feature tier

- [x] 2.1 Keep `128-column-tables` and `64-column-tables` in `Cargo.toml`. Verify `rg -- 'column-tables' Cargo.toml` lists both tiers and `cargo check --workspace --all-features` exits 0.
- [x] 2.2 Record the `local_site` constraint in `design.md`. Verify the note names `local_site` and the 66-column count.
- [x] 2.3 Run `cargo test -p lemmy_db_schema --features full` and confirm the diesel-backed tests pass with the 128 tier restored.

## 3. Restore the config defaults

- [x] 3.1 Align the plugin example URL in `crates/utils/src/settings/structs.rs` to `LemmyMultisite-plugins`. Verify `rg -- 'LemmyMultisite-plugins'` finds the same URL in `structs.rs`, `config/defaults.hjson`, and `docker/federation/lemmy_epsilon.hjson`.
- [x] 3.2 Regenerate `config/defaults.hjson` with `scripts/update_config_defaults.sh`. Verify the diff covers the S3 comments, the `setup.hostname` example, and the plugin URL, with no unrelated settings changes.

## 4. Remove the unused pictrs error variants

- [x] 4.1 Remove `PictrsPurgeResponseError` and `PictrsApiKeyNotProvided` from `LemmyErrorType`. Verify `rg` finds no references and `cargo check -p lemmy_utils --features full` exits 0.

## 5. Fix pre-existing test fixtures

- [x] 5.1 Create one local user per person in `init_data` and keep `timmy_local_user` for the existing assertions. Verify `scripts/test.sh lemmy_db_views_modlog` exits 0.
- [x] 5.2 Use a non-admin viewer in the home-hidden `PostView::read` assertion. Verify `scripts/test.sh lemmy_db_views_post test::post_listings_home_hidden_visibility` exits 0.
- [x] 5.3 Add the test site id to the paged registration application queries. Verify `scripts/test.sh lemmy_db_views_registration_applications` exits 0.
- [x] 5.4 Fix the invalid historical down migrations. Verify `scripts/test.sh lemmy_diesel_utils` exits 0.
- [x] 5.5 Add indexes for the four foreign keys reported by the schema setup test. Verify `scripts/test.sh lemmy_diesel_utils` exits 0.

## 6. Verify parallel test isolation

- [x] 6.1 Run `scripts/test.sh lemmy_utils` and confirm the package run exits 0 with the default job count and parallel test threads.
- [x] 6.2 Run `scripts/test.sh` with no arguments and confirm the workspace suite exits 0 with parallel test threads. If a test fails, add `#[serial]` to the test and rerun until the suite passes.
- [x] 6.3 Serialize the `lemmy_apub_send` test contexts with a shared async mutex. Verify the package tests pass without `--test-threads=1` and `rg -- '--test-threads' scripts/test.sh` returns no matches.
- [x] 6.4 Run the complete local entry point once more after any test annotation and confirm it starts the database, runs the workspace suite, and exits 0.
