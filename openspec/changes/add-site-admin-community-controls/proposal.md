# Proposal

## Why

Site administrators need one consistent way to inspect and manage communities owned by their site. Communities copied from another site or a remote instance also need a site-scoped ban that hides them and their content on the current site without changing shared community data or another site's state.

## What Changes

- Add an administrator community listing for the current site. It returns every community owned by the current site, including hidden, private, removed, and deleted ones, plus non-local communities that the current site has banned. It supports search and cursor pagination.
- Let a site administrator perform existing community management actions on every community owned by the current site without being a moderator of that community. Existing input validation and administrator hierarchy rules still apply.
- Add site-local ban and unban actions for communities not owned by the current site. A ban hides the community and its content from non-administrator users on the current site, rejects local interactions, and prevents later federation activity from restoring access.
- Store bans as current-site state. Banning or unbanning must not modify canonical community fields, another site's presence or moderation state, shared media, or federation queues. Record each action in the current site's moderation log with its reason.
- Keep community removal separate from a site ban. Removing a community affects its normal visibility state, while a ban takes precedence until an administrator lifts it.
- Reject attempts to ban a community owned by the current site or to act on a community outside the current site's visible scope.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/site-administration`: Add administrator community listing, site-owner community management, and site-scoped banning of non-local communities.
- `multisite/tenant-authorization`: Define authorization and side-effect boundaries for site-local community bans and cross-site actions.
- `multisite/activitypub-objects`: Keep canonical community data and other site state separate from a site's local community ban, and prevent federation from restoring banned communities on that site.

## Impact

Affected code includes community routes and handlers, administrator community queries, shared authorization helpers, community and content query filters, ActivityPub receive paths, moderation logs, database schema and migrations, generated TypeScript types, and API tests.
