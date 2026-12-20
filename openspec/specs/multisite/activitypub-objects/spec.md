# Activitypub Objects Specification

## Purpose

Store each ActivityPub object once per installation while keeping per-site visibility, moderation, and derived data separate.

## Requirements

### Requirement: Canonical object uniqueness
Person, Community, Post, Comment, and Site SHALL have one canonical row per `ap_id`. The row SHALL record `origin_local_site_id` when the object belongs to a site in this installation, and NULL when it belongs to an external instance.

#### Scenario: Shared remote post
- **WHEN** site A and site B fetch the same remote Post
- **THEN** the database contains one Post row for that `ap_id`
- **AND** each site has its own site state row

#### Scenario: Same name on two sites
- **WHEN** site A and site B each create a community named `general`
- **THEN** the two Community rows have different `ap_id` values
- **AND** each row has its own `origin_local_site_id`

### Requirement: Site presence controls visibility
A site SHALL see an object only when the site has a presence row for that object. Creating a local object SHALL create the origin site's presence row. Receiving an activity SHALL create the destination site's presence row. The existence of a canonical row alone MUST NOT make an object visible to a site. Optimizations to site-scoped post listings MUST preserve this visibility rule.

#### Scenario: Activity not delivered
- **WHEN** site A creates a local post
- **AND** site B has not received the post through federation
- **THEN** site B does not list or read the post

#### Scenario: Activity delivered
- **WHEN** site B receives the post
- **THEN** site B creates its presence row
- **AND** the post becomes visible to site B under its federation policy

#### Scenario: Bootstrap actors
- **WHEN** first-site setup or site provisioning creates the administrator or system account
- **THEN** the owning site has a `person_site` row for that Person

#### Scenario: Existing local person without presence
- **WHEN** the installation has a local Person row with no site presence
- **THEN** the owning site gains a presence row for that Person

#### Scenario: Local active listing preserves site scope
- **WHEN** a client requests the local active post listing on site A
- **THEN** the response includes only posts visible to site A
- **AND** ranking and pagination return the same results as the unoptimized query

### Requirement: Origin moderation and local moderation are separate
The canonical object SHALL store moderation and deletion state that the origin instance published. Site state rows SHALL store moderation that the local site applied. A local removal on site A MUST NOT change the canonical object or site B's view.

#### Scenario: Local removal of a remote post
- **WHEN** site A's administrator removes a remote post
- **THEN** site A's state row records the removal
- **AND** site B's view and the canonical post remain unchanged

#### Scenario: Origin removal
- **WHEN** the origin community removes a post
- **THEN** the canonical post records the origin removal
- **AND** every site that has the post sees it as removed

### Requirement: Shared rows contain source data
Canonical rows SHALL store source URLs and media identifiers. They MUST NOT store proxy URLs or thumbnail URLs that contain a site hostname. Views SHALL build per-site proxy and thumbnail URLs from the tenant context.

#### Scenario: Remote image post
- **WHEN** site A fetches a remote image post
- **THEN** the canonical row keeps the source URL
- **AND** site A and site B each render their own proxy URL

### Requirement: Aggregates follow content scope
Aggregates for content that is globally shared in the Fediverse MAY be stored at installation level. Aggregates or state that depend on a site's local users or local moderation SHALL be stored in the site state rows.

#### Scenario: Shared remote post score
- **WHEN** users on site A and site B vote on the same remote post
- **THEN** the installation may keep a combined score for the canonical post
- **AND** site-local moderation and presence remain separate

### Requirement: Object upsert is idempotent
Receiving the same object or activity more than once SHALL update the canonical row in place and MUST NOT create a duplicate. Activity delivery records SHALL be scoped per site.

#### Scenario: Duplicate activity
- **WHEN** site A receives the same activity twice
- **THEN** the second delivery is ignored for site A
- **AND** a later delivery to site B is processed for site B

### Requirement: Private messages stay private
PrivateMessage rows SHALL be visible only to the sender's site and the recipient's site. Shared object rules MUST NOT expose a private message to an unrelated site.

#### Scenario: Private message on another site
- **WHEN** site A's user sends a private message to a user on site B
- **THEN** site C cannot read or list that message

### Requirement: Permanent deletion respects ownership and shared references
A site administrator SHALL permanently purge only objects owned by the current site. Purging or banning SHALL NOT delete or modify another site's local objects, shared canonical objects, other sites' state, or media still referenced by another site. Site-local moderation of shared objects SHALL change only the acting site's state unless an authorized origin action applies. The system SHALL reject a purge before side effects when physical deletion would affect protected dependencies that cannot be preserved safely. Background cleanup and federation side effects SHALL observe the same boundary.

