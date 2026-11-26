//! Minimal HTML tree + the Brenton chapter extractor. Emulates the subset of
//! BeautifulSoup(html.parser) that `import_brenton_septuagint.py:parse_chapter`
//! relies on: void elements, end-tag popping, entity decoding, and
//! `get_text()` that skips script/style/template text and comments.

use crate::error::{ContentError, Result};

#[derive(Debug, Clone)]
pub enum Node {
    Text(String),
    Element(Element),
}

#[derive(Debug, Clone)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const RAW_TEXT: &[&str] = &["script", "style", "template"];

impl Element {
    fn new(name: String, attrs: Vec<(String, String)>) -> Self {
        Self {
            name,
            attrs,
            children: Vec::new(),
        }
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.attr("class")
            .is_some_and(|c| c.split_ascii_whitespace().any(|t| t == class))
    }
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let decoded = after.find(';').filter(|end| *end <= 10).and_then(|end| {
            let body = &after[..end];
            let ch = if let Some(num) = body.strip_prefix('#') {
                let code = match num.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => num.parse::<u32>().ok(),
                };
                code.and_then(char::from_u32)
            } else {
                match body {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    "mdash" => Some('\u{2014}'),
                    "ndash" => Some('\u{2013}'),
                    "hellip" => Some('\u{2026}'),
                    "lsquo" => Some('\u{2018}'),
                    "rsquo" => Some('\u{2019}'),
                    "ldquo" => Some('\u{201c}'),
                    "rdquo" => Some('\u{201d}'),
                    _ => None,
                }
            };
            ch.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == ':' || c == '_'
}

fn push_closed(stack: &mut [Element], el: Element) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(Node::Element(el));
    }
}

fn close_top(stack: &mut Vec<Element>) {
    if stack.len() > 1 {
        if let Some(el) = stack.pop() {
            push_closed(stack, el);
        }
    }
}

fn push_text(stack: &mut [Element], text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(top) = stack.last_mut() {
        top.children.push(Node::Text(text));
    }
}

/// Parse an HTML document into a synthetic root element named `[document]`.
pub fn parse(html: &str) -> Element {
    let mut stack = vec![Element::new("[document]".to_string(), Vec::new())];
    let bytes = html.as_bytes();
    let len = html.len();
    let mut i = 0;
    let mut text_start = 0;

    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            push_text(&mut stack, decode_entities(&html[text_start..i]));
            let end = html[i + 4..].find("-->").map_or(len, |p| i + 4 + p + 3);
            i = end;
            text_start = i;
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            push_text(&mut stack, decode_entities(&html[text_start..i]));
            let end = rest.find('>').map_or(len, |p| i + p + 1);
            i = end;
            text_start = i;
        } else if rest.starts_with("</") && rest[2..].starts_with(|c: char| c.is_ascii_alphabetic())
        {
            push_text(&mut stack, decode_entities(&html[text_start..i]));
            let name_end = html[i + 2..]
                .find(|c: char| !is_name_char(c))
                .map_or(len, |p| i + 2 + p);
            let name = html[i + 2..name_end].to_ascii_lowercase();
            let end = html[name_end..].find('>').map_or(len, |p| name_end + p + 1);
            if let Some(idx) = stack.iter().rposition(|e| e.name == name) {
                if idx > 0 {
                    while stack.len() > idx {
                        close_top(&mut stack);
                    }
                }
            }
            i = end;
            text_start = i;
        } else if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            push_text(&mut stack, decode_entities(&html[text_start..i]));
            let (el, self_closing, end) = parse_start_tag(html, i);
            let name = el.name.clone();
            i = end;
            text_start = i;
            if RAW_TEXT.contains(&name.as_str()) && !self_closing {
                let close = format!("</{name}");
                let lower = html[i..].to_ascii_lowercase();
                let content_end = lower.find(&close).map_or(len, |p| i + p);
                let mut el = el;
                el.children
                    .push(Node::Text(html[i..content_end].to_string()));
                push_closed(&mut stack, el);
                i = html[content_end..]
                    .find('>')
                    .map_or(len, |p| content_end + p + 1);
                text_start = i;
            } else if self_closing || VOID.contains(&name.as_str()) {
                push_closed(&mut stack, el);
            } else {
                stack.push(el);
            }
        } else {
            // Literal '<' that does not start markup: leave it in the text run.
            i += 1;
        }
    }
    push_text(&mut stack, decode_entities(&html[text_start..len]));
    while stack.len() > 1 {
        close_top(&mut stack);
    }
    stack
        .pop()
        .unwrap_or_else(|| Element::new("[document]".to_string(), Vec::new()))
}

