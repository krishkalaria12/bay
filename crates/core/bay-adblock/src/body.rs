//! Text decoding/encoding for `$replace` and HTML filtering.

use encoding_rs::Encoding;

pub const MAX_BODY: usize = 10 * 1024 * 1024;

pub fn charset(content_type: &str, mime: &str, body: &[u8]) -> Option<&'static Encoding> {
    let encoding = if let Some((encoding, _)) = Encoding::for_bom(body) {
        encoding
    } else if let Some(label) = charset_label(content_type.as_bytes()) {
        Encoding::for_label(label.as_bytes())?
    } else if matches!(
        mime,
        "text/html" | "application/xhtml+xml" | "text/css" | "application/xml"
    ) {
        charset_label(&body[..body.len().min(64 * 1024)])
            .and_then(|label| Encoding::for_label(label.as_bytes()))
            .unwrap_or(encoding_rs::UTF_8)
    } else {
        encoding_rs::UTF_8
    };
    (encoding.output_encoding() == encoding).then_some(encoding)
}

fn charset_label(bytes: &[u8]) -> Option<String> {
    const NEEDLE: &[u8] = b"charset";
    let at = bytes
        .windows(NEEDLE.len())
        .position(|w| w.eq_ignore_ascii_case(NEEDLE))?;
    let rest = bytes[at + NEEDLE.len()..].trim_ascii_start();
    let rest = rest.strip_prefix(b"=")?.trim_ascii_start();
    let rest = rest
        .strip_prefix(b"\"")
        .or_else(|| rest.strip_prefix(b"'"))
        .unwrap_or(rest);
    let label: Vec<u8> = rest
        .iter()
        .copied()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
        .collect();
    (!label.is_empty()).then(|| String::from_utf8_lossy(&label).to_ascii_lowercase())
}

pub fn encode(text: &str, encoding: &'static Encoding) -> Vec<u8> {
    encoding.encode(text).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_charset_from_the_mark_the_header_then_markup() {
        assert_eq!(
            charset("text/html; charset=windows-1252", "text/html", b""),
            Some(encoding_rs::WINDOWS_1252)
        );
        assert_eq!(
            charset(
                "text/html; charset=windows-1252",
                "text/html",
                b"\xef\xbb\xbf"
            ),
            Some(encoding_rs::UTF_8)
        );
        assert_eq!(
            charset("text/html", "text/html", b"<meta charset='iso-8859-2'>"),
            Some(encoding_rs::ISO_8859_2)
        );
        assert_eq!(
            charset("text/plain", "text/plain", b"charset=iso-8859-2"),
            Some(encoding_rs::UTF_8)
        );
        assert_eq!(
            charset("text/html", "text/html", b""),
            Some(encoding_rs::UTF_8)
        );
    }

    #[test]
    fn leaves_what_it_could_not_write_back() {
        assert_eq!(
            charset("text/html; charset=made-up", "text/html", b""),
            None
        );
        assert_eq!(charset("text/html", "text/html", b"\xff\xfea\0"), None);
        assert_eq!(
            charset("text/html; charset=utf-16le", "text/html", b""),
            None
        );
    }
}
