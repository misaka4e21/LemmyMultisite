# Installation Administration API

Installation administrators manage the deployment, its sites, and installation-wide policy. They are stored in `installation_admin` and are not Fediverse actors, local users, or site administrators.

All routes in this document live under `/api/v4/installation`. They do not resolve a site from the Host header, so they work without an enabled site and before the first site exists. Except for `POST /login`, every route requires an installation administrator credential from the dedicated `installation_admin_jwt` cookie or an `Authorization: Bearer` token. Installation credentials cannot call site APIs, and site session credentials cannot call installation routes.

## Authentication and sessions

### Sign in

```bash
curl -c installation-admin.cookies -X POST http://localhost:8536/api/v4/installation/login \
  -H 'Content-Type: application/json' \
  -d '{"username":"lemmy_install","password":"replace-with-a-valid-password"}'
```

The login response sets a host-only `installation_admin_jwt` cookie with `Path=/api/v4/installation`, `HttpOnly`, `SameSite=Lax`, a one-day lifetime, and `Secure` when the deployment uses HTTPS. The response body does not contain a session token.

```json
{"success":true}
```

The dedicated name and path keep the installation session separate from the site `jwt` cookie. The cookie is sent only to installation API paths. `Authorization: Bearer` remains accepted for compatibility with existing API clients, and takes precedence when both credentials are present. The login endpoint no longer issues new Bearer tokens.

Login attempts are rate-limited by client IP with a stricter bucket than other installation routes.

### Read the current administrator

```bash
curl http://localhost:8536/api/v4/installation/me \
  -b installation-admin.cookies
```

### Log out

```bash
curl -X POST http://localhost:8536/api/v4/installation/logout \
  -b installation-admin.cookies \
  -c installation-admin.cookies
```

Logout revokes only the current session and clears the installation cookie.

### Change the current password

```bash
curl -X PUT http://localhost:8536/api/v4/installation/password \
  -b installation-admin.cookies \
  -c installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{
    "current_password": "old-valid-password",
    "new_password": "new-valid-password",
    "new_password_verify": "new-valid-password"
  }'
```

Passwords must be between 10 and 60 characters. A successful password change revokes every session for the administrator and clears the installation cookie, so the next request must sign in again.

### List, create, and delete administrators

```bash
curl http://localhost:8536/api/v4/installation/admins \
  -b installation-admin.cookies

curl -X POST http://localhost:8536/api/v4/installation/admins \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{"username":"second_install","password":"another-valid-password"}'

curl -X DELETE http://localhost:8536/api/v4/installation/admins/2 \
  -b installation-admin.cookies
```

Administrator responses never include password hashes. The system rejects deleting the currently authenticated administrator and deleting the last remaining administrator.

## Sites

### List sites

```bash
curl http://localhost:8536/api/v4/installation/sites \
  -b installation-admin.cookies
```

The list includes disabled sites. Each item has the site ID, hostname, site name, `active` or `disabled` status, creation time, federation state, registration mode, safe counters, and whether SMTP is configured. SMTP connection strings are not returned.

### Read one site

```bash
curl http://localhost:8536/api/v4/installation/sites/1 \
  -b installation-admin.cookies
```

### Create a site

```bash
curl -X POST http://localhost:8536/api/v4/installation/sites \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{
    "hostname": "b.example",
    "site_name": "Site B",
    "admin_username": "alice",
    "admin_password": "valid-site-password",
    "admin_email": "alice@b.example",
    "smtp_from_address": "noreply@b.example"
  }'
```

When provided, `smtp_connection` and `smtp_from_address` must pass the same SMTP URL and sender address validation used by installation email settings. Omit an optional SMTP field to leave that site override unset.

### Enable and disable a site

```bash
curl -X PUT http://localhost:8536/api/v4/installation/sites/1/disable \
  -b installation-admin.cookies

curl -X PUT http://localhost:8536/api/v4/installation/sites/1/enable \
  -b installation-admin.cookies
```

Disabling a site stops request routing and background federation work while preserving its data. Enabling restores routing and worker membership without a process restart.

### Change a site hostname

