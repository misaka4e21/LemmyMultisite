# Design

## Context

The installation administration routes live under `/api/v4/installation`, but the whole Actix application resolves a tenant before routing. `TenantMiddleware` rejects a request when Host does not match an enabled `local_site`, and `TenantFederationMiddleware` expects a tenant extension. The API rate limiter falls back to `LocalSiteId(1)` when no tenant extension exists. As a result, the installation API works only while at least one enabled site exists and only when the caller supplies that site's Host.

Installation authentication is a stateless one-day JWT with no session row. The JWT validator checks the scope but does not check that the administrator row still exists. Site lifecycle helpers invalidate some caches, while federation configuration is built once at startup. `SendManager` and scheduled tasks iterate `SiteView::read_all`, which includes disabled sites. Site removal relies on foreign-key cascades and can fail on `media_content_reference.serving_site_id`, whose foreign key uses `ON DELETE NO ACTION`. Hostname changes trust cached content counters instead of actual rows.

The remaining installation features have no storage or API. Site blocklists are site-scoped, the media deletion queue has no failure state, and `LocalSite.smtp_connection` is serialized by public site responses. See `proposal.md` for motivation and the capability deltas for observable requirements.

## Goals / Non-Goals

**Goals:**

- Serve installation administration routes without tenant resolution and with authentication and rate limiting that do not depend on a site row.
- Keep site lifecycle state consistent across request routing, caches, scheduled tasks, federation workers, and startup bootstrap.
- Give installation administrators account management, revocable sessions, installation email settings, a global instance denylist, media queue controls, and an audit trail.
- Remove credentials from API responses without breaking site administration workflows.
- Keep the new tables and APIs compatible with existing sites, site users, and site administrators.

**Non-Goals:**

- Change site-level moderation, community controls, or site settings editing.
- Make database, pict-rs, object storage, bind address, worker counts, or logging mutable at runtime. The settings API reports their configured state as read-only.
- Add installation-wide person bans or a global URL blocklist. The global denylist covers remote instance domains.
- Add a soft-delete retention window or content migration for removed sites.
- Provide a deployment administration frontend.

## Decisions

### Route installation requests without a tenant

Recognize the installation administration prefix in one shared helper, `/api/v4/installation`, including the exact path and its descendants. `TenantMiddleware` passes these requests through without reading Host or creating a `TenantContext`. `TenantFederationMiddleware` passes through when no tenant extension exists. `SessionMiddleware` skips site session parsing when no tenant context is present and marks installation responses `Cache-Control: no-store`.

Installation handlers continue to receive the base Actix `Data<LemmyContext>`, which already contains the database pool, HTTP clients, secret, and rate limiter. They use `InstallationAdminAuth` for authorization. Login remains the only unauthenticated installation route. The route configuration and middleware must not fall back to `LocalSiteId(1)` or any site rate-limit row.

Use a dedicated installation rate-limit scope with fixed conservative limits, keyed by client IP. Give login a stricter bucket than authenticated administration calls. The rate-limit input resolver selects this scope for installation paths before the shared `/api/v4` message limiter can charge site 1. The rate-limit backend can use a reserved synthetic scope that cannot collide with a database site ID, and the server initializes its configuration at startup without reading a `local_site` row. This replaces the current fallback to site 1.

An alternative is to require a dedicated administration hostname. That model gives cleaner cookie and network isolation, but it needs a new DNS name, TLS certificate, proxy block, and configuration before a deployment can create its first site. The current proxy forwards `/api/` to Lemmy for every host, so path-based bypass keeps the existing deployment working. Access can still be restricted at the reverse proxy when an operator wants host isolation.

### Persist installation administrator sessions

Add `installation_admin_session` with the administrator ID, a unique session identifier, creation and expiry times, revocation time, client address, and user agent. The JWT contains the administrator ID, session identifier, scope, issued-at time, and expiry. Its issuer is a stable installation constant rather than a site hostname.

`InstallationAdminAuth` validates the signature, scope, and expiry, then loads the session and administrator row. A missing, expired, or revoked session is rejected. A deleted administrator cannot use an existing token because the session foreign key cascades and the administrator row is also checked.

Login creates a session row before returning the token. Logout revokes the current session. Password change verifies the current password, validates the new password with the shared 10 to 60 character policy, updates the hash, and revokes every session for that administrator. Deleting an administrator cascades its sessions. The API prevents deleting the currently authenticated administrator and deleting the last remaining administrator.

