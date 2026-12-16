# Design

## Context

See `proposal.md` for the motivation and the delta specs for required behavior.

The current data model already separates community ownership from site visibility. `community.origin_local_site_id` identifies the owning site and is NULL for external communities. `community_site(local_site_id, community_id)` records whether a site can see a community and stores `removed` for site-local removal. `community_actions` stores per-user follows, moderator roles, and blocks. `local_user.admin` marks a site administrator. `federation_blocklist` blocks an entire instance for a site.

Authorization is split between two helpers. `check_community_mod_action` grants every site administrator authority over any community. `check_community_global_mod_action` requires site ownership or an explicit community moderator role. Several handlers still call the weaker check, including icon and banner updates, community deletion, and community removal. Existing `remove_community` writes `community_site.removed` for non-origin communities, but post and comment queries, notifications, and federation ingestion do not enforce that state.

## Goals / Non-Goals

**Goals:**

- Give site administrators one query for all owned communities and one query for locally banned communities.
- Make site ownership sufficient for managing every community owned by the current site.
- Store a site-local community ban independently from presence and removal state, and enforce it across reads, writes, notifications, and federation ingestion.
- Keep ban and unban actions auditable and reversible.

**Non-Goals:**

- Ban expiration, scheduled unban, or automatic review.
- Notifying the origin instance or publishing a federation activity for a site-local ban.
- Changing user-level community blocks, instance blocklists, or community removal semantics.
- Migrating existing `community_site.removed` rows into bans.
- Frontend changes.

## Decisions

### Store bans in a dedicated `community_ban` table

Add a migration for `community_ban` with `(local_site_id, community_id)` as the primary key, `published_at`, and `updated_at`. Add foreign keys to `local_site` and `community`, with cascade delete, and an index on `community_id` for cascades and joins.

`community_site` models whether a site has a presence row for a community. Presence rows can be created, refreshed, or pruned by federation and media work. A ban is site policy and must survive those operations. Keeping it in a separate table also lets `NOT EXISTS` filters apply uniformly even when a community has no current-site presence row.

Banning requires an existing `community_site` row for the current site. This keeps the action bounded to communities the site can already see and avoids probing canonical objects that belong to another site. Unbanning deletes the row. A missing or local-only ban row is treated as no ban.

The alternative was a `banned_at` column on `community_site`. That would reduce joins, but it couples persistent policy to presence lifecycle and makes accidental clearing likely during fetch or cleanup code.

### Use explicit authorization helpers for shared and site-local actions

Introduce two authorization paths in `lemmy_api_utils::utils` and use them at every community management handler.

- Shared community actions require site ownership or an explicit community moderator role. Site administrators receive implicit authority only when `community.origin_local_site_id` equals the acting site. This covers edits, policy changes, tags, icon and banner changes, canonical delete and restore, moderator changes, user bans, transfer, and community purge.
- Site-local community actions require a site administrator and a visible target. Local removal of a non-origin community may write `community_site.removed`. Ban and unban write only `community_ban`. Neither path may modify canonical community fields.

Replace direct calls to `is_mod_or_admin` and `check_community_mod_action` in mutating community handlers with the appropriate helper. Keep `is_mod_or_admin` only for read visibility and UI capability flags. Existing top-mod, hierarchy, recipient consent, and input validation checks remain in place.

For owned communities, site administrators may delete, restore, remove, transfer, and manage moderators without holding a moderator role. For non-origin communities, administrator authority does not extend to canonical shared mutations. Local removal remains a site-local state change, and the new ban action provides the stronger site-local prohibition.

### Add administrator community endpoints

Add the following v4 routes under the existing administrator scope in `crates/api/routes/src/lib.rs`.

- `GET /api/v4/admin/communities` lists administrator community views. Query parameters are `view` (`local` by default, or `banned`), `search_term`, `page_cursor`, and `limit`. The response is `PagedResponse<AdminCommunityView>`.
- `POST /api/v4/admin/communities/ban` accepts `community_id`, `banned`, and `reason`, and returns the updated `AdminCommunityView`.

