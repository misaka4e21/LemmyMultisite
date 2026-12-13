# Design

## Context

This change builds on `add-admin-user-security-api`. That change adds typed session addresses, the account security read, session revocation, and TOTP reset. See proposal.md for the motivation and the spec deltas for observable behavior.

Current login data lives in `login_token` and is deleted when a session is revoked. Account creation happens in two places, password registration and OAuth registration, and both receive the original `HttpRequest`. Normal login and OAuth login both call `Claims::generate`, which already extracts the client address for the session row.

The public `modlog` records moderation and some administrator actions, but its entries are visible to ordinary users. Security actions and IP data need a separate store.

## Goals / Non-Goals

**Goals:**

- Keep registration and last-seen addresses after a session is deleted.
- Keep a bounded per-account address history with first-seen and last-seen times.
- Extend the admin security read and user filters with persisted IP fields.
- Record session revocation and TOTP reset in a site-scoped administrator audit log.
- Let site administrators read and filter that log.

**Non-Goals:**

- Import historical Discourse IP history or staff action logs.
- Record every administrator action in the new log. This change covers the security actions from the prior change.
- Add global or installation-wide IP policy.
- Add GeoIP, reverse DNS, or suspicious-login detection.

## Decisions

### Keep IP columns off the general local-user serializer

Add `registration_ip` and `last_ip` columns to `local_user`, but mark both fields `#[serde(skip)]` in the `LocalUser` struct. The admin security response reads them explicitly. This avoids adding personal network data to every endpoint that returns `LocalUserView`.

The insert form gains `registration_ip`. The update form gains `last_ip`. Site provisioning and test helpers continue to use defaults, so they store null values.

Alternative considered: add the fields to `LocalUserView`. That would expose them in account settings and registration-application responses, which the specs do not require.

### Record registration and login addresses at their existing boundaries

Password registration and OAuth registration set `registration_ip` in the insert form from the shared client-address parser. They already have the request and the tenant.

Normal login, OAuth login, password change, and site-setup session creation all pass through `Claims::generate`. That function records the session IP in both the text and typed columns from the prior change. It then calls a best-effort `record_login_ip` helper that updates `local_user.last_ip` and the history table when the current tenant is available.

The helper stays best-effort because `Claims::generate` is also used in tests and bootstrap paths without a tenant site view. Production login and registration paths always have a tenant. A missing tenant skips the account-level IP update while session creation continues.

Alternative considered: add a local-site parameter to every `Claims::generate` call. That touches tests, session middleware, password change, and setup code without changing behavior.

### Bound history with a site-level count

Add `local_site.ip_history_limit` with a default of 10 and a validation range of 0 to 100. Zero disables new history rows. The history update upserts on `(user_id, ip_address)`, then deletes rows beyond the most recently seen limit.

The history table stores `first_seen_at`, `last_seen_at`, and a foreign key to `local_user` with cascade delete. The user ID already determines the site, so a separate site column would duplicate ownership.

Alternative considered: use an installation setting. Sites can have different retention needs, and the rest of account policy is already site-scoped.

### Backfill from login sessions

The migration sets `last_ip` from the latest non-feed login token per account and inserts one history row per distinct non-feed session address. It leaves `registration_ip` null for existing accounts because the earliest token does not prove when or where registration happened.

The backfill uses the typed address column from the prior change where available. Rows without a parseable address are skipped. The migration can run after the prior change has populated or backfilled that column.

Alternative considered: set every existing registration IP from the earliest token. That would invent a value the system never recorded.

### Use a separate administrator action log

Add `admin_action_log` with these fields: `id`, `local_site_id`, `actor_person_id`, `actor_name`, `target_person_id`, `target_name`, `action`, `reason`, `ip_address`, `details`, and `created_at`. Actor and target person references use `ON DELETE SET NULL`, while the name snapshots remain so entries survive account deletion.

The action kind is a database enum with `logout_user` and `disable_2fa` for this change. Later changes add screened-IP kinds. Details are JSONB and must not contain tokens, secrets, passwords, or request bodies.

Security actions are stored only in `admin_action_log`.

Alternative considered: extend `modlog` with visibility flags. That would require every modlog query and every client to understand visibility, and a mistake would expose security records to the public view.

### Make audit writes part of the action transaction

Session revocation deletes tokens and inserts the audit entry in one transaction. TOTP reset updates the account and inserts the audit entry in one transaction. A failed audit insert rolls back the action, so a successful response always has a matching audit entry.

This requires connection-level helpers rather than the existing pool-level convenience functions. The handlers open a connection, run the action, insert the audit row, and commit.

Alternative considered: write the audit entry after the action and log failures. That can leave a security change with no record, so the log would be incomplete.

### Read the audit log through a site-scoped paged view

Add `GET /api/v4/admin/security_logs` with optional `target_person_id`, `action`, `page_cursor`, and `limit` filters. The query filters `admin_action_log.local_site_id` first, then applies the optional filters and cursor pagination.

The response includes actor and target IDs and name snapshots, action, reason, IP, details, and time. It is available only through `is_admin` and the current tenant.

Alternative considered: return raw table rows. That would expose internal columns and make later response changes harder.

## Risks / Trade-offs

- [IP history increases personal data retention] -> Use a site-level limit, default to a small count, allow zero, and keep reads administrator-only.
- [Best-effort account IP updates can miss a last IP when no tenant is attached] -> Production request paths always attach a tenant. Tests and bootstrap paths do not need account-level history.
- [Audit name snapshots can disagree with a renamed account] -> The snapshot records the name at action time, which is the useful value for an audit trail.
- [History pruning adds writes to the login path] -> Keep the limit small and update only the rows needed for the current address before deleting overflow rows.
- [A migration over many login tokens can take time] -> Backfill in bounded statements, keep the new columns nullable, and deploy during a maintenance window.

## Migration Plan

1. Apply the prior change so typed session addresses exist.
2. Add `local_user.registration_ip`, `local_user.last_ip`, `local_site.ip_history_limit`, `user_ip_history`, and `admin_action_log`.
3. Backfill `last_ip` and history from non-feed login tokens.
4. Deploy code that records IPs, writes audit entries, and serves the new read routes.
5. Verify with two sites that history and audit reads stay within each tenant.

Rollback removes the new routes and code paths. Dropping the new columns and tables loses the persisted IP history and audit entries, so take a backup before rollback if those records are needed.
