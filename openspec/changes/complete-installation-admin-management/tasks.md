# Tasks

## 1. Schema and shared data layer

- [x] 1.1 Add reversible migrations for `installation_admin_session`, `installation_setting`, `installation_instance_denylist`, `installation_audit_log`, and the `media_deletion_queue` attempt columns, then update `lemmy_db_schema_file` and verify the forward and reverse migration diff check passes
- [x] 1.2 Add source and implementation types for installation administrator sessions with create, active read, single revoke, and revoke-all operations, then verify tests cover expiry, revocation, and cascade deletion
- [x] 1.3 Add source and implementation types for installation settings with allowlisted get, set, and clear operations, then verify tests cover missing, stored, and cleared values
- [x] 1.4 Add source and implementation types for the installation instance denylist with active and full listing, create, delete, expiry cleanup, and domain normalization, then verify tests cover active filtering and expiry
- [x] 1.5 Add source and implementation types for installation audit entries with insert and cursor listing, plus a shared audit writer, then verify tests cover ordering and bounded pagination
- [x] 1.6 Add media deletion queue queries that join media metadata and record an attempt, last attempt time, last error, and stale row removal, then verify tests cover failed and successful attempts
- [x] 1.7 Add an enabled-site `SiteView` reader and a real local-content existence query for hostname guards, then verify tests cover disabled sites and stale cached counters

## 2. Installation route foundation and authentication plumbing

- [x] 2.1 Add a shared installation path helper and update `TenantMiddleware`, `TenantFederationMiddleware`, and `SessionMiddleware` so installation routes run without a tenant and return no-store caching, then verify tests cover missing Host, disabled Host, no sites, and unchanged 404 behavior for site routes
- [x] 2.2 Add a dedicated installation rate-limit scope configured without a site row, keyed by client IP with a stricter login bucket, then verify tests prove installation limits work with no site and do not share site message buckets
- [x] 2.3 Replace stateless installation claims with session-backed claims that validate signature, scope, expiry, session state, administrator existence, and a stable issuer, then verify tests cover valid, expired, revoked, deleted-administrator, wrong-scope, and cross-token cases
- [x] 2.4 Enforce the shared password policy in installation administrator bootstrap and creation, then verify invalid passwords fail with a clear error and valid passwords succeed

## 3. Site lifecycle and runtime federation state

- [x] 3.1 Add installation site response types and handlers for site listing, site detail, and removed-site tombstones, then verify tests cover disabled status, unknown identifiers, removed hostnames, and omission of SMTP credentials
- [x] 3.2 Add installation site enable and disable handlers with cache invalidation, worker removal, and audit entries, then verify repeated calls are safe, another site is unaffected, and disabled sites stop serving and sending
- [x] 3.3 Fix hostname changes to use actual local-content checks, reject tombstoned hostnames, allow empty disabled sites, and invalidate routing and federation state with an audit entry, then verify tests cover stale counters, tombstone rejection, disabled empty sites, and old and new Host resolution
- [x] 3.4 Make site removal disable first in one committed step and then clean cross-site serving references, site data, and tombstones in one transaction with an audit entry, then verify tests cover cross-site media references, rollback on failure, shared media preservation, and reserved hostnames
- [x] 3.5 Introduce a dynamic federation configuration store and update `TenantFederationMiddleware` and `SendManager` to follow enabled sites and empty installations without restart, then verify new sites get workers and disabled or removed sites lose workers
- [x] 3.6 Update bootstrap and server startup for zero sites, existing sites without the bootstrap hostname, and a tombstoned bootstrap hostname, then mount protocol and WebFinger routes without a first-site gate and enforce federation state per resolved site, then verify a server starts with no site and remains usable after the last site is removed and restarted
- [x] 3.7 Update scheduled per-site tasks to iterate enabled sites, then verify disabled sites do not publish, count, or enqueue work while enabled sites continue normally
- [x] 3.8 Update `docker/federation/create-multisite-sites.sh` and `docker/README.md` for host-independent installation calls and the new site response shape, then verify the script uses no Host workaround and its request parsing matches the API

