# Tasks

## 1. Schema and rule model

- [ ] 1.1 Add the `screened_ip_action` enum, `screened_ip` table, unique and lookup indexes, and `local_site.admin_ip_allowlist_enabled`. Verify with `cargo test -p lemmy_db_schema screened_ip` and inspect the generated schema.
- [ ] 1.2 Add the `ScreenedIp` source type, insert and update forms, CIDR Diesel wrapper, and response view. Verify the model tests compile and serialize a canonical range.
- [ ] 1.3 Add `admin_ip_allowlist_enabled` to the site create and edit requests and forms with a default of false. Verify site create and edit tests persist the flag.

## 2. Rule management API

- [ ] 2.1 Add list, create, update, and delete handlers behind `is_admin` and the current site. Verify each handler accepts a current-site rule and rejects a rule ID from another site as not found.
- [ ] 2.2 Canonicalize single addresses to host routes and normalize CIDR host bits before writing. Verify invalid input is rejected and an equivalent range is stored once.
- [ ] 2.3 Add the address or CIDR list filter with overlap matching. Verify a filter returns the expected overlapping rules and orders them by match count and last match time.
- [ ] 2.4 Wrap each create, update, and delete in a transaction with an `admin_action_log` insert. Verify successful changes create one audit entry and rejected changes create none.

## 3. Enforcement

- [ ] 3.1 Add a site-scoped match query that selects the longest matching prefix and returns its action. Verify block, allow, allow_admin, and no-match cases with overlapping ranges.
- [ ] 3.2 Add block checks to password registration, password login, and OAuth login before the account or token is created. Verify blocked registration leaves no account and blocked login issues no token.
- [ ] 3.3 Add the administrator allowlist check after credentials and TOTP succeed. Verify an unlisted administrator is rejected when the flag is enabled, a covered administrator succeeds, and a non-administrator is unaffected.
- [ ] 3.4 Increment the matched rule's count and last match time in a background task. Verify a block match and an allow match update the counter without changing the login result when the counter write fails.

## 4. Configuration safeguards

- [ ] 4.1 Reject enabling `admin_ip_allowlist_enabled` when the site has no `allow_admin` rule. Verify the flag stays disabled and the response is an error.
- [ ] 4.2 Reject deleting the last `allow_admin` rule while the flag is enabled. Verify the rule remains and the flag remains enabled.
- [ ] 4.3 Reject changing the last `allow_admin` rule to another action while the flag is enabled. Verify the rule keeps its action.

## 5. Integration checks

- [ ] 5.1 Run `./scripts/test.sh lemmy_api screened_ip` and verify rule CRUD, audit, and site isolation tests pass.
- [ ] 5.2 Run `./scripts/test.sh lemmy_api login` and verify blocked registration, blocked login, OAuth blocking, and administrator allowlist tests pass.
- [ ] 5.3 Run `./scripts/test.sh lemmy_api site` and verify site edit flag validation tests pass.
- [ ] 5.4 Run `openspec validate add-site-ip-screening --strict` and verify the change validates.
