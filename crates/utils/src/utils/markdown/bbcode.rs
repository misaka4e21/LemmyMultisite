use markdown_it::MarkdownIt;
use regex::Regex;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;
use url::Url;

pub const SUPPORTED_TAGS: &[&str] = &[
  "b", "i", "u", "s", "url", "email", "img", "code", "quote", "details", "spoiler",
];

const BLOCK_TAGS: &[&str] = &["code", "quote", "details", "spoiler"];

static CLOSING_TAG: LazyLock<Regex> = LazyLock::new(|| match Regex::new(r"^\[/([-\w]+)\]") {
  Ok(regex) => regex,
  Err(_) => panic!("invalid BBCode closing tag regex"),
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTag {
  pub tag: String,
  pub closing: bool,
  pub attrs: BTreeMap<String, String>,
  pub length: usize,
}

impl ParsedTag {
  pub fn default_value(&self) -> Option<&str> {
    self.attrs.get("_default").map(String::as_str)
  }

  pub fn has_attr(&self, name: &str) -> bool {
    self.attrs.contains_key(name)
  }
}

pub fn is_supported_tag(tag: &str) -> bool {
  SUPPORTED_TAGS.contains(&tag)
}

pub fn is_block_tag(tag: &str) -> bool {
  BLOCK_TAGS.contains(&tag)
}

pub fn add(md: &mut MarkdownIt) {
  bbcode_render::add(md);
}

pub fn normalize_bbcode(src: &str) -> Cow<'_, str> {
  if !src.contains('[') {
    return Cow::Borrowed(src);
  }

  let lines = split_lines(src);
  let normalized = normalize_block(src, &lines, 0, lines.len(), 0);
  if normalized == src {
    Cow::Borrowed(src)
  } else {
    Cow::Owned(normalized)
  }
}

pub fn parse_tag(src: &str, start: usize, max: usize, multiline: bool) -> Option<ParsedTag> {
  let text = src.get(start..max)?;
  let bytes = text.as_bytes();
  if bytes.first() != Some(&b'[') {
    return None;
  }

  if let Some(captures) = CLOSING_TAG.captures(text) {
    let full = captures.get(0)?;
    let tag = captures.get(1)?.as_str().to_ascii_lowercase();
    if multiline && !trailing_space_only(text, full.end()) {
      return None;
    }
    return Some(ParsedTag {
      tag,
      closing: true,
      attrs: BTreeMap::new(),
      length: full.end(),
    });
  }

  let mut pos = 1usize;
  let name_start = pos;
  while let Some(&byte) = bytes.get(pos) {
    if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
      pos = pos.checked_add(1)?;
    } else {
      break;
    }
  }
  if pos == name_start {
    return None;
  }

  let tag = text.get(name_start..pos)?.to_ascii_lowercase();
  let mut attrs = BTreeMap::new();

  if bytes.get(pos) == Some(&b'=') {
    pos = pos.checked_add(1)?;
    let allow_spaces = tag == "quote";
    let (value, next) = parse_value(text, pos, allow_spaces)?;
    attrs.insert("_default".to_string(), value);
    pos = next;
  }

  loop {
    while matches!(bytes.get(pos), Some(b' ' | b'\t')) {
      pos = pos.checked_add(1)?;
    }

    match bytes.get(pos) {
      None => return None,
      Some(b']') => {
        pos = pos.checked_add(1)?;
        break;
      }
      _ => {}
    }

    let key_start = pos;
    while let Some(&byte) = bytes.get(pos) {
      if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
        pos = pos.checked_add(1)?;
      } else {
        break;
      }
    }
    if pos == key_start {
      return None;
    }

    let key = text.get(key_start..pos)?.to_ascii_lowercase();
    let value = if bytes.get(pos) == Some(&b'=') {
      pos = pos.checked_add(1)?;
      let (value, next) = parse_value(text, pos, false)?;
      pos = next;
      value
    } else {
      String::new()
    };
    attrs.insert(key, value);
  }

  if multiline && !trailing_space_only(text, pos) {
    return None;
  }

  Some(ParsedTag {
    tag,
    closing: false,
    attrs,
    length: pos,
  })
}

