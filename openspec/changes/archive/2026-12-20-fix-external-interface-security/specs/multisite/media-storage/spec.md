# Spec Delta

## ADDED Requirements

### Requirement: Image upload policy applies to every image endpoint
Every endpoint that accepts an image upload SHALL enforce `image_upload_disabled` and reject banned or deleted users before contacting pict-rs. This includes avatar, user banner, community icon, community banner, site icon, and site banner uploads. A rejected upload MUST create no media object, media reference, or entity update.

#### Scenario: Image uploads are disabled
- **WHEN** a site disables image uploads and a client uses any image upload endpoint
- **THEN** the request is rejected as disabled without contacting pict-rs or changing the target

#### Scenario: Banned user uploads an avatar or banner
- **WHEN** a banned user submits an avatar or banner upload
- **THEN** the request is rejected without creating media storage rows or updating the profile

#### Scenario: Allowed avatar upload
- **WHEN** an active user uploads an avatar on a site with image uploads enabled
- **THEN** the image is stored and returned with the existing response shape

#### Scenario: Rejected site image upload
- **WHEN** an administrator attempts a site icon or banner upload while image uploads are disabled
- **THEN** the request is rejected without changing the site or media tables

### Requirement: Unknown media aliases are denied
An image request SHALL require a media object row for the requested alias. When no row exists, the server MUST return not found before contacting pict-rs, even when the storage backend still holds a file for that alias. Registered references SHALL keep their existing site and protected-media checks.

#### Scenario: Unregistered alias
- **WHEN** a client requests an image alias with no media object row
- **THEN** the server returns not found without contacting pict-rs

#### Scenario: Deleted media row with a storage file
- **WHEN** the media object row no longer exists while pict-rs still has the alias
- **THEN** the server returns not found and serves no bytes

#### Scenario: Registered protected image
- **WHEN** a registered protected image is requested by an authorized viewer
- **THEN** the existing reference authorization runs before any pict-rs response is returned

#### Scenario: Registered image without current-site reference
- **WHEN** a registered image has no reference for the current site
- **THEN** the server returns not found
