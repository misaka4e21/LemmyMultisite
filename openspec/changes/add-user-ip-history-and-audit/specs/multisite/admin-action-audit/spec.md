# Spec Delta

## Purpose

Record administrator security actions in a site-scoped log that supports later investigation. The log is readable by site administrators and stays out of public moderation views.

## ADDED Requirements

### Requirement: Session revocation is audited
The system SHALL append an audit entry when a site administrator revokes all sessions for a local account. The entry SHALL include the site, acting person, target person, action kind, and time. A cross-site or rejected request SHALL NOT append an entry.

#### Scenario: Session revocation entry
- **WHEN** a site administrator revokes all sessions for a current-site account
- **THEN** an audit entry records the actor, target, action, and time

#### Scenario: Rejected revocation has no entry
- **WHEN** a session revocation is rejected because the target belongs to another site or outranks the actor
- **THEN** no audit entry is appended

### Requirement: TOTP reset is audited
The system SHALL append an audit entry when a site administrator disables TOTP for a local account. The entry SHALL include the site, acting person, target person, action kind, and time. A request that changes nothing because TOTP was already disabled SHALL still record the administrative action.

#### Scenario: TOTP reset entry
- **WHEN** a site administrator disables TOTP for a current-site account
- **THEN** an audit entry records the actor, target, action, and time

#### Scenario: Idempotent reset entry
- **WHEN** a site administrator disables TOTP for an account whose TOTP is already disabled
- **THEN** the request succeeds and an audit entry records the action

### Requirement: Audit entries are site-scoped and administrator-only
The system SHALL allow a site administrator to read audit entries for the current site. It SHALL support filters for target person, action kind, and cursor paging. A non-administrator SHALL be rejected, and entries from another site SHALL NOT appear.

#### Scenario: Authorized audit read
- **WHEN** a site administrator reads the audit log for the current site
- **THEN** the response contains entries for that site and the requested filters

#### Scenario: Non-administrator audit read
- **WHEN** a non-administrator requests the audit log
- **THEN** the request is rejected as unauthorized

#### Scenario: Cross-site entries are absent
- **WHEN** a site administrator reads the audit log while another site has entries
- **THEN** the other site's entries are absent

### Requirement: Audit entries avoid sensitive values
The audit log SHALL store the actor and target display names, action, optional reason, and optional request IP. It MUST NOT store login tokens, TOTP secrets, password material, or request bodies.

#### Scenario: Audit entry fields
- **WHEN** an audit entry is created
- **THEN** it contains no login token, TOTP secret, password material, or request body

### Requirement: Audit entries survive account deletion
The system SHALL keep an audit entry when its actor or target person is later deleted. The entry SHALL retain the stored display names for both people.

#### Scenario: Target deletion keeps entry
- **WHEN** a person referenced by an audit entry is deleted
- **THEN** the audit entry remains readable with the stored target display name
