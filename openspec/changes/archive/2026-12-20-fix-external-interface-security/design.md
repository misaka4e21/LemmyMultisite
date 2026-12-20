# Design

## Context

The multisite model keeps canonical rows for people, communities, posts, comments, private messages, reports, and multi-communities, and adds a presence row per site that can see the object. Most read views already include the presence check, while several API handlers load canonical rows directly by ID and then call shared helpers that do not know the request site.

Notification delivery reads subscription rows without rechecking current access. Site login and session validation check deletion but not site bans. Password reset and email verification token queries look up the token alone. ActivityPub sent activities have a `sensitive` flag for public fetch blocking, and several targeted moderation activities pass `false`. Image upload handlers share a storage helper, but only one route checks `image_upload_disabled`. The public federated-instance view embeds installation denylist and queue-state rows.

The change uses current views and presence helpers where possible, adds shared predicates for the combined queries, and avoids new tables.

## Goals / Non-Goals

**Goals:**

- Enforce site presence on every content list, community interaction, and shared community mutation in scope.
- Revalidate notification recipients against current access before creating rows or sending email.
- Deny banned accounts during login and session validation, and invalidate their tokens on ban.
- Bind password reset and email verification token use to the request tenant.
- Remove installation and queue diagnostics from public responses.
- Limit ActivityPub moderation activity reads and private-community content access to authorized actors.
- Centralize image upload policy and close unknown-alias download access.

**Non-Goals:**

- Redesign community roles or add new moderator permissions.
- Add a new audit log for security actions.
- Change ActivityPub delivery, inbox handlers, or signed-request key formats.
- Add a new installation-runner queue dashboard.
- Backfill or migrate media objects. The existing media table migration already backfilled legacy image rows.

## Decisions

### Enforce presence in the shared content queries

Add `local_site_id` to `PersonContentCombinedQuery` and pass it from the person content API, user RSS, export data, and tests. Keep `local_instance_id` because community-ban filters use it.

Add SQL predicate helpers for site presence and deletion state. For a post row, require a `post_site` row for the current site and filter `post.deleted`, `post.removed`, `community.deleted`, `community.removed`, `post_site.removed`, and `post_site.ban_removed`. For a comment row, add the same check against `comment_site` and filter `comment.deleted`, `comment.removed`, `comment_site.removed`, and `comment_site.ban_removed`. The combined query left-joins `comment`, so apply the comment presence predicate as `comment_id IS NULL OR EXISTS (comment_site...)` and apply the post presence predicate to the parent post.

Pass the same predicates to `PersonSavedCombinedQuery` and `PersonLikedCombinedQuery`. These queries already receive `LocalUserView`, so the local site ID is available from `local_user.local_site_id`.

Use the same `is_mod_or_admin = false` visibility rules used by direct public reads. The profile and saved/liked lists should not add a moderator bypass for removed content. Existing private-community admin access through `filter_private_or_followed` can stay because the site presence check now runs first.

Alternative considered: replace the combined queries with `PostView::read` and `CommentView::read` per row. That would avoid duplicate filters but turn pagination into N+1 reads and break the existing cursor query. Shared predicates keep the query single-pass.

### Put site visibility checks in shared interaction helpers

Extend `check_community_user_action` to require `community_site_exists` for the actor's site before checking deletion, bans, and private membership. This covers reports, votes, post creation, comment actions, and other callers that already depend on that helper.

`create_community_report` will load the community through `CommunityView::read` with the current local site and banned-state filters, then run `check_community_user_action`. The report response will be built only after this check, so an unseen community cannot produce a report or reply fields.

`do_follow_community` must allow following a visible private community without already being a follower, so it cannot call `check_community_user_action`. Add a direct presence check there before any `community_actions` write or queued activity, while preserving the join-policy checks.

`edit_community_notifications` will load the community through `CommunityView::read` and run `check_community_user_action`. This rejects non-followers on private communities and absent communities before the notification upsert. `edit_post_notifications` will load the post through `PostView::read` with the current user and instance, then run the same community user action check. Both handlers call `check_local_user_banned_or_deleted` first.

Alternative considered: add presence checks only in each handler. A shared check covers all current callers and prevents a new caller from missing the rule. Follow keeps its explicit path because joining a private community is allowed for non-followers.

### Recheck notification access at delivery and list time

