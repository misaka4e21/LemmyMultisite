# Proposal

## Why

Content on this installation can contain Discourse-style BBCode from imported posts, federated Friendica and Discourse actors, and users who type it directly. The backend stores that text unchanged and renders only Markdown for ActivityPub, email, and feeds, so BBCode reaches other servers as literal tags. The Vue frontend now renders the supported BBCode set, and backend output needs the same content semantics.

## What Changes

- Normalize supported BBCode to Lemmy Markdown at content write time when the conversion is exact.
- Keep BBCode spans that have no exact Markdown equivalent and render them to HTML in the backend Markdown renderer.
- Preserve the distinction between `[details]`, `[spoiler]`, and `::: spoiler`. Details and `::: spoiler` are disclosure widgets. `[spoiler]` is blurred reveal content.
- Apply normalization to local and inbound federated content through `process_markdown`, including posts, comments, private messages, sidebars, biographies, taglines, and person notes.
- Leave historical content unchanged. Existing BBCode is handled by the backend fallback renderer and the frontend.
- Add conformance tests for the supported tag set and the exactness boundaries.

## Capabilities

### New Capabilities

- `content-rendering`: Normalize exact BBCode to Markdown on write, render remaining BBCode to HTML for outbound content, and preserve code and spoiler semantics.

### Modified Capabilities

None.

## Impact

- `crates/utils/src/utils/markdown`: BBCode parser, normalizer, and fallback Markdown renderer.
- `crates/api/api_utils/src/utils.rs`: call normalization from `process_markdown`.
- `crates/apub/objects`, `crates/email`, and `crates/routes`: consume the updated renderer for ActivityPub, email, and feeds.
- No database migration and no historical content rewrite.
- The frontend repository is read-only for this change. Its existing BBCode plugin defines the supported tag set.