/// Parse `<name attr="v" ...>` starting at `start` (which points at '<').
/// Returns the element, whether it was self-closed, and the index after '>'.
fn parse_start_tag(html: &str, start: usize) -> (Element, bool, usize) {
    let bytes = html.as_bytes();
    let len = html.len();
    let mut j = start + 1;
    while j < len && is_name_char(bytes[j] as char) {
        j += 1;
    }
    let name = html[start + 1..j].to_ascii_lowercase();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_closing = false;
    loop {
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= len {
            break;
        }
        if bytes[j] == b'>' {
            j += 1;
            break;
        }
        if bytes[j] == b'/' {
            if j + 1 < len && bytes[j + 1] == b'>' {
                self_closing = true;
                j += 2;
                break;
            }
            j += 1;
            continue;
        }
        let key_start = j;
        while j < len
            && !bytes[j].is_ascii_whitespace()
            && bytes[j] != b'='
            && bytes[j] != b'>'
            && bytes[j] != b'/'
        {
            j += 1;
        }
        let key = html[key_start..j].to_ascii_lowercase();
        let mut k = j;
        while k < len && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        let mut value = String::new();
        if k < len && bytes[k] == b'=' {
            k += 1;
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < len && (bytes[k] == b'"' || bytes[k] == b'\'') {
                let quote = bytes[k];
                let vstart = k + 1;
                let mut vend = vstart;
                while vend < len && bytes[vend] != quote {
                    vend += 1;
                }
                value = decode_entities(&html[vstart..vend]);
                k = (vend + 1).min(len);
            } else {
                let vstart = k;
                while k < len && !bytes[k].is_ascii_whitespace() && bytes[k] != b'>' {
                    k += 1;
                }
                value = decode_entities(&html[vstart..k]);
            }
            j = k;
        }
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }
    (Element::new(name, attrs), self_closing, j)
}

fn strip_notemarks(el: &mut Element) {
    el.children.retain(|n| match n {
        Node::Element(c) => !(c.name == "a" && c.has_class("notemark")),
        Node::Text(_) => true,
    });
    for child in &mut el.children {
        if let Node::Element(c) = child {
            strip_notemarks(c);
        }
    }
}

/// Replace each `span.verse` body with a NUL-delimited sentinel carrying its number.
fn mark_verses(el: &mut Element) {
    for child in &mut el.children {
        if let Node::Element(c) = child {
            if c.name == "span" && c.has_class("verse") {
                let vnum: String = c.attr("id").unwrap_or("").chars().skip(1).collect();
                c.children = vec![Node::Text(format!("\0{vnum}\0"))];
            } else {
                mark_verses(c);
            }
        }
    }
}

fn find_main_mut(el: &mut Element) -> Option<&mut Element> {
    if el.name == "div" && el.has_class("main") {
        return Some(el);
    }
    for child in &mut el.children {
        if let Node::Element(c) = child {
            if let Some(found) = find_main_mut(c) {
                return Some(found);
            }
        }
    }
    None
}

/// BeautifulSoup `get_text()`: text nodes in document order, skipping script/style/template.
fn get_text(el: &Element, out: &mut String) {
    for node in &el.children {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Element(c) => {
                if !RAW_TEXT.contains(&c.name.as_str()) {
                    get_text(c, out);
                }
            }
        }
    }
}

/// `{verse_number: text}` for one eBible Brenton chapter, in first-seen order.
pub fn parse_chapter(html: &str) -> Result<Vec<(u32, String)>> {
    let mut doc = parse(html);
    let Some(main) = find_main_mut(&mut doc) else {
        return Ok(Vec::new());
    };
    strip_notemarks(main);
    mark_verses(main);
    let mut text = String::new();
    get_text(main, &mut text);

    let parts: Vec<&str> = text.split('\0').collect();
    let mut verses: Vec<(u32, String)> = Vec::new();
    let mut i = 1;
    while i + 1 < parts.len() {
        let number = parts[i]
            .parse::<u32>()
            .map_err(|_| ContentError::InvalidNumber {
                context: "brenton verse marker".to_string(),
                value: parts[i].to_string(),
            })?;
        let collapsed = crate::re!(r"\s+").replace_all(parts[i + 1], " ");
        let value = collapsed.trim().to_string();
        if !value.is_empty() {
            match verses.iter_mut().find(|(n, _)| *n == number) {
                Some(slot) => slot.1 = value,
                None => verses.push((number, value)),
            }
        }
        i += 2;
    }
    Ok(verses)
}
