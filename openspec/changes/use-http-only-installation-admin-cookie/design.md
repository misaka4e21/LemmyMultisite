# Design

## Context

See `proposal.md` for the motivation and `specs/multisite/site-administration/spec.md` for the required behavior.

Installation administration routes run without a tenant. They use the base context, so they cannot copy the site cookie's `Secure` calculation from `TenantContext`. The deployment TLS setting already defines the public scheme for this server and is used when installation routes provision sites.

The site browser session uses a host cookie named `jwt` with `Path=/`. The installation panel runs on the same origin. A second cookie named `jwt` would overwrite the site session and be ambiguous to every authentication helper.

The backend session table already stores an expiry and supports revoking one session or every session for an administrator. This change changes credential transport and lifecycle cleanup. Session lookup and revocation stay in the database.

## Goals / Non-Goals

**Goals:**

- Keep the installation administrator token out of browser JavaScript storage and response bodies.
- Isolate the installation cookie from site cookies and site API requests.
- Preserve existing Bearer tokens for API clients during the transition.
- Keep operator scripts and documentation working with cookie jars.
- Keep browser state valid across reloads and tabs for the existing one-day session lifetime.

**Non-Goals:**

- Add a new programmatic API token format or an opt-in login parameter that returns the JWT.
- Change the site `jwt` cookie or site authentication.
- Change session duration, revocation storage, or rate limits.
- Add cross-tab logout broadcasts. Other tabs clear when their next request returns unauthorized.

## Decisions

### Use a dedicated path-scoped cookie

Define `installation_admin_jwt` as the cookie name. Set it with `Path=/api/v4/installation`, no `Domain` attribute, `HttpOnly`, `SameSite=Lax`, and a max age equal to `INSTALLATION_ADMIN_SESSION_DAYS` days.

The narrower path keeps the browser from sending the administrator cookie to site APIs, frontend assets, or other routes. The site `jwt` cookie has `Path=/` and still reaches installation routes, so the backend ignores it during installation authentication. The distinct names prevent one session from overwriting the other.

Use `SameSite=Lax` to match the existing site cookie. Installation mutations use POST, PUT, and DELETE. Browsers do not attach Lax cookies to cross-site requests with those methods, and top-level navigation cannot perform the mutations.

### Derive Secure from the deployment TLS setting

Set `Secure` when `context.settings().tls_enabled` is true. Installation route handlers have no tenant and no trusted proxy scheme setting. Reusing the deployment protocol setting matches site provisioning and avoids basing cookie security on an untrusted forwarding header.

Deployments that terminate TLS at a proxy already need this setting to describe their public scheme. A test deployment over plain HTTP sets it false.

### Return a success body without a token

Change login to return the shared success response. Remove the login response type that contains `jwt`. Do not add a request flag or query parameter that returns the token.

An opt-in switch would still let same-origin script ask for the token during login. The repository has three non-browser callers, and each can keep the cookie with a cookie jar or by reading `Set-Cookie`. Removing token issuance gives browser sessions one path and makes the security property easy to test.

The backend continues to accept Bearer tokens that already exist. This keeps existing API clients working at deployment time. After this change, Bearer authentication does not provide a way to obtain a new token through the login endpoint.

### Use one credential source with Bearer precedence

Installation authentication checks for an Authorization Bearer token first. If one is present, the request uses it and fails when it is invalid. If no Bearer token is present, authentication reads `installation_admin_jwt`. A request does not fall back from a rejected Bearer token to a cookie.

This keeps API client behavior explicit. Browser requests do not send an Authorization header, so they use the cookie. Using one credential per request avoids ambiguity when a browser or test sends both values and makes session revocation predictable.

The selected credential goes through the existing claim validation, active session lookup, administrator ID check, and administrator row lookup.

### Clear the cookie when the session ends

Logout resolves the request credential and adds a removal cookie with the same name, path, and security attributes. When authentication succeeds, it revokes the current session and returns success. When authentication fails, it still clears the cookie and returns the existing unauthorized error. The handler must build the response directly so the unauthorized path also includes the removal cookie.

