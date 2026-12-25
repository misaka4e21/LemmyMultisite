# Site Administration Specification

## Purpose

Let an installation operator create and manage independent Fediverse sites without giving the operator a Fediverse Person identity.

## Requirements

### Requirement: Installation administrator is separate
The system SHALL provide an installation administrator identity that is not a Person, LocalUser, or ActivityPub actor. Installation administrator credentials MUST NOT authenticate against a site API.

#### Scenario: Installation admin login
- **WHEN** the installation administrator signs in
- **THEN** the session can list and manage sites
- **AND** the session cannot act as a site user

### Requirement: Site provisioning
Creating a site SHALL create an Instance row for the hostname, a Site actor with its keypair and AP identifiers, a system account, a LocalSite row, a LocalSiteRateLimit row, and the initial site administrator in one transaction.

#### Scenario: Create site
- **WHEN** the installation administrator creates `b.example` with an initial administrator
- **THEN** the new site can serve `/api/v4/site` on `b.example`
- **AND** its AP actor identifiers use `https://b.example`

#### Scenario: Hostname conflict
- **WHEN** the installation administrator creates a site with an existing hostname
- **THEN** the transaction fails and no partial site rows remain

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

### Requirement: Existing account exemptions are site-scoped
When a site changes from not requiring email verification to requiring it, the system SHALL mark existing local accounts owned by that site as email verified. When a site changes from not requiring registration applications to requiring them, the system SHALL mark existing local accounts owned by that site as having accepted applications. These changes MUST NOT alter accounts owned by another site. New registrations SHALL remain subject to the site's current policy.

#### Scenario: Enable email verification
- **WHEN** site A enables required email verification
- **THEN** existing site A accounts are marked email verified
- **AND** site B account verification states remain unchanged

#### Scenario: Enable registration applications
- **WHEN** site A enables required registration applications
- **THEN** existing site A accounts are marked as having accepted applications
- **AND** site B account application states remain unchanged

#### Scenario: Policy remains enabled
- **WHEN** site A edits settings without transitioning either policy from disabled to enabled
- **THEN** the edit does not grant the corresponding exemption to its accounts

#### Scenario: New account after policy change
- **WHEN** an account registers on site A after the relevant policy is enabled
- **THEN** the account is subject to the site's verification and application policy

### Requirement: Site-owned administrative configuration
OAuth providers, custom emoji and taglines SHALL belong to exactly one site. Create, list, site response, update and delete operations SHALL use the current site; modifying one site's configuration SHALL NOT change another site's configuration or cached responses.

#### Scenario: Cross-site configuration ID
- **WHEN** site A's administrator updates or deletes site B's OAuth provider, custom emoji or tagline by ID
- **THEN** the request is rejected and site B's configuration remains unchanged

#### Scenario: Site configuration listing
- **WHEN** a client reads site A's configuration or lists its emoji or taglines
- **THEN** it receives only site A's corresponding records

### Requirement: Administrative targets and reports are scoped
Administrator assignment, removal, hierarchy checks, site bans, registration actions, reports, report counts, bulk operations and purge SHALL be scoped to the current site and the action's target. Handling a report SHALL require authority over that report; a report's global ID alone MUST NOT grant access to its content.

#### Scenario: Assign another site's user
- **WHEN** site A's administrator attempts to grant or remove administrator status for a site B account
- **THEN** the system rejects the request and leaves site B's account unchanged

#### Scenario: Another site's private message report
- **WHEN** site A's administrator attempts to resolve or read a private message report outside site A's authority
- **THEN** the system rejects the request without returning the report or private message

#### Scenario: Report count
- **WHEN** an administrator reads the current site's report count
- **THEN** the count excludes reports outside that site's authority

#### Scenario: Federated report received by multiple sites
- **WHEN** a federated report is received by site A and site B
- **THEN** each receiving site has its own report association and resolution state
- **AND** resolving the report on site A does not resolve or expose site B's state

### Requirement: Registration decisions are authorized before side effects
The system SHALL verify that the request site, administrator account, and registration application belong to the same site before changing an application or account. Approval and denial SHALL update the application and account atomically. The system MUST NOT send a decision email for a rejected or failed decision.

#### Scenario: Another site's application
- **WHEN** a site A administrator approves or denies a site B application by ID
- **THEN** the request is rejected
- **AND** the application and account remain unchanged and no decision email is sent

#### Scenario: Valid decision
- **WHEN** a site A administrator approves or denies a site A application
- **THEN** the application and account reflect the decision together
- **AND** any decision email uses site A's configuration

