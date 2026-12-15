use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::jwt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ApiKeyLocation {
    #[default]
    Header,
    Query,
}

/// JWT signing inputs. Boxed inside [`Auth::Jwt`] because a request is copied and kept in
/// history far more often than it is signed, so the enum stays small.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JwtAuth {
    /// HS256 is the only algorithm; kept verbatim so the editor shows what the user typed,
    /// and anything else sends no header instead of a wrong token.
    pub algorithm: String,
    pub secret: String,
    pub header_json: String,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Auth {
    #[default]
    None,
    Bearer {
        token: String,
    },
    Basic {
        username: String,
        password: String,
    },
    ApiKey {
        name: String,
        value: String,
        location: ApiKeyLocation,
    },
    Jwt(Box<JwtAuth>),
    Cookie {
        value: String,
    },
    /// Credentials for a `401` Digest challenge; the header is negotiated by the engine.
    Digest {
        username: String,
        password: String,
    },
}

impl Auth {
    pub fn header(&self) -> Option<(String, String)> {
        match self {
            Auth::None => None,
            Auth::Bearer { token } => Some(("Authorization".into(), format!("Bearer {token}"))),
            Auth::Basic { username, password } => Some((
                "Authorization".into(),
                format!(
                    "Basic {}",
                    base64(format!("{username}:{password}").as_bytes())
                ),
            )),
            Auth::ApiKey {
                name,
                value,
                location: ApiKeyLocation::Header,
            } if !name.is_empty() => Some((name.clone(), value.clone())),
            Auth::ApiKey { .. } => None,
            Auth::Jwt(spec) if spec.algorithm.trim().eq_ignore_ascii_case("HS256") => Some((
                "Authorization".into(),
                format!(
                    "Bearer {}",
                    jwt::hs256_token(&spec.header_json, &spec.payload_json, &spec.secret)
                ),
            )),
            Auth::Jwt(_) => None,
            Auth::Cookie { value } if !value.is_empty() => Some(("Cookie".into(), value.clone())),
            Auth::Cookie { .. } => None,
            Auth::Digest { .. } => None,
        }
    }

    pub fn query_param(&self) -> Option<(String, String)> {
        match self {
            Auth::ApiKey {
                name,
                value,
                location: ApiKeyLocation::Query,
            } if !name.is_empty() => Some((name.clone(), value.clone())),
            _ => None,
        }
    }

