//! Bible links: `metanoia://bible/<book>/<chapter>[/<verse>]` and
//! `https://metanoia.bytecats.codes/bible/<book>/<chapter>[/<verse>]`.
//! The book is returned as written (percent-decoded); the runtime resolves it to a work id.

/// A parsed Bible link, before the book name is resolved against the corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRef {
    pub book: String,
    pub chapter: u16,
    pub verse: Option<u16>,
}

const PREFIXES: [&str; 3] = [
    "metanoia://bible/",
    "https://metanoia.bytecats.codes/bible/",
    "http://metanoia.bytecats.codes/bible/",
];

/// Parses a Bible link. `None` for any other URI, a missing book, or a chapter/verse
/// that is not a positive number. A trailing slash, query or fragment is ignored.
pub fn parse_link(uri: &str) -> Option<LinkRef> {
    let uri = uri.trim();
    let rest = PREFIXES.iter().find_map(|p| {
        uri.get(..p.len())
            .filter(|head| head.eq_ignore_ascii_case(p))
            .map(|_| &uri[p.len()..])
    })?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let (book, chapter, verse) = match parts.as_slice() {
        [b, c] => (*b, *c, None),
        [b, c, v] => (*b, *c, Some(*v)),
        _ => return None,
    };
    let book = percent_decode(book)?;
    if book.trim().is_empty() {
        return None;
    }
    Some(LinkRef {
        book: book.trim().to_string(),
        chapter: positive(chapter)?,
        verse: match verse {
            Some(v) => Some(positive(v)?),
            None => None,
        },
    })
}

fn positive(s: &str) -> Option<u16> {
    s.parse::<u16>().ok().filter(|n| *n > 0)
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = s.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}
