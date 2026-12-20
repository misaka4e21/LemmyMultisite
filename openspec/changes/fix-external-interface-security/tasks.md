# Tasks

## 1. Site-scoped content lists

- [x] 1.1 Add reusable post, comment, and community presence and removal predicates in `lemmy_db_schema`. Verify unit tests cover missing presence, deleted or removed rows, site-removed rows, and valid current-site rows.
- [x] 1.2 Add `local_site_id` to `PersonContentCombinedQuery` and apply the presence and deletion filters to posts and comments. Verify the query unit tests reject content without current-site presence.
- [x] 1.3 Update the person content API, user RSS, export data, and test callers to pass the request or user site. Verify a two-site API test omits site B public, local-only, private, deleted, and removed content from site A requests.
- [x] 1.4 Add the same presence and deletion filters to `PersonSavedCombinedQuery` and `PersonLikedCombinedQuery`. Verify saved and liked responses omit content without current-site presence or with removed state.

## 2. Community interaction visibility

- [x] 2.1 Add a current-site presence check to `check_community_user_action`. Verify callers reject a community with no `community_site` row before votes, posts, comments, or reports continue.
- [x] 2.2 Update community report creation to load a site-scoped community and run the user action check before writing. Verify an unseen site B community produces no report, response metadata, admin email, or federation activity from site A.
- [x] 2.3 Add presence checks to the follow path while preserving joining a visible private community. Verify following an unseen community creates no follow row or activity, and following a visible private community still creates the expected pending request.
- [x] 2.4 Update community and post notification setting handlers to load targets through site-scoped views, check banned users, and check private community access. Verify unseen targets and private non-followers are rejected without changing action rows.

## 3. Notification delivery revalidation

- [x] 3.1 Add a recipient visibility check that applies current-site presence, community bans, private membership, and target removal rules. Verify unit tests cover an allowed follower, a removed follower, a user without site presence, and a banned recipient.
- [x] 3.2 Call the visibility check in notification delivery before creating notification rows or sending email. Verify private mentions, parent replies, and subscriber posts send nothing to recipients who lack current access, while authorized recipients still receive their notification.
- [x] 3.3 Add presence and target visibility filters to notification list, unread count, and direct read queries. Verify unavailable posts, comments, and communities are absent from notification results.

## 4. Shared management authority

- [x] 4.1 Update multi-community edit and entry handlers to require creator ownership or current-site administrator authority for the owning site, current-site multi-community presence, and visible entry communities. Verify site A administrator edits and entry changes against site B leave rows and activity unchanged.
- [x] 4.2 Update community post feature handling to load a visible post and use the shared community moderation check for canonical feature state. Verify a site A administrator without a moderator role cannot change a site B community post, while an authorized community moderator or site-local admin succeeds as specified.
- [x] 4.3 Update community transfer to require top-moderator authority or an administrator of the community's owning site, plus current-site presence. Verify a site A administrator who is a regular moderator of a site B community is rejected, while the owning-site administrator or top moderator succeeds.

## 5. Public federation view

- [x] 5.1 Remove `installation_denied` and `queue_state` from `FederatedInstanceView` and its public queries, and limit `kind=blocked` to site block entries. Verify the view tests and a public API test expose no installation denylist or queue fields.
- [x] 5.2 Update generated TypeScript bindings and any API tests that referenced the removed fields. Verify the generated client types contain no public `installation_denied` or `queue_state` fields while the installation denylist endpoint still returns its entries.

## 6. Authentication and site bans

- [x] 6.1 Refactor site password verification so unknown usernames and accounts without a local password run the fixed dummy verifier, and both return the same login error. Verify helper tests show both missing-account branches call the dummy verifier, and API tests cover unknown username, OAuth-only account, wrong password, and correct password for a banned account.
- [x] 6.2 Run fixed Argon2 verifier work for unknown installation administrator usernames. Verify helper tests show an unknown username and a wrong password use the verifier path and return the same error response.
- [x] 6.3 Reject banned users during JWT session validation and invalidate all login tokens for the local account when a site ban is applied. Verify normal and feed-only tokens fail after a ban, remain invalid after an unban, and new login succeeds only after unban.

## 7. Tenant-bound account tokens

- [x] 7.1 Add site-filtered password reset token lookup that leaves a token unused when submitted to another site, and add `TenantContext` to the password change handler. Verify a site A token sent to site B is rejected with the password and old login tokens unchanged.
- [x] 7.2 Add site-filtered email verification token lookup using the request site before account load and email send. Verify a site A token sent to site B is rejected with no account change and no email sent.

## 8. ActivityPub moderation activity access

- [x] 8.1 Audit all `send_lemmy_activity` calls and mark reports, warnings, report resolutions, and announces carrying them as non-public. Verify `GET /activities/{type}/{id}` denies anonymous and unrelated authenticated reads without returning JSON.
- [x] 8.2 Verify inbox delivery still processes the marked activities and public create, update, follow, and community announce activities remain readable through the GET route.

## 9. Private community ActivityPub signers

- [x] 9.1 Split user actor and instance actor authorization for local private community content. Verify a non-follower user actor from an instance with a different accepted follower is denied, an accepted follower user actor is allowed, an instance actor with a follower is allowed, and an instance actor without one is denied.
- [x] 9.2 Verify public and unlisted community ActivityPub fetches keep their current behavior with the new signer branch.

## 10. Media upload and download policy

- [x] 10.1 Move `image_upload_disabled` and banned or deleted account checks into the shared image upload path. Verify with route tests and an unreachable pict-rs URL that avatar, user banner, community icon, community banner, site icon, and site banner endpoints return the disabled or ban error and leave entity and media rows unchanged.
- [x] 10.2 Add the banned or deleted account check to document upload before reading the body or calling S3. Verify with handler tests and a failing S3 client that banned and deleted users create no object or reference while active users keep the existing response shape.
- [x] 10.3 Return `NotFound` from the image route when no media object row exists for the alias. Verify with an unreachable pict-rs URL that an unregistered alias and a deleted media row return not found rather than a storage error, while registered protected image tests still pass.

## 11. Integration checks

- [x] 11.1 Run `cargo check --workspace --tests` and verify all signature changes compile. Run `openspec validate fix-external-interface-security --strict` and verify the change validates.
- [x] 11.2 Run the affected package tests with `./scripts/test.sh lemmy_api`, `./scripts/test.sh lemmy_apub`, `./scripts/test.sh lemmy_routes`, and the person content, notification, and site view test packages with full features. Verify all pass against the disposable database.
- [x] 11.3 Review the final diff for rejected-request side effects and confirm every new rejection path returns before database writes, modlog creation, notification rows, email sends, media calls, or queued activity.