`AdminCommunityView` contains the existing `Community` row and a `banned` boolean. The `local` view filters on `community.origin_local_site_id.eq(current_local_site_id)` and does not apply directory, login, privacy, removal, deletion, or follow filters. The `banned` view filters on the existence of a `community_ban` row for the current site. Both views apply case-insensitive partial matching on community name and title and use existing cursor pagination.

The ban handler requires a site administrator, a non-empty reason, and an existing current-site `community_site` row. It rejects communities owned by the current site. Inside one transaction it inserts or deletes the `community_ban` row and adds a moderation log entry only when the state changes. Repeated requests that already match the requested state return the current view without another log entry. No federation activity or media work runs in this handler.

Add `ModlogKind::AdminBanCommunity` and a `ModlogInsertForm` constructor that stores the actor, community ID, reason, and resulting state through `is_revert`. Update modlog filters and feed rendering for the new kind. The migration adds the enum value and creates the table.

### Enforce bans through shared SQL filters and guards

Add a Diesel filter helper in the schema query helpers that excludes rows with a `community_ban` row for a supplied `LocalSiteId`. Use it in every site-scoped read path that can return a community or content joined to a community:

- community list, search, random selection, direct read, and resolver responses
- multi-community entries and follower content
- post and comment feeds, search, direct reads, saved, liked, and hidden content
- notifications whose target belongs to a community

Normal community endpoints apply the filter to every caller. The administrator listing is the only community read path that returns banned rows. This keeps read behavior consistent and avoids duplicating administrator exceptions in feed and content queries.

Add a write guard that loads the current-site ban state for a community and rejects non-administrator interactions. Apply it through the shared community user action check and at handlers that do not use that check, including follow, invitations, community reports, votes, post and comment creation, and community management. The guard runs before state changes, notifications, modlog writes, media work, and activity submission.

Apply the same ban check in ActivityPub receive paths before creating site presence or site-scoped side effects. A banned community must not gain new `post_site` or `comment_site` rows for the current site, new notifications, or changed follow state. Canonical source data may still be updated from an origin activity because bans are site-local, but those updates must not clear the ban or create current-site visibility. Synchronous API and queue workers must use the request site context already carried by `LemmyContext` and `SendActivityData`.

### Keep removal and bans independent

`community_site.removed` continues to represent local removal and is displayed as before. A ban does not modify `removed`. Unbanning therefore returns the community to its prior removal state and normal policy checks. Ban filters apply in addition to removal filters, so a banned community stays hidden while removed, after restore, and while a remote community is refetched.

Task-specific tests must cover the main leak paths instead of relying on one query test. Add regression coverage for community lists, direct reads, post and comment feeds, saved content, notifications, follow and write rejection, incoming federation after a ban, moderation log records, and unban restoration.

## Risks / Trade-offs

[Leak through a missed query path] -> Centralize the `NOT EXISTS` filter and add coverage for every view crate that joins `community`. Search for all site-scoped content queries and verify each one accepts or can obtain the current `LocalSiteId`.

[Ban lost when local presence changes] -> Keep bans in `community_ban` and check them independently from `community_site` lifecycle. Tests should remove and recreate presence rows while the ban remains active.

[Canonical data updated by a banned community] -> Limit federation guards to site-scoped writes and side effects. Origin source updates may continue on the shared row, while site presence and user-visible queries remain blocked.

[Administrator list exposes another site's community] -> The `local` view filters strictly on `origin_local_site_id`. The `banned` view exposes only communities the current site has already seen and explicitly banned.

[Destructive or accidental bans] -> Use a separate table and explicit unban action. Existing content, follows, and media remain stored and become visible again after unban under normal policy checks.

## Migration Plan

Create a forward migration that adds the `community_ban` table and the `AdminBanCommunity` moderation log enum value. The down migration drops the table and removes the enum value using the project's existing enum rebuild pattern.

There is no data backfill. Existing `community_site.removed` rows keep their current meaning, and existing `community_ban` rows do not exist. Deploying the new code requires the schema migration because query filters reference the new table.