#### Scenario: Request site differs from administrator site
- **WHEN** an administrator submits a registration decision through a different site
- **THEN** the request is rejected before any update or email

#### Scenario: Decision update fails
- **WHEN** either database update fails
- **THEN** neither update is committed and no decision email is sent

### Requirement: Existing configuration migration preserves ownership
Migration SHALL assign existing global configuration to one site per record. A single-site installation SHALL assign records to its only site. A multi-site installation SHALL require an explicit complete ownership mapping and SHALL reject migration when ownership or OAuth account associations are ambiguous or inconsistent; failed migration MUST leave existing data unchanged.

#### Scenario: Incomplete multi-site mapping
- **WHEN** a multi-site installation migrates with a missing or invalid configuration mapping
- **THEN** migration fails without assigning or copying the affected records

#### Scenario: Existing OAuth association
- **WHEN** an OAuth account belongs to a different site from its mapped provider
- **THEN** migration fails and reports the conflict for resolution

### Requirement: Site administrator can search the site user list
The admin user list SHALL support case-insensitive partial matching against a local user's username or email while retaining current-site filtering and cursor pagination.

#### Scenario: Search by username or email
- **WHEN** a site administrator searches with a fragment matching a local user's username or email regardless of letter case
- **THEN** the site user list includes that account

#### Scenario: Search is tenant-scoped
- **WHEN** a site administrator searches for a username or email belonging only to another site's local account
- **THEN** that account is absent from the result

#### Scenario: Search results use pagination
- **WHEN** a search matches more local accounts than the requested page size
- **THEN** the API returns the matching accounts across pages using its cursor pagination

### Requirement: Site administrator can read a site user's details
The admin user detail endpoint SHALL require a site administrator and SHALL return details, including administrator status, only for a local account owned by the current site.

#### Scenario: Authorized detail read
- **WHEN** a site administrator reads a local account owned by the current site
- **THEN** the API returns that account's user details and administrator status

#### Scenario: Non-administrator detail read
- **WHEN** a non-administrator requests the admin user detail endpoint
- **THEN** the API rejects the request as unauthorized

#### Scenario: Cross-site detail read
- **WHEN** a site administrator requests details for a local account owned by another site
- **THEN** the API returns NotFound and does not disclose the account details

### Requirement: Site administrators can list all local and banned communities
The administrator community listing SHALL require a site administrator for the current site. It SHALL return every community owned by the current site, including directory-hidden, login-required, private, removed, deleted, and unfollowed communities. It SHALL also return non-local communities banned on the current site with their ban state. Results SHALL support case-insensitive partial search and cursor pagination. Communities owned by another site that are not banned on the current site MUST NOT appear.

#### Scenario: Owned communities appear regardless of visibility
- **WHEN** a site A administrator lists communities
- **THEN** every community whose origin is site A appears
- **AND** directory visibility, login requirements, privacy, removal, deletion, and follow state do not exclude it

#### Scenario: Banned non-local communities appear with ban state
- **WHEN** site A has banned a non-local community
- **THEN** the administrator listing includes it with a banned flag
- **AND** the normal community listing does not return it to ordinary users

#### Scenario: Search and pagination
- **WHEN** a site administrator searches with a partial name or title in any letter case and more matches exist than the limit
- **THEN** the response contains only matching communities across cursor pages

#### Scenario: Another site's community is excluded unless banned
- **WHEN** site B owns a local community that is visible to site A but not banned on site A
- **THEN** it does not appear in site A's administrator community listing

### Requirement: Site administrators can manage every community owned by the current site
A site administrator SHALL be authorized to perform community management actions on a community whose origin is the current site without holding a moderator role in that community. Actions include editing metadata or policy, removing or restoring, deleting or restoring, purging when eligible, assigning or removing moderators, banning users, transferring ownership, and managing tags or images. Existing input validation, recipient consent, and administrator hierarchy checks SHALL still apply.

#### Scenario: Administrator edits a community without being its moderator
- **WHEN** a site A administrator who is not a moderator edits a site A community
- **THEN** the update is accepted and recorded

#### Scenario: Administrator removes, deletes, or purges a local community
- **WHEN** a site A administrator removes, deletes, or purges an eligible site A community
- **THEN** the action succeeds under the community's origin rules
- **AND** the corresponding state and moderation log reflect the action

#### Scenario: Administrator assigns or removes a moderator
- **WHEN** a site A administrator assigns or removes a moderator for a site A community
- **THEN** the moderator change succeeds subject to existing hierarchy and consent rules

