# Proposal

## Why

The installation administration panel keeps its bearer token in `sessionStorage`, where any script on the shared frontend origin can read it. That token can manage every site and installation setting, and it remains valid for a day. Moving the browser session into a dedicated HttpOnly cookie gives the deployment administration role the same protection that site sessions already use, while keeping the installation and site cookies separate.

## What Changes

- Set an `installation_admin_jwt` cookie after a successful login. The cookie uses `Path=/api/v4/installation`, `HttpOnly`, `SameSite=Lax`, `Secure` when the deployment uses HTTPS, and a max age equal to the existing one-day session lifetime.
- **BREAKING**: Remove `jwt` from the login response body and return the usual success response instead. Browser and operator scripts must use the cookie.
- Accept the installation cookie in installation administrator authentication. Continue accepting `Authorization: Bearer` as a compatibility path for tokens already issued or held by API clients. Bearer takes precedence when both are present.
- Keep using the same session row, expiry, administrator lookup, and revocation checks for both cookie and Bearer credentials. A site `jwt` cookie or site session must not authorize an installation route.
- Clear the installation cookie on logout and on a successful password change. Logout still requires a valid session and revokes only that session. Password change continues to revoke every session for the administrator.
- Update the operator scripts and API documentation to use a cookie jar. Remove the JSON token dependency from the curl examples, file-storage integration test, and federation site-creation script.
- Update the Vue deployment administration client to build its session from the cookie and `/me` validation. Remove the `Authorization` header, `sessionStorage` token, and installation auth adapter token getter. Requests use same-origin credentials so the browser can send the installation cookie.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/site-administration`: Installation administrator login, session authentication, logout, and password change use a dedicated HttpOnly cookie. The login response no longer exposes the session token, and Bearer authentication remains a compatibility path.

## Impact

- Backend routes and authentication: `crates/api/api_utils/src/installation_admin.rs`, `crates/api/api_utils/src/utils.rs`, `crates/api/routes/src/installation.rs`, `crates/db_views/site/src/installation.rs`, and installation route tests.
- Backend operator tooling and documentation: `docs/installation-administration.md`, `scripts/test_file_storage_integration.py`, and `docker/federation/create-multisite-sites.sh`.
- Frontend repository `lemmyms-ui`: `vue-app/src/services/installationAdmin.ts`, `vue-app/src/services/installationAdminSession.ts`, router and component tests, `docs/installation-admin-panel.md`, and the `installation-administration-ui` specification.
- No database migration is required. Existing sessions remain usable through the cookie or the Bearer fallback until they expire or are revoked. Clients that parse `jwt` from the login response must be updated during deployment.