    /// The `Authorization` header answering a `401` Digest challenge. `None` when this is not
    /// Digest auth, the challenge is malformed, or it asks for an algorithm or qop we cannot
    /// compute honestly.
    pub fn digest_authorization(&self, challenge: &str, method: &str, uri: &str) -> Option<String> {
        let Auth::Digest { username, password } = self else {
            return None;
        };
        digest_header(username, password, challenge, method, uri, &client_nonce())
    }
}

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let packed = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        for index in 0..4 {
            if index <= chunk.len() {
                let sextet = (packed >> (18 - 6 * index)) & 0x3f;
                out.push(BASE64_ALPHABET[sextet as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
enum DigestHash {
    Md5,
    Sha256,
}

fn digest_hash(name: &str) -> Option<(DigestHash, bool)> {
    match name.to_ascii_lowercase().as_str() {
        "" | "md5" => Some((DigestHash::Md5, false)),
        "md5-sess" => Some((DigestHash::Md5, true)),
        "sha-256" => Some((DigestHash::Sha256, false)),
        "sha-256-sess" => Some((DigestHash::Sha256, true)),
        _ => None,
    }
}

fn digest_hex(hash: DigestHash, data: &str) -> String {
    let bytes = match hash {
        DigestHash::Md5 => md5(data.as_bytes()).to_vec(),
        DigestHash::Sha256 => jwt::sha256(data.as_bytes()).to_vec(),
    };
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn digest_header(
    username: &str,
    password: &str,
    challenge: &str,
    method: &str,
    uri: &str,
    cnonce: &str,
) -> Option<String> {
    let trimmed = challenge.trim_start();
    if !trimmed
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("digest"))
    {
        return None;
    }
    let params = challenge_params(trimmed.get(6..)?);
    let realm = params.get("realm")?;
    let nonce = params.get("nonce")?;
    let (hash, session) = digest_hash(params.get("algorithm").map_or("", String::as_str))?;
    let qop = match params.get("qop") {
        Some(offered) => {
            let has_auth = offered
                .split(',')
                .map(str::trim)
                .any(|token| token.eq_ignore_ascii_case("auth"));
            if !has_auth {
                return None;
            }
            Some("auth")
        }
        None => None,
    };

    let mut ha1 = digest_hex(hash, &format!("{username}:{realm}:{password}"));
    if session {
        ha1 = digest_hex(hash, &format!("{ha1}:{nonce}:{cnonce}"));
    }
    let ha2 = digest_hex(hash, &format!("{method}:{uri}"));
    let (response, qop_fields) = match qop {
        Some(qop) => {
            let response = digest_hex(
                hash,
                &format!("{ha1}:{nonce}:00000001:{cnonce}:{qop}:{ha2}"),
            );
            (
                response,
                format!(", qop={qop}, nc=00000001, cnonce=\"{}\"", quoted(cnonce)),
            )
        }
        None => (
            digest_hex(hash, &format!("{ha1}:{nonce}:{ha2}")),
            String::new(),
        ),
    };

    let mut header = format!(
        "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{response}\"",
        quoted(username),
        quoted(realm),
        quoted(nonce),
        quoted(uri)
    );
    if let Some(algorithm) = params.get("algorithm") {
        header.push_str(&format!(", algorithm={algorithm}"));
    }
    if let Some(opaque) = params.get("opaque") {
        header.push_str(&format!(", opaque=\"{}\"", quoted(opaque)));
    }
    header.push_str(&qop_fields);
    Some(header)
}

fn quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn client_nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or_default();
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(nanos);
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{:016x}", hasher.finish())
}

/// Comma-separated `key=value` pairs where a value may be a quoted string containing commas.
fn challenge_params(raw: &str) -> BTreeMap<String, String> {
    let bytes = raw.as_bytes();
    let mut params = BTreeMap::new();
    let mut at = 0;
    while at < bytes.len() {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b',') {
            at += 1;
        }
        let key_start = at;
        while at < bytes.len() && bytes[at] != b'=' && bytes[at] != b',' {
            at += 1;
        }
        let key = raw[key_start..at].trim().to_ascii_lowercase();
        if at >= bytes.len() || bytes[at] != b'=' {
            break;
        }
        at += 1;
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let value = if at < bytes.len() && bytes[at] == b'"' {
            let content_start = at + 1;
            let mut end = raw.len();
            let mut escaped = false;
            for (offset, character) in raw[content_start..].char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                match character {
                    '\\' => escaped = true,
                    '"' => {
                        end = content_start + offset;
                        break;
                    }
                    _ => {}
                }
            }
            at = (end + 1).min(bytes.len());
            raw[content_start..end]
                .replace("\\\"", "\"")
                .replace("\\\\", "\\")
        } else {
            let start = at;
            while at < bytes.len() && bytes[at] != b',' {
                at += 1;
            }
            raw[start..at].trim().to_string()
        };
        if !key.is_empty() {
            params.insert(key, value);
        }
    }
    params
}

const MD5_SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

fn md5(data: &[u8]) -> [u8; 16] {
    let mut state = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let bit_length = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_length.to_le_bytes());

    for block in padded.chunks_exact(64) {
        let mut words = [0u32; 16];
        for (word, chunk) in words.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        let [mut a, mut b, mut c, mut d] = state;
        for index in 0..64 {
            let (mixed, word) = match index / 16 {
                0 => ((b & c) | (!b & d), index),
                1 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                2 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let rotated = a
                .wrapping_add(mixed)
                .wrapping_add(MD5_K[index])
                .wrapping_add(words[word])
                .rotate_left(MD5_SHIFTS[index]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    for (chunk, word) in digest.chunks_exact_mut(4).zip(state) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        let vectors = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ];
        for (input, expected) in vectors {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn basic_auth_encodes_user_and_password() {
        let auth = Auth::Basic {
            username: "Aladdin".into(),
            password: "open sesame".into(),
        };
        assert_eq!(
            auth.header().unwrap().1,
            "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
    }

    #[test]
    fn api_key_goes_to_exactly_one_place() {
        let header = Auth::ApiKey {
            name: "X-Key".into(),
            value: "v".into(),
            location: ApiKeyLocation::Header,
        };
        assert_eq!(header.header(), Some(("X-Key".into(), "v".into())));
        assert_eq!(header.query_param(), None);
        let query = Auth::ApiKey {
            name: "X-Key".into(),
            value: "v".into(),
            location: ApiKeyLocation::Query,
        };
        assert_eq!(query.header(), None);
        assert_eq!(query.query_param(), Some(("X-Key".into(), "v".into())));
    }

    #[test]
    fn nameless_api_key_sends_nothing() {
        let auth = Auth::ApiKey {
            name: String::new(),
            value: "v".into(),
            location: ApiKeyLocation::Header,
        };
        assert_eq!(auth.header(), None);
    }

    #[test]
    fn jwt_header_is_a_bearer_token_signed_with_hs256() {
        let auth = Auth::Jwt(Box::new(JwtAuth {
            algorithm: "HS256".into(),
            secret: "your-256-bit-secret".into(),
            header_json: r#"{"alg":"HS256","typ":"JWT"}"#.into(),
            payload_json: r#"{"sub":"1234567890","name":"John Doe","iat":1516239022}"#.into(),
        }));
        assert_eq!(
            auth.header(),
            Some((
                "Authorization".into(),
                "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.\
                 eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.\
                 SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
                    .into()
            ))
        );
    }

    #[test]
    fn unsupported_jwt_algorithm_sends_nothing() {
        let auth = Auth::Jwt(Box::new(JwtAuth {
            algorithm: "RS256".into(),
            secret: "s".into(),
            header_json: "{}".into(),
            payload_json: "{}".into(),
        }));
        assert_eq!(auth.header(), None);
    }

    #[test]
    fn cookie_auth_sends_the_raw_cookie() {
        let auth = Auth::Cookie {
            value: "session=abc; theme=dark".into(),
        };
        assert_eq!(
            auth.header(),
            Some(("Cookie".into(), "session=abc; theme=dark".into()))
        );
        assert_eq!(
            Auth::Cookie {
                value: String::new()
            }
            .header(),
            None
        );
    }

    #[test]
    fn digest_auth_sends_no_preemptive_header() {
        let auth = Auth::Digest {
            username: "u".into(),
            password: "p".into(),
        };
        assert_eq!(auth.header(), None);
        assert_eq!(
            Auth::None.digest_authorization("Digest realm=\"r\"", "GET", "/"),
            None
        );
    }

    #[test]
    fn md5_matches_rfc1321_vectors() {
        let vectors = [
            ("", "d41d8cd98f00b204e9800998ecf8427e"),
            ("abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (
                "abcdefghijklmnopqrstuvwxyz",
                "c3fcd3d76192e4007dfb496cca67e13b",
            ),
        ];
        for (input, expected) in vectors {
            assert_eq!(hex(&md5(input.as_bytes())), expected, "{input:?}");
        }
    }

    #[test]
    fn challenge_params_keep_quoted_commas_and_unescape() {
        let params =
            challenge_params(r#"realm="a, b", nonce="n\"1", qop=auth, opaque="o", stale=FALSE"#);
        assert_eq!(params["realm"], "a, b");
        assert_eq!(params["nonce"], "n\"1");
        assert_eq!(params["qop"], "auth");
        assert_eq!(params["stale"], "FALSE");
    }

    #[test]
    fn digest_response_matches_the_rfc2617_example() {
        let challenge = r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#;
        let header = digest_header(
            "Mufasa",
            "Circle Of Life",
            challenge,
            "GET",
            "/dir/index.html",
            "0a4f113b",
        )
        .unwrap();
        assert!(header.contains(r#"username="Mufasa""#), "{header}");
        assert!(header.contains(r#"realm="testrealm@host.com""#), "{header}");
        assert!(header.contains(r#"uri="/dir/index.html""#), "{header}");
        assert!(
            header.contains(r#"response="6629fae49393a05397450978507c4ef1""#),
            "{header}"
        );
        assert!(header.contains("qop=auth, nc=00000001"), "{header}");
        assert!(header.contains(r#"cnonce="0a4f113b""#), "{header}");
        assert!(
            header.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#),
            "{header}"
        );
    }

    #[test]
    fn digest_rejects_unsupported_algorithms_and_missing_nonce() {
        assert_eq!(
            digest_header(
                "u",
                "p",
                r#"Digest realm="r", nonce="n", algorithm=SHA-512"#,
                "GET",
                "/",
                "c"
            ),
            None
        );
        assert_eq!(
            digest_header(
                "u",
                "p",
                r#"Digest realm="r", qop="auth-int""#,
                "GET",
                "/",
                "c"
            ),
            None
        );
        assert_eq!(
            digest_header("u", "p", r#"Digest realm="r""#, "GET", "/", "c"),
            None
        );
    }

    #[test]
    fn digest_ignores_non_digest_challenges() {
        assert_eq!(
            digest_header("u", "p", r#"Basic realm="r""#, "GET", "/", "c"),
            None
        );
    }

    #[test]
    fn digest_without_qop_uses_the_legacy_response() {
        let header =
            digest_header("u", "p", r#"Digest realm="r", nonce="n""#, "GET", "/", "c").unwrap();
        assert!(!header.contains("qop="), "{header}");
        assert!(header.contains("response="), "{header}");
    }

    #[test]
    fn base64_pads_every_remainder_and_handles_binary_bytes() {
        assert_eq!(base64(&[0, 1, 2]), "AAEC");
        assert_eq!(base64(&[0xff]), "/w==");
        assert_eq!(base64(&[0xff, 0xff]), "//8=");
        assert_eq!(base64(&[0xff, 0xff, 0xff]), "////");
        for len in 0..=8 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37) as u8).collect();
            let encoded = base64(&bytes);
            assert_eq!(encoded.len() % 4, 0, "output is always a multiple of four");
        }
    }

    #[test]
    fn bearer_sends_the_token_even_when_empty() {
        assert_eq!(
            Auth::Bearer {
                token: String::new()
            }
            .header(),
            Some(("Authorization".into(), "Bearer ".into()))
        );
    }

    #[test]
    fn basic_auth_encodes_utf8_credentials_byte_for_byte() {
        let auth = Auth::Basic {
            username: "üser".into(),
            password: "pä ss".into(),
        };
        let (name, value) = auth.header().unwrap();
        assert_eq!(name, "Authorization");
        let expected = format!("Basic {}", base64("üser:pä ss".as_bytes()));
        assert_eq!(value, expected);
    }

    #[test]
    fn digest_authorization_uses_the_request_method_and_uri() {
        let auth = Auth::Digest {
            username: "u".into(),
            password: "p".into(),
        };
        let header = auth
            .digest_authorization(
                r#"Digest realm="r", nonce="n", qop="auth""#,
                "POST",
                "/api/items?page=2",
            )
            .unwrap();
        assert!(header.starts_with("Digest "), "{header}");
        assert!(header.contains(r#"uri="/api/items?page=2""#), "{header}");
        assert!(header.contains("qop=auth"), "{header}");
        assert!(
            auth.digest_authorization(r#"Basic realm="r""#, "GET", "/")
                .is_none()
        );
    }
}
