//! Port of the portable parts of qwentts.cpp `src/utf8.h`.
//!
//! The Windows-only helpers (UTF-16 argv, `_wfopen`, ANSI recode) do not apply
//! to this crate. What remains is the lenient codepoint decoder used by the
//! byte-level pre-tokenizer and the BOM strip from `utf8_normalize`.

/// Byte at `i`, or 0 past the end (mirrors reading the C string terminator).
pub fn byte_at(s: &[u8], i: usize) -> u32 {
    s.get(i).map_or(0, |&b| u32::from(b))
}

/// Decodes the codepoint starting at `s[i]` and returns `(codepoint, advance)`.
///
/// Same lenient rules as the C++ `utf8_codepoint`: continuation bytes are read
/// as-is, and an invalid lead byte advances by one and yields the raw byte.
pub fn codepoint(s: &[u8], i: usize) -> (u32, usize) {
    let c = byte_at(s, i);
    if c < 0x80 {
        return (c, 1);
    }
    if c & 0xE0 == 0xC0 {
        return (((c & 0x1F) << 6) | (byte_at(s, i + 1) & 0x3F), 2);
    }
    if c & 0xF0 == 0xE0 {
        let cp =
            ((c & 0x0F) << 12) | ((byte_at(s, i + 1) & 0x3F) << 6) | (byte_at(s, i + 2) & 0x3F);
        return (cp, 3);
    }
    if c & 0xF8 == 0xF0 {
        let cp = ((c & 0x07) << 18)
            | ((byte_at(s, i + 1) & 0x3F) << 12)
            | ((byte_at(s, i + 2) & 0x3F) << 6)
            | (byte_at(s, i + 3) & 0x3F);
        return (cp, 4);
    }
    (c, 1)
}

/// Strips a leading UTF-8 byte order mark, if present.
pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_each_width() {
        assert_eq!(codepoint("A".as_bytes(), 0), (0x41, 1));
        assert_eq!(codepoint("é".as_bytes(), 0), (0xE9, 2));
        assert_eq!(codepoint("€".as_bytes(), 0), (0x20AC, 3));
        assert_eq!(codepoint("😀".as_bytes(), 0), (0x1F600, 4));
    }

    #[test]
    fn past_end_reads_zero() {
        assert_eq!(byte_at(b"ab", 5), 0);
        assert_eq!(codepoint(&[0xC3], 0), (0xC0, 2));
    }

    #[test]
    fn strips_only_leading_bom() {
        assert_eq!(strip_bom("\u{FEFF}hi"), "hi");
        assert_eq!(strip_bom("hi\u{FEFF}"), "hi\u{FEFF}");
    }
}
