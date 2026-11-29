# Design

## Context

The community visibility enum currently combines browsing access, federation behavior, and feed listing behavior. `Private` uses accepted follower state for access and approval on follow. `Unlisted` remains browseable to everyone and is excluded from Local/All feeds, with a follower exception. Community directory queries do not currently filter `Unlisted`.

## Goals / Non-Goals

**Goals:**
- Add two visibility modes with home-feed exclusion and distinct browsing permissions.
- Keep existing visibility modes and ActivityPub representations compatible.
- Keep both new modes visible in community and multi-community directories.

**Non-Goals:**
- Change the behavior of existing `Unlisted` or `Private` communities.
- Change community federation or local-only behavior for the new modes.
- Hide a community from search or direct links.

## Decisions

### Add two explicit database enum values

Add one enum value for a public community hidden from home feeds and one for a followers-only community hidden from home feeds. Explicit values keep the API selection clear and avoid changing `Unlisted`, whose current discoverability behavior and ActivityPub `discoverable` mapping are distinct.

An alternative was adding a separate boolean for home-feed visibility. That would create combinations with unclear behavior alongside `Unlisted`, `Private`, and local-only modes, so the existing visibility enum remains the source of truth.

### Share access rules with Public and Private

The public hidden mode uses Public browsing access. The followers-only hidden mode uses Private browsing access and the existing approval-required follow flow. The followers-only mode must be included anywhere the code currently identifies Private access, including content reads, ActivityPub follower approval metadata, and moderator approval behavior.

An alternative was adding a new independent follower approval mechanism. Reusing the existing Private flow keeps approval and access checks consistent.

### Filter home feed queries independently from directory queries

Exclude both new modes from the top-level All post and comment feeds, regardless of follow state. Leave Local feeds and explicit community, post, and multi-community queries unchanged. Leave community and multi-community directory filtering unchanged so these communities remain discoverable there.

An alternative was treating the new modes as Unlisted in the shared helper. That would inherit Unlisted's follower exception and could affect other feed surfaces. Use a separate home-feed predicate so each mode's behavior stays explicit.

### Keep ActivityPub access and local feed behavior separate

The public hidden mode remains publicly browseable and discoverable through the ActivityPub community representation. The followers-only mode advertises manually approved followers, like Private. Neither mode changes federation eligibility; only existing local-only visibility modes prevent federation. ActivityPub has no standard field for excluding posts from remote home feeds, so feed exclusion is guaranteed only by this server's All listing. The public hidden mode remains publicly accessible through local APIs even though feed visibility is filtered.

## Risks / Trade-offs

- [Visibility checks are spread across reads, feed queries, and ActivityPub conversion] -> Update each access path together and add tests for anonymous users, accepted followers, pending followers, moderators, and administrators.
- [Database enum values cannot be safely removed in a simple rollback] -> Rollback application code first; if reverting the schema, migrate affected communities to Public or Private before rebuilding the enum.
- [Some clients may not recognize the new enum values] -> Keep API values additive and provide frontend labels/descriptions; older clients may need to display an unknown value safely.

## Migration Plan

1. Add both enum values in a forward migration.
2. Deploy server and client changes that understand both values.
3. No existing rows are rewritten; existing communities retain their current visibility.
4. To roll back, first remap communities using the new values to the corresponding Public or Private mode, then remove the enum values using a database rebuild migration if required.
