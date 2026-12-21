# Tasks

## 1. Request contract and input validation

- [x] 1.1 Add the `InstallationSiteEmailUpdate` request type with double-option SMTP connection and sender fields. Verify unit tests cover omitted, string, and `null` JSON inputs.
- [x] 1.2 Validate non-null site SMTP connection and sender values before site provisioning in the installation create-site flow. Verify route tests reject an invalid connection and an invalid sender without creating a site.

## 2. Site SMTP update operation

- [x] 2.1 Add a transactional site SMTP update helper that compares current values, skips writes and audit on a no-op, updates changed fields, and records a `site.email_update` audit entry with changed-field booleans. Verify API tests cover setting both fields, partial updates, clears to `null`, no-op behavior, and audit details that omit the connection string.
- [x] 2.2 Register and implement `PUT /api/v4/installation/sites/{id}/email` with installation administrator authorization, validation, disabled-site support, not-found handling, post-commit cache invalidation, and an `InstallationSiteView` response. Verify route tests cover authorization, unknown identifiers, disabled sites, response redaction, fresh detail reads after an update, and isolation from another site.
- [x] 2.3 Document the site SMTP update endpoint, field semantics, create-site validation, and fallback behavior in `docs/installation-administration.md`. Verify the documented requests, responses, and precedence rules match the route tests and handler contract.

## 3. Integration checks

- [x] 3.1 Run `cargo test -p lemmy_api_routes --test installation` and `cargo test -p lemmy_email` and verify all new and existing SMTP tests pass.
- [x] 3.2 Run `cargo fmt --check` and `cargo clippy -p lemmy_api_routes -p lemmy_routes -p lemmy_db_views_site --tests`, then verify there are no new warnings or formatting errors.