A successful password change revokes every session for the administrator and returns a removal cookie with the success response. A rejected password change leaves the cookie intact.

The login handler replaces any existing installation cookie on success and leaves cookies unchanged on failure. All login and logout responses keep the installation route no-store policy.

### Let the frontend rely on the cookie and memory

Remove the login response's token field and the auth adapter's token getter. Installation requests no longer add `Authorization` and use `credentials: "same-origin"` so the browser sends the cookie. The login request still skips the unauthorized session callback so invalid credentials do not look like an expired existing session.

The Vue session service keeps the current administrator and status in reactive memory. It has no token field and does not read or write `sessionStorage`. On a new page load, the router validates through `/api/v4/installation/me`. A successful response restores the in-memory administrator. A 401 or 403 clears the state and triggers the existing redirect behavior.

Login posts credentials, then calls `/me` to populate the administrator from the cookie session. Logout and password change clear memory after the backend accepts the request. A failed logout keeps memory so the operator can retry. A 401 during logout already clears memory through the unauthorized path.

Closing a tab no longer ends the session. The cookie is shared within the browser profile, and each tab validates it on load. Logout in one tab changes the shared session, while another open tab discovers the change on its next request and follows the existing unauthorized redirect.

### Update operator tooling

The curl examples save the login cookie and send it on later requests. The Python file-storage integration test reads the login `Set-Cookie` header and sends the cookie pair. The federation shell script uses a temporary cookie jar and removes it on exit.

The documentation drops the JSON token example and describes cookie authentication plus the Bearer compatibility path.

### Verify the isolation boundaries

Backend tests cover cookie attributes for HTTP and HTTPS deployments, login without a body token, cookie-only auth, Bearer auth, Bearer precedence, site cookie rejection, installation cookie rejection on site routes, logout revocation and cookie clearing, password-change cookie clearing, admin deletion, and expired sessions. Route-level tests exercise login through cookie then use only the cookie for subsequent requests.

Frontend tests cover same-origin credentials, absence of Authorization headers, no session storage access, session restore through `/me`, invalid login, logout success and failure, password change, unauthorized redirects, and router entry without a stored token.

## Risks / Trade-offs

- [Same-origin script can still call installation APIs while the browser holds a valid cookie] -> HttpOnly stops token theft and offline reuse. Path scoping and SameSite reduce exposure. A full cross-site scripting fix remains separate.
- [Mixed backend and frontend versions break login] -> Deploy both images from one release tag. The standard Compose deployment already resolves both images from one tag. A zero-downtime rolling release needs a temporary phase that returns the token before this final removal.
- [Existing API clients cannot obtain new Bearer tokens after deployment] -> Update in-repository scripts to cookie jars in the same change. Existing Bearer tokens remain valid until expiry or revocation.
- [A revoked session leaves an expired cookie in the browser after an unrelated 401] -> The cookie expires with the one-day session, and login replaces it. Logout and password change clear it immediately.
- [Other tabs keep in-memory administrator state until their next request] -> Every installation request handles 401 through the shared unauthorized path. Adding a broadcast channel is outside this change.
- [A proxy deployment with an incorrect TLS setting can omit Secure] -> Use the same `tls_enabled` setting that already controls public site URLs and document the requirement for HTTPS deployments.

## Migration Plan

1. Implement backend cookie issuance, cookie authentication, Bearer compatibility, cookie clearing, and response changes. Update backend tests, operator scripts, and API documentation.
2. Update the frontend session service and request helper in the same release. Update frontend tests, documentation, and the `installation-administration-ui` specification.
3. Deploy matching backend and frontend images. Users with only a `sessionStorage` token sign in once. Existing cookie or Bearer credentials remain usable until their session expires or is revoked.
4. Roll back by deploying the previous matching image pair. No database migration or data rollback is required. Sessions created by the new version remain ordinary expired or revocable rows, and the old frontend ignores the new cookie.
