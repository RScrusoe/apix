use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ApiKeyLocation {
    #[default]
    Header,
    Query,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
