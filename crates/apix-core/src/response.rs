use std::time::Duration;

/// Phase durations of one exchange. Connection phases are `None` when a pooled connection was
/// reused (or, for `tls`, on plain http) — never a fake zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timing {
    pub dns: Option<Duration>,
    pub connect: Option<Duration>,
    pub tls: Option<Duration>,
    /// Request written → response head received.
    pub ttfb: Duration,
    /// Response head → last body byte.
    pub download: Duration,
    pub total: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub headers: u64,
    /// Body bytes as received, before content decoding.
    pub body_wire: u64,
    /// Body bytes after gzip/br/deflate/zstd decoding.
    pub body_decoded: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub http_version: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// True when the body hit the client's size cap and was cut.
    pub body_truncated: bool,
    pub timing: Timing,
    pub size: Size,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn content_type(&self) -> Option<&str> {
        self.header("content-type")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_lookup_is_case_insensitive() {
        let response = Response {
            headers: vec![("Content-Type".into(), "application/json".into())],
            ..Response::default()
        };
        assert_eq!(response.content_type(), Some("application/json"));
        assert_eq!(response.header("x-missing"), None);
    }
}
