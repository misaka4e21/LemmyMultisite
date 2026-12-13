# Tasks

## 1. Session address storage

- [ ] 1.1 Add a migration that creates `login_token.ip_address` as nullable `inet`, backfills it from parseable `ip` text, and adds indexes on `(user_id, published_at)` and `ip_address`. Verify with `cargo test -p lemmy_db_schema login_token` and inspect the generated schema.
- [ ] 1.2 Add the Diesel `inet` wrapper for `std::net::IpAddr` and a shared client-address parser that handles IPv4, IPv6, IPv4 with port, and bracketed IPv6 with port. Verify unit tests cover each form and an unparsable value.
- [ ] 1.3 Update `Claims::generate` to write the existing text field and the typed address from the shared parser. Verify login and OAuth token creation tests assert both columns.
- [ ] 1.4 Add `LoginToken` queries for ordered non-feed sessions, latest non-feed IP, and existence by exact address or CIDR. Verify database tests cover feed-only exclusion, ordering, exact match, and range match.
- [ ] 1.5 Add the `ipnet` workspace dependency and parse IP filters as a single address or CIDR before querying. Verify invalid input is rejected and a valid range is accepted.

## 2. Account security read

- [ ] 2.1 Add response types for the security summary, session rows, and last IP in `lemmy_db_views_local_user`. Verify the types compile and export in the generated TypeScript bindings.
- [ ] 2.2 Add `admin_get_user_security` behind `is_admin` and `LocalUserView::read_person_for_site`. Verify an API test returns TOTP state, email state, sessions, and last IP for a current-site account.
- [ ] 2.3 Add tests for a non-administrator and a cross-site target. Verify both requests fail without returning target data.
- [ ] 2.4 Register `GET /api/v4/admin/users/{person_id}/security` and verify the route reaches the handler in the API route test.

## 3. Session revocation and TOTP reset

- [ ] 3.1 Add `admin_logout_user` using `LoginToken::invalidate_all`. Verify a valid token for the target fails on the next authenticated test request and a token for another account still works.
- [ ] 3.2 Add `admin_disable_user_totp` using `LocalUser::update_for_site` with the secret cleared and the flag disabled. Verify an enabled account becomes disabled and a second call succeeds without further change.
- [ ] 3.3 Apply the site target lookup and `is_higher_admin_check` to both actions. Verify a cross-site target is not found and a lower-ranked administrator cannot modify a higher-ranked target.
- [ ] 3.4 Register both admin action routes and verify they reject a non-administrator before any write.

## 4. IP and same-IP user filters

- [ ] 4.1 Extend `AdminListUsers` and `LocalUserQuery` with `ip` and `same_ip_person_id`. Verify exact address, CIDR range, no-match, and combined search plus filter cases in the local-user query tests.
- [ ] 4.2 Resolve a same-IP target through the current site before building the list query. Verify a cross-site target returns not found and never reaches the user query.
- [ ] 4.3 Add the same-IP lookup response and handler, reusing the list predicate and excluding the target account. Verify the returned page and total contain only current-site accounts.
- [ ] 4.4 Register `GET /api/v4/admin/users/{person_id}/same_ip` and verify pagination and total count through an API test.

## 5. Integration checks

- [ ] 5.1 Run `./scripts/test.sh lemmy_api admin_user` and verify the admin user API tests pass against two sites.
- [ ] 5.2 Run `cargo test -p lemmy_db_views_local_user --features full` and verify the list query, same-IP, and pagination tests pass.
- [ ] 5.3 Run `openspec validate add-admin-user-security-api --strict` and verify the change validates.
