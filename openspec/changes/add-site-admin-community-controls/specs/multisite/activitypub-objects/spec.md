# Spec Delta

## ADDED Requirements

### Requirement: Site-local community bans are separate from canonical moderation
A site-local ban SHALL be stored only in the banning site's state. The canonical Community row and the origin site's moderation state MUST remain unchanged. The ban SHALL suppress the community's visibility and federation effects on that site until an administrator unbans it. Unbanning SHALL restore normal site visibility without deleting existing posts, comments, follows, media, or another site's references.

#### Scenario: Ban does not change canonical or other site state
- **WHEN** site A bans a remote community that site B also sees
- **THEN** the canonical community row is unchanged
- **AND** site B's presence, moderation state, and content visibility remain unchanged

#### Scenario: Incoming federation does not restore access
- **WHEN** site A receives a community update, follow, post, or comment activity for a community banned on site A
- **THEN** the ban remains active and the community and content remain inaccessible to non-administrators on site A
- **AND** processing for other sites is unaffected

#### Scenario: Unban preserves shared data
- **WHEN** site A unbans a community whose posts or media are also referenced by site B
- **THEN** site A restores normal policy-based visibility
- **AND** shared posts, comments, media, and site B references remain intact
