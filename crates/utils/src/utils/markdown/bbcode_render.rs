use super::{
  ParsedTag, find_inline_close, find_inline_tag_close, is_allowed_url, is_block_tag,
  is_supported_tag, parse_tag,
};
use markdown_it::{
  MarkdownIt, Node, NodeValue, Renderer,
  parser::{
    block::{BlockRule, BlockState},
    inline::{InlineRoot, InlineRule, InlineState, Text},
  },
  plugins::cmark::block::{fence::FenceScanner, paragraph::Paragraph},
};

#[derive(Debug)]
struct BbcodeStyle {
  tag: &'static str,
}

impl NodeValue for BbcodeStyle {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.open(self.tag, &node.attrs);
    fmt.contents(&node.children);
    fmt.close(self.tag);
  }
}

#[derive(Debug)]
struct BbcodeCodeInline {
  content: String,
}

impl NodeValue for BbcodeCodeInline {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.open("code", &node.attrs);
    fmt.text(&self.content);
    fmt.close("code");
  }
}

#[derive(Debug)]
struct BbcodeCodeBlock {
  content: String,
}

impl NodeValue for BbcodeCodeBlock {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.cr();
    fmt.open("pre", &[]);
    fmt.open("code", &node.attrs);
    fmt.text(&self.content);
    fmt.close("code");
    fmt.close("pre");
    fmt.cr();
  }
}

#[derive(Debug)]
struct BbcodeLink {
  url: String,
}

impl NodeValue for BbcodeLink {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.open(
      "a",
      &[("href", self.url.clone()), ("rel", "nofollow".to_string())],
    );
    fmt.contents(&node.children);
    fmt.close("a");
  }
}

#[derive(Debug)]
struct BbcodeImage {
  src: String,
}

impl NodeValue for BbcodeImage {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    let mut attrs = node.attrs.clone();
    attrs.push(("src", self.src.clone()));
    attrs.push(("alt", String::new()));
    fmt.self_close("img", &attrs);
  }
}

#[derive(Debug)]
struct BbcodeDetails {
  open: bool,
  summary: String,
}

impl NodeValue for BbcodeDetails {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.cr();
    let attrs = if self.open {
      vec![("open", String::new())]
    } else {
      Vec::new()
    };
    fmt.open("details", &attrs);
    fmt.cr();
    fmt.open("summary", &[]);
    fmt.text(&self.summary);
    fmt.close("summary");
    fmt.cr();
    fmt.contents(&node.children);
    fmt.cr();
    fmt.close("details");
    fmt.cr();
  }
}

#[derive(Debug)]
struct BbcodeSpoiler {
  inline: bool,
}

impl NodeValue for BbcodeSpoiler {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    if self.inline {
      fmt.open("span", &[("class", "spoiler".to_string())]);
      fmt.contents(&node.children);
      fmt.close("span");
    } else {
      fmt.cr();
      fmt.open("div", &[("class", "spoiler".to_string())]);
      fmt.cr();
      fmt.contents(&node.children);
      fmt.cr();
      fmt.close("div");
      fmt.cr();
    }
  }
}

#[derive(Debug)]
struct BbcodeQuote {
  author: Option<String>,
  href: Option<String>,
}

impl NodeValue for BbcodeQuote {
  fn render(&self, node: &Node, fmt: &mut dyn Renderer) {
    fmt.cr();
    fmt.open("blockquote", &[("class", "bbcode-quote".to_string())]);
    fmt.cr();

    if self.author.is_some() || self.href.is_some() {
      fmt.open("div", &[("class", "bbcode-quote-author".to_string())]);
      if let Some(author) = &self.author {
        let href = format!("/u/{}", urlencoding::encode(author));
        fmt.open("a", &[("href", href), ("class", "user-link".to_string())]);
        fmt.text(author);
        fmt.close("a");
      }
      if let Some(href) = &self.href {
        fmt.open(
          "a",
          &[
            ("href", href.clone()),
            ("class", "bbcode-quote-source".to_string()),
            ("title", "Permalink".to_string()),
            ("aria-label", "Permalink".to_string()),
          ],
        );
        fmt.text("↗");
        fmt.close("a");
      }
      fmt.close("div");
    }

    fmt.contents(&node.children);
    fmt.cr();
    fmt.close("blockquote");
    fmt.cr();
  }
}

