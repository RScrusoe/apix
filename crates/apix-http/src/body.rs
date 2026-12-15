use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::task::{Context, Poll};

use apix_core::{Body, KeyValue, Part, PartValue};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use tokio::io::{AsyncRead, ReadBuf};

use crate::SendError;

const FILE_CHUNK_BYTES: usize = 64 * 1024;

enum Segment {
    Bytes(Bytes),
    File(tokio::fs::File),
}

/// Request payload made of in-memory pieces and open files, streamed without loading files
/// into memory. Files are opened up front so a missing file fails before any network I/O.
pub(crate) struct SegmentBody {
    segments: VecDeque<Segment>,
    reading: Option<tokio::fs::File>,
    remaining: u64,
}

impl SegmentBody {
    fn new(segments: VecDeque<Segment>, total: u64) -> Self {
        Self {
            segments,
            reading: None,
            remaining: total,
        }
    }
}

impl http_body::Body for SegmentBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        loop {
            if let Some(file) = self.reading.as_mut() {
                let mut chunk = vec![0u8; FILE_CHUNK_BYTES];
                let mut buffer = ReadBuf::new(&mut chunk);
                match Pin::new(file).poll_read(cx, &mut buffer) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(Err(error)) => return Poll::Ready(Some(Err(error))),
                    Poll::Ready(Ok(())) if buffer.filled().is_empty() => self.reading = None,
                    Poll::Ready(Ok(())) => {
                        let filled = buffer.filled().len();
                        chunk.truncate(filled);
                        self.remaining = self.remaining.saturating_sub(filled as u64);
                        return Poll::Ready(Some(Ok(Frame::data(Bytes::from(chunk)))));
                    }
                }
                continue;
            }
            match self.segments.pop_front() {
                None => return Poll::Ready(None),
                Some(Segment::File(file)) => self.reading = Some(file),
                Some(Segment::Bytes(bytes)) => {
                    self.remaining = self.remaining.saturating_sub(bytes.len() as u64);
                    return Poll::Ready(Some(Ok(Frame::data(bytes))));
                }
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.remaining == 0 && self.segments.is_empty() && self.reading.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.remaining)
    }
}

/// Response body collector that keeps its buffer close to the bytes actually received:
/// it reserves from the advertised length (never past the cap) and gives memory back when
/// the body was cut at the cap.
pub(crate) struct WireBody {
    bytes: Vec<u8>,
    cap: u64,
    truncated: bool,
}

impl WireBody {
    pub(crate) fn new(cap: u64, expected: Option<u64>) -> Self {
        let reserve = expected.unwrap_or(0).min(cap);
        Self {
            bytes: Vec::with_capacity(usize::try_from(reserve).unwrap_or(usize::MAX)),
            cap,
            truncated: false,
        }
    }

    /// False once the cap was hit; `append_capped` then cut the chunk to fit.
    pub(crate) fn push(&mut self, chunk: &Bytes) -> bool {
        let complete = crate::exchange::append_capped(&mut self.bytes, chunk, self.cap);
        self.truncated |= !complete;
        complete
    }

    pub(crate) fn finish(mut self) -> (Vec<u8>, bool) {
        if self.truncated {
            self.bytes.shrink_to_fit();
        }
        (self.bytes, self.truncated)
    }
}

pub(crate) struct PreparedBody {
    pub body: SegmentBody,
    /// Set when the body dictates the Content-Type (multipart, because of its boundary).
    pub forced_content_type: Option<String>,
}

pub(crate) async fn prepare_body(body: &Body) -> Result<PreparedBody, SendError> {
    let prepared = |segments: VecDeque<Segment>, total: u64| PreparedBody {
        body: SegmentBody::new(segments, total),
        forced_content_type: None,
    };
    match body {
        Body::None => Ok(prepared(VecDeque::new(), 0)),
        Body::Raw { text, .. } => Ok(in_memory(prepared, Bytes::from(text.clone().into_bytes()))),
        Body::Form(pairs) => Ok(in_memory(prepared, Bytes::from(encode_form(pairs)))),
        Body::Binary { path, .. } => {
            let (file, length) = open_file(path).await?;
            Ok(prepared(VecDeque::from([Segment::File(file)]), length))
        }
        Body::Multipart(parts) => prepare_multipart(parts).await,
    }
}

