# Proposal

## Why

Site administrators can list and inspect local accounts, but they cannot see where an account has signed in, force a compromised account out, or reset a lost second factor. That leaves account takeover response dependent on the affected user still having access to their own session.

## What Changes

- Add a site-scoped admin security view for one local account. It returns the account's TOTP state, active login sessions with stored IP and user-agent text, and the most recent login IP.
- Add an admin action that revokes every normal login session for a local account. Feed-only tokens are revoked with the same action so a compromised account cannot keep using a long-lived feed token.
- Add an admin action that disables TOTP for a local account. The action clears both the secret and the enabled flag.
- Extend the admin user list with an exact or CIDR `ip` filter and a `same_ip_person_id` filter. Add a same-IP lookup endpoint that returns other local accounts on the current site.
- Normalize client IP text before writing login tokens, and add an index that supports per-user session ordering and IP lookup.
- Keep every new read and write inside the request tenant. A target that belongs to another site resolves as not found.
- Require the acting site administrator to be a higher administrator than the target before a session revocation or TOTP reset.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/site-administration`: Add site-scoped admin user security reads, session revocation, TOTP reset, and IP or same-IP user filtering.

## Impact

Affected code includes the admin user list and detail handlers, admin user routes, `LocalUserQuery`, `LoginToken` query helpers, the shared client-IP extraction path, and a database migration for the login-token index and stored IP normalization. API tests and generated TypeScript types will change. Audit logging, persistent IP history, and IP blocking are handled by later changes.
