# Tasks

## 1. Parser and tag registry

- [x] 1.1 Add `crates/utils/src/utils/markdown/bbcode.rs` with the opening tag, closing tag, default attribute, and key-value attribute parser. Verify unit tests cover quoted values, unquoted values, case-insensitive names, multiline trailing whitespace, and malformed tags.
- [x] 1.2 Add the prose and code-region scanner used by the normalizer. Verify tests keep fenced code, indented code, and inline code unchanged while parsing tags in surrounding prose.
- [x] 1.3 Add the supported tag registry for `b`, `i`, `u`, `s`, `url`, `email`, `img`, `code`, `quote`, `details`, and `spoiler`. Verify a registry test accepts every supported tag and rejects unsupported tags.
- [x] 1.4 Document the supported tag set, exactness boundary, and spoiler semantics in `docs/content-formatting.md`. Verify the tag list matches the registry and the documented examples match the parser and normalizer fixtures.

## 2. Exact normalizer

- [x] 2.1 Add recursive source-span tracking and exactness results. Verify a test copies an unchanged subtree byte for byte, including original whitespace and attribute quoting.
- [x] 2.2 Implement `b`, `i`, and `s` conversion. Verify tests cover simple content, leading and trailing whitespace, same-tag nesting, delimiter conflicts, and fallback to the original span.
- [x] 2.3 Implement inline and block `code` conversion with dynamic delimiters. Verify tests cover backticks inside inline code, fence runs inside block code, multiline content, and unchanged line order.
- [x] 2.4 Implement `url`, `email`, and `img` conversion with scheme checks and nested inline content. Verify tests cover labeled links, bare links, email links, images, relative URLs, and rejected `javascript:` sources.
- [x] 2.5 Implement `quote` conversion for unattributed quotes. Verify tests cover single-line quotes, multiline quotes, nested quotes, and attributed quotes that stay BBCode.
- [x] 2.6 Implement `details=Title` conversion. Verify tests cover plain titles, untitled details, `open` details, Markdown control characters in titles, bare `:::` lines in content, and nested details.
- [x] 2.7 Verify `[u]` and `[spoiler]` always remain BBCode. Verify tests cover inline spoilers, block spoilers, and a case that mixes convertible and fallback tags in one document.

## 3. Fallback renderer

- [x] 3.1 Add the details node with optional `open` and a plain-text summary. Verify rendering tests cover titled, untitled, and open details.
- [x] 3.2 Add the inline and block spoiler nodes. Verify rendering tests produce `span.spoiler` and `div.spoiler` and never produce a details element.
- [x] 3.3 Add the attributed quote node with author and permalink metadata. Verify tests cover author-only, topic-only, post-only, and combined metadata.
- [x] 3.4 Add the inline formatting, code, link, and image nodes. Verify tests cover nested tags, unmatched opening tags, and literal text for unsupported tags.
- [x] 3.5 Register the block rule after fenced code and before paragraphs, and the inline rule after Markdown links and images. Verify tests cover line-start tags, mid-line block tags, code fences, and Markdown link precedence.
- [x] 3.6 Apply the URL scheme policy to fallback links and images and keep the blocklist check on the write path. Verify tests reject `javascript:`, reject blocked hosts on write, and allow relative, `http`, `https`, `mailto`, and `tel` links.

## 4. Write-path integration

- [x] 4.1 Call the normalizer from `process_markdown` before slur removal, URL cleaning, blocklist checks, and image proxying. Verify an API utility test shows a normalized link, a normalized image, and a fallback span in one stored value.
- [x] 4.2 Convert legal nested children inside fallback spans. Verify tests show `[img]` and `[url]` inside `[spoiler]` are normalized while the spoiler tag remains BBCode.
- [x] 4.3 Verify local create, local update, and inbound ActivityPub content all pass through the normalizer. Use the existing post, comment, private-message, sidebar, biography, tagline, and person-note write paths in tests or fixtures.

## 5. Outbound rendering

- [x] 5.1 Verify ActivityPub post and comment objects render fallback details, spoilers, quotes, and inline formatting. Add or extend object tests for each tag group.
- [x] 5.2 Verify email notification HTML renders details and spoilers with distinct markup. Add or extend notification tests for both forms.
- [x] 5.3 Verify RSS and Atom feed descriptions render the same fallback tags. Add or extend feed tests for details, spoilers, and inline formatting.
- [x] 5.4 Verify a historical BBCode row remains unchanged in storage and renders through the fallback path. Verify editing that row sends it through the normalizer on save.

## 6. Integration verification

- [x] 6.1 Run `cargo test -p lemmy_utils -p lemmy_api_utils -p lemmy_apub_objects -p lemmy_email -p lemmy_routes` and verify the BBCode, API, federation, email, and feed tests pass.
- [x] 6.2 Run `openspec validate normalize-bbcode-content --strict` and verify the change validates.
- [x] 6.3 Build a fixture with Markdown and BBCode mixed in one post, including a code fence, a quote, a details block, an inline spoiler, a block spoiler, and a historical BBCode image. Verify stored content, ActivityPub HTML, email HTML, and feed HTML match the spec boundaries.