pub fn find_inline_close(
  src: &str,
  tag: &str,
  content_start: usize,
  max: usize,
) -> Option<(usize, usize)> {
  let bytes = src.as_bytes();
  let mut possible_tag = false;

  for index in (content_start..max).rev() {
    let Some(&byte) = bytes.get(index) else {
      continue;
    };

    if !possible_tag {
      if byte == b']' {
        possible_tag = true;
        continue;
      }
      if !byte.is_ascii_whitespace() {
        break;
      }
      continue;
    }

    if byte == b'['
      && let Some(parsed) = parse_tag(src, index, max, false)
      && parsed.closing
      && parsed.tag == tag
    {
      return Some((index, parsed.length));
    }
    if byte == b'[' {
      possible_tag = false;
    }
  }

  None
}

pub fn find_inline_tag_close(
  src: &str,
  tag: &str,
  content_start: usize,
  max: usize,
) -> Option<(usize, usize)> {
  let bytes = src.as_bytes();
  let mut index = content_start;
  let mut nesting = 0usize;

  while index < max {
    let Some(&byte) = bytes.get(index) else {
      break;
    };

    if byte == b'`' {
      let run = count_run(bytes, index, b'`');
      if let Some(close) = find_code_close(bytes, index.saturating_add(run), run) {
        index = close.saturating_add(run);
      } else {
        index = index.saturating_add(1);
      }
      continue;
    }

    if byte == b'['
      && let Some(parsed) = parse_tag(src, index, max, false)
    {
      if parsed.tag == tag {
        if parsed.closing {
          if nesting == 0 {
            return Some((index, parsed.length));
          }
          nesting = nesting.saturating_sub(1);
        } else {
          nesting = nesting.saturating_add(1);
        }
      }
      index = index.saturating_add(parsed.length);
      continue;
    }

    index = index.saturating_add(1);
  }

  None
}

fn parse_value(text: &str, start: usize, allow_spaces: bool) -> Option<(String, usize)> {
  let bytes = text.as_bytes();
  let first = *bytes.get(start)?;

  if let Some(closing) = quote_closing(first) {
    let mut pos = start.checked_add(1)?;
    while let Some(&byte) = bytes.get(pos) {
      if byte == closing {
        let value = text.get(start.checked_add(1)?..pos)?.trim().to_string();
        return Some((value, pos.checked_add(1)?));
      }
      pos = pos.checked_add(1)?;
    }
    return None;
  }

  let mut pos = start;
  while let Some(&byte) = bytes.get(pos) {
    if byte == b']' || (!allow_spaces && (byte == b' ' || byte == b'\t')) {
      break;
    }
    pos = pos.checked_add(1)?;
  }

  let value = text.get(start..pos)?.trim().to_string();
  Some((value, pos))
}

fn quote_closing(byte: u8) -> Option<u8> {
  match byte {
    b'"' => Some(b'"'),
    b'\'' => Some(b'\''),
    _ => None,
  }
}

fn trailing_space_only(text: &str, start: usize) -> bool {
  let Some(rest) = text.get(start..) else {
    return true;
  };

  for character in rest.chars() {
    if character == '\n' {
      return true;
    }
    if !character.is_whitespace() {
      return false;
    }
  }

  true
}

#[derive(Debug, Clone, Copy)]
struct Line<'a> {
  start: usize,
  next: usize,
  text: &'a str,
}

fn split_lines(src: &str) -> Vec<Line<'_>> {
  let mut lines = Vec::new();
  let mut start = 0usize;

  while start < src.len() {
    let Some(rest) = src.get(start..) else {
      break;
    };
    let (text_end, next) = match rest.find('\n') {
      Some(offset) => {
        let text_end = start.checked_add(offset).unwrap_or(src.len());
        (text_end, text_end.saturating_add(1))
      }
      None => (src.len(), src.len()),
    };
    let raw = src.get(start..text_end).unwrap_or_default();
    let text = raw.strip_suffix('\r').unwrap_or(raw);
    lines.push(Line { start, next, text });
    start = next;
  }

  lines
}

