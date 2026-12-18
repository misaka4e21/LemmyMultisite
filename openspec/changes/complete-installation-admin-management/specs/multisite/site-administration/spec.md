# Spec Delta

## MODIFIED Requirements

### Requirement: Site removal
Removing a site SHALL first disable it, stop its background and federation work, then remove or archive its local accounts, local actors, local content, site-scoped policy, queues, and media references in one transaction. Cross-site media serving references to the removed site SHALL be cleared. Shared remote objects and media objects with other references MUST remain. The hostname SHALL be recorded as removed, and a failed removal MUST NOT commit partial deletion and leave the site disabled.

#### Scenario: Remove one site
- **WHEN** the installation administrator removes site A
- **THEN** site A stops serving requests
- **AND** remote objects and media still used by site B remain available

#### Scenario: Remove a site referenced by another site's media
- **WHEN** site B content references media served by site A and the installation administrator removes site A
- **THEN** the removal succeeds
- **AND** site B's content row remains
- **AND** media still referenced by another site remains available

#### Scenario: Removal fails
- **WHEN** a database or storage cleanup step fails during site removal
- **THEN** the site remains disabled and no partial deletion is committed

#### Scenario: AP identifier reuse
- **WHEN** a site is removed
- **THEN** its hostname and AP identifiers are not reassigned by site creation, hostname change, or startup bootstrap

#### Scenario: Remove the last site
- **WHEN** the installation administrator removes the last remaining site
- **THEN** the installation administration API remains reachable
- **AND** restarting the process does not recreate the removed bootstrap hostname

### Requirement: Administrator boundaries
A site administrator SHALL manage only the current site. The installation administrator SHALL manage site lifecycle, installation settings, installation administrator accounts, the installation-wide instance denylist, the media deletion queue, and the installation audit log. The installation administrator MUST NOT gain site-level moderation powers through that role, and a site administrator MUST NOT call installation administration endpoints.

#### Scenario: Cross-site admin call
- **WHEN** site A's administrator calls an admin endpoint on site B
- **THEN** the system returns 403

#### Scenario: Site administrator calls an installation endpoint
- **WHEN** a site administrator calls an installation administration endpoint with a site session
- **THEN** the request is rejected as unauthorized
- **AND** no installation setting, lifecycle state, denylist entry, or media queue state changes

### Requirement: Configuration boundary
Installation configuration SHALL contain database, pict-rs, SMTP transport, bind address, worker counts, logging, and object storage. Site configuration SHALL contain hostname, site name, SMTP sender, registration policy, federation policy, image policy, languages, and site administrators. Installation SMTP transport and fallback sender SHALL be readable and updatable through the installation settings API. Site SMTP settings take precedence.

#### Scenario: New site without restart
- **WHEN** the installation administrator creates a site
- **THEN** the site starts serving without editing the installation config file or restarting the process

#### Scenario: Site SMTP settings override installation settings
- **WHEN** a site has a site-specific SMTP connection and the installation administrator changes the installation SMTP connection
- **THEN** email sent for that site uses the site-specific connection
- **AND** other sites without a site-specific connection use the updated installation connection

## ADDED Requirements

### Requirement: Installation administration routes are host-independent
Installation administration routes SHALL run with the base application context and SHALL NOT require a matching enabled LocalSite. Except for login, they SHALL require an installation administrator session. Site sessions MUST NOT authorize them, and installation administrator credentials MUST NOT authorize site APIs. Responses SHALL set no-store caching and MUST NOT disclose site-scoped content.

#### Scenario: No site exists
- **WHEN** a deployment has zero local sites and the installation administrator signs in
- **THEN** login succeeds
- **AND** the installation administrator can list sites and create a site

#### Scenario: All sites are disabled
- **WHEN** every site is disabled and the installation administrator calls an installation route
- **THEN** the route performs the requested installation action
- **AND** disabled sites still return not found to ordinary site requests

#### Scenario: Cross-token use
- **WHEN** a site session token is sent to an installation route or an installation token is sent to a site API route
- **THEN** the request is rejected as unauthorized

#### Scenario: Caching
- **WHEN** a client receives a response from an installation administration route
- **THEN** the response carries a no-store cache policy

### Requirement: Installation site listing and detail
The installation administrator SHALL list every local site, including disabled sites, with its identifier, hostname, site name, status, creation time, and safe configuration summary. The installation administrator SHALL read one site by identifier and SHALL read removed-site tombstones. Responses MUST NOT include SMTP connection strings or other credentials. Unknown identifiers SHALL return not found.