Notification creation has two layers. Subscription rows identify candidates. Before creating a notification row or sending email, `NotifyData::send_internal` will resolve the local recipient, reject banned or deleted recipients, and run a visibility check for the target post or comment on the recipient's site. The helper uses the same presence, community-ban, private-follow, and removal rules as direct reads. Mentions and parent notifications go through the same check so a mention in a private community does not leak content to a non-follower.

Notification list, unread count, and direct notification read queries will add presence predicates matching the target type. Post notifications require `post_site` for the user's site. Comment notifications require `comment_site`. Community and modlog targets require `community_site` when a community ID is present. Private-message notifications keep their existing private-message filters.

Alternatives considered: filter subscriber queries by presence and membership. That is not enough for existing subscription rows when a community becomes private, a follower is rejected, or a site loses presence after the subscription was created. Rechecking at delivery and read time handles state changes without a migration.

### Put shared management actions behind owner or community checks

`check_multi_community_creator` will take the current `local_site_id`. The creator branch stays unchanged. The administrator branch will require `multi.origin_local_site_id == Some(local_site_id)`. All multi-community edit and entry handlers will check `multi_community_site` presence before writing. Entry creation also requires `community_site_exists` for the added community.

`feature_post` will load the post through `PostView::read` for its presence and visibility check. Community feature changes will use `check_community_global_mod_action`, which requires a moderator role for a community owned by another site. Site-local feature changes keep `is_admin` and only write `post_site` state. Remove the early `Post::read` and raw `Community::read` path from this handler.

`transfer_community` will check `community_site_exists` for the acting site. After `check_community_global_mod_action`, allow the transfer only when the caller is the community's top moderator or an administrator of the community's owning site. A site administrator from another site no longer satisfies the top-moderator branch.

Alternative considered: leave shared authority in each handler. The current bugs came from two different definitions of administrator scope, so the ownership comparison belongs in the shared check and in the handler that substitutes an admin for the top moderator.

### Remove administrative fields from the public federation list

Remove `installation_denied` and `queue_state` from `FederatedInstanceView` and from the list and read queries used by the public route. Drop the installation-denylist join from the view. Keep site blocklist and allowlist joins, and make the `Blocked` filter use only the current site's blocklist.

Site-based block and allow handlers return this reduced view. Installation administrators already read denylist entries through the installation API. Queue state remains in the worker tables and is not exposed by a site route. A future diagnostics endpoint can be added under installation authentication if operators need it.

Alternative considered: serialize the fields as optional and populate them only for privileged callers. The public route uses a site session, and installation administrators use a separate token type that site APIs reject. Splitting by caller role would add a special-case session path for data that already has an installation API. Removing the fields is simpler and makes the public contract explicit.

Update the view tests under `crates/db_views/site/src/impls.rs` that currently assert `installation_denied` and `queue_state` on this view.

### Check bans and verifier work in authentication

Factor the password check and fixed dummy verifier into shared helpers. Site login will run the verifier for unknown usernames and for accounts with no local password, then return the same `IncorrectLogin` error. After a successful password check, login will call `check_local_user_banned_or_deleted`. Installation administrator login will run a fixed Argon2 verifier when the username is missing and return the same error as a wrong password.

`LocalUserView::read` already computes `banned` from the user's home instance action row. Change `local_user_view_from_jwt` to call `check_local_user_banned_or_deleted` after loading that view. Protected handlers then fail with the existing ban error, and the session middleware ignores the token as invalid auth for optional-login routes.

When `ban_from_site` applies a ban, look up the target's local user row for the current site and call `LoginToken::invalidate_all`. Unban does not create tokens, so old tokens cannot become valid again. The session check still enforces bans even if a token row was missed.

This change treats a site ban as a full site-authentication block. A read-only ban mode would need an explicit allowlist of read routes and a different spec. The decision matches the existing shared ban checks and removes the per-handler gaps.

### Bind reset and verification tokens by joining the account site

Password reset and email verification tables do not need a new column because each token belongs to a local user that already has `local_site_id`. Add token queries that join `local_user` and filter both token and `local_user.local_site_id` by the request tenant.

For password reset, read and delete the token only when the joined account belongs to the request site. The handler will add `TenantContext` and keep password update and token invalidation after the site check. A token submitted to another site is left unused and rejected before password update.

For email verification, resolve the token with the tenant site filter before loading the account or sending email. The existing `TenantContext` in the handler supplies that site ID.

