# Design

## Context

This change builds on the typed session addresses from `add-admin-user-security-api` and the administrator action log from `add-user-ip-history-and-audit`. See proposal.md for the motivation and the spec deltas for observable behavior.

Registration and password login already receive the original `HttpRequest`. OAuth login also receives the request. The shared client-address parser from the first change handles forwarded addresses, ports, and bracketed IPv6. Site configuration is stored on `local_site` and edited through `EditSite`.

There is no existing IP screening table or enforcement point. Rate limiting already keys requests by site and client address. Access denial by CIDR rule is new.

## Goals / Non-Goals

**Goals:**

- Let a site administrator manage CIDR rules with block, allow, and administrator-allow actions.
- Block registration and login from matching addresses.
- Let a more specific rule override a broader rule.
- Restrict site administrator login to approved ranges when the site enables that policy.
- Record rule changes in the administrator action log.

**Non-Goals:**

- Installation-wide or cross-site IP rules.
- GeoIP, ASN lookup, reverse DNS, or country blocking.
- Blocking every authenticated request by address. Enforcement happens at registration and login.
- Importing Discourse screened IP rows.
- Automatic lockout recovery for a site that loses its last allowed administrator network.

## Decisions

### Store rules as site-owned CIDR rows

Add `screened_ip` with `id`, `local_site_id`, `ip_address cidr`, `action`, `match_count`, `last_match_at`, `created_at`, and `updated_at`. The unique key is `(local_site_id, ip_address)`. The action enum has `block`, `allow`, and `allow_admin`.

A CIDR column lets PostgreSQL apply containment and prefix-length ordering without parsing text at query time. A single address is stored as a host route, `/32` for IPv4 and `/128` for IPv6. The API canonicalizes input with `ipnet` before writing.

Alternative considered: store text and cast during matching. Invalid rows or malformed input would turn a login check into a database error.

### Match the longest prefix and let allow beat block

Enforcement selects the matching rule with the largest `masklen(ip_address)`. A `block` result rejects the request. An `allow` result permits it. An `allow_admin` result permits it for regular users and satisfies the administrator allowlist for administrators.

This makes a narrow exception possible inside a broad block, which is the common case for a shared address range with one abusive host.

Alternative considered: apply any matching block regardless of specificity. That makes exceptions impossible without splitting the broad range into many rows.

### Enforce rules at registration and login

Password registration checks the rule before creating the account. Password login checks the rule before user lookup, then checks the administrator allowlist after credentials and TOTP succeed. OAuth login checks the rule before exchanging or accepting the login, then applies the administrator allowlist after the account is known.

The rules apply when a session starts or an account is created. Revoking existing sessions remains a separate administrator action.

Alternative considered: add a per-request middleware. That adds a database or cache lookup to every API call and changes the meaning of an active session.

### Use an explicit administrator allowlist flag

Add `local_site.admin_ip_allowlist_enabled` with a default of false. When enabled, a site administrator login requires an `allow_admin` match. Non-administrators ignore the flag.

The site edit handler rejects enabling the flag when the site has no `allow_admin` rule. The rule update and delete handlers reject removing or changing the last `allow_admin` rule while the flag is enabled. These guards prevent the most common configuration lockout.

Alternative considered: enforce the allowlist whenever any `allow_admin` row exists. Adding the first row would silently lock out every administrator outside it.

### Count matches without delaying the decision

After the enforcement decision, a background task increments `match_count` and sets `last_match_at` for the matched rule. The allow or deny result is returned before the counter update runs.

The first version queries the table on each registration or login. The site and CIDR indexes keep that lookup small. Add a cache only if measurements show a problem.

Alternative considered: update the counter inside the login transaction. That adds a write to every login and makes unrelated counter failures visible to users.

### Audit rule changes in the existing administrator action log

Create, update, and delete operations run in a transaction with an `admin_action_log` insert. The action kind gains `create_screened_ip`, `update_screened_ip`, and `delete_screened_ip`. Details store the previous and new range or action. Rejected requests write no entry.

This reuses the site-scoped audit read from the prior change. Rule changes are recorded in `admin_action_log`.

### Expose a small administrator CRUD surface

Add these routes under the existing admin scope.

```text
GET    /api/v4/admin/screened_ips
POST   /api/v4/admin/screened_ips
PUT    /api/v4/admin/screened_ips/{id}
DELETE /api/v4/admin/screened_ips/{id}
```

The list accepts an address or CIDR filter and returns overlapping rules, ordered by match count and last match time. Responses include the canonical range, action, match count, last match time, and creation time. All handlers require `is_admin` and the current site.

Alternative considered: a single replace-all endpoint. Per-rule CRUD gives stable IDs, clearer audit entries, and simpler conflict handling.

## Risks / Trade-offs

- [A site can lock out all of its administrators with a bad allowlist] -> Require at least one rule before enabling, reject removal of the last rule, and document that installation operators may need database access to recover a lost network.
- [Shared NAT or campus ranges can affect many users] -> Support narrow `allow` exceptions and show match counts so administrators can see which rule is active.
- [Forwarded addresses can be spoofed when proxy headers are trusted from an untrusted peer] -> Use the same client-address path as rate limiting and document the proxy boundary.
- [Overlapping rules can be confusing] -> Define longest-prefix matching in the API response and tests, and return the canonical stored range.
- [Counter writes add background work on every match] -> Keep the update best-effort and limited to one matched row.

## Migration Plan

1. Apply `add-user-ip-history-and-audit` so the action log exists.
2. Add the action enum values, `screened_ip` table, indexes, and `local_site.admin_ip_allowlist_enabled`.
3. Deploy the CRUD routes, enforcement checks, and site edit validation.
4. Verify with two sites that each site keeps its own rules and that a narrow allow exception works inside a broader block.

Rollback removes the routes and enforcement checks. The table can remain without effect, or be dropped after a backup.