#### Scenario: List includes disabled sites
- **WHEN** the installation administrator lists sites and one site is disabled
- **THEN** the response includes that site with a disabled status

#### Scenario: Read one site
- **WHEN** the installation administrator requests an existing site by identifier
- **THEN** the response returns that site's detail
- **AND** the response omits SMTP connection credentials

#### Scenario: Unknown site
- **WHEN** the installation administrator requests a missing site identifier
- **THEN** the request returns not found

#### Scenario: Removed hostnames remain visible
- **WHEN** the installation administrator lists removed-site tombstones
- **THEN** the response contains each removed hostname and removal time

### Requirement: Installation site enable and disable
The installation administrator SHALL enable or disable an existing site. Disabling SHALL stop the site from serving requests and from starting new sends, retries, or background work while preserving its data. Enabling SHALL restore request routing, background work, and federation configuration without a process restart. Repeated requests that leave the state unchanged SHALL succeed without changing other sites.

#### Scenario: Disable a site
- **WHEN** the installation administrator disables site A
- **THEN** site A stops serving requests
- **AND** site A's workers stop starting new sends or retries
- **AND** site B continues to serve requests and federate

#### Scenario: Enable a site
- **WHEN** the installation administrator enables site A
- **THEN** site A serves requests again without a restart
- **AND** its federation workers resume when scheduled

#### Scenario: Repeated disable or enable
- **WHEN** the installation administrator disables an already disabled site or enables an already enabled site
- **THEN** the request succeeds and no other site changes

### Requirement: Installation runtime follows site lifecycle changes
Creating, enabling, disabling, renaming, or removing a site SHALL update runtime tenant caches, site-view caches, federation policy caches, federation configuration, and worker membership without a process restart. A new or re-enabled site SHALL be able to send and receive federation according to its configuration. A disabled or removed site MUST NOT retain active outbound workers.

#### Scenario: Create a site during runtime
- **WHEN** the installation administrator creates site B while the process is running
- **THEN** site B serves requests on its hostname
- **AND** outbound and inbound federation for site B work without a restart

#### Scenario: Remove a site during runtime
- **WHEN** the installation administrator removes site A while workers are active
- **THEN** site A's workers stop
- **AND** no queued activity for site A is sent or retried

### Requirement: Installation administrator accounts
The installation administrator SHALL list installation administrators, create another administrator with a unique username and a password meeting the shared password policy, and delete another administrator. The system MUST prevent deletion of the last remaining administrator and deletion of the currently authenticated administrator. Administrator responses MUST NOT include password hashes.

#### Scenario: Create a second administrator
- **WHEN** an authenticated installation administrator creates another administrator with a valid username and password
- **THEN** the new administrator can sign in
- **AND** the password hash is not returned

#### Scenario: Reject invalid password
- **WHEN** an administrator creation or password change uses a password outside the allowed length range
- **THEN** the request is rejected and no account or password changes

#### Scenario: Protect the last administrator
- **WHEN** an administrator tries to delete the last remaining installation administrator
- **THEN** deletion is rejected

#### Scenario: Reject deleting the current administrator
- **WHEN** an administrator tries to delete the account used for the request
- **THEN** deletion is rejected

### Requirement: Installation administrator sessions
Each successful login SHALL create a revocable session bound to the administrator. An installation token MUST be validated against an existing, unexpired, unrevoked session and an existing administrator row. Logout SHALL revoke the current session. Password change SHALL revoke every session for that administrator. Login attempts SHALL be rate-limited independently of site limits, and failed logins MUST NOT reveal whether a username exists.

#### Scenario: Logout revokes the session
- **WHEN** an administrator logs out with a valid token
- **THEN** that token is rejected on later requests
- **AND** other active sessions for that administrator remain valid

#### Scenario: Password change revokes sessions
- **WHEN** an administrator changes their password with the correct current password
- **THEN** every existing session for that administrator is revoked
- **AND** subsequent requests must sign in with the new password

#### Scenario: Deleted administrator token
- **WHEN** an administrator account is deleted and a previously issued token is used
- **THEN** the request is rejected

#### Scenario: Login rate limit
- **WHEN** a client exceeds the login attempt limit
- **THEN** further login attempts from that client are rejected
- **AND** the response does not reveal whether a username exists

### Requirement: Installation settings management
The installation administrator SHALL read a safe installation settings view and SHALL update installation SMTP transport and fallback sender. Site SMTP settings override installation settings, and installation settings override the config file. Startup-only settings SHALL be reported read-only. Invalid connections or addresses MUST be rejected. Responses and audit records MUST NOT contain SMTP credentials.

