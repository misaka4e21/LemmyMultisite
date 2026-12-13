# content-rendering Specification

## Purpose

Normalize supported BBCode into Lemmy Markdown when the conversion is exact, and render the remaining BBCode to safe HTML for outbound content while preserving code and spoiler semantics.

## Requirements

### Requirement: Exact normalization boundary
When content is created or updated, the system SHALL convert supported BBCode to Lemmy Markdown only when the result preserves the original content semantics. A BBCode span SHALL remain unchanged when the conversion cannot guarantee that preservation.

#### Scenario: Convert exact inline formatting
- **WHEN** content contains `[b]bold[/b]`, `[i]italic[/i]`, or `[s]strike[/s]` with plain text and no nested tags
- **THEN** the stored content contains the equivalent Markdown emphasis or strikethrough

#### Scenario: Keep an inexact span as BBCode
- **WHEN** an inline formatting tag has leading or trailing whitespace, same-tag nesting, or another condition that prevents an exact Markdown result
- **THEN** the original BBCode span remains in the stored content

#### Scenario: Keep an unsupported tag literal
- **WHEN** content contains a BBCode tag outside the supported set
- **THEN** the tag remains literal text

### Requirement: Code preservation
BBCode inside fenced code blocks, indented code blocks, and inline code spans SHALL remain literal during normalization and rendering.

#### Scenario: Preserve BBCode in a fenced code block
- **WHEN** content contains `[b]text[/b]` inside a Markdown code fence
- **THEN** the stored and rendered code contains the literal tag

#### Scenario: Preserve BBCode in an inline code span
- **WHEN** content contains `[quote]text[/quote]` inside backticks
- **THEN** the tag remains part of the code span

### Requirement: Code tag normalization
The system SHALL convert inline `[code]` to a code span and block `[code]` to a fenced code block when the chosen delimiter preserves the content exactly. It SHALL choose a delimiter longer than any matching run inside the content.

#### Scenario: Convert inline code
- **WHEN** content places `[code]example[/code]` within a line of prose
- **THEN** the stored content contains a Markdown code span with the same text

#### Scenario: Convert a multiline code block
- **WHEN** content contains a block `[code]` with multiple lines
- **THEN** the stored content contains a fenced code block whose content and line order are unchanged

### Requirement: Link, email, and image normalization
The system SHALL convert `[url]`, `[email]`, and `[img]` to equivalent Markdown when the link or image source uses an allowed scheme and the label contains only convertible inline content. Invalid or blocked sources SHALL NOT become active links or images.

#### Scenario: Convert a labeled link
- **WHEN** content contains `[url=https://example.org]Example[/url]`
- **THEN** the stored content contains an equivalent Markdown link

#### Scenario: Convert an image
- **WHEN** content contains `[img]https://example.org/image.png[/img]`
- **THEN** the stored content contains an equivalent Markdown image

#### Scenario: Convert an email link
- **WHEN** content contains `[email]user@example.org[/email]`
- **THEN** the stored content contains a Markdown link using the `mailto:` scheme

### Requirement: Quote normalization
The system SHALL convert an unattributed `[quote]` block to a Markdown blockquote. An attributed quote or a quote that cannot preserve its metadata SHALL remain BBCode for fallback rendering.

#### Scenario: Convert a plain quote
- **WHEN** content contains `[quote]quoted text[/quote]` without attributes
- **THEN** the stored content contains an equivalent Markdown blockquote

#### Scenario: Keep an attributed quote
- **WHEN** content contains `[quote="author, post:1"]text[/quote]`
- **THEN** the original BBCode remains available for fallback rendering

### Requirement: Details normalization
The system SHALL convert `[details=Title]` to Lemmy's `::: spoiler Title` syntax only when the title is non-empty plain text, the tag has no `open` attribute, and the content can be represented without changing the disclosure. Other `[details]` forms SHALL remain BBCode.

#### Scenario: Convert a titled details block
- **WHEN** content contains `[details=Summary]body[/details]` with a plain-text title
- **THEN** the stored content contains a `::: spoiler Summary` block with the same body

#### Scenario: Keep an untitled details block
- **WHEN** content contains `[details]body[/details]` without a title
- **THEN** the original BBCode remains available for fallback rendering

