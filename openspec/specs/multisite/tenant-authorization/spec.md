# Tenant Authorization Specification

## Purpose

Enforce authorization for every protected action using the request site, the acting identity, and the target resource, including indirect and asynchronous operations.

## Requirements

### Requirement: Authorization binds actor, action, target, and site
The system SHALL authorize every protected read and write against the authenticated identity, requested action, target resource, and current site. A site administrator role SHALL NOT grant authority over another site's resources. A community moderator SHALL retain explicitly granted authority within that community, subject to the action's rules. Installation administrator credentials SHALL NOT confer site-user authority.

#### Scenario: Cross-site target ID
- **WHEN** an administrator on site A submits a protected action using a target ID owned by site B
- **THEN** the system rejects the action without exposing protected target data
- **AND** no database, cache, media, notification, federation, or queued-task side effect occurs

#### Scenario: Same-site authorized action
- **WHEN** a site A administrator performs a permitted action on an eligible site A resource
- **THEN** the system permits the action subject to existing role and hierarchy rules

#### Scenario: Community moderator
- **WHEN** a user with an explicit moderator role performs an allowed action in that community
- **THEN** the system authorizes the action under the community's applicable rules

### Requirement: Complete authorization audit
The implementation SHALL inventory and audit registered v4 and v3 routes, authentication paths, media, private messages, federation handlers, scheduled jobs, queues and background tasks for actor, target, action, tenant and side effects. It SHALL fix confirmed authorization gaps discovered by this audit and retain a reviewable record of coverage and outcomes.

#### Scenario: An additional unscoped write is found
- **WHEN** the audit confirms that a handler can change another site's protected data
- **THEN** the handler and its indirect effects are fixed and covered by a regression test before the audit task is complete

### Requirement: Authorization is preserved across indirect work
The system SHALL preserve and enforce the authorized site's scope in asynchronous work, batch operations, notifications, federation and cache invalidation. Rejected requests MUST NOT enqueue work or partially mutate protected resources.

#### Scenario: Rejected operation with background work
- **WHEN** a cross-site action would normally schedule a background deletion
- **THEN** the request is rejected before scheduling and the target remains unchanged

### Requirement: Community ban authority stays within the acting site
Authorization for a community ban or unban SHALL bind the request site, acting site administrator, target community, and current-site visibility. A ban action MUST NOT create authority over the canonical community, another site's presence, or another site's moderation state. Any rejected ban or unban SHALL stop before database changes, moderation logs, media work, notifications, or federation submissions.

#### Scenario: Cross-site ban target
- **WHEN** a site A administrator submits a ban for a community with no site A visibility
- **THEN** the request is rejected without creating a site A ban or exposing the community

#### Scenario: Banned state cannot cross sites
- **WHEN** site A bans a community visible to both site A and site B
- **THEN** site B users and administrators continue to see the community according to site B policy
- **AND** site B has no ban row or moderation log entry

#### Scenario: Rejected ban has no indirect side effects
- **WHEN** a ban or unban request fails authorization or target validation
- **THEN** no ban row, moderation log, media change, notification, or federation activity is created

### Requirement: Site-scoped content views enforce presence and removal state
Person content, user RSS, saved content, and liked content SHALL include an object only when the requesting site has the matching presence row and the caller may currently view it. Deleted, removed, and site-removed content MUST follow the same visibility rules as direct post and comment reads.

#### Scenario: Person content from another site without presence
- **WHEN** a client requests person content or a user RSS feed for a user on site B from site A and site A has no presence rows for the posts or comments
- **THEN** the response omits that content

#### Scenario: Local-only community content stays on its site
- **WHEN** a user on site A requests person content for a site B user whose content belongs to a local-only community on site B
- **THEN** the response omits that content

#### Scenario: Removed or deleted content in profile views
- **WHEN** a post or comment is deleted, removed, or removed on the requesting site
- **THEN** person content, RSS, saved content, and liked content omit it for callers that could not read it directly

#### Scenario: Saved and liked content without current presence
- **WHEN** a user saved or liked content that no longer has a presence row on the current site
- **THEN** the saved or liked list omits that content

### Requirement: Community interactions require current-site visibility
Community reports and notification settings SHALL require current-site presence and the access needed to read the target. Follow actions SHALL require current-site presence and community join policy. A rejected request MUST create no report, follow, notification row, modlog entry, email, or federation activity.

#### Scenario: Report an invisible community
- **WHEN** a site A user reports a public site B community that has no presence row on site A
- **THEN** the request is rejected without a report, admin email, or federation activity

#### Scenario: Follow an invisible community
- **WHEN** a site A user follows a site B community that has no presence row on site A
- **THEN** the request is rejected without a follow row or federation activity