```bash
curl -X PUT http://localhost:8536/api/v4/installation/sites/1/hostname \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{"hostname":"new-name.example"}'
```

The hostname can change only while the site has no local users, actors, communities, posts, comments, or other local content. The new hostname must not match an existing site or a removed-site tombstone. An empty disabled site may be renamed.

### Update site SMTP settings

```bash
curl -X PUT http://localhost:8536/api/v4/installation/sites/1/email \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{
    "smtp_connection": "smtps://user:password@smtp.example:465",
    "smtp_from_address": "noreply@b.example"
  }'
```

Fields that are absent stay unchanged. Send `null` to clear a site override for that field. The site then uses the installation SMTP connection or sender for that field, and falls back to the config file when no installation value exists. The connection and sender resolve independently, so setting or clearing one field does not modify the other.

Invalid non-null connections or sender addresses are rejected before any update. The endpoint works for active and disabled sites, returns the updated site view without the connection string, and records an audit entry only when a value changes.

### Remove a site

```bash
curl -X DELETE http://localhost:8536/api/v4/installation/sites/1 \
  -b installation-admin.cookies
```

Removal disables the site first, then removes site-owned data and cross-site serving references in one transaction. Shared remote objects and media with remaining references stay available. The hostname is reserved and cannot be assigned again.

### List removed hostnames

```bash
curl http://localhost:8536/api/v4/installation/removed-sites \
  -b installation-admin.cookies
```

## Installation settings

### Read settings

```bash
curl http://localhost:8536/api/v4/installation/settings \
  -b installation-admin.cookies
```

The response reports the installation email transport source and sender, sites that override email settings, and read-only startup summaries. Database URLs, pict-rs keys, object-storage credentials, and SMTP connection strings are omitted.

### Update installation email transport

```bash
curl -X PUT http://localhost:8536/api/v4/installation/settings/email \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{
    "smtp_connection": "smtps://user:password@smtp.example:465",
    "smtp_from_address": "noreply@example.com"
  }'
```

Fields that are absent stay unchanged. Send `null` for a field to clear the database value and fall back to the config file. A site with site-specific SMTP settings continues to use those settings. The precedence is site, then database, then config file.

## Installation-wide instance denylist

### List entries

```bash
curl http://localhost:8536/api/v4/installation/denylist \
  -b installation-admin.cookies
```

### Add an entry

```bash
curl -X POST http://localhost:8536/api/v4/installation/denylist \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{
    "domain": "evil.example",
    "reason": "spam",
    "expires_at": 1893456000
  }'
```

Domains are normalized to lower case and must not include a scheme, path, or port. Local site hostnames are rejected. A global entry applies to every site, stops outbound delivery, and takes precedence over site allowlists and site blocklists. Site administrators cannot remove a global entry.

### Remove an entry

```bash
curl -X DELETE http://localhost:8536/api/v4/installation/denylist/1 \
  -b installation-admin.cookies
```

## Media deletion queue

### List pending deletions

```bash
curl 'http://localhost:8536/api/v4/installation/media/deletion-queue?limit=20' \
  -b installation-admin.cookies
```

Each entry includes media metadata, queue time, attempt count, last attempt time, and last error. Pass the returned `next_page` value as `page_cursor` for the next page.

### Retry pending deletions

```bash
curl -X POST http://localhost:8536/api/v4/installation/media/deletion-queue/retry \
  -b installation-admin.cookies \
  -H 'Content-Type: application/json' \
  -d '{}'
```

With an empty object the endpoint retries every pending entry. Supply `{"media_ids":[12,15]}` to retry selected entries. The response reports attempted, deleted, failed, and remaining counts. Retries re-check references and storage state before deleting an object.

## Audit log

```bash
curl 'http://localhost:8536/api/v4/installation/audit?limit=20' \
  -b installation-admin.cookies
```

Successful site lifecycle, administrator account, installation setting, denylist, and media retry actions create audit entries. Rejected actions and no-op requests do not. Entries contain the actor, action, target, time, and redacted details, and never store passwords, tokens, or SMTP credentials. Use the returned `next_page` value as `page_cursor` to continue.
