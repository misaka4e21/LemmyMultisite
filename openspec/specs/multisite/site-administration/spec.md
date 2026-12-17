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
Removing a site SHALL first disable it, then remove or archive its local accounts, local actors, local content, site-scoped policy, queues, and media references. Shared remote objects and media objects with other references MUST remain.

#### Scenario: Remove one site
- **WHEN** the installation administrator removes site A
- **THEN** site A stops serving requests
- **AND** remote objects and media still used by site B remain available

#### Scenario: AP identifier reuse
- **WHEN** a site is removed
- **THEN** its hostname and AP identifiers are not reassigned to a new site

### Requirement: Administrator boundaries
A site administrator SHALL manage only the current site. The installation administrator SHALL manage site lifecycle and installation settings and MUST NOT gain site-level moderation powers through that role.

#### Scenario: Cross-site admin call
- **WHEN** site A's administrator calls an admin endpoint on site B
- **THEN** the system returns 403

### Requirement: Configuration boundary
Installation configuration SHALL contain database, pict-rs, SMTP transport, bind address, worker counts, logging, and object storage. Site configuration SHALL contain hostname, site name, SMTP sender, registration policy, federation policy, image policy, languages, and site administrators.

#### Scenario: New site without restart
- **WHEN** the installation administrator creates a site
- **THEN** the site starts serving without editing the installation config file or restarting the process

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
