# Proposal

## Why

A static audit of the registered v4, v3, ActivityPub, RSS, media, and installation routes found cross-site reads and writes, notification leaks, and weak account session handling. Several handlers load canonical rows by global ID and skip the current site's presence, membership, or ownership checks. Banned users can keep valid sessions, and some public or targeted responses expose administrative state. These gaps break the multisite authorization boundary and should close before wider deployment.

## What Changes

- Apply current-site presence, membership, and deletion rules to person content, user RSS, saved and liked lists, community reports, follows, and notification settings.
- Revalidate recipient access when subscriptions, notification rows, and notification emails are created. A user who cannot currently view a community, post, or comment receives no notification for it.
- Require the owning site or an explicit community role for multi-community edits, community post feature changes, and community transfers.
- Remove installation denylist details and federation queue diagnostics from the public federated-instance listing.
- Perform password verification work when a login name is unknown or has no local password so login failures do not reveal account existence. Both site login and installation administrator login need the same behavior.
- Reject banned users at login and session validation, and revoke their login tokens when a site ban is applied.
- Bind password reset and email verification tokens to the issuing site before changing an account.
- Restrict anonymous reads of targeted ActivityPub activities and require a user signer to hold private-community access.
- Apply `image_upload_disabled` and banned-account checks to every image upload endpoint. Reject image aliases that have no media object row before contacting pict-rs.
- Add regression tests for cross-site IDs, private content, banned accounts, token site binding, notification delivery, ActivityPub activity access, and media policy.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/tenant-authorization`: Require site presence and explicit authority for content reads, community interactions, notification delivery, multi-community management, shared post feature changes, and community transfers.
- `multisite/local-identity`: Add uniform login failure work, banned-account login and session rejection, and site binding for password reset and email verification tokens.
- `multisite/site-administration`: Add uniform installation login failure work and keep installation denylist and queue state out of public site responses.
- `multisite/activitypub-objects`: Authorize targeted activity fetches and private-community content fetches by the signing actor.
- `multisite/media-storage`: Apply upload policy and account state to every image upload endpoint, and deny aliases that lack a media object record.
- `multisite/file-storage`: Require an active, non-banned account for document uploads.

## Impact

The change touches v4 and v3 authentication handlers, RSS handlers, community, post, report, and notification handlers, database views for person content and notifications, ActivityPub HTTP and activity send code, media upload and download routes, and shared authorization helpers. Response payloads change for non-administrators on `GET /api/v4/federated_instances`, which will stop returning `installation_denied` and `queue_state`.

No database schema migration is expected. Existing rows remain valid, and the new checks use current site, presence, follower, moderator, and ban records.
