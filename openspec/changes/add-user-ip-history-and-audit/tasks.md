# Tasks

## 1. Schema and models

- [ ] 1.1 Add a migration for `local_user.registration_ip`, `local_user.last_ip`, `local_site.ip_history_limit`, `user_ip_history`, and `admin_action_log` with foreign keys, cascade rules, and query indexes. Verify with `cargo test -p lemmy_db_schema local_user` and inspect the generated schema.
- [ ] 1.2 Add the `IpAddr` fields to `LocalUser` with serialization skipped, extend the insert and update forms, and add the `UserIpHistory` and `AdminActionLog` source types. Verify the schema and model tests compile with the new fields.
- [ ] 1.3 Add `ip_history_limit` to the site create and edit requests with a 0 to 100 validation range. Verify site create and edit API tests reject negative and oversized values and persist a valid value.
- [ ] 1.4 Backfill `last_ip` from the latest non-feed token and create history rows from distinct non-feed token addresses. Verify a migration test leaves `registration_ip` empty for existing accounts.

## 2. IP capture and retention

- [ ] 2.1 Set `registration_ip` during password registration and OAuth registration from the shared client-address parser. Verify both registration tests assert the stored address and the invalid-address case stores null.
- [ ] 2.2 Add a login IP recorder that updates `local_user.last_ip` and upserts `user_ip_history` with first-seen and last-seen times. Verify repeated-address and new-address tests produce the expected rows.
- [ ] 2.3 Apply the site history limit after each history update and delete the least recently seen overflow rows. Verify a limit of zero skips new rows and a limit of two keeps the two most recent addresses.
- [ ] 2.4 Call the recorder from the common token generation path when a tenant site view is available, and verify password login, OAuth login, and password change update the account IP without blocking session creation when no tenant exists.

## 3. Administrator action audit

- [ ] 3.1 Add the action kind enum, audit insert helper, and paged read query. Verify database tests cover actor and target snapshots, action filtering, target filtering, and cursor order.
- [ ] 3.2 Wrap session revocation and its audit insert in one transaction. Verify a successful revocation leaves one audit entry and a forced audit failure leaves the target's tokens intact.
- [ ] 3.3 Wrap TOTP reset and its audit insert in one transaction. Verify a successful reset leaves one audit entry and a forced audit failure leaves the TOTP state unchanged.
- [ ] 3.4 Add `GET /api/v4/admin/security_logs` with target person, action, cursor, and limit filters. Verify an administrator reads current-site entries, a non-administrator is rejected, and another site's entries are absent.

## 4. Admin reads and filters

- [ ] 4.1 Extend the account security summary with `registration_ip`, `last_ip`, and retained history rows. Verify the summary test checks first-seen and last-seen times and a cross-site target still resolves as not found.
- [ ] 4.2 Extend the admin user list with a registration-IP filter and reuse the typed address comparison. Verify exact match, CIDR match, no-match, and cross-site isolation cases.
- [ ] 4.3 Verify the existing session-IP filters still work after the account fields are added, including feeds excluded from session matches.

## 5. Integration checks

- [ ] 5.1 Run `./scripts/test.sh lemmy_api admin_user` and verify the admin security, audit, and filter tests pass against two sites.
- [ ] 5.2 Run `./scripts/test.sh lemmy_api login` and verify password and OAuth login IP recording tests pass.
- [ ] 5.3 Run `cargo test -p lemmy_db_schema --features full` and verify the new tables, forms, and backfill tests pass.
- [ ] 5.4 Run `openspec validate add-user-ip-history-and-audit --strict` and verify the change validates.
