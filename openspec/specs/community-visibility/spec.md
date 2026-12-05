# community-visibility Specification

## Purpose

Defines community visibility modes so moderators can control who may browse a community and whether its posts appear in home feeds.

## Requirements

### Requirement: Followers-only community hidden from home feeds
Moderators SHALL be able to configure a private community that remains in community and multi-community directories, excludes its posts and comments from All and Local feeds, and permits browsing by accepted followers, moderators and administrators.

#### Scenario: Accepted follower browses the community
- **WHEN** an accepted follower opens the community or its posts
- **THEN** the content is available but its posts and comments do not appear in All or Local feeds, even for that follower

#### Scenario: Unapproved user browses the community
- **WHEN** an unauthorized user opens the community or its posts
- **THEN** the content is not available

#### Scenario: Community directory lists the community
- **WHEN** directory visibility is enabled
- **THEN** community and multi-community directories can list the community

### Requirement: Public community hidden from home feeds
Moderators SHALL be able to configure a public community that remains in directories, excludes its posts and comments from All and Local feeds, and permits all users to browse its content when login is not required.

#### Scenario: Any user browses the community
- **WHEN** any user opens the community or its posts and login is not required
- **THEN** the content is available but its posts and comments do not appear in All or Local feeds

#### Scenario: Community directory lists the community
- **WHEN** directory visibility is enabled
- **THEN** community and multi-community directories can list the community

#### Scenario: Explicit community or multi-community listing
- **WHEN** a user with access lists content within the community or a multi-community containing it
- **THEN** home-feed hiding does not exclude that content

#### Scenario: Subscribed feed
- **WHEN** a user with access lists subscribed content
- **THEN** home-feed hiding does not exclude subscribed content

### Requirement: Home-feed-hidden communities are local to this instance
Home-feed hiding SHALL be independent of federation; migrated home-feed-hidden communities SHALL remain local until explicitly changed.

#### Scenario: Remote instance requests community content
- **WHEN** a remote instance requests an actor, post or comment from a local-only community
- **THEN** the request is not served

#### Scenario: Community changes to a home-feed-hidden mode
- **WHEN** a federated community becomes local-only
- **THEN** the instance sends a removal activity to remote instances

#### Scenario: Community changes back to a federated mode
- **WHEN** a local-only community becomes federated
- **THEN** the instance sends a restoration activity

### Requirement: Existing community visibility behavior is preserved
Migration SHALL preserve each existing mode's access, directory, feed, membership approval and federation behavior.

#### Scenario: Existing Unlisted community
- **WHEN** an Unlisted community is migrated
- **THEN** it remains publicly readable, appears in directories as before, and its content appears in aggregate feeds only to followers

#### Scenario: Existing Private community
- **WHEN** a Private community is migrated
- **THEN** it retains follower approval, browsing and federation behavior

#### Scenario: Existing LocalOnlyPrivate community
- **WHEN** a LocalOnlyPrivate community is migrated
- **THEN** logged-in local users can browse without membership and join without approval
- **AND** anonymous users cannot browse it and remote access remains disabled

### Requirement: Independent community settings
Community administrators SHALL configure visibility as public, unlisted or private independently from login requirements, federation, directory visibility and hiding content from all aggregate feed viewers.

#### Scenario: Federated private community
- **WHEN** a community is private and federated
- **THEN** remote users can request membership and approved remote followers can access content subject to the membership policy

#### Scenario: Unlisted community
- **WHEN** a community is unlisted, login is not required and all-viewer hiding is disabled
- **THEN** non-followers can browse its public content directly but do not see its content in All or Local feeds

#### Scenario: Directory hidden from non-followers
- **WHEN** directory visibility is disabled
- **THEN** non-followers do not see the community in community or multi-community directory results
- **AND** directory hiding does not grant or revoke content access

### Requirement: Login required for browsing
Community administrators SHALL be able to require login for browsing independently of membership, while all other access controls remain in force.

#### Scenario: Logged-in nonmember browses a public community
- **WHEN** login is required for a public community and a logged-in user who is not a member opens its content
- **THEN** the user can browse subject to other access controls

#### Scenario: Anonymous user browses a login-required community
- **WHEN** an anonymous user requests a login-required community or its content
- **THEN** the content is unavailable

#### Scenario: Federated community requires login
- **WHEN** a federated community requires login
- **THEN** its content is addressed and delivered only to accepted followers, without public addressing
- **AND** remote non-followers may be unable to browse the content
- **AND** a local logged-in nonmember can browse public or unlisted content subject to other access controls

#### Scenario: Administrator enables federation and required login
- **WHEN** an administrator configures a community with both federation and required login enabled
- **THEN** the settings interface warns that content is sent only to accepted followers and remote non-followers may be unable to browse it
