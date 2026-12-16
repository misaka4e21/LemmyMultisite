# Spec Delta

## ADDED Requirements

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
