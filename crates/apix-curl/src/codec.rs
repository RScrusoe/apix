pub const URLENCODED: &str = "application/x-www-form-urlencoded";

/// Braces stay literal so `{{variables}}` survive a round trip through form bodies.
pub fn percent_encode(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'{' | b'}' => {
                encoded.push(byte as char)
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

pub fn percent_decode(raw: &str) -> String {
    let plus_as_space: Vec<u8> = raw
        .bytes()
        .map(|byte| if byte == b'+' { b' ' } else { byte })
        .collect();
    decode_escapes(&plus_as_space)
}

fn decode_escapes(input: &[u8]) -> String {
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let hex = |offset: usize| {
            input
                .get(index + offset)
                .and_then(|byte| (*byte as char).to_digit(16))
        };
        if let (b'%', Some(high), Some(low)) = (input[index], hex(1), hex(2)) {
            decoded.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        decoded.push(input[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for ch in input.trim().trim_end_matches('=').chars() {
        let sextet = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | sextet;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            decoded.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(decoded)
}

/// POSIX single-quote escaping: `'` becomes `'\''`.
pub fn shell_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

/// Bare when every character is shell-safe, quoted otherwise.
pub fn shell_word(raw: &str) -> String {
    let safe = !raw.is_empty()
        && raw
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_@%+=:,./-".contains(ch));
    if safe {
        raw.to_string()
    } else {
        shell_quote(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_round_trip_keeps_braces_and_unicode() {
        let raw = "a b&c=d/é{{var}}+";
        let encoded = percent_encode(raw);
        assert_eq!(encoded, "a%20b%26c%3Dd%2F%C3%A9{{var}}%2B");
        assert_eq!(percent_decode(&encoded), raw);
    }

    #[test]
    fn percent_decode_handles_plus_and_broken_escapes() {
        assert_eq!(percent_decode("a+b%20c"), "a b c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
    }

    #[test]
    fn base64_decodes_rfc_vectors_and_rejects_garbage() {
        assert_eq!(base64_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(base64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(base64_decode("Zg==").unwrap(), b"f");
        assert!(base64_decode("not base64!").is_none());
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn shell_word_quotes_only_when_needed() {
        assert_eq!(shell_word("POST"), "POST");
        assert_eq!(shell_word("a b"), "'a b'");
        assert_eq!(shell_word(""), "''");
    }
}
