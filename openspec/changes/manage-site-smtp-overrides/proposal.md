# Proposal

## Why

Deployment administrators can supply site SMTP settings when creating a site and can change installation-wide email settings later. They cannot edit or clear a site's SMTP connection or sender after creation, so sites with stale overrides cannot fall back to installation defaults without direct database changes.

## What Changes

- Add an installation-administrator endpoint at `PUT /api/v4/installation/sites/{id}/email` for the site's SMTP connection and sender.
- Treat absent request fields as unchanged, string values as replacements, and `null` as removal of the site override so that field falls back to installation settings.
- Validate non-null values with the existing SMTP connection and sender validators, and apply the same validation when an installation administrator creates a site with SMTP fields.
- Update changed fields atomically, create an audit entry only when a value changes, and omit SMTP credentials from the audit details and response.
- Refresh site, tenant, and public site response caches after a successful update so later reads and email use the new configuration without a restart.
- Document the endpoint and cover updates, partial updates, clears, validation failures, no-op requests, audit details, and cache behavior with tests.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/site-administration`: Adds explicit site SMTP override management and validation for deployment-created sites.

## Impact

Affected code is in the installation route handlers, site SMTP validation flow, site cache invalidation, installation API documentation, and route tests. This change adds no database migration and leaves the public site API and site administrator API unchanged.
