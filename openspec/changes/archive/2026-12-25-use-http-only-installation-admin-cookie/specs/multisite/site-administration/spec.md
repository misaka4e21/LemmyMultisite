# Spec Delta

## MODIFIED Requirements

### Requirement: Installation administrator sessions
Each successful login SHALL create a revocable session bound to the administrator and set the installation administrator cookie. An installation credential MUST be validated against an existing, unexpired, unrevoked session and an existing administrator row. Logout SHALL revoke the current session and clear the cookie. Password change SHALL revoke every session for that administrator and clear the cookie. Login attempts SHALL be rate-limited independently of site limits, and failed logins MUST NOT reveal whether a username exists.

#### Scenario: Logout revokes the session
- **WHEN** an administrator logs out with a valid installation cookie or Bearer token
- **THEN** that session is rejected on later requests
- **AND** the response clears the installation cookie
- **AND** other active sessions for that administrator remain valid

#### Scenario: Password change revokes sessions
- **WHEN** an administrator changes their password with the correct current password
- **THEN** every existing session for that administrator is revoked
- **AND** the response clears the installation cookie
- **AND** subsequent requests must sign in with the new password

#### Scenario: Deleted administrator token
- **WHEN** an administrator account is deleted and a previously issued installation credential is used
- **THEN** the request is rejected

#### Scenario: Login rate limit
- **WHEN** a client exceeds the login attempt limit
- **THEN** further login attempts from that client are rejected
- **AND** the response does not reveal whether a username exists

## ADDED Requirements

### Requirement: Installation administrator login cookie
The login response SHALL set a host-only `installation_admin_jwt` cookie with `Path=/api/v4/installation`, `HttpOnly`, `SameSite=Lax`, and `Secure` when the deployment uses HTTPS. The cookie SHALL expire after the one-day installation session lifetime. The login response body MUST NOT contain a session token.

#### Scenario: Successful login sets the cookie
- **WHEN** an installation administrator submits valid credentials
- **THEN** the response sets the `installation_admin_jwt` cookie with the required attributes
- **AND** the response body does not contain `jwt` or another session token

#### Scenario: HTTPS deployment uses a secure cookie
- **WHEN** the deployment uses HTTPS
- **THEN** the login cookie includes the `Secure` attribute

#### Scenario: Installation cookie remains separate from the site cookie
- **WHEN** the browser already holds a site `jwt` cookie and an installation administrator signs in
- **THEN** the installation response sets `installation_admin_jwt` without replacing the site `jwt` cookie
- **AND** the two cookies retain their separate names and scopes

### Requirement: Installation administrator credential sources
The system SHALL accept installation administrator credentials from the `installation_admin_jwt` cookie and retain `Authorization: Bearer` for compatibility. Bearer SHALL take precedence when both are present. A site session cookie or site token MUST NOT authorize installation routes, and an installation cookie MUST NOT authorize site API routes.

#### Scenario: Cookie-only installation request
- **WHEN** a client sends a valid installation cookie without an Authorization header
- **THEN** the installation route accepts the request

#### Scenario: Bearer compatibility
- **WHEN** a client sends a valid installation Bearer token without the installation cookie
- **THEN** the installation route accepts the request

#### Scenario: Bearer takes precedence
- **WHEN** a request contains both an installation cookie and an Authorization Bearer header
- **THEN** authentication uses the Bearer token and does not fall back to the cookie

#### Scenario: Site credentials are rejected
- **WHEN** a client sends a site `jwt` cookie or site session token to an installation route
- **THEN** the request is rejected as unauthorized

#### Scenario: Installation cookie is rejected by site routes
- **WHEN** a client sends the installation cookie to a site API route
- **THEN** the route does not authenticate the request as a site user
