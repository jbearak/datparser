//! Text that is not UTF-8, read as Windows-1252 (see ADR 0004 of
//! dta-parser, where this code comes from).

/// For bytes that are not all UTF-8 but hold UTF-8 characters past
/// ASCII, the line (from 1) of the first such character: read as
/// Windows-1252, each shows as two or more others. Lines end at LF, or
/// at CR in bytes with no LF. `None` for UTF-8, or for bytes with no
/// such character, as Windows-1252 text almost always is.
pub(crate) fn utf8_in_other_bytes(bytes: &[u8]) -> Option<usize> {
    if std::str::from_utf8(bytes).is_ok() {
        return None;
    }
    let mut at = 0;
    for chunk in bytes.utf8_chunks() {
        if let Some(i) = chunk.valid().bytes().position(|b| !b.is_ascii()) {
            let before = &bytes[..at + i];
            let end = if bytes.contains(&b'\n') { b'\n' } else { b'\r' };
            return Some(1 + before.iter().filter(|&&b| b == end).count());
        }
        at += chunk.valid().len() + chunk.invalid().len();
    }
    None
}

/// `bytes` decoded as Windows-1252.
#[cfg(test)]
pub(crate) fn windows_1252(bytes: &[u8]) -> String {
    let mut s = String::new();
    push_windows_1252(bytes, &mut s);
    s
}

/// The bytes of `bytes` decoded as Windows-1252, in UTF-8; `usize::MAX`
/// if more, as on a 32-bit system they can be, so that asking for that
/// much memory fails.
pub(crate) fn windows_1252_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .map(|&b| match b {
            0x00..=0x7f => 1,
            0x80..=0x9f => WINDOWS_1252[(b - 0x80) as usize].len_utf8(),
            _ => 2,
        })
        .fold(0usize, usize::saturating_add)
}

/// `bytes` decoded as Windows-1252, pushed onto `s`.
pub(crate) fn push_windows_1252(bytes: &[u8], s: &mut String) {
    // ASCII is valid UTF-8.
    if let Some(ascii) = bytes.is_ascii().then(|| std::str::from_utf8(bytes).ok()).flatten() {
        s.push_str(ascii);
        return;
    }
    s.extend(bytes.iter().map(|&b| match b {
        0x80..=0x9f => WINDOWS_1252[(b - 0x80) as usize],
        _ => b as char,
    }));
}

/// `text` encoded as Windows-1252, the inverse of [`windows_1252`], or
/// `None` if it has a character Windows-1252 has not.
pub(crate) fn to_windows_1252(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|c| match WINDOWS_1252.iter().position(|&w| w == c) {
            Some(i) => Some(0x80 + i as u8),
            None => match u32::from(c) {
                b @ (0..=0x7f | 0xa0..=0xff) => Some(b as u8),
                _ => None,
            },
        })
        .collect()
}

/// Windows-1252 bytes 0x80 to 0x9f. The five bytes the code page leaves
/// undefined map to the C1 control of the same number, as Latin-1 does.
const WINDOWS_1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_windows_1252() {
        assert_eq!(windows_1252(&[b'a', 0xe9, 0x80]), "aé€");
        assert_eq!(windows_1252(b"plain"), "plain");
        // Its length, without decoding, is the decoded text's.
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(windows_1252_len(&all), windows_1252(&all).len());
    }

    #[test]
    fn encodes_windows_1252() {
        // Every byte round-trips, the five undefined ones included.
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(to_windows_1252(&windows_1252(&all)), Some(all));
        // U+0080 is not the euro sign's byte, and CJK has no byte.
        assert_eq!(to_windows_1252("\u{80}"), None);
        assert_eq!(to_windows_1252("\u{4e2d}"), None);
        assert_eq!(to_windows_1252("é€"), Some(vec![0xe9, 0x80]));
    }
}
