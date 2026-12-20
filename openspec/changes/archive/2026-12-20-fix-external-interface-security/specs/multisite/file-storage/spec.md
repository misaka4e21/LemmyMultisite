# Spec Delta

## ADDED Requirements

### Requirement: Document upload requires an active account
`POST /api/v4/file` SHALL reject deleted or site-banned accounts before reading the upload body or writing to object storage. A rejected account MUST create no file object, site reference, or storage write.

#### Scenario: Banned user uploads a document
- **WHEN** a banned local user submits a document upload
- **THEN** the request is rejected without creating an object or reference

#### Scenario: Deleted user uploads a document
- **WHEN** a deleted account submits a document upload
- **THEN** the request is rejected without creating an object or reference

#### Scenario: Active user uploads a document
- **WHEN** an active user uploads an allowed document on an enabled site
- **THEN** the existing upload behavior and response shape remain unchanged
