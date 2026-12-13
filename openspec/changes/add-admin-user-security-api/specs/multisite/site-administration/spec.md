# Spec Delta

## ADDED Requirements

### Requirement: Site administrator can read account security details
A site administrator SHALL be able to read a security summary for a local account owned by the current site. The summary SHALL include the account's TOTP state, email verification state, accepted application state, active login sessions, and most recent login IP. Each session SHALL include its login time, stored IP text, and user-agent text. Feed-only tokens SHALL NOT appear as sessions.

#### Scenario: Authorized security read
- **WHEN** a site administrator requests the security summary for a local account on the current site
- **THEN** the response contains that account's TOTP state and non-feed login sessions
- **AND** the most recent session IP is returned as the last login IP

#### Scenario: Non-administrator security read
- **WHEN** a non-administrator requests an account security summary
- **THEN** the request is rejected as unauthorized

#### Scenario: Cross-site security read
- **WHEN** a site administrator requests the security summary for an account owned by another site
- **THEN** the request resolves as not found without returning account or session data

### Requirement: Site administrator can revoke an account's sessions
A site administrator SHALL be able to revoke every login session for a local account owned by the current site. The operation SHALL delete normal and feed-only login tokens for the target account. A token deleted by this operation MUST fail authentication on its next use.

#### Scenario: Revoke all sessions
- **WHEN** a site administrator revokes all sessions for a local account on the current site
- **THEN** every login token for that account is deleted
- **AND** a previously valid token for that account is rejected on its next request

#### Scenario: Revoke another site's sessions
- **WHEN** a site administrator attempts to revoke sessions for an account owned by another site
- **THEN** the request is rejected without deleting any token

#### Scenario: Lower administrator target
- **WHEN** a site administrator attempts to revoke sessions for a higher-ranked administrator on the same site
- **THEN** the request is rejected and the target's tokens remain

### Requirement: Site administrator can disable account TOTP
A site administrator SHALL be able to disable TOTP for a local account owned by the current site. Disabling SHALL clear the stored TOTP secret and set the enabled flag to false. The operation SHALL succeed when TOTP is already disabled and leave the account unchanged.

#### Scenario: Disable enabled TOTP
- **WHEN** a site administrator disables TOTP for a local account with TOTP enabled
- **THEN** the stored secret is cleared and TOTP is disabled

#### Scenario: Disable disabled TOTP
- **WHEN** a site administrator disables TOTP for a local account with TOTP already disabled
- **THEN** the request succeeds and the account remains unchanged

#### Scenario: Cross-site TOTP target
- **WHEN** a site administrator attempts to disable TOTP for an account owned by another site
- **THEN** the request is rejected without changing the target account

#### Scenario: Lower administrator target for TOTP reset
- **WHEN** a site administrator attempts to disable TOTP for a higher-ranked administrator on the same site
- **THEN** the request is rejected and the target's TOTP state remains

### Requirement: Admin user list can filter by login IP
The admin user list SHALL accept an `ip` filter that matches an exact address or a CIDR range against the stored IP of a local account's non-feed login sessions. The result SHALL contain only local accounts owned by the current site. An account with no matching session SHALL be absent.

#### Scenario: Exact IP filter
- **WHEN** a site administrator filters the user list by an exact IP used by a current-site account
- **THEN** the list contains that account
- **AND** accounts owned by other sites are absent

#### Scenario: CIDR IP filter
- **WHEN** a site administrator filters the user list by a CIDR range that contains a stored session IP
- **THEN** the list contains the account that owns that session

#### Scenario: No matching IP
- **WHEN** no current-site account has a session inside the requested IP or range
- **THEN** the list is empty

### Requirement: Admin user list can filter by same IP account
The admin user list SHALL accept a `same_ip_person_id` filter. The filter SHALL use the target account's most recent non-feed session IP and return other local accounts on the current site that share that IP. The target account itself SHALL be excluded.

#### Scenario: Same-IP filter
- **WHEN** a site administrator filters by a current-site account with a known session IP
- **THEN** the list contains other current-site accounts with a session on the same IP
- **AND** the target account is absent

#### Scenario: Same-IP target without sessions
- **WHEN** the target account has no non-feed session IP
- **THEN** the list is empty

#### Scenario: Same-IP target from another site
- **WHEN** a site administrator filters by an account owned by another site
- **THEN** the request resolves as not found

### Requirement: Site administrator can list accounts sharing an IP
The system SHALL provide a site-scoped endpoint that lists other local accounts sharing a target account's most recent non-feed session IP. The response SHALL include the matching accounts and a total count. Matching SHALL use the current site only.

#### Scenario: List same-IP accounts
- **WHEN** a site administrator requests accounts sharing the target account's session IP
- **THEN** the response contains other current-site accounts with a session on that IP
- **AND** the response includes the total count

#### Scenario: Cross-site same-IP request
- **WHEN** a site administrator requests same-IP accounts for a target owned by another site
- **THEN** the request resolves as not found

### Requirement: Login IP text is normalized
The system SHALL store a normalized IP address for each new login session when the client address is valid. It SHALL accept IPv4, IPv6, and bracketed IPv6 addresses with a port. It MUST leave the stored value empty when the client address cannot be parsed.

#### Scenario: Bracketed IPv6 address
- **WHEN** a login records the client address `[2001:db8::1]:443`
- **THEN** the stored session IP is `2001:db8::1`

#### Scenario: Invalid client address
- **WHEN** a login records a client address that cannot be parsed as an IP address
- **THEN** the session is stored without an IP value
