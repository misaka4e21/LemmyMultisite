# Proposal

## Why

The admin security view from `add-admin-user-security-api` reads active login tokens. Once a user logs out or an administrator revokes the sessions, the IP evidence disappears. Security investigations also need a record of who revoked sessions or reset a second factor, and that record needs a store separate from the public modlog.

## What Changes

- Record a registration IP when a local account is created and update a last-seen IP on every successful login or OAuth login.
- Add a per-account IP history with first-seen and last-seen timestamps. Keep it bounded by a site-level retention count.
- Backfill last-seen IPs and IP history from existing login tokens. Existing accounts keep a null registration IP because their first login token is not proof of registration address.
- Extend the admin security summary with the registration IP and IP history.
- Extend the admin user list with a registration-IP filter.
- Add an admin-only action log with site, actor, target, action, reason, and timestamp fields. Record session revocation and TOTP reset entries.
- Add a site-scoped admin endpoint for reading action log entries with filters for target account, action kind, and cursor paging.
- Return IP history and action logs only to site administrators. Store only the action context allowed by the audit specification.

## Capabilities

### New Capabilities

- `multisite/user-ip-history`: Record registration, last-seen, and bounded per-account IP history for local accounts.
- `multisite/admin-action-audit`: Record and read site-scoped administrator security actions.

### Modified Capabilities

- `multisite/site-administration`: Extend the admin security summary and user filters with persisted registration IP and IP history.

## Impact

This change depends on `add-admin-user-security-api` for the security summary, session revocation, and TOTP reset actions. It affects local-user schema and forms, registration and login handlers, OAuth registration and login, admin security handlers, the admin route tree, and API tests. It adds two tables and a site-level retention setting, and it changes generated TypeScript types. Historical Discourse IP and audit import remains outside this change.