## 4. Installation administrator and audit APIs

- [x] 4.1 Update login to create a session and add logout and current-administrator endpoints, then verify tests cover session creation, single-session logout, and untouched sibling sessions
- [x] 4.2 Add the password change endpoint with current-password verification, policy validation, audit entry, and revoke-all behavior, then verify tests cover success, wrong current password, invalid new password, and revocation
- [x] 4.3 Add administrator list, create, and delete endpoints with username uniqueness, last-administrator and self-delete protection, password-hash omission, and audit entries, then verify tests cover successful creation, rejected deletion, and deleted-administrator token rejection
- [x] 4.4 Add the audit listing endpoint with bounded pagination and redacted details, then verify tests cover ordering, pagination, omission of secrets, and absence of entries for rejected or no-op actions
- [x] 4.5 Create `docs/installation-administration.md` with authentication, session, password, and administrator endpoint examples, then verify the documented requests match the implemented routes

## 5. Installation settings and response redaction

- [x] 5.1 Add runtime installation email settings with site, database, and config-file precedence plus cache loading and refresh, then verify tests cover each precedence layer and clearing the database override
- [x] 5.2 Add settings read and email settings update endpoints with URL and sender validation, absent versus null update semantics, read-only startup summaries, and audited updates, then verify API tests cover success, validation failure, clear, and secret omission
- [x] 5.3 Stop serializing `LocalSite.smtp_connection` in API responses and report only configured state and sender in installation views, then verify public site responses and installation responses omit the connection string
- [x] 5.4 Extend `docs/installation-administration.md` with settings precedence and response redaction details, then verify the documented fields match the API

## 6. Installation-wide denylist

- [x] 6.1 Add active installation denylist data to cached federation policy and check it before site allowlists and site blocklists, with cache invalidation for every site, then verify tests cover global denial precedence and cache refresh
- [x] 6.2 Update outbound worker eligibility and federated instance views for global denials, then verify workers treat globally denied instances as disallowed without changing site policy rows
- [x] 6.3 Add denylist list, create, and delete endpoints with domain, reason, expiry, local-hostname rejection, audit entries, and cache invalidation, then verify API tests cover successful changes, validation errors, and site-administrator removal rejection
- [x] 6.4 Add scheduled expiry cleanup for global denylist entries with cache invalidation, then verify expired entries stop blocking and are removed by the task
- [x] 6.5 Extend `docs/installation-administration.md` with denylist behavior and endpoint examples, then verify the documented precedence and validation rules match the API

## 7. Media deletion queue management

- [x] 7.1 Move media deletion retry into a shared operation used by the scheduled task and installation API, record attempts and errors, remove stale queue rows, and re-check references before deletion, then verify tests cover failure, recovery, new references, and successful deletion
- [x] 7.2 Add media deletion queue list and retry endpoints with pagination, selected or full retry, response counts, authorization, and audit entries, then verify API tests cover queue metadata and retry outcomes
- [x] 7.3 Extend `docs/installation-administration.md` with media deletion queue endpoints and recovery workflow, then verify the documented requests match the implemented routes

## 8. Integration checks

- [ ] 8.1 Run formatting and lint checks for the affected crates, then verify `cargo fmt --check` and clippy complete without new warnings or errors
- [x] 8.2 Run the focused test suites for middleware, authentication, lifecycle, federation config, settings, denylist, media queue, and migrations, then verify all pass
- [x] 8.3 Run a two-site integration flow covering no-site startup, site create, disable, enable, rename, removal, global denylist changes, media retry, and administrator session revocation, then verify shared remote objects and shared media remain intact
- [x] 8.4 Exercise the documented installation API examples and the Docker multisite script against a disposable local server with no enabled site Host, then verify the examples work as written
