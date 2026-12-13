# Design

## Context

See proposal.md for motivation. The backend renders Markdown to HTML through `lemmy_utils::utils::markdown::markdown_to_html`. ActivityPub objects, email notifications, and feeds call this function. The write path `process_markdown` runs on local and inbound content and currently removes slurs, cleans tracking parameters, checks the URL blocklist, and proxies images.

The Vue frontend already implements the supported BBCode set in `vue-app/src/services/bbcode.ts`. That tag list is the compatibility contract for this change. The frontend renders `[details]` and `::: spoiler` as native `<details>` elements and renders `[spoiler]` as a blurred span or div through `SpoilerContent.vue`.

Historical content will not be rewritten. The backend fallback renderer must therefore handle every supported tag for old rows and for spans that the normalizer leaves unchanged.

The backend uses the Rust `markdown-it` crate, whose parser builds an AST directly. The frontend uses the JavaScript `markdown-it` delimiter model. The port preserves the tag grammar and rendering semantics. The token pipeline differs because the Rust parser builds an AST.

## Goals / Non-Goals

**Goals:**

- Convert exact BBCode to Lemmy Markdown on create and update.
- Render the remaining supported BBCode to safe HTML for ActivityPub, email, and feed output.
- Preserve the difference between disclosure content and blurred spoiler content.
- Keep code fences, inline code, and historical content unchanged.

**Non-Goals:**

- Backfill or rewrite existing rows.
- Change the frontend repository.
- Add email-specific elision of hidden content.
- Support BBCode tags outside the frontend set.
- Normalize BBCode in post titles, community names, or other plain-text fields.

## Decisions

### Exact normalizer plus fallback renderer

The change has two layers. The write-time normalizer converts only spans that have an exact Markdown equivalent. The fallback renderer handles every supported tag that reaches HTML rendering, including historical rows, federated input that bypassed a conversion, and writes that failed an exactness check.

This keeps the normalizer conservative. A failed conversion does not break rendering because the original source span is preserved for the fallback renderer.

**Alternative considered:** a regular expression preprocessor. It cannot distinguish code fences from prose, cannot handle nested tags, and loses attribute quoting rules.

**Alternative considered:** normalize every tag. Lemmy Markdown has no equivalent for underline, inline spoiler, block spoiler, or attributed quotes, so this would change content.

### Shared tag parser with source spans

Port the frontend `parseBBCodeTag` grammar to `crates/utils/src/utils/markdown/bbcode.rs`. The parser recognizes opening and closing tags, quoted and unquoted attributes, a default attribute, case-insensitive tag names, and trailing whitespace on block tags. Each parsed node keeps its byte span so the normalizer can copy an unchanged subtree verbatim.

The normalizer and fallback renderer share this parser. A tag is accepted only when it appears in the supported registry.

### Code-region protection

The normalizer tokenizes the input into prose, fenced code, indented code, and inline code before parsing BBCode. Tags inside code regions remain literal.

The fallback renderer relies on rule order. The block rule is registered after the fenced-code rule and before the paragraph rule. The inline rule is registered after the Markdown link and image rules. Line-start block tags use the block rule. A block tag that appears mid-line is handled by the inline rule and renders its block element in place.

### Exactness model

The normalizer walks the source with a recursive parser that keeps byte spans for text, tag, and code segments. Each tag reports whether it can be rendered exactly. A parent converts only when each fallback child is legal inside the target Markdown construct. When a segment cannot convert, the normalizer emits its original source slice.

The conversion table is:

| BBCode | Markdown target | Exactness condition |
|---|---|---|
| `[b]x[/b]` | `**x**` | No leading or trailing whitespace, no same-tag nesting, no unescaped delimiter conflict |
| `[i]x[/i]` | `*x*` | Same conditions as bold |
| `[s]x[/s]` | `~~x~~` | Same conditions as bold |
| `[u]x[/u]` | none | Always fallback |
| `[code]x[/code]` inline | backtick span | A delimiter longer than any backtick run in the content |
| `[code]x[/code]` block | fenced code block | A fence longer than any fence run in the content |
| `[url]x[/url]` | `[x](url)` | Allowed scheme and a label with no blocking fallback |
| `[url=url]x[/url]` | `[x](url)` | Allowed scheme and a label with no blocking fallback |
| `[email]x[/email]` | `[x](mailto:x)` | Valid address and a label with no blocking fallback |
| `[img]url[/img]` | `![](url)` | Allowed scheme or relative URL |
| `[quote]x[/quote]` | `> x` | No attributes |
| `[details=Title]x[/details]` | `::: spoiler Title` | Non-empty plain title, no `open`, and no unescaped bare `:::` line |
| `[spoiler]x[/spoiler]` | none | Always fallback |

