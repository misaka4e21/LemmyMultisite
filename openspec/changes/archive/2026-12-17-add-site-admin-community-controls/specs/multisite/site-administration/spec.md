# Spec Delta

## ADDED Requirements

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