#### Scenario: Read settings
- **WHEN** the installation administrator reads installation settings
- **THEN** the response reports mutable email settings, read-only startup setting status, and whether each mutable email value comes from a site, database, or config file
- **AND** secrets are omitted or masked

#### Scenario: Update installation email transport
- **WHEN** the installation administrator sets a valid installation SMTP connection and fallback sender
- **THEN** later email for sites without site SMTP settings uses the new values without a restart

#### Scenario: Site override takes precedence
- **WHEN** a site has its own SMTP connection and the installation email transport changes
- **THEN** that site keeps using its own connection

#### Scenario: Invalid setting
- **WHEN** the installation administrator submits an invalid SMTP URL or sender address
- **THEN** the request is rejected and the stored settings remain unchanged

#### Scenario: Clear database override
- **WHEN** the installation administrator clears the database email setting
- **THEN** sites without site SMTP settings fall back to the config file

### Requirement: Installation-wide instance denylist management
The installation administrator SHALL list, create, and remove installation-wide instance denylist entries with a domain, reason, optional expiry, and creator. The system MUST reject invalid domains and hostnames owned by a local site, and SHALL prevent site administrators from removing global entries. Responses SHALL include current entries and their expiry state.

#### Scenario: Create and list a global denial
- **WHEN** the installation administrator creates a denial for evil.example with a reason
- **THEN** the entry appears in the installation denylist
- **AND** the response includes the target domain, reason, creator, and optional expiry

#### Scenario: Remove a global denial
- **WHEN** the installation administrator removes an existing global denial
- **THEN** the entry is removed

#### Scenario: Site administrator cannot remove global entry
- **WHEN** a site administrator tries to unblock a globally denied instance through a site endpoint
- **THEN** the global entry remains in effect

#### Scenario: Invalid or local domain
- **WHEN** the installation administrator submits an invalid domain or a hostname owned by a local site
- **THEN** the request is rejected and no entry is created

### Requirement: Installation media deletion queue management
The installation administrator SHALL list pending media deletion queue entries with media metadata, queue time, attempt count, last attempt time, and last error, and SHALL trigger a retry for one entry or all pending entries. A retry SHALL use the same reference and storage checks as normal cleanup. Mutating actions SHALL be audited.

#### Scenario: List pending deletions
- **WHEN** the installation administrator lists the media deletion queue
- **THEN** the response returns pending entries with their media metadata and retry state

#### Scenario: Retry a failed entry
- **WHEN** the installation administrator retries a queued entry whose storage deletion failed earlier
- **THEN** the retry runs through the normal storage and reference checks
- **AND** the entry records the new attempt result

#### Scenario: Retry succeeds
- **WHEN** the storage deletion and object removal succeed during a retry
- **THEN** the queue entry is removed

### Requirement: Installation administration audit log
Successful site lifecycle changes, administrator account changes, installation setting changes, denylist changes, and media retry actions SHALL create an audit entry with the acting administrator, action, target type and identifier, time, and redacted summary. The installation administrator SHALL list audit entries with bounded pagination. Rejected actions and attempts that make no change MUST NOT create an entry. Audit entries MUST NOT store passwords, tokens, or SMTP credentials.

#### Scenario: Mutating action is recorded
- **WHEN** an installation administrator disables a site, updates a setting, changes the denylist, or retries media cleanup
- **THEN** one audit entry records the actor, action, target, and time

#### Scenario: Rejected action is not recorded
- **WHEN** an installation administrator action is rejected or does not change state
- **THEN** no audit entry is created

#### Scenario: Audit read is paginated
- **WHEN** the installation administrator lists more audit entries than the page size
- **THEN** entries are returned in bounded pages

#### Scenario: Secrets are omitted
- **WHEN** the audited action changes installation email settings
- **THEN** the audit summary does not contain the SMTP connection string or password

### Requirement: Installation API responses do not expose secrets
API responses SHALL omit SMTP connection strings and other credentials. Public site responses MUST NOT expose installation or site SMTP connection values. Installation site views and settings views SHALL report only whether credentials are configured, the non-secret sender address, and the configured source.

#### Scenario: Public site response
- **WHEN** any client reads the public site API
- **THEN** the response contains no SMTP connection string

#### Scenario: Installation site view
- **WHEN** the installation administrator reads site details
- **THEN** the response reports whether SMTP is configured and its sender address
- **AND** it does not contain the SMTP connection string
