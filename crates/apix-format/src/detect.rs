use crate::Kind;

const SNIFF_BYTES: usize = 8192;
const INVALID_UTF8_BINARY_PERCENT: usize = 30;
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

const BINARY_SUBTYPES: &[&str] = &[
    "pdf",
    "zip",
    "gzip",
    "x-gzip",
    "x-tar",
    "wasm",
    "x-protobuf",
    "protobuf",
    "x-7z-compressed",
    "vnd.ms-excel",
];
const BINARY_TYPES: &[&str] = &["image", "audio", "video", "font"];
const HTML_SNIFF_TAGS: &[&str] = &["html", "head", "body", "div", "span", "p", "ul", "table"];

enum Declared {
    Kind(Kind),
    Binary,
    Unknown,
}

pub fn detect(content_type: Option<&str>, body: &[u8]) -> Kind {
    match content_type.map_or(Declared::Unknown, classify_media_type) {
        Declared::Binary => Kind::Binary,
        Declared::Kind(_) if looks_binary(body) => Kind::Binary,
        Declared::Kind(kind) => kind,
        Declared::Unknown => sniff(body),
    }
}

fn classify_media_type(content_type: &str) -> Declared {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let Some((main_type, subtype)) = essence.split_once('/') else {
        return Declared::Unknown;
    };
    if subtype == "json" || subtype.ends_with("+json") {
        Declared::Kind(Kind::Json)
    } else if subtype == "html" || subtype == "xhtml+xml" {
        Declared::Kind(Kind::Html)
    } else if subtype == "xml" || subtype.ends_with("+xml") {
        Declared::Kind(Kind::Xml)
    } else if main_type == "text"
        || matches!(
            subtype,
            "javascript" | "x-javascript" | "ecmascript" | "css"
        )
    {
        Declared::Kind(Kind::Text)
    } else if BINARY_TYPES.contains(&main_type) || BINARY_SUBTYPES.contains(&subtype) {
        Declared::Binary
    } else {
        Declared::Unknown
    }
}

fn sniff(body: &[u8]) -> Kind {
    if looks_binary(body) {
        return Kind::Binary;
    }
    let content = trim_leading_whitespace(body.strip_prefix(UTF8_BOM).unwrap_or(body));
    match content.first() {
        Some(b'{' | b'[') => Kind::Json,
        Some(b'<') => sniff_markup(content),
        _ => Kind::Text,
    }
}

fn sniff_markup(content: &[u8]) -> Kind {
    let head = &content[..content.len().min(64)];
    let lowered = head.to_ascii_lowercase();
    if lowered.starts_with(b"<!doctype html") {
        return Kind::Html;
    }
    let tag_name: Vec<u8> = lowered
        .iter()
        .skip(1)
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .copied()
        .collect();
    if HTML_SNIFF_TAGS.iter().any(|tag| tag.as_bytes() == tag_name) {
        Kind::Html
    } else {
        Kind::Xml
    }
}

fn trim_leading_whitespace(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[start..]
}

fn looks_binary(body: &[u8]) -> bool {
    let sample = &body[..body.len().min(SNIFF_BYTES)];
    if sample.contains(&0) {
        return true;
    }
    let invalid_bytes: usize = sample
        .utf8_chunks()
        .map(|chunk| chunk.invalid().len())
        .sum();
    invalid_bytes * 100 > sample.len() * INVALID_UTF8_BINARY_PERCENT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(content_type: &str, body: &[u8]) -> Kind {
        detect(Some(content_type), body)
    }

    #[test]
    fn json_media_types() {
        for ct in [
            "application/json",
            "application/json; charset=utf-8",
            "APPLICATION/JSON",
            "application/problem+json",
            "application/vnd.api+json",
            "text/json",
        ] {
            assert_eq!(kind(ct, b"{}"), Kind::Json, "{ct}");
        }
    }

    #[test]
    fn xml_media_types() {
        for ct in [
            "application/xml",
            "text/xml; charset=utf-8",
            "application/atom+xml",
            "image/svg+xml",
        ] {
            assert_eq!(kind(ct, b"<a/>"), Kind::Xml, "{ct}");
        }
    }

    #[test]
    fn html_media_types() {
        assert_eq!(kind("text/html; charset=utf-8", b"<p>"), Kind::Html);
        assert_eq!(kind("application/xhtml+xml", b"<p>"), Kind::Html);
    }

    #[test]
    fn text_media_types() {
        for ct in [
            "text/plain",
            "text/csv",
            "application/javascript",
            "text/css",
            "application/x-javascript",
        ] {
            assert_eq!(kind(ct, b"hello"), Kind::Text, "{ct}");
        }
    }

    #[test]
    fn declared_binary_media_types() {
        for ct in [
            "image/png",
            "application/pdf",
            "audio/mpeg",
            "application/zip",
        ] {
            assert_eq!(kind(ct, b"plain ascii"), Kind::Binary, "{ct}");
        }
    }

    #[test]
    fn declared_text_but_nul_bytes_is_binary() {
        assert_eq!(kind("application/json", b"{\0}"), Kind::Binary);
        assert_eq!(kind("text/plain", b"a\0b"), Kind::Binary);
    }

    #[test]
    fn sniffs_when_content_type_missing_or_generic() {
        assert_eq!(detect(None, b"  {\"a\":1}"), Kind::Json);
        assert_eq!(detect(None, b"[1,2]"), Kind::Json);
        assert_eq!(
            detect(Some("application/octet-stream"), b"{\"a\":1}"),
            Kind::Json
        );
        assert_eq!(detect(None, b"<?xml version=\"1.0\"?><a/>"), Kind::Xml);
        assert_eq!(detect(None, b"<root><a/></root>"), Kind::Xml);
        assert_eq!(detect(None, b"<!DOCTYPE html><html></html>"), Kind::Html);
        assert_eq!(detect(None, b"\n<HTML><body>"), Kind::Html);
        assert_eq!(detect(None, b"just words"), Kind::Text);
        assert_eq!(detect(None, b""), Kind::Text);
        assert_eq!(detect(Some("not a media type"), b"x"), Kind::Text);
    }

    #[test]
    fn sniff_skips_bom() {
        assert_eq!(detect(None, b"\xEF\xBB\xBF{\"a\":1}"), Kind::Json);
    }

    #[test]
    fn sniffs_binary() {
        assert_eq!(
            detect(None, &[0x89, b'P', b'N', b'G', 0, 1, 2]),
            Kind::Binary
        );
        assert_eq!(
            detect(None, &[0xFF, 0xFE, 0xFD, 0xFC, 0xFB, 0xFA, 0xF9, 0xF8]),
            Kind::Binary
        );
    }

    #[test]
    fn mostly_valid_utf8_with_a_stray_byte_is_text() {
        let mut body = "hello world, this is fine ".repeat(10).into_bytes();
        body.push(0xFF);
        assert_eq!(detect(None, &body), Kind::Text);
    }
}
