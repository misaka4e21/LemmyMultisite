# community-membership Specification

## Purpose

Define community membership policies and user consent for invitations and administrator additions.

## Requirements

### Requirement: Community joining policy
Community administrators SHALL choose open joining, approval required, or closed self-service. Private communities SHALL NOT allow open joining. Site administrators and community moderators SHALL be able to invite or directly add eligible users under the user's privacy preference.

#### Scenario: Closed self-service
- **WHEN** a nonmember attempts to join or apply to a closed community
- **THEN** the request is rejected and existing memberships remain unchanged

#### Scenario: Approval required
- **WHEN** an eligible user applies to a community requiring approval
- **THEN** membership is pending until an authorized moderator approves it

#### Scenario: Open joining
- **WHEN** an eligible user joins a public or unlisted community configured for open joining
- **THEN** the user becomes an accepted member

#### Scenario: Private community cannot allow open joining
- **WHEN** a request configures a private community for open joining
- **THEN** the system rejects the configuration without changing the existing settings

### Requirement: Recipient controls membership invitations
Users SHALL be able to allow direct additions and invitations, allow invitations only, or reject both. The default SHALL be invitations only. Site administrators and community moderators SHALL NOT bypass this preference.

#### Scenario: Invitation only
- **WHEN** an administrator invites a user whose preference allows invitations only
- **THEN** the invitation does not create membership until the user accepts
- **AND** direct addition is rejected

#### Scenario: Reject both
- **WHEN** an administrator attempts to invite or directly add a user who rejects both
- **THEN** the action is rejected without creating membership or an invitation

#### Scenario: Direct addition permitted
- **WHEN** an authorized administrator directly adds an eligible user who permits direct addition
- **THEN** the user becomes an accepted member

### Requirement: Membership actions enforce eligibility and consent
Membership actions SHALL enforce bans, community federation scope and recipient consent on the server. Remote users SHALL NOT be directly added; remote invitations SHALL require recipient acceptance and SHALL be unavailable when consent cannot be verified.

#### Scenario: Remote user and unsupported consent
- **WHEN** a remote server cannot support a verifiable invitation acceptance
- **THEN** the system rejects the invitation without creating membership

#### Scenario: Banned user accepts
- **WHEN** a banned user attempts to accept an invitation
- **THEN** the system rejects the acceptance
