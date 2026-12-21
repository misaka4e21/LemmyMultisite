# Spec Delta

## ADDED Requirements

### Requirement: Installation administrator can manage site SMTP overrides
The installation administrator SHALL set or clear a site's SMTP connection and sender through an installation administration endpoint. An absent field SHALL remain unchanged, a string value SHALL replace it, and `null` SHALL remove the site override for that field so it falls back to installation settings. Setting or clearing one field MUST NOT modify the other. Active and disabled sites SHALL both be manageable.

#### Scenario: Set both site SMTP fields
- **WHEN** the installation administrator submits a valid SMTP connection and sender for an existing site
- **THEN** the site's SMTP settings are updated
- **AND** the response reports the configured state and sender without including the connection string

#### Scenario: Update one field
- **WHEN** the installation administrator submits only the SMTP sender
- **THEN** the sender changes and the stored SMTP connection remains unchanged

#### Scenario: Clear a site override
- **WHEN** the installation administrator submits `null` for the site SMTP connection or sender
- **THEN** that site override is removed and the field falls back to installation settings
- **AND** the other field remains unchanged

#### Scenario: Update a disabled site
- **WHEN** the installation administrator changes SMTP settings for a disabled site
- **THEN** the update succeeds and the site remains disabled

#### Scenario: Unknown site
- **WHEN** the installation administrator submits an unknown site identifier
- **THEN** the request fails as not found and no site changes

### Requirement: Site SMTP inputs are validated for deployment operations
When an installation administrator creates or updates a site, the system SHALL validate non-null SMTP connections and sender addresses with the same format rules used for installation email settings. Invalid values MUST be rejected without changing stored site settings or creating a site.

#### Scenario: Invalid create request
- **WHEN** site creation includes an invalid SMTP connection or sender address
- **THEN** the request is rejected and no site is created

#### Scenario: Invalid update request
- **WHEN** a site SMTP update includes an invalid connection or sender address
- **THEN** the request is rejected and the stored connection and sender remain unchanged

### Requirement: Site SMTP changes are audited and refresh runtime state
A successful site SMTP update SHALL commit changed values and its audit entry together, and MUST create an audit entry only when at least one value changes. Audit details MUST NOT contain the SMTP connection string. Subsequent site detail reads and email delivery SHALL use the new values without a process restart, and another site's settings MUST remain unchanged.

#### Scenario: Successful update is audited
- **WHEN** the installation administrator changes a site SMTP value
- **THEN** one site email update audit entry is recorded for that site
- **AND** its details identify only which fields changed

#### Scenario: No-op update
- **WHEN** a request leaves both stored values unchanged
- **THEN** the request succeeds and no audit entry is created

#### Scenario: Updated settings take effect
- **WHEN** a site SMTP override changes successfully
- **THEN** later site detail reads and email resolution use the updated values without a restart
- **AND** another site's SMTP settings remain unchanged