Add `GET /api/v4/installation/me`, `POST /api/v4/installation/logout`, `PUT /api/v4/installation/password`, `GET /api/v4/installation/admins`, `POST /api/v4/installation/admins`, and `DELETE /api/v4/installation/admins/{id}`. Responses omit password hashes. Login and administrator creation use the shared password length check. Invalid username or password returns the same error text, and the login rate limit reduces password guessing.

An alternative is to add a token version integer to `installation_admin` and keep tokens stateless. That supports revoking every session after a password change, but it cannot revoke one logout session without a deny list. A session table matches the existing site `login_token` model and supports per-session revocation.

### Refresh site lifecycle state across runtime subsystems

Add installation site routes for listing, detail, enable, disable, hostname change, removal, and removed-site tombstones. Existing routes for site creation, disable, removal, and hostname change keep their paths. Site list and detail responses use a dedicated installation view that contains the site ID, hostname, site name, status, creation time, safe counters, federation state, and whether SMTP is configured, without the SMTP connection string. Disabled sites appear with a disabled status.

Disable updates `local_site.disabled`, commits, invalidates the tenant cache and site view cache, removes the site from active worker membership, and clears the federation config entry. Enable reverses the flag, invalidates the same state, and lets the next worker loop and request build a fresh configuration. Repeated enable or disable calls succeed without affecting other sites.

Hostname change reads actual row existence instead of cached counters. Reject the change when the site owns any local user, local person, community, post, comment, or other local content. Reject a target hostname that matches an enabled or disabled site or a `removed_site` tombstone. An empty disabled site may be renamed. Perform the hostname, `site.ap_id`, inbox URL, and instance domain updates in one transaction, then invalidate old and new tenant entries, the site view cache, the federation config entry, and worker state.

Removal first disables the site and commits that change, so a later failure leaves the site disabled rather than serving again. A second transaction records the removed hostname, clears `media_content_reference` rows where the removed site is the serving site, deletes site-owned references and rows, and removes the site, site actor, and local instance in dependency order. Cleared serving references can queue unshared media objects for deletion through the existing trigger. Shared remote objects and media objects with remaining references stay in place. After commit, invalidate caches and remove worker entries. This removes the foreign-key failure path for cross-site media references.

Startup no longer assumes that one site exists. `setup_local_site` checks `removed_site` before creating the configured bootstrap site, returns no site when that hostname was removed, and also allows startup when existing sites do not include the bootstrap hostname. The HTTP server and background tasks then start without a tenant. Protocol and WebFinger routes are mounted independently of the first site, with a per-site check that rejects those routes when the resolved site has federation disabled. Tenant resolution continues to return 404 for hosts without an enabled site.

### Replace startup federation maps with a dynamic store

Build a shared federation config store keyed by `local_site_id` that can get or build a config from a `SiteView` and invalidate one or all entries. `TenantFederationMiddleware` uses this store and skips requests without a tenant. `SendManager` reads enabled sites from the database on each recheck, obtains configs from the store, starts workers for new sites, and stops workers whose site was disabled or removed. Its loop can run with zero sites and pick up a site created later without restart.

`SiteView` gains an enabled-site reader alongside the all-sites reader. Installation listing uses the all-sites reader. Federation workers, scheduled per-site tasks, and rate-limit refresh use enabled sites. The startup-only federation config lookup and the first-site requirement disappear.

An alternative is to recreate workers only on process restart. That keeps the current static map but violates the site creation and lifecycle requirements and leaves disabled sites sending queue retries.

### Keep installation email settings mutable with clear precedence

Add an `installation_setting` key-value table with an allowlist for runtime settings. The first allowed keys are `smtp_connection` and `smtp_from_address`. Each row records the updating administrator and update time. Clearing a key deletes the row and falls back to the config file.

Email resolution uses site SMTP values first, then the database installation setting, then `Settings.email`. The existing site fields already override the config file. Insert the database lookup between those two layers and keep field precedence independent, so a site can override the connection while inheriting the installation sender.

Read installation email settings through a shared cache loaded from the database at startup and refreshed after a settings update and after a short TTL. Most email call sites are synchronous or run inside detached tasks, so a process cache keeps them simple. The TTL also lets another server process converge without a direct invalidation channel. The supported deployment remains one process and one database.