#[derive(Debug)]
pub struct BbcodeBlock;

impl BlockRule for BbcodeBlock {
  fn check(state: &mut BlockState) -> Option<()> {
    let line = state.get_line(state.line);
    let parsed = parse_tag(line, 0, line.len(), false)?;
    if parsed.closing || !is_block_tag(&parsed.tag) {
      return None;
    }

    if find_inline_close(line, &parsed.tag, parsed.length, line.len()).is_some() {
      return Some(());
    }

    find_block_close_state(
      state,
      state.line.saturating_add(1),
      state.line_max,
      &parsed.tag,
    )
    .map(|_| ())
  }

  fn run(state: &mut BlockState) -> Option<(Node, usize)> {
    let start_line = state.line;
    let line = state.get_line(start_line);
    let parsed = parse_tag(line, 0, line.len(), false)?;
    if parsed.closing || !is_block_tag(&parsed.tag) {
      return None;
    }

    let inline_close = find_inline_close(line, &parsed.tag, parsed.length, line.len());
    let (content, close_line, same_line) = if let Some((close_start, _close_length)) = inline_close
    {
      let content = line.get(parsed.length..close_start)?.to_string();
      (content, start_line, true)
    } else {
      let close_line = find_block_close_state(
        state,
        start_line.saturating_add(1),
        state.line_max,
        &parsed.tag,
      )?;
      let content = state
        .get_lines(start_line.saturating_add(1), close_line, 0, false)
        .0;
      (content, close_line, false)
    };

    let node = build_block_node(state, &parsed, content, close_line, same_line)?;
    Some((
      node,
      close_line.saturating_sub(start_line).saturating_add(1),
    ))
  }
}

#[derive(Debug)]
pub struct BbcodeInline;

impl InlineRule for BbcodeInline {
  const MARKER: char = '[';

  fn run(state: &mut InlineState) -> Option<(Node, usize)> {
    let pos = state.pos;
    let parsed = parse_tag(&state.src, pos, state.pos_max, false)?;
    if parsed.closing || !is_supported_tag(&parsed.tag) {
      return None;
    }

    let content_start = pos.checked_add(parsed.length)?;
    let (close_start, close_length) =
      find_inline_tag_close(&state.src, &parsed.tag, content_start, state.pos_max)?;
    let content = state.src.get(content_start..close_start)?.to_string();
    let node = build_inline_node(state, &parsed, &content)?;
    let consumed = close_start.checked_add(close_length)?.checked_sub(pos)?;
    Some((node, consumed))
  }
}

fn build_block_node(
  state: &mut BlockState,
  parsed: &ParsedTag,
  content: String,
  close_line: usize,
  same_line: bool,
) -> Option<Node> {
  match parsed.tag.as_str() {
    "code" => Some(Node::new(BbcodeCodeBlock { content })),
    "quote" => {
      let metadata = quote_metadata(parsed.default_value());
      let container = Node::new(BbcodeQuote {
        author: metadata.author,
        href: metadata.href,
      });
      Some(fill_block_children(
        state, container, content, close_line, same_line,
      ))
    }
    "details" => {
      let container = Node::new(BbcodeDetails {
        open: parsed.has_attr("open"),
        summary: parsed
          .default_value()
          .map_or_else(String::new, ToString::to_string),
      });
      Some(fill_block_children(
        state, container, content, close_line, same_line,
      ))
    }
    "spoiler" => {
      let container = Node::new(BbcodeSpoiler { inline: false });
      Some(fill_block_children(
        state, container, content, close_line, same_line,
      ))
    }
    _ => None,
  }
}

