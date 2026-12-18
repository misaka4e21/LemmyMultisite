# Spec Delta

## ADDED Requirements

### Requirement: Site removal clears cross-site serving references
Removing a local site SHALL clear media content references that name the removed site as the serving site. Media objects with references from remaining sites SHALL remain available. Media objects with no remaining reference SHALL enter the normal deletion queue.

#### Scenario: Shared media with another serving site
- **WHEN** site B content references media served by site A and site A is removed
- **THEN** the serving reference to site A is cleared
- **AND** media referenced by site B or another site remains available

#### Scenario: Last serving reference removed
- **WHEN** no remaining reference serves a media object after site removal
- **THEN** the media object enters the deletion queue

### Requirement: Media deletion queue records retry state
The system SHALL retain a media deletion queue entry until storage deletion and local object removal succeed. Each failed attempt SHALL update an attempt count, last attempt time, and last error. Retrying an entry SHALL re-check references and storage state before deleting the object. The queue SHALL expose enough metadata for an installation administrator to identify the media and diagnose failures.

#### Scenario: Failed attempt is retained
- **WHEN** storage deletion fails for a queued media object
- **THEN** the queue entry remains
- **AND** its attempt count, last attempt time, and last error are updated

#### Scenario: Retry re-checks references
- **WHEN** a media object gains a new reference before a queued deletion is retried
- **THEN** the retry removes the queue entry without deleting the object

#### Scenario: Successful retry
- **WHEN** storage deletion and object removal succeed during a retry
- **THEN** the queue entry is removed
