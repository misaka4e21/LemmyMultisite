# Tasks

## 1. Schema and moderation log model

- [ ] 1.1 Add a migration that creates `community_ban(local_site_id, community_id, published_at, updated_at)` with a composite primary key, foreign keys to `local_site` and `community`, an index on `community_id`, and the `AdminBanCommunity` value in `modlog_kind`. Verify by running migration up and down and inspecting the resulting table and enum.
- [ ] 1.2 Add `lemmy_db_schema` source and implementation types for `CommunityBan`, including `ban`, `unban`, `is_banned_for_site`, and `is_banned_for_community` helpers. Verify with unit tests for insert, duplicate ban, unban, and per-site lookup isolation.
- [ ] 1.3 Add the shared query filter helper that excludes banned communities for a supplied `LocalSiteId`, and update `ModlogKind` filters, `ModlogInsertForm::admin_ban_community`, and modlog feed rendering. Verify exhaustive enum matches compile and the new moderation log tests pass.

## 2. Community authorization and local management

- [ ] 2.1 Add explicit shared-community and site-local-community authorization helpers in `lemmy_api_utils::utils`. Verify unit tests cover a site administrator managing an owned community, a site administrator targeting another site's or a remote community, an explicit community moderator, and a user with no role.
- [ ] 2.2 Update community edit, delete, restore, transfer, moderator, user ban, tag, icon, and banner handlers to use the new helpers. Verify local site administrators can manage owned communities without a moderator role, while non-local shared changes are rejected.
- [ ] 2.3 Keep `community/remove` as site-local removal for non-origin communities and ensure it writes only `community_site.removed`. Verify tests show a site administrator can set current-site removal on a visible remote community without changing the canonical community or another site's state.
- [ ] 2.4 Update purge and moderator hierarchy checks to preserve ownership, recipient consent, and higher-administrator constraints under the new helpers. Verify targeted tests for purge ownership, moderator assignment consent, and hierarchy failures create no side effects.

## 3. Administrator community API

- [ ] 3.1 Add `AdminCommunityView`, list parameters, and ban request types in `lemmy_db_views_community`, plus the query implementation for `local` and `banned` views with case-insensitive name or title search and cursor pagination. Verify query tests cover visibility-hidden local communities, banned non-local communities, search matching, and exclusion of unbanned communities owned by other sites.
- [ ] 3.2 Add `GET /api/v4/admin/communities` and `POST /api/v4/admin/communities/ban` under the administrator route scope, requiring a current-site administrator and binding the site from `TenantContext`. Verify route tests accept an administrator, reject non-administrators, and return only current-site scoped results.
- [ ] 3.3 Implement ban and unban as a transaction that validates a non-empty reason, requires current-site visibility, rejects current-site-owned targets, writes or deletes `community_ban`, and records a moderation log only when state changes. Verify tests for ban, repeat ban, unban, missing reason, local target, invisible target, and unchanged state.
- [ ] 3.4 Verify ban and unban never emit federation activity, never modify canonical or other-site rows, and leave shared media untouched. Add assertions to the ban handler tests for queue, modlog, canonical community, and other-site state.

## 4. Read, write, and notification enforcement

- [ ] 4.1 Apply the ban filter to community list, search, random, direct read, resolver responses, multi-community entries, and multi-community follower results. Verify tests return not found or omit banned communities for anonymous and ordinary users while the administrator listing still includes them.
- [ ] 4.2 Apply the ban filter to post and comment feeds, search, direct reads, person content, saved, liked, hidden content, and notifications. Verify tests for feed listing, direct post and comment URLs, saved content, and notifications return no banned community content.
- [ ] 4.3 Apply the ban write guard through shared community action checks and direct handlers for follows, invitations, community reports, votes, posts, comments, and community management. Verify rejected writes create no database rows, moderation logs, notifications, media references, or queued activity.

## 5. Federation and unban behavior

- [ ] 5.1 Add the current-site ban check to ActivityPub receive paths before creating site presence, content presence, follow state, or notifications. Verify federation tests show banned communities do not gain `community_site`, `post_site`, `comment_site`, or notification rows on the banned site while another site still processes the activity.
- [ ] 5.2 Verify a ban persists when current-site presence is removed and recreated and that incoming community updates do not clear `community_ban`. Verify tests cover presence removal, re-fetch, and incoming update activity.
- [ ] 5.3 Verify unban deletes only the current-site ban and restores visibility under existing community policy and prior removal state. Verify existing posts, comments, follows, and shared media remain intact and visible according to policy after unban.

## 6. Integration checks

- [ ] 6.1 Run the affected database view, API, route, and ActivityPub test suites plus `cargo check --workspace --all-targets`, and confirm generated TypeScript bindings build without errors.