fn fill_block_children(
  state: &mut BlockState,
  mut container: Node,
  content: String,
  close_line: usize,
  same_line: bool,
) -> Node {
  if same_line {
    let mut paragraph = Node::new(Paragraph);
    paragraph
      .children
      .push(Node::new(InlineRoot::new(content, vec![(0, 0)])));
    container.children.push(paragraph);
    return container;
  }

  let parent_node = std::mem::replace(&mut state.node, container);
  let parent_line = state.line;
  let parent_max = state.line_max;
  state.line = parent_line.saturating_add(1);
  state.line_max = close_line;
  state.md.block.tokenize(state);
  state.line = parent_line;
  state.line_max = parent_max;
  std::mem::replace(&mut state.node, parent_node)
}

fn build_inline_node(state: &mut InlineState, parsed: &ParsedTag, content: &str) -> Option<Node> {
  match parsed.tag.as_str() {
    "b" => {
      let mut node = Node::new(BbcodeStyle { tag: "strong" });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "i" => {
      let mut node = Node::new(BbcodeStyle { tag: "em" });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "u" => {
      let mut node = Node::new(BbcodeStyle { tag: "u" });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "s" => {
      let mut node = Node::new(BbcodeStyle { tag: "s" });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "code" => Some(Node::new(BbcodeCodeInline {
      content: content.to_string(),
    })),
    "url" => {
      let mut children = parse_inline_children(state, content);
      let label_text = collect_children_text(&mut children);
      let url = parsed
        .default_value()
        .map(str::trim)
        .unwrap_or(label_text.trim());
      if !is_allowed_url(url, true) {
        return None;
      }
      let mut node = Node::new(BbcodeLink {
        url: url.to_string(),
      });
      node.children = children;
      Some(node)
    }
    "email" => {
      let mut children = parse_inline_children(state, content);
      let label_text = collect_children_text(&mut children);
      let email = parsed
        .default_value()
        .map(str::trim)
        .unwrap_or(label_text.trim());
      if email.is_empty() || email.chars().any(char::is_whitespace) || !email.contains('@') {
        return None;
      }
      let mut node = Node::new(BbcodeLink {
        url: format!("mailto:{email}"),
      });
      node.children = children;
      Some(node)
    }
    "img" => {
      let src = content.trim();
      if !is_allowed_url(src, false) {
        return None;
      }
      Some(Node::new(BbcodeImage {
        src: src.to_string(),
      }))
    }
    "quote" => {
      let metadata = quote_metadata(parsed.default_value());
      let mut node = Node::new(BbcodeQuote {
        author: metadata.author,
        href: metadata.href,
      });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "details" => {
      let mut node = Node::new(BbcodeDetails {
        open: parsed.has_attr("open"),
        summary: parsed
          .default_value()
          .map_or_else(String::new, ToString::to_string),
      });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    "spoiler" => {
      let mut node = Node::new(BbcodeSpoiler { inline: true });
      node.children = parse_inline_children(state, content);
      Some(node)
    }
    _ => None,
  }
}

fn parse_inline_children(state: &mut InlineState, content: &str) -> Vec<Node> {
  let md = state.md;
  let root_ext = &mut *state.root_ext;
  let inline_ext = &mut *state.inline_ext;
  let root = Node::new(Text {
    content: String::new(),
  });
  let mut parsed = md.inline.parse(
    content.to_string(),
    vec![(0, 0)],
    root,
    md,
    root_ext,
    inline_ext,
  );
  std::mem::take(&mut parsed.children)
}

fn collect_children_text(children: &mut Vec<Node>) -> String {
  let mut holder = Node::new(Text {
    content: String::new(),
  });
  holder.children = std::mem::take(children);
  let text = holder.collect_text();
  *children = std::mem::take(&mut holder.children);
  text
}

#[derive(Debug, Default)]
struct QuoteMetadata {
  author: Option<String>,
  href: Option<String>,
}

fn quote_metadata(value: Option<&str>) -> QuoteMetadata {
  let Some(value) = value else {
    return QuoteMetadata::default();
  };

  let mut author: Option<String> = None;
  let mut topic: Option<i64> = None;
  let mut post: Option<i64> = None;

  for (index, part) in value.split(',').enumerate() {
    let part = part.trim();
    if index == 0 {
      author = Some(part.to_string());
      continue;
    }
    if let Some(name) = part.strip_prefix("username:") {
      author = Some(name.trim().to_string());
      continue;
    }
    if let Some(number) = part.strip_prefix("topic:") {
      topic = number.trim().parse::<i64>().ok();
      continue;
    }
    if let Some(number) = part.strip_prefix("post:") {
      post = number.trim().parse::<i64>().ok();
    }
  }

  author = author.filter(|name| !name.is_empty());
  let href = match (topic, post) {
    (Some(topic), Some(post)) => Some(format!("/post/{topic}/{post}")),
    (Some(topic), None) => Some(format!("/post/{topic}")),
    (None, Some(post)) => Some(format!("/comment/{post}")),
    (None, None) => None,
  };

  QuoteMetadata { author, href }
}

fn find_block_close_state(
  state: &BlockState,
  start: usize,
  end: usize,
  tag: &str,
) -> Option<usize> {
  let mut nesting = 0usize;

  for index in start..end {
    let line = state.get_line(index);
    if !line.starts_with('[') {
      continue;
    }
    let Some(parsed) = parse_tag(line, 0, line.len(), true) else {
      continue;
    };
    if parsed.tag != tag {
      continue;
    }
    if parsed.closing {
      if nesting == 0 {
        return Some(index);
      }
      nesting = nesting.saturating_sub(1);
    } else {
      nesting = nesting.saturating_add(1);
    }
  }

  None
}

pub fn add(md: &mut MarkdownIt) {
  md.block.add_rule::<BbcodeBlock>().after::<FenceScanner>();
  md.inline.add_rule::<BbcodeInline>().after_all();
}

#[cfg(test)]
mod tests {
  use super::*;
  use markdown_it::{MarkdownIt, plugins::cmark};
  use std::sync::LazyLock;

  static PARSER: LazyLock<MarkdownIt> = LazyLock::new(|| {
    let mut parser = MarkdownIt::new();
    cmark::add(&mut parser);
    markdown_it::plugins::extra::add(&mut parser);
    add(&mut parser);
    parser
  });

  fn render(source: &str) -> String {
    PARSER.parse(source).xrender()
  }

  #[test]
  fn renders_details_forms() {
    let titled = render("[details=Summary]\nbody\n[/details]");
    assert!(titled.contains("<details>"));
    assert!(titled.contains("<summary>Summary</summary>"));
    assert!(titled.contains("<p>body</p>"));

    let untitled = render("[details]\nbody\n[/details]");
    assert!(untitled.contains("<summary></summary>"));

    let open = render("[details open]\nbody\n[/details]");
    assert!(open.contains("<details open"));
  }

  #[test]
  fn renders_spoilers_without_details() {
    let inline = render("before [spoiler]hidden[/spoiler] after");
    assert!(inline.contains("<span class=\"spoiler\">hidden</span>"));

    let block = render("[spoiler]\nhidden\n[/spoiler]");
    assert!(block.contains("<div class=\"spoiler\">"));
    assert!(!block.contains("<details>"));
  }

  #[test]
  fn renders_quotes_and_inline_tags() {
    let quote = render("[quote=\"alice, post:1\"]hello[/quote]");
    assert!(quote.contains("<blockquote class=\"bbcode-quote\">"));
    assert!(quote.contains("href=\"/u/alice\""));
    assert!(quote.contains("href=\"/comment/1\""));

    let inline = render("[b]bold[/b] [i]italic[/i] [u]under[/u] [s]strike[/s]");
    assert!(inline.contains("<strong>bold</strong>"));
    assert!(inline.contains("<em>italic</em>"));
    assert!(inline.contains("<u>under</u>"));
    assert!(inline.contains("<s>strike</s>"));
  }

  #[test]
  fn renders_links_images_and_code() {
    let link = render("[url=https://example.org]Example[/url]");
    assert!(link.contains("href=\"https://example.org\""));
    assert!(link.contains(">Example</a>"));

    let image = render("[img]https://example.org/image.png[/img]");
    assert!(image.contains("src=\"https://example.org/image.png\""));

    let inline = render("use [code]x++[/code] now");
    assert!(inline.contains("<code>x++</code>"));

    let block = render("[code]\nx++\ny++\n[/code]");
    assert!(block.contains("<pre><code>"));
    assert!(block.contains("++"));
  }

  #[test]
  fn keeps_unmatched_and_fenced_content_literal() {
    let unmatched = render("[b]bold");
    assert!(unmatched.contains("[b]bold"));

    let fenced = render("```\n[quote]hello[/quote]\n```");
    assert!(fenced.contains("[quote]hello[/quote]"));
    assert!(!fenced.contains("bbcode-quote"));
  }

  #[test]
  fn markdown_links_take_precedence() {
    let link = render("[text](https://example.org)");
    assert!(link.contains("href=\"https://example.org\""));
    assert!(link.contains(">text</a>"));
  }

  #[test]
  fn rejects_script_urls() {
    let link = render("[url=javascript:alert(1)]x[/url]");
    assert!(!link.contains("href=\"javascript:"));

    let image = render("[img]javascript:alert(1)[/img]");
    assert!(!image.contains("src=\"javascript:"));
  }

  #[test]
  fn quote_metadata_forms() {
    let author = quote_metadata(Some("alice"));
    assert_eq!(author.author.as_deref(), Some("alice"));
    assert!(author.href.is_none());

    let topic = quote_metadata(Some("alice, topic:2"));
    assert_eq!(topic.href.as_deref(), Some("/post/2"));

    let post = quote_metadata(Some("alice, post:3"));
    assert_eq!(post.href.as_deref(), Some("/comment/3"));

    let both = quote_metadata(Some("alice, topic:2, post:3"));
    assert_eq!(both.href.as_deref(), Some("/post/2/3"));

    let username = quote_metadata(Some("Display, username:alice"));
    assert_eq!(username.author.as_deref(), Some("alice"));
  }

  #[test]
  fn renders_mid_line_blocks_and_nested_inline_tags() {
    let mid_line = render("text [details=Summary]body[/details] more");
    assert!(mid_line.contains("<details>"));
    assert!(mid_line.contains("<summary>Summary</summary>"));

    let nested = render("[b]bold [i]italic[/i][/b]");
    assert!(nested.contains("<strong>bold <em>italic</em></strong>"));
  }

  #[test]
  fn keeps_unsupported_tags_literal() {
    let unsupported = render("[foo]bar[/foo]");
    assert!(unsupported.contains("[foo]bar[/foo]"));
  }

  #[test]
  fn renders_nested_inline_content_in_links() {
    let link = render("[url][b]https://example.org[/b][/url]");
    assert!(link.contains("href=\"https://example.org\""));
    assert!(link.contains("<strong>https://example.org</strong>"));
  }

  #[test]
  fn escapes_summary_and_metadata() {
    let details = render("[details=<script>alert(1)</script>]body[/details]");
    assert!(!details.contains("<script>"));
    assert!(details.contains("&lt;script&gt;"));

    let quote = render("[quote=\"<script>alert(1)</script>\"]body[/quote]");
    assert!(!quote.contains("<script>"));
    assert!(quote.contains("&lt;script&gt;"));
  }
}