#### Scenario: Keep an open details block
- **WHEN** content contains `[details open]body[/details]`
- **THEN** the original BBCode remains available for fallback rendering

#### Scenario: Keep a title with Markdown control characters
- **WHEN** a details title contains Markdown control characters that would change the summary
- **THEN** the original BBCode remains available for fallback rendering

### Requirement: Spoiler separation
`[spoiler]` SHALL remain BBCode during normalization. It SHALL render as blurred inline or block content and MUST NOT be converted to `::: spoiler`, `[details]`, or a disclosure widget.

#### Scenario: Render an inline spoiler
- **WHEN** content contains `[spoiler]hidden[/spoiler]` inside a paragraph
- **THEN** the rendered HTML contains an inline element with the spoiler class

#### Scenario: Render a block spoiler
- **WHEN** content contains a block `[spoiler]` that starts at a line boundary
- **THEN** the rendered HTML contains a block element with the spoiler class

#### Scenario: Keep the spoiler container separate
- **WHEN** content contains `::: spoiler Title`
- **THEN** it renders as a disclosure widget and is not treated as a blurred spoiler

### Requirement: Fallback BBCode rendering
The backend Markdown renderer SHALL render remaining supported BBCode to HTML for ActivityPub, email, and feed output. It SHALL accept the full supported tag set so historical and remote content renders without rewriting stored text.

#### Scenario: Render historical details content
- **WHEN** a stored post contains `[details=Summary]body[/details]` and is delivered through ActivityPub
- **THEN** the outbound HTML contains a details element with a summary and the body

#### Scenario: Render historical inline formatting
- **WHEN** a stored post contains `[u]underlined[/u]` and is delivered through a feed
- **THEN** the outbound HTML contains an underline element

#### Scenario: Leave an unmatched tag literal
- **WHEN** content contains an opening BBCode tag without a matching close tag
- **THEN** the rendered HTML shows the tag text

### Requirement: Details fallback rendering
A `[details]` that remains BBCode SHALL render as native `<details>` with an optional `open` attribute and a plain-text `<summary>`.

#### Scenario: Render details without a title
- **WHEN** `[details]body[/details]` reaches the fallback renderer
- **THEN** the HTML contains an empty summary and the body

#### Scenario: Render open details
- **WHEN** `[details open]body[/details]` reaches the fallback renderer
- **THEN** the HTML details element carries the `open` attribute

### Requirement: BBCode URL safety
BBCode link and image sources SHALL use the same scheme policy as Markdown links and images. The content write path SHALL apply the site URL blocklist before storing BBCode links and images. A disallowed scheme SHALL NOT become an active link or image in rendered HTML.

#### Scenario: Reject a script URL
- **WHEN** content contains `[url=javascript:alert(1)]x[/url]` or `[img]javascript:alert(1)[/img]`
- **THEN** the rendered HTML contains no active link or image for that source

#### Scenario: Apply the URL blocklist
- **WHEN** a BBCode link targets a blocked host
- **THEN** the content write path rejects it before storage

### Requirement: Historical content remains unchanged
The change SHALL NOT rewrite stored content. Existing BBCode SHALL continue to render through the fallback renderer and the frontend.

#### Scenario: Render an existing BBCode post
- **WHEN** a post stored before this change contains supported BBCode
- **THEN** its stored value remains unchanged and outbound HTML renders the supported tags

#### Scenario: Normalize an edited historical post
- **WHEN** a user edits an existing BBCode post and saves it
- **THEN** the saved content passes through the write-time normalization boundary

### Requirement: Outbound channel consistency
ActivityPub, email, and feed output SHALL use the same fallback BBCode rendering for the supported tag set. Disclosure content SHALL remain a details element, and blurred spoiler content SHALL remain an inline or block spoiler element.

#### Scenario: Render disclosure content in email
- **WHEN** an email notification includes `[details=Summary]body[/details]`
- **THEN** the email HTML contains a details element with a summary

#### Scenario: Render spoiler content in email
- **WHEN** an email notification includes `[spoiler]hidden[/spoiler]`
- **THEN** the email HTML contains a spoiler element and does not treat it as a details disclosure
