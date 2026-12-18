# Proposal

## Why

Deployment-level administration is limited to a handful of endpoints, and those endpoints stay unreachable whenever no enabled site matches the request Host. An operator cannot create the first site after removing or disabling the bootstrap site, re-enable a disabled site, or trust that site removal, hostname changes, and background workers follow the requested lifecycle. The same administrator also has no way to manage multiple deployment administrators, revoke sessions, change installation email transport, block an abusive instance across every site, or inspect and retry failed media cleanup work.

## What Changes

- Make `/api/v4/installation/*` independent of the request Host and tenant resolution. These routes use the base application context, a dedicated rate-limit scope, and installation administrator authentication, and they remain reachable when no site is enabled.
- Add site lifecycle reads and controls. This includes site list and detail views, enable and disable actions, removed-site tombstones, and hostname changes guarded by actual content counts and tombstone checks. Creating, enabling, disabling, renaming, or removing a site refreshes runtime caches and federation configuration without a process restart.
- Make site removal complete and retry-safe. Remove site-owned data and cross-site media references without deleting shared remote objects or media that other references still use. Keep removed hostnames reserved, stop background work for inactive sites, and prevent startup from recreating a removed bootstrap hostname.
- Add installation administrator account management. Administrators can be listed, created, and deleted. The current administrator can be read, change their password, log out, and revoke sessions. Store revocable sessions, validate tokens against a live session and administrator row, enforce the shared password policy, and rate-limit login attempts separately from site limits.
- Add an installation settings API for the runtime email transport fallback. Site SMTP settings override the database setting, the database setting overrides the config file, and startup-only settings such as database, pict-rs, object storage, bind address, worker counts, and logging are reported read-only without secrets.
- Add an installation-wide instance denylist. A global entry applies to every site, overrides site allowlists, stops outbound delivery, and blocks inbound federation. Site administrators cannot remove a global entry.
- Add installation administrator inspection and retry of the media deletion queue. Deletion attempts record attempt count, last attempt time, and last error so failed work can be reviewed and retried.
- Add an installation audit log for mutating lifecycle, administrator, settings, denylist, and media queue actions.
- Redact SMTP connection strings and other credentials from API responses, including public site responses and installation site views. **BREAKING** for clients that read `local_site.smtp_connection` or depend on the raw `SiteView` shape in installation responses.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/site-administration`: Add host-independent installation API behavior, complete site lifecycle controls, installation administrator accounts and sessions, runtime installation email settings, global denylist management, media queue management, audit logging, and secret redaction.
- `multisite/site-routing`: Installation routes bypass tenant resolution and use a dedicated rate-limit scope. Hostname changes use actual content checks, tombstone checks, and runtime invalidation.
- `multisite/federation`: Installation-wide denylist entries override site federation policy, and federation configuration and workers follow site lifecycle changes without a restart.
- `multisite/media-storage`: Media deletion queue state records retry outcomes and supports installation administrator inspection and retry. Site removal clears cross-site serving references.

## Impact

Affected code spans `lemmy_api_routes`, `lemmy_api_utils`, `lemmy_routes`, `lemmy_db_schema`, `lemmy_db_schema_file`, `lemmy_db_views_site`, `lemmy_apub_objects`, `lemmy_apub_send`, `lemmy_email`, `lemmy_utils`, and `lemmy_server`. New migrations add installation administrator sessions, installation settings, an installation denylist, media queue attempt state, and an installation audit log. Middleware, rate limiting, federation config storage, scheduled tasks, Docker multisite scripts, and API tests change as well.