`GET /api/v4/installation/settings` returns the mutable email fields, whether credentials are configured, the sender address, the value source, and read-only summaries for startup settings. It omits database URLs, pict-rs API keys, and object-storage credentials. `PUT /api/v4/installation/settings/email` updates or clears the two email keys. Request fields distinguish an absent field from an explicit null clear. Validate SMTP URLs and sender addresses before writing. Audit the change without recording the connection string.

An alternative is to expose all fields from `Settings` as writable. Database, pict-rs, object storage, bind, worker, and logging changes require rebuilding clients or restarting workers and have different failure modes. Keeping them read-only avoids partial runtime reconfiguration.

### Apply the installation denylist before site policy

Add `installation_instance_denylist` with a normalized domain, reason, optional expiry, creator, and timestamps. Validate that the domain has no scheme, path, or port, that it is not owned by a local site, and that the reason is non-empty. Allow one row per domain. An expiry reuses the existing expiry validation used by site instance blocks.

Extend cached federation data with the active installation denylist. Update the federation validity check to reject a globally denied domain before checking site blocklists or allowlists. Update outbound worker eligibility so a globally denied instance is treated as disallowed even when a site allowlist contains it. Site administrator unblock calls delete only site rows, so they cannot remove a global entry.

Site federated instance listings SHALL show a globally denied instance as blocked. Site administrator unblock actions continue to affect only site rows and cannot change the global entry.

Add cache invalidation for all site federation data. Creating, removing, or expiring a global entry clears every site's cached policy. A scheduled cleanup removes expired entries, and active policy queries also ignore expired rows so a small cleanup delay cannot block or unblock incorrectly.

Routes are `GET /api/v4/installation/denylist`, `POST /api/v4/installation/denylist`, and `DELETE /api/v4/installation/denylist/{id}`. Responses include the current entries and whether an expiry has passed.

An alternative is to add nullable `local_site_id` rows to `federation_blocklist`. That would mix site and installation ownership in one primary key and complicate every site query and site admin unblock path. A separate table keeps site policy untouched and makes the precedence explicit.

### Record media deletion attempts and expose them to administrators

Add attempt count, last attempt time, and last error columns to `media_deletion_queue`. Move the retry logic into one shared operation used by the scheduled task and the installation API. The operation checks references and the backfill state before contacting pict-rs, deletes the stored alias and media row on success, and records an attempt with an error on failure. A stale queue row whose media row is already gone is removed.

Installation routes list the queue joined with media metadata and trigger a retry for selected media IDs or all pending entries. The list is bounded and paginated. Retry responses report attempted, deleted, and remaining counts. The scheduled task keeps its one-minute cadence. Site removal clears cross-site serving references before deletion, which lets the existing deletion queue handle media without remaining references while leaving shared media intact.

An alternative is to add a manual purge endpoint that removes every reference to one media object. That can break unrelated content and is not needed to diagnose or retry normal cleanup. The queue API covers failed cleanup recovery.

### Store an installation audit trail

Add `installation_audit_log` with the actor administrator, action name, target kind and identifier, timestamp, and a structured detail field. Write an entry inside the same transaction as the mutation where possible, after validation and state change, so rejected requests and no-op requests do not leave entries. For actions that span a disable step and removal transaction, write the removal entry in the removal transaction.

Record successful site create, enable, disable, hostname change, and removal actions, administrator create, delete, and password change actions, installation email setting changes, denylist changes, and media retry actions. Store only allowlisted detail fields. Never write passwords, session identifiers, tokens, SMTP connection strings, or request bodies. `GET /api/v4/installation/audit` returns entries newest first with cursor pagination.

### Redact credentials at the serialization boundary

Stop serializing `LocalSite.smtp_connection` in API responses. The site administration forms still accept the field for create and update. Public `/api/v4/site` responses and installation site views no longer expose it. Installation site views report a boolean configured state and the sender address. The settings view reports credential presence and source instead of the value.

This is a breaking response change for any client that reads `local_site.smtp_connection`. It closes an existing leak because `GetSiteResponse` includes `SiteView` and is available to anonymous clients. No database migration is needed for this field because existing site rows keep their connection values.

## API Surface

