# Content formatting

LemmyMultisite accepts Markdown and a subset of Discourse BBCode in post bodies, comments, private messages, community sidebars, site sidebars, biographies, taglines, and person notes. The backend normalizes BBCode to Lemmy Markdown at write time when the conversion is exact. Remaining BBCode is rendered to HTML for ActivityPub, email, and feed output. The Vue frontend renders the same tag set for the web interface.

## Supported tags

| Tag | Forms | Stored result |
|---|---|---|
| `[b]` | `[b]text[/b]` | Markdown bold when exact |
| `[i]` | `[i]text[/i]` | Markdown italic when exact |
| `[s]` | `[s]text[/s]` | Markdown strikethrough when exact |
| `[u]` | `[u]text[/u]` | BBCode, rendered as `<u>` |
| `[code]` | inline and block | Code span or fenced code block |
| `[url]` | `[url]url[/url]`, `[url=url]label[/url]` | Markdown link when exact |
| `[email]` | `[email]name@example.org[/email]` | Markdown `mailto:` link |
| `[img]` | `[img]url[/img]` | Markdown image |
| `[quote]` | plain and attributed | Markdown blockquote for plain quotes, BBCode when attributed |
| `[details]` | titled, untitled, and `open` | `::: spoiler Title` when exact, BBCode otherwise |
| `[spoiler]` | inline and block | BBCode, rendered as a blurred span or div |

Unsupported tags remain literal text. Unmatched opening tags remain literal.

## Exactness boundary

The normalizer copies a BBCode span unchanged when a Markdown conversion would change the visible result. Common reasons to keep BBCode:

- `[b]`, `[i]`, or `[s]` content starts or ends with whitespace.
- The same tag appears nested inside itself.
- The content contains the Markdown delimiter or another escape conflict.
- A link label contains a nested link or image that Markdown cannot represent.
- A quote carries an author, topic, or post attribute.
- A details block has no title, has the `open` attribute, or has a title containing Markdown control characters.

The fallback renderer handles every supported tag, so an unchanged span still renders correctly in outbound HTML.

## Details, spoiler containers, and spoilers

`[details=Title]` and `::: spoiler Title` both render a native `<details>` element. The normalizer uses `::: spoiler` only for a titled details block with a plain-text title and no `open` attribute.

`[spoiler]` is different. It renders a blurred `span` or `div` that the frontend reveals on click or Enter. The backend never converts `[spoiler]` to `[details]` or `::: spoiler`.

## Code and URLs

BBCode inside fenced code blocks, indented code blocks, and inline code spans stays literal.

Links and images use the same scheme policy as Markdown. Relative URLs, `http`, `https`, `mailto`, and `tel` links are allowed. Script and data URLs are rejected. The site URL blocklist still applies at write time.

## Historical content

Existing rows are not rewritten. They continue to render through the backend fallback renderer and the frontend. Editing an existing post sends its content through the normalizer on save.

## Examples

```text
[b]bold[/b]                 -> **bold**
[u]underlined[/u]           -> [u]underlined[/u]
[url=https://example.org]Example[/url]
                            -> [Example](<https://example.org>)
[details=Summary]body[/details]
                            -> ::: spoiler Summary
                               body
                               :::
[spoiler]hidden[/spoiler]   -> [spoiler]hidden[/spoiler]
```
