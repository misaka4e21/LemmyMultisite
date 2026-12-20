# Spec Delta

## ADDED Requirements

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
