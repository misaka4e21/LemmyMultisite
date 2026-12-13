# Spec Delta

## ADDED Requirements

### Requirement: Security summary includes persisted IP data
The admin security summary SHALL include the target account's registration IP, last IP, and retained IP history with first-seen and last-seen timestamps. These values SHALL come from the current site's persisted account and history records.

#### Scenario: Security summary includes registration IP
- **WHEN** a site administrator reads the security summary for a current-site account with a registration IP
- **THEN** the response includes that registration IP

#### Scenario: Security summary includes history
- **WHEN** a site administrator reads the security summary for a current-site account with retained IP history
- **THEN** the response includes each retained address with its first-seen and last-seen timestamps

#### Scenario: Cross-site persisted IP read
- **WHEN** a site administrator reads the security summary for an account owned by another site
- **THEN** the request resolves as not found

### Requirement: Admin user list can filter by registration IP
The admin user list SHALL accept a registration-IP filter. The filter SHALL compare against the stored registration IP of current-site local accounts. An account without a registration IP SHALL NOT match.

#### Scenario: Registration IP match
- **WHEN** a site administrator filters by an address recorded as a current-site account's registration IP
- **THEN** the list contains that account

#### Scenario: Registration IP absent
- **WHEN** a current-site account has no registration IP
- **THEN** it does not match a registration-IP filter

#### Scenario: Cross-site registration IP isolation
- **WHEN** an address is recorded only as another site's registration IP
- **THEN** a registration-IP filter on the current site does not return that account
