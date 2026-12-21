# Design

## Context

See `proposal.md` for motivation. `LocalSite` stores site-level `smtp_connection` and `smtp_from_address` values, and `crates/email/src/send.rs` resolves each field independently through site, installation database, and configuration file. The installation email settings endpoint already defines absent, value, and `null` update semantics and validates non-null values. Installation routes use installation administrator authentication and do not require a tenant.

Site detail reads go through the cached `SiteView` path, request handling caches a tenant context by hostname, and the public site response has its own cache. Updating `local_site` without invalidating these caches can leave later reads and email sends on the old configuration. Site creation accepts SMTP fields but currently stores them without using the installation email validators.

## Goals / Non-Goals

**Goals:**

- Add an installation-administrator-only update operation for site SMTP overrides with absent, value, and clear semantics.
- Validate SMTP values during both site creation and site override updates.
- Keep the stored fields, audit entry, and cache state consistent after a successful change.
- Keep SMTP connection strings out of API responses and audit records.

**Non-Goals:**

- Change the site administrator `PUT /api/v4/site` contract or add validation to that separate authorization path.
- Add a database migration or change the established site, installation database, and config file precedence.
- Add test-email delivery or a combined provisioning endpoint.
- Build the frontend controls in this repository. The matching frontend change handles them.

## Decisions

### Use a dedicated double-option request type

Add `InstallationSiteEmailUpdate` with `smtp_connection: Option<Option<SensitiveString>>` and `smtp_from_address: Option<Option<String>>`, using the same deserialization rule as `InstallationEmailSettingsUpdate`. A distinct type keeps the site route contract separate from deployment defaults while preserving the established absent, value, and clear meanings. Reusing the settings type would make two externally different operations share a request contract.

### Validate before opening the write transaction

The update handler validates each non-null connection and sender before any database write. The create-site handler applies the same validation before `provision_site` so an invalid request cannot leave a partially created site. Blank non-null strings are invalid and are rejected, while clearing uses `null`.

### Commit updates and audit together

Read the current `LocalSite`, compare both requested fields, and calculate whether each field actually changes. If neither changes, return the current site view without a write or audit. Otherwise, update the changed columns and insert one `site.email_update` audit entry with `smtp_connection_changed` and `smtp_from_address_changed` booleans inside the same transaction. This matches the existing site lifecycle audit pattern and prevents a successful data change without its audit record.

### Invalidate caches after commit

After a successful database commit, invalidate the affected site's `SiteView`, tenant context, and cached public site response before reading the result. Federation caches do not depend on SMTP settings and remain untouched. The handler returns `InstallationSiteView`, which exposes `smtp_configured` and `smtp_from_address` but omits the connection string.

### Preserve field independence

Each field falls back independently, as `resolve_smtp_settings` already does. Setting a site connection does not require a site sender, and clearing a site connection leaves a site sender in place. The endpoint accepts changes to disabled sites because the site may be configured before it is re-enabled.

## Risks / Trade-offs

- [Stale runtime configuration after a database update] → Invalidate all three caches only after the transaction commits, then re-read the site for the response.
- [Update succeeds while audit fails] → Perform the column update and audit insert in one transaction.
- [Credentials leak through responses or audit details] → Use `SensitiveString` for the request, keep existing response redaction, and audit only changed-field booleans.
- [Breaking existing create clients that send blank SMTP strings] → Treat only absent fields as unset and document that clearing uses `null`; client form code should omit blank optional fields.
- [Independent fallback can leave an incomplete configuration] → Preserve existing field-level precedence. Email sending continues to report missing setup when no connection or sender can be resolved.

## Migration Plan

Deploy the backend before the matching frontend change. No schema or stored-data migration is needed. Rolling back removes the new endpoint while existing site overrides continue to be honored by email resolution.

## Open Questions

None.