Escaping is handled during conversion. If an escape would change the visible text, the node falls back. This is especially important for emphasis delimiters, link labels, and details titles.

### Details and spoiler boundaries

`[details]` and `::: spoiler` both render native `<details>`. The normalizer may merge them only under the conditions in the table. The backend spoiler plugin renders the summary as plain text, while the frontend container plugin renders the summary as inline Markdown. A details title with Markdown control characters therefore falls back to BBCode so both renderers show the same text.

An untitled `[details]` and any `[details open]` fall back. Lemmy's `::: spoiler` syntax requires a title and has no open state.

`[spoiler]` stays BBCode. The fallback renderer emits `<span class="spoiler">` for inline content and `<div class="spoiler">` for block content. It never maps the tag to `<details>` or `::: spoiler`.

### Fallback rendering nodes

Add these `NodeValue` types to the Markdown parser:

- Details: native `<details>`, optional `open`, and a plain-text `<summary>`.
- Spoiler: an inline span or block div with the `spoiler` class.
- Quote: a blockquote with optional author and permalink metadata.
- Inline formatting: strong, em, underline, strike, and code nodes.
- Link and image: reuse the existing link and image nodes after URL validation.

An unmatched opening tag returns no node, so the source text remains literal. Nested tags are parsed recursively. Maximum nesting uses the parser's existing limit.

### Write-path integration order

`process_markdown` calls the normalizer before slur removal, URL cleaning, blocklist checks, and image proxying. This order lets converted links and images participate in the existing remote-link and image handling.

For a span that stays BBCode, the normalizer still converts legal nested children such as `[img]` and `[url]`. This keeps image proxying and remote-link rewriting working inside fallback spans.

### URL policy

BBCode links and images use `url::Url` for scheme checks. Links allow `http`, `https`, `mailto`, `tel`, and relative URLs. Images allow `http`, `https`, and relative URLs. Schemes such as `javascript:` and `data:` are rejected. The existing URL blocklist and image proxy validation still apply.

An invalid source stays literal in stored content and produces no active link or image in rendered HTML.

### Testing against the frontend contract

Port the frontend `bbcode.test.ts` and the BBCode cases from `services.test.ts` into Rust fixtures. Cover inline formatting, links, images, email, code, quotes, details, spoilers, unmatched tags, code fences, and sanitization.

Add round-trip tests for each exact conversion and fallback tests for each inexact condition. Add rendering tests for ActivityPub, email, and feed call sites.

## Risks / Trade-offs

- [Many emphasis edge cases fall back to BBCode] -> Keep the exactness checks conservative and measure how often each condition triggers in test fixtures.
- [The Rust parser and frontend plugin drift] -> Keep the tag registry and fixtures aligned with the frontend test cases.
- [Details titles render differently in backend and frontend] -> Convert only plain-text titles and send all other titles through the fallback renderer.
- [Hidden content appears in email] -> Keep disclosure and spoiler markup distinct now, and add an email-specific elision pass later if operators need it.
- [Historical BBCode images are not proxied or tracked] -> Render them directly for old content and document the limitation. New content is normalized before image handling.
- [Historical BBCode links bypass the site URL blocklist at render time] -> The write path applies the blocklist. Historical rows stay unchanged by design, so an old blocked link can still render until an operator removes it.
- [Email titles pass through the shared Markdown renderer] -> A title containing BBCode can render as formatted HTML in email. Titles are not normalized or rewritten.
- [Content is parsed on write and again on render] -> The write path runs once per save. The render path only enters BBCode parsing when the content contains an opening bracket.

## Migration Plan

No database migration is required. Deploy the parser, normalizer, and fallback renderer together. New and edited content is normalized on write. Historical rows stay unchanged and render through the fallback path.

Rollback restores the previous code. Content already normalized to Lemmy Markdown remains valid, including `::: spoiler` blocks. No data restoration is needed.
