# community-visibility Specification

## Purpose

Defines community visibility modes so moderators can control who may browse a community and whether its posts appear in home feeds.

## Requirements

### Requirement: Followers-only community hidden from home feeds
Moderators SHALL be able to set a community mode that keeps the community in community and multi-community directories, excludes its posts from the All feed, and allows browsing only to accepted followers, moderators, and administrators.

#### Scenario: Accepted follower browses the community
- **WHEN** an accepted follower opens the community or its posts
- **THEN** the community and posts are available
- **AND** its posts do not appear in the All feed

#### Scenario: Unapproved user browses the community
- **WHEN** a user who is not an accepted follower opens the community or its posts
- **THEN** the content is not available

#### Scenario: Community directory lists the community
- **WHEN** a user lists communities or multi-communities
- **THEN** the community remains discoverable in directory results

### Requirement: Public community hidden from home feeds
Moderators SHALL be able to set a community mode that keeps the community in community and multi-community directories, excludes its posts from the All feed, and allows all users to browse its content.

#### Scenario: Any user browses the community
- **WHEN** any user opens the community or its posts
- **THEN** the content is available
- **AND** its posts do not appear in the All feed

#### Scenario: Community directory lists the community
- **WHEN** a user lists communities or multi-communities
- **THEN** the community remains discoverable in directory results

### Requirement: Home-feed-hidden communities are local to this instance
Communities using either home-feed-hidden mode SHALL remain local to the current instance and SHALL NOT expose community content or accept follows through ActivityPub.

#### Scenario: Remote instance requests community content
- **WHEN** a remote instance requests a community actor, post, or comment from a home-feed-hidden community through ActivityPub
- **THEN** the request is not served

#### Scenario: Community changes to a home-feed-hidden mode
- **WHEN** a community changes from a federated visibility mode to either home-feed-hidden mode
- **THEN** the instance sends a community removal activity so remote Lemmy instances hide their cached community content

#### Scenario: Community changes back to a federated mode
- **WHEN** a community changes from a home-feed-hidden mode to a federated visibility mode
- **THEN** the instance sends a restoration activity for the community

### Requirement: Existing community visibility behavior is preserved
Adding the home-feed-hidden modes MUST NOT change the behavior of Public, Unlisted, Private, or local-only community visibility modes.

#### Scenario: Existing Unlisted community
- **WHEN** a community remains configured as Unlisted
- **THEN** it retains its existing directory, feed, and browsing behavior

#### Scenario: Existing Private community
- **WHEN** a community remains configured as Private
- **THEN** it retains its existing follower approval and browsing behavior