Alternative considered: add `local_site_id` to both token tables. That duplicates ownership already stored on `local_user` and requires a migration. The join keeps one source of truth.

### Mark targeted ActivityPub activities non-public

The existing `sent_activity.sensitive` flag already makes `get_activity` return 403. Audit every `send_lemmy_activity(..., false)` call and set `sensitive` to true for reports, warnings, report resolutions, and announces that carry those activities. Also mark other targeted moderation activities whose body includes a private reason or recipient-specific state.

`get_activity` keeps returning public create, update, follow, delete, and community announce activities. Inbox delivery still uses the same activity objects, so marking them sensitive changes only the public GET route.

Alternative considered: authorize each GET with HTTP signatures and recipient checks. The endpoint currently has no signed-request path for site users, and remote instances receive these activities through POST inbox delivery. The existing sensitive flag is the direct control for public fetch blocking. If a future protocol flow requires authorized GET of a sensitive activity, add a signed fetch path and a spec update with it.

### Separate user signers from instance signers for private communities

In `check_community_content_fetchable`, inspect the signing actor variant for local private communities. When a user actor signs the request, require an accepted follower, moderator, or administrator relation for that person and community. When a site or other instance actor signs, keep the existing accepted-follower-from-instance check so signed instance fetches continue to work.

Add tests for a non-follower user actor on an instance that has a different accepted follower, an accepted follower user actor, an instance actor with a follower, and an instance actor without one.

Alternative considered: require actor-level membership for every signer. That would block instance-actor signed fetch used by remote servers. The split rule closes direct user-actor access without changing instance fetch compatibility.

### Apply upload policy and deny unregistered aliases in shared helpers

Move the `image_upload_disabled` check and `check_local_user_banned_or_deleted` into the common image upload path used by every image endpoint. All image handlers call `do_upload_image` before deleting old media or updating the person, community, or site row, so a rejection leaves those rows untouched. Remove the duplicate check from `upload_image`.

Add `check_local_user_banned_or_deleted` to `upload_file` before reading the multipart body or calling S3.

In `get_image`, return `NotFound` when `MediaObject::read_by_alias` returns `None`. The route will no longer fall through to pict-rs for aliases that have no media row. Registered rows keep the current reference, unprotected media, and protected-media checks.

Alternative considered: keep the fallback and add a signed alias check. The media object table is the source of truth for local aliases and the migration backfilled legacy rows, so rejecting unknown aliases is the smaller and stricter path.

## Risks / Trade-offs

- [Notification visibility checks add queries per recipient] -> Use a single predicate helper per recipient that checks the recipient's site row and target presence instead of calling full view queries in a loop. Apply the same predicate to list and unread count queries.
- [A full site-ban auth block changes behavior for banned readers] -> Treat this as the intended meaning of a site ban and cover it in API tests. If read-only access is wanted later, add a named read-only mode with its own requirements.
- [Hiding removed and deleted content from saved and profile lists removes rows users previously saw] -> This matches direct reads and the site visibility rules. Keep the rows in the database so restoring content restores visibility.
- [Removing `installation_denied` and `queue_state` changes the public response type] -> Regenerate TypeScript bindings and update tests that read the public view. Keep installation denylist reads on the installation endpoint.
- [Marking reports and warnings sensitive blocks public GET] -> Remote delivery uses inbox POST. If federation testing shows an authorized GET flow is required, add signed fetch for those activity types instead of exposing them anonymously.
- [Private-community user-actor checks can depend on how remote software chooses signing keys] -> Preserve the instance-actor path and test both user and site signatures before release.
- [Image upload disabled now blocks administrator icon and banner uploads] -> Keep the current site policy behavior and provide the existing settings flow to enable uploads when needed. If an admin override is desired, add it to the site policy and spec first.
- [Dummy verifier work still cannot prove equal wall-clock time] -> Make both failure paths call the same verifier helper against a fixed hash, and test the helper selection rather than asserting a timing threshold in CI.

## Migration Plan

No database migration is required.

1. Deploy the view and handler checks behind the existing API routes.
2. Update generated TypeScript types for the reduced federated-instance view.
3. Run the two-site API, view, authentication, ActivityPub, and media test suites.
4. Rollback is a code revert. No stored rows are rewritten, so previous behavior returns without data repair.