#### Scenario: Purge another site's content
- **WHEN** site A's administrator attempts to purge a person, community, post or comment owned by site B
- **THEN** the request is rejected and the object and associated data remain unchanged

#### Scenario: Moderate a shared remote object
- **WHEN** site A applies a permitted local moderation action to a shared remote object
- **THEN** site A's state changes without deleting or altering the canonical object or site B's state

#### Scenario: Shared media
- **WHEN** an authorized purge removes an eligible site A object whose media is still referenced by site B
- **THEN** site B's media remains available

#### Scenario: Cross-site dependent content
- **WHEN** purging a site A community, post, or comment would cascade into site B or shared content
- **THEN** the system preserves the protected content and site state
- **AND** it rejects the purge before side effects if preservation cannot be guaranteed

#### Scenario: User purge background cleanup
- **WHEN** site A purges its user who has content or moderation relationships visible to another site
- **THEN** background cleanup does not modify another site's local objects or state
- **AND** no unauthorized federation activity is emitted

#### Scenario: Rejected purge
- **WHEN** a purge is rejected due to ownership or protected dependencies
- **THEN** it creates no moderation log, background cleanup, or federation activity

### Requirement: Site-local community bans are separate from canonical moderation
A site-local ban SHALL be stored only in the banning site's state. The canonical Community row and the origin site's moderation state MUST remain unchanged. The ban SHALL suppress the community's visibility and federation effects on that site until an administrator unbans it. Unbanning SHALL restore normal site visibility without deleting existing posts, comments, follows, media, or another site's references.

#### Scenario: Ban does not change canonical or other site state
- **WHEN** site A bans a remote community that site B also sees
- **THEN** the canonical community row is unchanged
- **AND** site B's presence, moderation state, and content visibility remain unchanged

#### Scenario: Incoming federation does not restore access
- **WHEN** site A receives a community update, follow, post, or comment activity for a community banned on site A
- **THEN** the ban remains active and the community and content remain inaccessible to non-administrators on site A
- **AND** processing for other sites is unaffected

#### Scenario: Unban preserves shared data
- **WHEN** site A unbans a community whose posts or media are also referenced by site B
- **THEN** site A restores normal policy-based visibility
- **AND** shared posts, comments, media, and site B references remain intact

### Requirement: Targeted moderation activities are not public
Activities addressed only to specific inboxes, including reports, warnings, report resolutions, and announcements that carry them, SHALL be marked non-public. `GET /activities/{type}/{id}` MUST deny non-public activities without returning their JSON. Direct inbox delivery and public activities SHALL keep existing behavior.

#### Scenario: Anonymous fetch of a moderation activity
- **WHEN** an anonymous client requests a report, warning, or report resolution activity URL
- **THEN** the server denies the request and returns no activity JSON

#### Scenario: Announce carrying a moderation activity
- **WHEN** an anonymous client requests an announce URL whose nested object is a targeted moderation activity
- **THEN** the server denies the request and returns no nested JSON

#### Scenario: Unrelated authenticated user
- **WHEN** an authenticated user who is not an intended recipient requests a targeted moderation activity
- **THEN** the server denies the request

#### Scenario: Public activity fetch
- **WHEN** a client requests a public create, update, or follow activity from a public community
- **THEN** the server returns the activity as before

#### Scenario: Inbox delivery
- **WHEN** a targeted moderation activity is delivered to its recipient inbox
- **THEN** the inbox processes it under existing handlers

### Requirement: Private community fetch checks the signed user
For a local private community, an ActivityPub content request signed by a user actor SHALL require that user to be an accepted follower, moderator, or administrator of the community. An instance actor signature MAY use the accepted-follower instance rule. Public and unlisted community behavior SHALL remain unchanged.

#### Scenario: User actor from an instance with one follower
- **WHEN** a remote user actor signs a request for a private community on an instance that has an accepted follower and the user is not accepted
- **THEN** the server denies access

#### Scenario: Accepted follower user actor
- **WHEN** an accepted follower signs a request for private community content
- **THEN** the server allows the request

#### Scenario: Instance actor signed fetch
- **WHEN** an instance actor signs a request for an instance that has an accepted follower
- **THEN** the existing instance-level signed-fetch rule applies

#### Scenario: Instance without accepted follower
- **WHEN** a site actor signs a request from an instance with no accepted follower
- **THEN** the server denies access

#### Scenario: Public community user actor
- **WHEN** a user actor requests content from a public community
- **THEN** public community access rules remain unchanged
