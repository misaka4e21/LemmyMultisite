# Spec Delta

## MODIFIED Requirements

### Requirement: Tenant-bound authentication
Login, registration, password reset, email verification, OAuth callback, and session validation SHALL use the request tenant. A JWT SHALL include `local_site_id`, and the system SHALL reject a token whose site does not match Host.

#### Scenario: Token used on another site
- **WHEN** a site A token is sent to site B
- **THEN** the system returns 403

#### Scenario: Password reset
- **WHEN** a user requests a password reset on site A
- **THEN** the email link and token work only on site A

#### Scenario: Password reset token on another site
- **WHEN** a site A password reset token is submitted to site B
- **THEN** the request is rejected before any password change or token revocation

#### Scenario: Email verification token on another site
- **WHEN** a site A email verification token is submitted to site B
- **THEN** the request is rejected before changing the account or sending email

## ADDED Requirements

### Requirement: Failed site login performs uniform verifier work
Site login SHALL perform the same password verifier work for an unknown username, an account with no local password, and a wrong local password. These failures SHALL return the same response. State checks for bans, deletion, email verification, and registration SHALL run after verifier work.

#### Scenario: Unknown username
- **WHEN** a client logs in with a username that does not exist on the current site
- **THEN** the server performs password verifier work against a fixed dummy verifier and returns the generic login error

#### Scenario: Account without local password
- **WHEN** a client logs in to an account that authenticates through an external provider and supplies a password
- **THEN** the server performs the same verifier work and returns the same generic login error as an unknown username

#### Scenario: Banned account with wrong password
- **WHEN** a client supplies a wrong password for a banned local account
- **THEN** the response is the generic login error

#### Scenario: Banned account with correct password
- **WHEN** a client supplies the correct password for a banned local account
- **THEN** login is rejected as banned and no token is created

### Requirement: Site-banned accounts cannot authenticate or keep sessions
A site-banned local account SHALL be denied at login and on every authenticated request for that site. The system SHALL invalidate existing login tokens when the ban is applied, and they MUST remain invalid after an unban. Ban enforcement MUST run during session validation so every protected handler is covered.

#### Scenario: Login after a site ban
- **WHEN** a banned local account submits the correct password
- **THEN** login is rejected and no login token is issued

#### Scenario: Existing normal token after a site ban
- **WHEN** a request presents a login token issued before the site ban
- **THEN** session validation rejects it before handler work or side effects

#### Scenario: Existing feed-only token after a site ban
- **WHEN** a feed request presents a feed-only token issued before the site ban
- **THEN** the feed request is rejected

#### Scenario: Old token after an unban
- **WHEN** a site administrator unbans the account and a client presents a token from before the ban
- **THEN** the old token is rejected and the user must sign in again

#### Scenario: Ban on another site
- **WHEN** a site A administrator bans a site A account
- **THEN** accounts and sessions on site B remain unaffected