fn in_memory(
    prepared: impl FnOnce(VecDeque<Segment>, u64) -> PreparedBody,
    bytes: Bytes,
) -> PreparedBody {
    let length = bytes.len() as u64;
    prepared(VecDeque::from([Segment::Bytes(bytes)]), length)
}

pub(crate) fn encode_form(pairs: &[KeyValue]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for pair in pairs
        .iter()
        .filter(|pair| pair.enabled && !pair.name.trim().is_empty())
    {
        serializer.append_pair(&pair.name, &pair.value);
    }
    serializer.finish()
}

async fn open_file(path: &Path) -> Result<(tokio::fs::File, u64), SendError> {
    let file_error = |error: io::Error| SendError::File {
        path: path.display().to_string(),
        message: error.to_string(),
    };
    let file = tokio::fs::File::open(path).await.map_err(file_error)?;
    let metadata = file.metadata().await.map_err(file_error)?;
    if !metadata.is_file() {
        return Err(SendError::File {
            path: path.display().to_string(),
            message: "not a regular file".into(),
        });
    }
    Ok((file, metadata.len()))
}

async fn prepare_multipart(parts: &[Part]) -> Result<PreparedBody, SendError> {
    let boundary = generate_boundary();
    let mut segments = VecDeque::new();
    let mut total = 0u64;
    fn push_bytes(segments: &mut VecDeque<Segment>, total: &mut u64, bytes: Vec<u8>) {
        *total += bytes.len() as u64;
        segments.push_back(Segment::Bytes(Bytes::from(bytes)));
    }
    for part in parts
        .iter()
        .filter(|part| part.enabled && !part.name.trim().is_empty())
    {
        match &part.value {
            PartValue::Text(text) => {
                push_bytes(
                    &mut segments,
                    &mut total,
                    part_head(&boundary, &part.name, None, None),
                );
                push_bytes(
                    &mut segments,
                    &mut total,
                    [text.as_bytes(), b"\r\n"].concat(),
                );
            }
            PartValue::File {
                path,
                filename,
                content_type,
            } => {
                let (file, length) = open_file(path).await?;
                let filename = filename.clone().unwrap_or_else(|| file_name_of(path));
                let content_type = content_type.clone().unwrap_or_else(|| guess_mime(path));
                push_bytes(
                    &mut segments,
                    &mut total,
                    part_head(&boundary, &part.name, Some(&filename), Some(&content_type)),
                );
                total += length;
                segments.push_back(Segment::File(file));
                push_bytes(&mut segments, &mut total, b"\r\n".to_vec());
            }
        }
    }
    push_bytes(
        &mut segments,
        &mut total,
        format!("--{boundary}--\r\n").into_bytes(),
    );
    Ok(PreparedBody {
        body: SegmentBody::new(segments, total),
        forced_content_type: Some(format!("multipart/form-data; boundary={boundary}")),
    })
}

fn part_head(
    boundary: &str,
    name: &str,
    filename: Option<&str>,
    content_type: Option<&str>,
) -> Vec<u8> {
    let mut head = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"",
        escape_quoted(name)
    );
    if let Some(filename) = filename {
        head.push_str(&format!("; filename=\"{}\"", escape_quoted(filename)));
    }
    head.push_str("\r\n");
    if let Some(content_type) = content_type {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    head.push_str("\r\n");
    head.into_bytes()
}

