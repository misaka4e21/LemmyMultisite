# Spec Delta

## MODIFIED Requirements

### Requirement: Followers-only community hidden from home feeds
Moderators SHALL be able to set a community mode that keeps the community in community and multi-community directories, excludes its posts and comments from the All and Local feeds, and allows browsing only to accepted followers, moderators, and administrators.

#### Scenario: Accepted follower browses the community
- **WHEN** an accepted follower opens the community or its posts
- **THEN** the community and posts are available
- **AND** its posts and comments do not appear in the All or Local feeds, even for an accepted follower

#### Scenario: Unapproved user browses the community
- **WHEN** a user who is not an accepted follower opens the community or its posts
- **THEN** the content is not available

#### Scenario: Community directory lists the community
- **WHEN** a user lists communities or multi-communities
- **THEN** the community remains discoverable in directory results

### Requirement: Public community hidden from home feeds
Moderators SHALL be able to set a community mode that keeps the community in community and multi-community directories, excludes its posts and comments from the All and Local feeds, and allows all users to browse its content.

#### Scenario: Any user browses the community
- **WHEN** any user opens the community or its posts
- **THEN** the content is available
- **AND** its posts and comments do not appear in the All or Local feeds

#### Scenario: Community directory lists the community
- **WHEN** a user lists communities or multi-communities
- **THEN** the community remains discoverable in directory results

#### Scenario: Explicit community or multi-community listing
- **WHEN** a user with access lists content within the community or a multi-community containing it
- **THEN** the home-feed hiding rule does not exclude that content

#### Scenario: Subscribed feed
- **WHEN** a user with access lists subscribed content
- **THEN** the home-feed hiding rule does not exclude content from a subscribed home-hidden community