| Method | Path | Purpose |
| --- | --- | --- |
| POST | `/api/v4/installation/login` | Create an installation administrator session |
| POST | `/api/v4/installation/logout` | Revoke the current session |
| GET | `/api/v4/installation/me` | Read the current administrator |
| PUT | `/api/v4/installation/password` | Change the current password and revoke sessions |
| GET | `/api/v4/installation/admins` | List installation administrators |
| POST | `/api/v4/installation/admins` | Create an installation administrator |
| DELETE | `/api/v4/installation/admins/{id}` | Delete an installation administrator |
| GET | `/api/v4/installation/sites` | List local sites with lifecycle status |
| GET | `/api/v4/installation/sites/{id}` | Read one local site |
| POST | `/api/v4/installation/sites` | Create a site |
| PUT | `/api/v4/installation/sites/{id}/enable` | Enable a site |
| PUT | `/api/v4/installation/sites/{id}/disable` | Disable a site |
| PUT | `/api/v4/installation/sites/{id}/hostname` | Change an empty site hostname |
| DELETE | `/api/v4/installation/sites/{id}` | Remove a site |
| GET | `/api/v4/installation/removed-sites` | List reserved removed hostnames |
| GET | `/api/v4/installation/settings` | Read safe installation settings |
| PUT | `/api/v4/installation/settings/email` | Update installation email transport |
| GET | `/api/v4/installation/denylist` | List global instance denials |
| POST | `/api/v4/installation/denylist` | Add a global instance denial |
| DELETE | `/api/v4/installation/denylist/{id}` | Remove a global instance denial |
| GET | `/api/v4/installation/media/deletion-queue` | List pending media deletions |
| POST | `/api/v4/installation/media/deletion-queue/retry` | Retry selected or all pending deletions |
| GET | `/api/v4/installation/audit` | List installation administration audit entries |

## Risks / Trade-offs

- [Path-based installation routing makes the API reachable through every proxied host] -> Keep installation authentication separate from site sessions, rate-limit login and administration calls independently, and document that operators can restrict the path at the reverse proxy.
- [Site removal permanently deletes local data] -> Disable first and commit, require an authenticated installation administrator, keep the removal in one transaction, write an audit entry, and reserve the hostname tombstone. Operators can back up the database before removal.
- [Installation email settings contain SMTP credentials in the database] -> Reuse the existing site SMTP storage model, keep values out of responses and logs, validate before storing, and record only redacted audit details. Database access and backups must be protected as they already are for site SMTP settings.
- [Per-process caches can stay stale across multiple server processes] -> Use a short TTL for installation email settings and tenant/config caches, and document that immediate convergence is guaranteed in the supported single-process deployment. A shared invalidation channel is separate work.
- [Existing installation administrator tokens become invalid after sessions are introduced] -> Deployers must sign in again after upgrade. Site user tokens are unaffected.
- [Dynamic worker changes can race with in-flight sends] -> Invalidate config entries and cancel workers for disabled or removed sites before final removal. A worker that was already sending can finish or fail, and no new retry for the inactive site is scheduled.
- [Global denylist entries can break local federation if a local hostname is entered] -> Reject hostnames owned by a local site on create and validate domain input. Deleting the entry restores federation when no site block remains.
- [Expired denylist rows may linger until cleanup] -> Filter expired rows out of active policy checks, invalidate caches on cleanup, and run cleanup on the scheduled task cadence.

## Migration Plan

1. Add reversible migrations for `installation_admin_session`, `installation_setting`, `installation_instance_denylist`, `installation_audit_log`, and the `media_deletion_queue` attempt columns. Existing media queue rows receive zero attempts and null last-attempt fields.
2. Load the new schemas into `lemmy_db_schema_file` and add source and implementation modules for settings, sessions, denylist entries, and audit entries.
3. Deploy the middleware, rate-limit, session, site lifecycle, dynamic federation config, worker, and email resolution changes.
4. Deploy the installation routes and response redaction. Existing installation administrator tokens are rejected until the administrator signs in again. Existing site sessions remain valid.
5. Update the Docker multisite script and documentation to call installation routes without a site Host and to expect the new site detail shape.
6. Run migration forward and backward checks, then verify two-site lifecycle, removal cleanup, global denylist enforcement, media retry, installation settings, and secret redaction with focused tests.

Rollback removes the new routes and code usage. The new tables and attempt columns can remain unreferenced during an emergency rollback, or the paired down migrations can remove them after stopping writes. Restoring the old serialization behavior would re-expose SMTP connection strings, so deployments should keep the redaction change unless they restore a full prior release.