fn normalize_block(
  src: &str,
  lines: &[Line<'_>],
  start: usize,
  end: usize,
  depth: usize,
) -> String {
  if depth > 16 {
    let slice_start = lines.get(start).map_or(0, |line| line.start);
    let slice_end = lines
      .get(end.saturating_sub(1))
      .map_or(src.len(), |line| line.next);
    return src
      .get(slice_start..slice_end)
      .unwrap_or_default()
      .to_string();
  }

  let mut output = String::with_capacity(src.len());
  let mut index = start;

  while index < end {
    let Some(line) = lines.get(index) else {
      break;
    };

    if is_fence_start(line.text) {
      let fence_end = find_fence_end(lines, index, end);
      let slice_end = lines
        .get(fence_end)
        .map_or(line.next, |closing| closing.next);
      output.push_str(src.get(line.start..slice_end).unwrap_or_default());
      index = fence_end.saturating_add(1);
      continue;
    }

    if is_indented_code(line.text) {
      let mut code_end = index.saturating_add(1);
      while let Some(next_line) = lines.get(code_end) {
        if !is_indented_code(next_line.text) && !next_line.text.trim().is_empty() {
          break;
        }
        code_end = code_end.saturating_add(1);
      }
      let slice_end = lines
        .get(code_end.saturating_sub(1))
        .map_or(line.next, |last| last.next);
      output.push_str(src.get(line.start..slice_end).unwrap_or_default());
      index = code_end;
      continue;
    }

    let trimmed = line.text.trim_start();
    if let Some(parsed) = parse_tag(trimmed, 0, trimmed.len(), false)
      && !parsed.closing
      && is_block_tag(&parsed.tag)
      && let Some((rendered, next_index)) =
        normalize_block_tag(src, lines, index, end, depth, &parsed)
    {
      output.push_str(&rendered);
      index = next_index;
      continue;
    }

    let line_with_ending = src.get(line.start..line.next).unwrap_or_default();
    output.push_str(&normalize_inline(line_with_ending, depth));
    index = index.saturating_add(1);
  }

  output
}

fn normalize_block_tag(
  src: &str,
  lines: &[Line<'_>],
  line_index: usize,
  end: usize,
  depth: usize,
  parsed: &ParsedTag,
) -> Option<(String, usize)> {
  let line = lines.get(line_index)?;
  let trimmed = line.text.trim_start();
  let indent = line.text.len().checked_sub(trimmed.len())?;
  let open_start = line.start.checked_add(indent)?;

  let inline_close = find_inline_close(trimmed, &parsed.tag, parsed.length, trimmed.len());
  let (content, close_source, close_line) = if let Some((close_start, close_length)) = inline_close
  {
    let content_start = parsed.length;
    let content = trimmed.get(content_start..close_start)?;
    let close_end = close_start.checked_add(close_length)?;
    let close_source = trimmed.get(close_start..close_end)?;
    (content.to_string(), close_source.to_string(), line_index)
  } else {
    let close_line = find_block_close(lines, line_index.saturating_add(1), end, &parsed.tag)?;
    let closing_line = lines.get(close_line)?;
    let closing_trimmed = closing_line.text.trim_start();
    let closing_parsed = parse_tag(closing_trimmed, 0, closing_trimmed.len(), false)?;
    if !closing_parsed.closing {
      return None;
    }
    let close_source = closing_trimmed.get(..closing_parsed.length)?.to_string();
    let content_start = line.next;
    let content_end = closing_line.start;
    let content = src.get(content_start..content_end)?;
    (content.to_string(), close_source, close_line)
  };

  let open_end = if close_line == line_index {
    open_start.checked_add(parsed.length)?
  } else {
    line.next
  };
  let open_source = src.get(open_start..open_end)?;
  let next_index = close_line.saturating_add(1);

  match parsed.tag.as_str() {
    "code" => Some((render_code_block(&content), next_index)),
    "quote" if parsed.attrs.is_empty() => {
      let normalized = normalize_fragment(&content, depth);
      Some((render_blockquote(&normalized), next_index))
    }
    "details" => {
      let normalized = normalize_fragment(&content, depth);
      if let Some(title) = details_title(parsed)
        && details_content_is_convertible(&content)
      {
        let rendered = format!(
          "::: spoiler {title}\n{}\n:::\n",
          normalized.trim_end_matches('\n')
        );
        return Some((rendered, next_index));
      }
      Some((
        format!("{open_source}{normalized}{close_source}"),
        next_index,
      ))
    }
    "spoiler" => {
      let normalized = normalize_fragment(&content, depth);
      Some((
        format!("{open_source}{normalized}{close_source}"),
        next_index,
      ))
    }
    _ => None,
  }
}

fn normalize_fragment(content: &str, depth: usize) -> String {
  let lines = split_lines(content);
  let normalized = normalize_block(content, &lines, 0, lines.len(), depth.saturating_add(1));
  if normalized.is_empty() {
    normalize_inline(content, depth.saturating_add(1))
  } else {
    normalized
  }
}

fn normalize_inline(src: &str, depth: usize) -> String {
  if depth > 16 {
    return src.to_string();
  }

  let mut output = String::with_capacity(src.len());
  let bytes = src.as_bytes();
  let mut index = 0usize;

  while index < src.len() {
    let Some(&byte) = bytes.get(index) else {
      break;
    };

    if byte == b'`' {
      let run = count_run(bytes, index, b'`');
      let close = find_code_close(bytes, index.saturating_add(run), run);
      match close {
        Some(close_start) => {
          let end = close_start.saturating_add(run);
          output.push_str(src.get(index..end).unwrap_or_default());
          index = end;
        }
        None => {
          output.push('`');
          index = index.saturating_add(1);
        }
      }
      continue;
    }

    if byte != b'[' {
      let next = find_next_special(bytes, index.saturating_add(1));
      output.push_str(src.get(index..next).unwrap_or_default());
      index = next;
      continue;
    }

    let Some(parsed) = parse_tag(src, index, src.len(), false) else {
      output.push('[');
      index = index.saturating_add(1);
      continue;
    };

    if parsed.closing || !is_supported_tag(&parsed.tag) {
      output.push('[');
      index = index.saturating_add(1);
      continue;
    }

    let content_start = index.checked_add(parsed.length).unwrap_or(src.len());
    let Some((close_start, close_length)) =
      find_inline_tag_close(src, &parsed.tag, content_start, src.len())
    else {
      output.push('[');
      index = index.saturating_add(1);
      continue;
    };

    let Some(content) = src.get(content_start..close_start) else {
      output.push('[');
      index = index.saturating_add(1);
      continue;
    };
    let close_end = close_start.saturating_add(close_length);
    let open_source = src.get(index..content_start).unwrap_or_default();
    let close_source = src.get(close_start..close_end).unwrap_or_default();
    let normalized_inner = normalize_inline(content, depth.saturating_add(1));

    let rendered = match parsed.tag.as_str() {
      "b" | "i" | "s" => convert_emphasis(&parsed, &normalized_inner)
        .unwrap_or_else(|| format!("{open_source}{normalized_inner}{close_source}")),
      "u" => format!("{open_source}{normalized_inner}{close_source}"),
      "code" => render_inline_code(content)
        .unwrap_or_else(|| format!("{open_source}{normalized_inner}{close_source}")),
      "url" => convert_url(&parsed, content, &normalized_inner)
        .unwrap_or_else(|| format!("{open_source}{normalized_inner}{close_source}")),
      "email" => convert_email(&parsed, content, &normalized_inner)
        .unwrap_or_else(|| format!("{open_source}{normalized_inner}{close_source}")),
      "img" => convert_image(content)
        .unwrap_or_else(|| format!("{open_source}{normalized_inner}{close_source}")),
      "quote" | "details" | "spoiler" => {
        format!("{open_source}{normalized_inner}{close_source}")
      }
      _ => format!("{open_source}{normalized_inner}{close_source}"),
    };

    output.push_str(&rendered);
    index = close_end;
  }

  output
}

fn find_next_special(bytes: &[u8], start: usize) -> usize {
  let mut index = start;
  while let Some(&byte) = bytes.get(index) {
    if byte == b'[' || byte == b'`' {
      break;
    }
    index = index.saturating_add(1);
  }
  index
}

fn count_run(bytes: &[u8], start: usize, marker: u8) -> usize {
  let mut count = 0usize;
  let mut index = start;
  while bytes.get(index) == Some(&marker) {
    count = count.saturating_add(1);
    index = index.saturating_add(1);
  }
  count
}

fn find_code_close(bytes: &[u8], start: usize, marker_len: usize) -> Option<usize> {
  let mut index = start;
  while let Some(&byte) = bytes.get(index) {
    if byte == b'`' {
      let run = count_run(bytes, index, b'`');
      if run == marker_len {
        return Some(index);
      }
      index = index.saturating_add(run);
    } else {
      index = index.saturating_add(1);
    }
  }
  None
}

fn convert_emphasis(parsed: &ParsedTag, content: &str) -> Option<String> {
  if !parsed.attrs.is_empty() || content.is_empty() || content.trim() != content {
    return None;
  }
  if content.contains('\n') || content.contains('\\') {
    return None;
  }

  let (delimiter, marker) = match parsed.tag.as_str() {
    "b" => ("**", '*'),
    "i" => ("*", '*'),
    "s" => ("~~", '~'),
    _ => return None,
  };

  if content.contains(marker) {
    return None;
  }
  if content.contains(&format!("[{}]", parsed.tag))
    || content.contains(&format!("[/{}]", parsed.tag))
  {
    return None;
  }

  Some(format!("{delimiter}{content}{delimiter}"))
}

fn convert_url(parsed: &ParsedTag, content: &str, normalized: &str) -> Option<String> {
  let href = parsed.default_value().unwrap_or(content).trim();
  if !is_allowed_url(href, true) || href.contains(['<', '>', '\n']) {
    return None;
  }

  let label = if parsed.default_value().is_some() {
    normalized
  } else {
    href
  };
  if label.is_empty() || label.contains(['[', ']', '\n']) {
    return None;
  }

  Some(format!("[{label}](<{href}>)"))
}

fn convert_email(parsed: &ParsedTag, content: &str, normalized: &str) -> Option<String> {
  let email = parsed.default_value().unwrap_or(content).trim();
  if email.is_empty() || email.contains(char::is_whitespace) || !email.contains('@') {
    return None;
  }

  let label = if parsed.default_value().is_some() {
    normalized
  } else {
    email
  };
  if label.is_empty() || label.contains(['[', ']', '\n']) {
    return None;
  }

  Some(format!("[{label}](mailto:{email})"))
}

fn convert_image(content: &str) -> Option<String> {
  let src = content.trim();
  if !is_allowed_url(src, false) {
    return None;
  }
  Some(format!("![](<{src}>)"))
}

fn render_inline_code(content: &str) -> Option<String> {
  if content.is_empty() || content.contains('\n') {
    return None;
  }

  let marker_len = max_run(content.as_bytes(), b'`').saturating_add(1);
  let delimiter = "`".repeat(marker_len);
  if content.starts_with(' ') || content.ends_with(' ') {
    Some(format!("{delimiter} {content} {delimiter}"))
  } else {
    Some(format!("{delimiter}{content}{delimiter}"))
  }
}

fn render_code_block(content: &str) -> String {
  let marker_len = max_line_run(content, b'`').saturating_add(1).max(3);
  let delimiter = "`".repeat(marker_len);
  let body = content.trim_end_matches('\n');
  if body.is_empty() {
    format!("{delimiter}\n{delimiter}\n")
  } else {
    format!("{delimiter}\n{body}\n{delimiter}\n")
  }
}

fn max_run(bytes: &[u8], marker: u8) -> usize {
  let mut max = 0usize;
  let mut current = 0usize;
  for &byte in bytes {
    if byte == marker {
      current = current.saturating_add(1);
      max = max.max(current);
    } else {
      current = 0;
    }
  }
  max
}

fn max_line_run(content: &str, marker: u8) -> usize {
  content
    .lines()
    .map(|line| count_run(line.trim_start().as_bytes(), 0, marker))
    .max()
    .unwrap_or(0)
}

fn details_title(parsed: &ParsedTag) -> Option<&str> {
  if parsed.attrs.len() != 1 || parsed.has_attr("open") {
    return None;
  }
  let title = parsed.default_value()?.trim();
  if title.is_empty() || title.chars().any(is_markdown_control) {
    return None;
  }
  Some(title)
}

fn details_content_is_convertible(content: &str) -> bool {
  if content.trim().is_empty() {
    return false;
  }
  !content
    .lines()
    .any(|line| line.trim_start().starts_with(":::"))
}

fn is_markdown_control(character: char) -> bool {
  matches!(character, '*' | '_' | '`' | '~' | '[' | ']' | '\\')
}

fn render_blockquote(content: &str) -> String {
  let body = content.trim_end_matches('\n');
  let mut output = String::new();
  for line in body.split('\n') {
    if line.is_empty() {
      output.push_str(">\n");
    } else {
      output.push_str("> ");
      output.push_str(line);
      output.push('\n');
    }
  }
  if output.is_empty() {
    output.push_str(">\n");
  }
  output
}

pub(crate) fn is_allowed_url(value: &str, allow_contact: bool) -> bool {
  let value = value.trim();
  if value.is_empty()
    || value.contains(['\n', '\r', '<', '>'])
    || value.chars().any(char::is_whitespace)
    || value.starts_with("//")
  {
    return false;
  }

  if value.starts_with('/') || value.starts_with("./") || value.starts_with("../") {
    return true;
  }

  if !value.contains(':') {
    return true;
  }

  match Url::parse(value) {
    Ok(url) => match url.scheme() {
      "http" | "https" => true,
      "mailto" | "tel" => allow_contact,
      _ => false,
    },
    Err(_) => false,
  }
}

fn is_fence_start(line: &str) -> bool {
  let trimmed = line.trim_start();
  if line.len().saturating_sub(trimmed.len()) >= 4 {
    return false;
  }
  let marker = match trimmed.chars().next() {
    Some('`') => '`',
    Some('~') => '~',
    _ => return false,
  };
  trimmed
    .chars()
    .take_while(|&character| character == marker)
    .count()
    >= 3
}

fn find_fence_end(lines: &[Line<'_>], start: usize, end: usize) -> usize {
  let Some(open) = lines.get(start) else {
    return start;
  };
  let trimmed = open.text.trim_start();
  let marker = trimmed.chars().next().unwrap_or('`');
  let open_len = trimmed
    .chars()
    .take_while(|&character| character == marker)
    .count();

  for index in start.saturating_add(1)..end {
    let Some(line) = lines.get(index) else {
      break;
    };
    let candidate = line.text.trim_start();
    let candidate_len = candidate
      .chars()
      .take_while(|&character| character == marker)
      .count();
    if candidate_len >= open_len
      && candidate
        .chars()
        .skip(candidate_len)
        .all(|character| character == ' ' || character == '\t')
    {
      return index;
    }
  }

  end.saturating_sub(1)
}

fn is_indented_code(line: &str) -> bool {
  line.starts_with("    ") || line.starts_with('\t')
}

fn find_block_close(lines: &[Line<'_>], start: usize, end: usize, tag: &str) -> Option<usize> {
  let mut nesting = 0usize;

  for index in start..end {
    let Some(line) = lines.get(index) else {
      break;
    };
    let trimmed = line.text.trim_start();
    if !trimmed.starts_with('[') {
      continue;
    }
    let Some(parsed) = parse_tag(trimmed, 0, trimmed.len(), true) else {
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

#[path = "bbcode_render.rs"]
mod bbcode_render;

#[cfg(test)]
mod tests {
  use super::*;
  use pretty_assertions::assert_eq;

  #[test]
  fn parses_tag_forms() {
    let Some(quoted) = parse_tag("[quote=\"alice, post:1\"]hello[/quote]", 0, 31, false) else {
      panic!("quoted tag should parse");
    };
    assert_eq!(quoted.tag, "quote");
    assert_eq!(quoted.default_value(), Some("alice, post:1"));

    let Some(unquoted) = parse_tag("[details=Summary]body[/details]", 0, 27, false) else {
      panic!("unquoted tag should parse");
    };
    assert_eq!(unquoted.tag, "details");
    assert_eq!(unquoted.default_value(), Some("Summary"));

    let Some(case) = parse_tag("[B]bold[/B]", 0, 11, false) else {
      panic!("case-insensitive tag should parse");
    };
    assert_eq!(case.tag, "b");

    let Some(open) = parse_tag("[details open]", 0, 14, true) else {
      panic!("boolean attribute should parse");
    };
    assert!(open.has_attr("open"));
  }

  #[test]
  fn rejects_malformed_tags() {
    assert!(parse_tag("[b", 0, 2, false).is_none());
    assert!(parse_tag("[=value]", 0, 8, false).is_none());
    assert!(parse_tag("[details] trailing", 0, 18, true).is_none());
  }

  #[test]
  fn normalizes_simple_inline_tags() {
    assert_eq!(normalize_bbcode("[b]bold[/b]"), "**bold**");
    assert_eq!(normalize_bbcode("[i]italic[/i]"), "*italic*");
    assert_eq!(normalize_bbcode("[s]strike[/s]"), "~~strike~~");
  }

  #[test]
  fn leaves_code_regions_alone() {
    let source = "```\n[b]bold[/b]\n```\n\n`[i]x[/i]`\n\n    [s]indented[/s]";
    assert_eq!(normalize_bbcode(source), source);
  }

  #[test]
  fn registry_matches_supported_tags() {
    for tag in SUPPORTED_TAGS {
      assert!(is_supported_tag(tag));
    }
    assert!(!is_supported_tag("foo"));
    assert!(is_block_tag("details"));
    assert!(!is_block_tag("b"));
  }

  #[test]
  fn normalizes_links_images_and_code() {
    assert_eq!(
      normalize_bbcode("[url=https://example.org]Example[/url]"),
      "[Example](<https://example.org>)"
    );
    assert_eq!(
      normalize_bbcode("[img]https://example.org/image.png[/img]"),
      "![](<https://example.org/image.png>)"
    );
    assert_eq!(
      normalize_bbcode("use [code]let x = 1;[/code] now"),
      "use `let x = 1;` now"
    );
  }

  #[test]
  fn finds_inline_code_close() {
    let source = "use [code]x[/code] now";
    let Some(parsed) = parse_tag(source, 4, source.len(), false) else {
      panic!("opening tag should parse");
    };
    assert_eq!(parsed.length, 6);
    let start = 4usize.saturating_add(parsed.length);
    assert!(find_inline_tag_close(source, "code", start, source.len()).is_some());
  }

  #[test]
  fn preserves_existing_markdown_links_and_images() {
    assert_eq!(
      normalize_bbcode("[text](https://example.org)"),
      "[text](https://example.org)"
    );
    assert_eq!(
      normalize_bbcode("![alt](https://example.org/image.png)"),
      "![alt](https://example.org/image.png)"
    );
    assert_eq!(
      normalize_bbcode("[b](https://example.org)"),
      "[b](https://example.org)"
    );
  }

  #[test]
  fn converts_blocks() {
    assert_eq!(normalize_bbcode("[quote]\nhello\n[/quote]\n"), "> hello\n");
    assert_eq!(
      normalize_bbcode("[details=Summary]\nbody\n[/details]\n"),
      "::: spoiler Summary\nbody\n:::\n"
    );
  }

  #[test]
  fn keeps_spoilers_and_underlines() {
    assert_eq!(normalize_bbcode("[u]under[/u]"), "[u]under[/u]");
    assert_eq!(
      normalize_bbcode("[spoiler]hidden[/spoiler]"),
      "[spoiler]hidden[/spoiler]"
    );
  }

  #[test]
  fn keeps_inexact_emphasis_spans() {
    assert_eq!(normalize_bbcode("[b] bold[/b]"), "[b] bold[/b]");
    assert_eq!(normalize_bbcode("[b]a*b[/b]"), "[b]a*b[/b]");

    let nested = normalize_bbcode("[b]a[b]b[/b]c[/b]");
    assert!(nested.contains("[b]"));
    assert!(nested.contains("**b**"));

    let empty = normalize_bbcode("[b][/b]");
    assert_eq!(empty, "[b][/b]");
  }

  #[test]
  fn preserves_original_span_when_fallback() {
    let source = "[quote=\"alice, post:1\"]  hello  [/quote]";
    assert_eq!(normalize_bbcode(source), source);
  }

  #[test]
  fn converts_nested_quotes_and_multiline_quotes() {
    let nested = normalize_bbcode("[quote]\na\n[quote]\nb\n[/quote]\n[/quote]\n");
    assert!(nested.contains("> a"));
    assert!(nested.contains("> > b"));

    let multiline = normalize_bbcode("[quote]\na\n\nb\n[/quote]\n");
    assert!(multiline.contains("> a"));
    assert!(multiline.contains(">\n"));
    assert!(multiline.contains("> b"));

    let attributed = normalize_bbcode("[quote=\"alice\"]hello[/quote]");
    assert!(attributed.starts_with("[quote="));
  }

  #[test]
  fn handles_details_boundaries() {
    assert_eq!(
      normalize_bbcode("[details]body[/details]"),
      "[details]body[/details]"
    );
    assert_eq!(
      normalize_bbcode("[details open]body[/details]"),
      "[details open]body[/details]"
    );
    assert_eq!(
      normalize_bbcode("[details=*bad*]body[/details]"),
      "[details=*bad*]body[/details]"
    );
    assert_eq!(
      normalize_bbcode("[details=Summary]\n:::\nbody\n[/details]"),
      "[details=Summary]\n:::\nbody\n[/details]"
    );

    let nested =
      normalize_bbcode("[details=Outer]\n[details=Inner]\nbody\n[/details]\n[/details]\n");
    assert!(nested.contains("::: spoiler Outer"));
    assert!(nested.contains("::: spoiler Inner"));
  }

  #[test]
  fn normalizes_nested_children_in_fallback_spans() {
    assert_eq!(
      normalize_bbcode("[spoiler][img]https://example.org/a.png[/img][/spoiler]"),
      "[spoiler]![](<https://example.org/a.png>)[/spoiler]"
    );
    assert_eq!(normalize_bbcode("[u][b]x[/b][/u]"), "[u]**x**[/u]");
  }

  #[test]
  fn enforces_url_policy() {
    assert!(is_allowed_url("/path", true));
    assert!(is_allowed_url("https://example.org", true));
    assert!(is_allowed_url("mailto:user@example.org", true));
    assert!(is_allowed_url("tel:+123", true));
    assert!(!is_allowed_url("javascript:alert(1)", true));
    assert!(!is_allowed_url("data:text/html,x", true));
    assert!(!is_allowed_url("//example.org", true));
    assert!(!is_allowed_url("not a url", true));
    assert_eq!(
      normalize_bbcode("[url]not a url[/url]"),
      "[url]not a url[/url]"
    );
    assert_eq!(
      normalize_bbcode("[img]javascript:alert(1)[/img]"),
      "[img]javascript:alert(1)[/img]"
    );
  }

  #[test]
  fn chooses_longer_code_delimiters() {
    let inline = normalize_bbcode("use [code]a`b[/code] now");
    assert!(inline.contains("``a`b``"));

    let block = normalize_bbcode("[code]\n```\nx\n```\n[/code]\n");
    assert!(block.starts_with("````\n"));
  }

  #[test]
  fn mixes_convertible_and_fallback_tags() {
    assert_eq!(
      normalize_bbcode("[b]bold[/b] [u]under[/u] [spoiler]hidden[/spoiler]"),
      "**bold** [u]under[/u] [spoiler]hidden[/spoiler]"
    );
  }

  #[test]
  fn renders_mixed_fixture() {
    let source = "# Title\n\n[b]bold[/b]\n\n[quote]\nquoted\n[/quote]\n\n[details=Summary]\nbody\n[/details]\n\n[spoiler]\nsecret\n[/spoiler]\n\n[code]\nlet x = 1;\n[/code]\n\n[img]/pictrs/image/a.png[/img]";
    let stored = normalize_bbcode(source);

    assert!(stored.contains("**bold**"));
    assert!(stored.contains("> quoted"));
    assert!(stored.contains("::: spoiler Summary"));
    assert!(stored.contains("[spoiler]\nsecret\n[/spoiler]"));
    assert!(stored.contains("```\nlet x = 1;\n```"));
    assert!(stored.contains("![](</pictrs/image/a.png>)"));

    let html = crate::utils::markdown::markdown_to_html(&stored);
    assert!(html.contains("<strong>bold</strong>"));
    assert!(html.contains("<blockquote"));
    assert!(html.contains("<details>"));
    assert!(html.contains("<div class=\"spoiler\">"));
    assert!(html.contains("<pre"));
    assert!(html.contains("let x = 1;"));
    assert!(html.contains("<img"));
  }

  #[test]
  fn historical_content_renders_without_rewrite() {
    let historical = "[b]bold[/b]";
    let html = crate::utils::markdown::markdown_to_html(historical);

    assert!(html.contains("<strong>bold</strong>"));
    assert_eq!(historical, "[b]bold[/b]");
    assert_eq!(normalize_bbcode(historical), "**bold**");
  }
}
