# Spec Delta

## ADDED Requirements

### Requirement: Public federation listing omits installation administration state
`GET /api/v4/federated_instances` SHALL return only current-site block and allow state plus public instance metadata. It MUST NOT include installation-wide denylist entries, their reasons or creators, or federation queue state. Installation denylist data SHALL remain available only through installation administrator endpoints.

#### Scenario: Public instance listing
- **WHEN** an anonymous or ordinary site user lists federated instances
- **THEN** the response omits installation denylist entries and federation queue state

#### Scenario: Blocked instance listing
- **WHEN** a site lists blocked instances
- **THEN** the response contains site-scoped block entries and omits instances denied only by the installation denylist

#### Scenario: Site policy remains visible
- **WHEN** site A blocks or allows an instance
- **THEN** site A's listing reports that site policy and site B's policy remains unchanged

#### Scenario: Installation administrator can still read denylist entries
- **WHEN** an installation administrator lists the installation denylist
- **THEN** the installation response still contains the domain, reason, creator, expiry, and state