/// Quotes, CR and LF would break out of the quoted-string; the WHATWG form encoding
/// percent-escapes them.
pub(crate) fn escape_quoted(raw: &str) -> String {
    raw.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn guess_mime(path: &Path) -> String {
    mime_guess::from_path(path)
        .first_or_octet_stream()
        .essence_str()
        .to_string()
}

fn generate_boundary() -> String {
    let state = std::collections::hash_map::RandomState::new();
    let mut high = state.build_hasher();
    high.write_u8(1);
    let mut low = state.build_hasher();
    low.write_u8(2);
    format!("----apix{:016x}{:016x}", high.finish(), low.finish())
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt;

    use super::*;

    async fn collect(prepared: PreparedBody) -> Vec<u8> {
        prepared.body.collect().await.unwrap().to_bytes().to_vec()
    }

    #[test]
    fn form_encoding_skips_disabled_and_blank_names_and_escapes() {
        let pairs = vec![
            KeyValue::new("a b", "1&2"),
            KeyValue {
                enabled: false,
                ..KeyValue::new("off", "x")
            },
            KeyValue::new("  ", "blank"),
            KeyValue::new("é", "ü"),
        ];
        assert_eq!(encode_form(&pairs), "a+b=1%262&%C3%A9=%C3%BC");
    }

    #[test]
    fn quoted_strings_escape_breakout_characters() {
        assert_eq!(escape_quoted("a\"b\r\nc"), "a%22b%0D%0Ac");
    }

    #[test]
    fn boundaries_are_unique_and_header_safe() {
        let first = generate_boundary();
        assert_ne!(first, generate_boundary());
        assert!(first.chars().all(|c| c == '-' || c.is_ascii_alphanumeric()));
    }

    #[tokio::test]
    async fn multipart_streams_files_and_declares_exact_length() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("note.txt");
        std::fs::write(&path, "file-bytes").unwrap();
        let parts = vec![
            Part {
                name: "field".into(),
                value: PartValue::Text("value".into()),
                enabled: true,
            },
            Part {
                name: "upload".into(),
                value: PartValue::File {
                    path,
                    filename: None,
                    content_type: None,
                },
                enabled: true,
            },
        ];
        let prepared = prepare_body(&Body::Multipart(parts)).await.unwrap();
        let declared = http_body::Body::size_hint(&prepared.body).exact().unwrap();
        let boundary = prepared
            .forced_content_type
            .as_deref()
            .unwrap()
            .split("boundary=")
            .nth(1)
            .unwrap()
            .to_string();
        let bytes = collect(prepared).await;
        assert_eq!(declared, bytes.len() as u64);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("name=\"field\"\r\n\r\nvalue\r\n"));
        assert!(
            text.contains(
                "filename=\"note.txt\"\r\nContent-Type: text/plain\r\n\r\nfile-bytes\r\n"
            )
        );
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
    }

    #[tokio::test]
    async fn missing_file_is_a_file_error() {
        let body = Body::Binary {
            path: "/definitely/not/here.bin".into(),
            content_type: None,
        };
        let error = prepare_body(&body).await.err().unwrap();
        assert!(matches!(error, SendError::File { ref path, .. } if path.ends_with("here.bin")));
    }

    #[test]
    fn wire_body_reserves_the_expected_length_capped_by_the_limit() {
        assert_eq!(WireBody::new(1024, Some(4096)).bytes.capacity(), 1024);
        assert_eq!(WireBody::new(1024, Some(100)).bytes.capacity(), 100);
        assert_eq!(WireBody::new(1024, None).bytes.capacity(), 0);
    }

    #[test]
    fn wire_body_shrinks_after_the_cap_cut_the_body() {
        let mut body = WireBody::new(5, None);
        assert!(body.push(&Bytes::from_static(b"a")));
        assert!(!body.push(&Bytes::from_static(b"bbbbbbbbbb")));
        let (bytes, truncated) = body.finish();
        assert!(truncated);
        assert_eq!(bytes, b"abbbb");
        assert_eq!(bytes.capacity(), bytes.len());
    }

    #[tokio::test]
    async fn empty_body_is_exactly_zero_bytes() {
        let prepared = prepare_body(&Body::None).await.unwrap();
        assert_eq!(http_body::Body::size_hint(&prepared.body).exact(), Some(0));
        assert!(collect(prepared).await.is_empty());
    }
}
