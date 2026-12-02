# Tasks

## 1. Resolve API and ActivityPub Conflicts

- [x] 1.1 Resolve `crates/api/api_crud/src/site/read.rs`, retaining tenant-aware site reads while keeping feed-only tokens in `MyUserInfo`; verify the file has no conflict markers, imports match their usage, and the API CRUD crate checks successfully.
- [x] 1.2 Resolve `crates/apub/objects/src/objects/community.rs`, retaining discoverable/indexable serialization assertions and necessary fixture cleanup; verify the focused test target compiles and run it when a local database is configured.

## 2. Resolve Validation and Rate Limit Conflicts

- [x] 2.1 Resolve `crates/utils/src/utils/validation.rs`, retaining local non-federated actor-name validation and the display-character helper; verify the utils crate's relevant validation tests pass.
- [x] 2.2 Resolve `crates/db_schema/src/impls/local_site_rate_limit.rs`, checking both import-user-settings and resend-verification-email fields; verify the db_schema test target compiles (there are no dedicated rate-limit tests).
- [x] 2.3 Update the four rate-limit backend test calls in `crates/utils/src/rate_limit/backend.rs` to include the configured `LocalSiteId`; verify the focused backend test compiles and passes.

## 3. Resolve Modlog Test Conflict

- [x] 3.1 Resolve imports in `crates/db_views/modlog/src/impls.rs`, retaining the local user fixture imports actually used by the tests; verify the focused modlog test target compiles.

## 4. Integration Verification

- [x] 4.1 Confirm no merge-conflict markers remain in the five affected files and run `cargo fmt --check` on the touched Rust code; record the stable toolchain's unsupported formatter settings if the check cannot pass.
- [x] 4.2 Run focused checks for the affected crates and review the final diff to confirm unrelated staged changes are unchanged.