#### Scenario: Administrator cannot use site authority on a non-local community
- **WHEN** a site A administrator who is not an authorized moderator attempts to edit, canonically delete, transfer, or purge a community owned by site B or a remote instance
- **THEN** the request is rejected before any shared state, moderation log, media, or federation side effect

### Requirement: Local removal remains separate from a site ban
A site administrator SHALL be able to mark a visible non-local community removed for the current site. This SHALL change only the current site's removal state, MUST NOT alter canonical community fields or another site's state, and SHALL NOT create a site ban. A banned community SHALL remain inaccessible regardless of its removal state.

#### Scenario: Locally remove a non-local community
- **WHEN** a site A administrator marks a visible remote or site B community removed
- **THEN** only site A's removal state changes
- **AND** the canonical community and other sites remain unchanged

#### Scenario: Removal does not override a ban
- **WHEN** a community is banned on site A and an administrator removes or restores it there
- **THEN** the community and its content remain inaccessible to non-administrators until the ban is lifted

### Requirement: Site administrators can ban non-local communities within the current site
A site administrator SHALL be able to ban or unban a community visible to the current site whose origin is not the current site. A ban SHALL require a non-empty reason, remain in effect until removed, and apply only to the current site. It MUST NOT modify the canonical community, another site's presence or moderation state, shared media, or federation queues, and MUST NOT emit an origin removal activity. Banning a community owned by the current site SHALL be rejected.

#### Scenario: Ban a remote community
- **WHEN** a site A administrator bans a remote community visible to site A with a reason
- **THEN** site A records the ban and a moderation log entry
- **AND** the canonical community and all other sites remain unchanged
- **AND** no federation activity is emitted for the ban

#### Scenario: Ban another site's local community
- **WHEN** a site A administrator bans a site B local community visible to site A
- **THEN** the ban applies only on site A
- **AND** site B's community, presence, and moderation state remain unchanged

#### Scenario: Unban restores normal visibility
- **WHEN** a site A administrator unbans a banned community with a reason
- **THEN** site A removes the ban state and records the unban
- **AND** ordinary visibility follows the community's current policy and any prior local removal state

#### Scenario: Ban current-site community is rejected
- **WHEN** a site A administrator attempts to ban a community owned by site A
- **THEN** the request is rejected without changing community state or moderation data

#### Scenario: Missing reason or invisible target
- **WHEN** a site administrator submits a ban without a reason, or for a community with no current-site visibility
- **THEN** the request is rejected without a ban record, moderation log entry, or queued work

### Requirement: A site-local ban hides the community and its content
On a site where a community is banned, the system SHALL hide the community and its content from every non-administrator user and reject their interactions with it. This includes listings, search, directories, direct reads, feeds, saved or liked content, notifications, follows, invitations, reports, votes, posts, comments, and community actions. Administrators SHALL retain access through the administrator listing so they can review and unban the community.

#### Scenario: Banned community is absent from discovery and direct reads
- **WHEN** an anonymous user or non-administrator lists, searches, or directly requests a banned community
- **THEN** the community is absent from listings or returned as not found

#### Scenario: Content is hidden from feeds and direct reads
- **WHEN** a non-administrator requests feeds, saved or liked content, notifications, or direct post or comment URLs for a banned community
- **THEN** content from that community is not returned

#### Scenario: Interactions are rejected
- **WHEN** a non-administrator attempts to follow, invite, report, vote, post, comment, or manage a banned community
- **THEN** the request is rejected without database, moderation log, notification, media, or federation side effects

#### Scenario: Administrator can review and unban
- **WHEN** a site administrator reads a banned community through the administrator community listing
- **THEN** the community and its banned state are returned
- **AND** unbanning restores ordinary visibility without deleting existing content or follows

### Requirement: Community ban actions are recorded in the moderation log
Each successful ban and unban SHALL create a moderation log entry scoped to the current site with the acting administrator, target community, action state, and reason. Rejected actions and repeated requests that leave the ban state unchanged MUST NOT create a duplicate entry.

#### Scenario: Successful ban or unban is logged
- **WHEN** a site administrator bans or unbans a non-local community
- **THEN** one moderation log entry records the actor, community, resulting state, and reason
- **AND** it is visible only within the current site

#### Scenario: Rejected or unchanged action is not logged
- **WHEN** a ban request is rejected or the community is already in the requested state
- **THEN** no additional moderation log entry is created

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
