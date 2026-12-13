# Proposal

## Why

A site administrator can see an abusive address after the fact but cannot stop future registrations or logins from it. There is also no way to limit administrator logins to an approved network. Both controls need to respect the site boundary so one site administrator cannot change access for another site.

## What Changes

- Add site-owned screened IP rules with `block`, `allow`, and `allow_admin` actions. Rules accept a single address or a CIDR range.
- Add site administrator endpoints to list, create, update, and delete screened IP rules. IDs from another site resolve as not found.
- Block matching addresses during password registration, password login, and OAuth login. A blocked request creates no account and issues no token.
- Let a more specific `allow` rule override a broader `block` rule.
- Add a site-level administrator IP allowlist flag. When enabled, a site administrator must log in from an address covered by an `allow_admin` rule.
- Prevent enabling the administrator allowlist without at least one `allow_admin` rule, and prevent removing the last such rule while the allowlist is enabled.
- Count rule matches and record the last match time.
- Record screened IP rule changes in the administrator action log.

## Capabilities

### New Capabilities

- `multisite/ip-screening`: Manage site-scoped IP rules and enforce them for registration, login, and administrator login.

### Modified Capabilities

- `multisite/site-administration`: Add the administrator IP allowlist flag to the site configuration boundary.

## Impact

This change depends on `add-user-ip-history-and-audit` for the administrator action log. It affects local-site schema and forms, the site edit API, registration and login handlers, OAuth login, the admin route tree, and API tests. It adds a screened IP table, an action enum, a site setting, and new API types. Installation-wide rules, GeoIP lookup, and Discourse screened-IP import are outside this change.
