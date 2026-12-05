# Design

## Context

The visibility enum drives follow approval, post and comment filters, and ActivityPub behavior. Unlisted is excluded from aggregate feeds with a follower exception, while both home-hidden modes are local and excluded even for followers. The group actor derives `discoverable` and `manuallyApprovesFollowers` from visibility. Multisite shares canonical remote objects across sites, so local policy and site ownership checks must remain scoped correctly.

## Goals / Non-Goals

**Goals:** Preserve existing communities through migration and enforce new policies at every server entry point, including federation.

**Non-Goals:** Guarantee deletion of content already cached remotely, or force remote servers to honor directory preferences.

## Decisions

1. Store visibility (`public`, `unlisted`, `private`), login requirement, federation scope, directory visibility, all-viewer aggregate-feed hiding and join policy separately. The login requirement excludes anonymous browsing without requiring membership; private visibility still requires membership or other authorization. Apply it consistently to content and listing endpoints. Access checks remain independent of directory and feed filtering. An enum for every combination would grow with each policy and obscure which rule applies.
2. Keep the existing follower relationship as membership. A separate invitation record carries recipient, issuer, community and status; acceptance rechecks the recipient preference, authorization, bans and scope in a transaction. No invitation or addition overrides a user's preference, including for site administrators. Default existing and new users to invitation-only. Members can still leave, and a policy change does not remove existing followers.
3. Use server-side policy checks for local and ActivityPub follow paths, and audit moderator and administrator bypasses. Local-only means the existing ActivityPub read and follow denial; federated private communities retain authenticated private delivery and approval. A remote user is never directly added. Deliver an invitation only where an interoperable acceptance can be authenticated; otherwise return an explicit unsupported result and do not grant membership. Avoid inventing an interoperability guarantee from `manuallyApprovesFollowers`.
4. Apply directory policy to community listings and nested multi-community directory results without treating it as a secrecy guarantee. Keep direct access governed by visibility and existing authorization. Map ActivityPub discoverability to directory policy when representing a local federated actor; remote servers can ignore it. Keep remote actor interpretation separate from local policy, and avoid inferring closed membership from an unsupported remote field.
5. Introduce independent API fields and retain the legacy visibility field for representable combinations during a compatibility period. Legacy writes map to the corresponding historic preset; conflicting new and old fields fail explicitly. For combinations the old enum cannot represent, reject legacy mutation rather than silently erase settings; expose a documented compatibility response and versioned new fields. Inventory all clients before choosing the concrete response shape.
6. Reject private plus open joining in all create and update paths. For a federated public or unlisted community requiring approval, publish `manuallyApprovesFollowers: true` to describe its follow policy. This follows the [ActivityPub extension's meaning](https://www.w3.org/community/reports/socialcg/CG-FINAL-apmisc-20260828/#manuallyApprovesFollowers). Existing Lemmy versions can interpret that value as private; accept that interoperability limitation. Use public addressing for public content only when login is not required. When a federated community requires login, address and deliver its content only to accepted followers; remote non-followers may be unable to browse it even when local logged-in nonmembers can. Remote servers control their own presentation and may not enforce this restriction after receiving content. Explain this tradeoff in documentation and warn administrators in the community settings interface whenever federation and required login are both enabled. [FEP-c180](https://fep.swf.pub/fep/c180/fep-c180.html) describes approval pending but does not disambiguate visibility; [FEP-1b12](https://helge.codeberg.page/fep/final/fep-1b12/) addresses group federation and moderation of content, not this distinction.

## Risks / Trade-offs

- Remote servers may retain cached data or ignore discovery hints. Sending the existing removal and restoration activities limits normal exposure but cannot erase remote copies.
- Older Lemmy instances can misclassify public or unlisted communities requiring approval as private. Document and test this limitation; do not misrepresent the approval policy to hide it.
- Stale invitations can outlive a policy or privacy change. Recheck all eligibility at acceptance and make acceptance idempotent.
- Independent combinations cannot all round-trip through old clients. Explicitly reject ambiguous writes and test upgrades and rollbacks.

## Migration Plan

Backfill each old value transactionally: Public maps to public/federated/open; Unlisted to unlisted/federated/open; Private to private/federated/approval; LocalOnlyPublic to public/local/open without a login requirement; LocalOnlyPrivate to public/local/open with login required. HomeHiddenPublic and HomeHiddenFollowers map to public and private respectively, local scope, and all-viewer hiding, with the latter requiring approval. Preserve existing anonymous-access behavior for all other modes and existing directory behavior, including unlisted and home-hidden entries. Check the actual legacy directory and feed queries for every mode during migration tests rather than assuming a uniform default.

Deploy database and compatible API changes before clients use independent fields. Preserve old data until rollback is no longer needed. Rollback must reject or explicitly map combinations that cannot be represented by the old enum; never silently broaden access or federation. Document the compatibility window and migration verification.