#### Scenario: Set notifications for an invisible community or post
- **WHEN** a site A user sets community or post notifications for a target with no presence row on site A
- **THEN** the request is rejected without creating or changing a notification setting

#### Scenario: Private community notification setting
- **WHEN** a site A user who is not an accepted follower, moderator, or administrator sets notifications for a private community
- **THEN** the request is rejected

#### Scenario: Follower sets notification on a visible private community
- **WHEN** an accepted follower sets notifications for a private community visible on their site
- **THEN** the request succeeds

### Requirement: Notification delivery requires current recipient access
Notification rows and emails SHALL be created only when the recipient can currently view the target community, post, or comment on their own site and is not banned or deleted. Notification lists SHALL apply the same presence and visibility rules. Losing membership, unfollowing, or losing site presence MUST stop new deliveries.

#### Scenario: Removed private community follower
- **WHEN** a user loses access to a private community and new content is created there
- **THEN** no notification row or email is created for that user

#### Scenario: Content absent from the recipient site
- **WHEN** a recipient has an old subscription row for content that has no presence on their site
- **THEN** new activity creates no notification row or email for that recipient

#### Scenario: Banned or deleted recipient
- **WHEN** new content is created in a community and the stored subscriber is banned or deleted
- **THEN** no notification row or email is created for that subscriber

#### Scenario: Notification list filters unavailable targets
- **WHEN** a user lists notifications and a target post, comment, or community is removed, deleted, or absent from their site
- **THEN** the notification list omits that notification

#### Scenario: Authorized recipient still receives notifications
- **WHEN** a user can still view the content and has notifications enabled
- **THEN** the notification row and email are created under the existing policy

### Requirement: Multi-community management follows the owning site
Editing a multi-community or changing its entries SHALL be limited to its creator or an administrator of the site recorded in `origin_local_site_id`. The target SHALL have current-site presence. A rejected request MUST leave the multi-community and its entries unchanged and emit no activity.

#### Scenario: Site A administrator edits a site B multi-community
- **WHEN** a site A administrator submits an edit for a local multi-community owned by site B
- **THEN** the request is rejected and the stored fields remain unchanged

#### Scenario: Site A administrator changes site B entries
- **WHEN** a site A administrator adds or removes an entry on a multi-community owned by site B
- **THEN** the request is rejected and the entry set remains unchanged

#### Scenario: Entry community absent from the current site
- **WHEN** a creator adds a community with no presence row on the current site to a multi-community
- **THEN** the request is rejected and no entry is created

#### Scenario: Creator or owning-site administrator edits
- **WHEN** the creator or a site B administrator edits a site B multi-community visible on site B
- **THEN** the edit succeeds

#### Scenario: Rejected multi-community change has no federation
- **WHEN** a multi-community edit or entry change is rejected
- **THEN** no update activity is queued

### Requirement: Shared post feature requires community moderator authority
Community post feature changes SHALL require an administrator of the owning site or an explicit moderator role in the target community. The post SHALL be visible on the requesting site. Site-local feature changes SHALL require a site administrator and current-site post presence. Rejected requests MUST leave post state and federation work unchanged.

#### Scenario: Site A administrator features a site B community post
- **WHEN** a site A administrator sets community feature state for a post in a site B community without a moderator role there
- **THEN** the request is rejected
- **AND** the canonical post, modlog, and federation queue remain unchanged

#### Scenario: Community moderator features a post
- **WHEN** a moderator of a visible community sets its community feature state
- **THEN** the canonical post and federation behavior follow the existing moderator rules

#### Scenario: Site-local feature requires presence
- **WHEN** a site administrator sets site-local feature state for a post with no presence on the current site
- **THEN** the request is rejected without creating a presence row

#### Scenario: Site-local feature on a visible post
- **WHEN** a site administrator sets site-local feature state for a post visible on the current site
- **THEN** only the current site's feature state changes

### Requirement: Community transfer requires top moderator or owning-site administrator
Transferring a community SHALL require its top moderator or an administrator of the community's owning site. An administrator of another site MUST NOT replace the top-moderator requirement. The community SHALL have presence on the requesting site.

#### Scenario: Site A administrator who is a regular moderator transfers a site B community
- **WHEN** a site A administrator who is not the top moderator submits a transfer for a site B community
- **THEN** the request is rejected without changing moderator order or creating activity

#### Scenario: Owning-site administrator transfers
- **WHEN** an administrator of the community's owning site submits a transfer
- **THEN** the transfer proceeds under the existing hierarchy rules

#### Scenario: Top moderator transfers from another site
- **WHEN** the top moderator of a community with presence on their site submits a transfer
- **THEN** the transfer proceeds

#### Scenario: Transfer target without current-site presence
- **WHEN** a caller submits a transfer for a community with no presence row on the requesting site
- **THEN** the request is rejected without changes
