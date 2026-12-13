# Design

## Context

The current admin user API has a list and a detail read. Both are already site-scoped through `LocalUserView::read_person_for_site` or `LocalUserQuery`. See proposal.md for the motivation and the spec delta for observable behavior.

Login state already provides most of the needed data. `Claims::generate` records the client address and user agent in `login_token`, and `Claims::validate` checks that token row on every authenticated request. Deleting a row therefore revokes the session immediately. `LoginToken::invalidate_all` already deletes both normal and feed-only tokens for a user.

The main gaps are read models and query support. `LocalUserView` has no IP field. `login_token.ip` is raw text, so it may contain a port or bracketed IPv6 and cannot safely participate in CIDR comparison. `AdminListUsers` and `LocalUserQuery` only support search, ban state, sort, and cursor paging.

## Goals / Non-Goals

**Goals:**

- Add a site-scoped security read for one local account, including active non-feed sessions and the latest session IP.
- Add administrator actions for revoking all sessions and disabling TOTP.
- Add IP and same-IP filters to the admin user list and a same-IP lookup endpoint.
- Make stored session addresses suitable for exact and CIDR comparison without breaking existing token reads.
- Reuse the existing admin authorization and higher-administrator checks.

**Non-Goals:**

- Add persistent IP history, audit logging, GeoIP lookup, or IP blocking. Later changes cover those.
- Add per-session revocation. The first version revokes every session for the target account.
- Change the login token format, JWT validation flow, or feed token behavior.
- Add a new administrator role or let installation administrators manage site users.

## Decisions

### Add a separate security read

Add `GET /api/v4/admin/users/{person_id}/security` with a new response type. Keep `GET /api/v4/admin/users/{person_id}` unchanged.

The existing detail endpoint returns `LocalUserView`, and changing that shape would force every client and generated TypeScript type to handle new nested fields. A separate read also lets the security response grow later without widening the general user detail contract.

The response contains the target `LocalUserView`, a boolean TOTP state, a boolean email verification state, a boolean accepted application state, the latest session IP, and a list of non-feed sessions ordered by login time descending. Session rows include the login time, stored IP text, and user agent. The token itself stays hidden because `LoginToken.token` is already `#[serde(skip)]`.

Alternative considered: add a `security` object to `LocalUserView`. That would mix general account data with an admin-only security read and would expose the object anywhere `LocalUserView` is serialized.

### Store a typed address beside the existing IP text

Add a nullable `login_token.ip_address inet` column and keep `login_token.ip` text for display and backward compatibility. New logins write both fields. A migration backfills `ip_address` only for rows whose text parses as an address. Invalid existing text is left with a null typed value.

Using the text column directly for CIDR matching would require casts that fail on malformed historical values. Changing the text column to `inet` in place would either fail the migration or lose rows. A second typed column gives the query path a stable type and keeps the existing serialized field.

The typed column uses a small Diesel wrapper around `std::net::IpAddr`. The wrapper implements the PostgreSQL `inet` SQL type and serializes as a string in API responses.

### Normalize client addresses at the login boundary

Add one shared helper that reads the request's forwarded client address and returns a parsed address. It accepts a bare IPv4 address, a bare IPv6 address, an IPv4 address with a port, and a bracketed IPv6 address with a port. The helper returns `None` for an address it cannot parse.

`Claims::generate` uses the helper for both the text and typed columns. The existing rate-limit key parser stays in place because it groups IPv6 addresses into /64 prefixes, while session storage needs the full address.

Alternative considered: reuse the rate-limit parser. That parser deliberately groups IPv6 addresses into four 16-bit segments, which would make same-IP and CIDR lookups less precise.

### Use existence subqueries for IP filters

Extend `AdminListUsers` and `LocalUserQuery` with `ip` and `same_ip_person_id`. The list handler resolves and validates a same-IP target through the current site before building the query.

For an exact address or CIDR, the query adds an `EXISTS` predicate against non-feed `login_token` rows whose `ip_address` matches. The handler parses the filter with `ipnet::IpNet` and rejects invalid input. PostgreSQL `inet` containment handles both cases. The site filter on `local_user` stays outside the subquery. For a same-IP target, the handler reads the target's latest non-feed address and binds it as the filter value. The target person ID is excluded from the result.

The same-IP lookup endpoint reuses the same predicate and returns a bounded page of `LocalUserView` rows plus a total count.

Alternative considered: join `login_token` directly and use `DISTINCT`. That complicates cursor pagination and can produce duplicate users before deduplication. An existence predicate keeps one row per local user.

### Reuse existing authorization and revocation primitives

All new handlers call `is_admin`. They read the target through `LocalUserView::read_person_for_site` with the tenant's local site ID. Session revocation and TOTP reset call `LocalUser::is_higher_admin_check` before writing.

Session revocation calls `LoginToken::invalidate_all`. TOTP reset calls `LocalUser::update_for_site` with `totp_2fa_secret: Some(None)` and `totp_2fa_enabled: Some(false)`. The update succeeds when TOTP is already disabled, which keeps retries safe.

Alternative considered: delete the target account or change its password. Those actions are broader than the requested controls and belong to separate account lifecycle work.

### Keep the session list bounded

The security read returns at most 100 non-feed sessions. The database query orders by `published_at` descending and uses the new `(user_id, published_at)` index. A separate paging endpoint is unnecessary for the first version because account session counts are normally small and the admin view needs the latest state.

## Risks / Trade-offs

- [Forwarded addresses can be spoofed when the process trusts proxy headers from an untrusted peer] -> Keep the existing proxy trust model used by rate limiting and document that deployments must terminate untrusted traffic before the proxy. Session storage uses the same proxy trust boundary as rate limiting.
- [IP data is personal data] -> Return it only to site administrators for accounts on their site, and keep it out of general user serialization and modlog entries.
- [The typed and text columns can drift if one write path is missed] -> Write both fields in one helper and backfill valid rows in the migration. Add tests for login and OAuth token creation.
- [A same-IP result can imply a relationship between accounts] -> Keep the query inside the current site and return only local accounts. This matches the existing site boundary.
- [The migration can be large on an installation with many login tokens] -> Backfill in one statement with a safe parse guard, deploy during a maintenance window, and keep the typed column nullable so old code can run during rollout.

## Migration Plan

1. Add `login_token.ip_address inet`, the `(user_id, published_at)` index, and the `(ip_address)` index.
2. Backfill `ip_address` from `ip` where the text parses as an address.
3. Deploy code that writes both fields and exposes the new routes.
4. Verify session reads, IP filters, revocation, and TOTP reset against two sites.

Rollback removes the new routes and the typed column usage. The old text column remains populated, so existing login data and session listings continue to work.
