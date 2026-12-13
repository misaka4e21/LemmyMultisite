# Spec Delta

## Purpose

Keep the registration address and a bounded history of login addresses for each local account so security investigations survive logout and session revocation. The data stays inside the site that owns the account.

## ADDED Requirements

### Requirement: Account creation records a registration IP
The system SHALL record the client IP address on a local account when the account is created through registration or OAuth registration. The value SHALL be parsed with the shared client-address parser. An address that cannot be parsed SHALL leave the registration IP empty.

#### Scenario: Registration records an address
- **WHEN** a local account is created from a request with a valid client address
- **THEN** the account stores that address as its registration IP

#### Scenario: OAuth registration records an address
- **WHEN** a local account is created through OAuth from a request with a valid client address
- **THEN** the account stores that address as its registration IP

#### Scenario: Invalid registration address
- **WHEN** a local account is created from a request whose client address cannot be parsed
- **THEN** the account is created with an empty registration IP

### Requirement: Successful login updates the last IP
The system SHALL update a local account's last IP after a successful password login or OAuth login. The stored value SHALL use the same parsed address recorded on the login session.

#### Scenario: Password login updates last IP
- **WHEN** a local account logs in with a valid password from a parsed client address
- **THEN** the account's last IP becomes that address

#### Scenario: OAuth login updates last IP
- **WHEN** a local account logs in through OAuth from a parsed client address
- **THEN** the account's last IP becomes that address

### Requirement: Per-account IP history is bounded
The system SHALL keep one history row for each address seen by a local account, with first-seen and last-seen timestamps. A repeated address SHALL update its last-seen timestamp instead of adding a row. Each site SHALL limit retained history rows per account with a site-level count.

#### Scenario: Repeated address updates history
- **WHEN** a local account logs in again from an address already present in its history
- **THEN** the existing history row keeps its first-seen time and receives a new last-seen time

#### Scenario: History limit prunes old addresses
- **WHEN** a new address would exceed the site's history limit for an account
- **THEN** the system removes the least recently seen address for that account

#### Scenario: History disabled
- **WHEN** the site's history limit is zero
- **THEN** the system does not retain an IP history row for new logins

### Requirement: Existing login sessions seed IP history
The migration SHALL populate a last IP from the latest non-feed login session for each existing local account and SHALL create history rows from distinct stored session addresses. Existing accounts SHALL keep an empty registration IP.

#### Scenario: Existing account last IP
- **WHEN** an existing local account has non-feed login sessions
- **THEN** the migration sets its last IP to the most recent session address

#### Scenario: Existing account history
- **WHEN** an existing local account has several distinct session addresses
- **THEN** the migration creates one history row for each distinct address

#### Scenario: Existing registration IP
- **WHEN** an existing local account is migrated
- **THEN** its registration IP remains empty

### Requirement: IP history follows account lifetime
The system SHALL delete an account's IP history when the local account is deleted. It SHALL NOT return one site's IP history to another site.

#### Scenario: Account deletion removes history
- **WHEN** a local account is deleted
- **THEN** its IP history rows are deleted with it

#### Scenario: Cross-site history read
- **WHEN** a site administrator requests IP history for an account owned by another site
- **THEN** the request resolves as not found
