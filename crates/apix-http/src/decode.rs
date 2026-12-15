use std::io::Read;

use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentEncoding {
    Gzip,
    Deflate,
    Brotli,
    Zstd,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DecodeFailure(pub String);

/// Encodings in the order they were applied by the server. `None` when any token is unknown,
/// because decoding only part of a chain would yield garbage.
pub(crate) fn parse_content_encodings(header_value: &str) -> Option<Vec<ContentEncoding>> {
    let mut encodings = Vec::new();
    for token in header_value
        .split(',')
        .map(|token| token.trim().to_ascii_lowercase())
    {
        match token.as_str() {
            "" | "identity" => {}
            "gzip" | "x-gzip" => encodings.push(ContentEncoding::Gzip),
            "deflate" => encodings.push(ContentEncoding::Deflate),
            "br" => encodings.push(ContentEncoding::Brotli),
            "zstd" => encodings.push(ContentEncoding::Zstd),
            _ => return None,
        }
    }
    Some(encodings)
}

/// Undoes `encodings` (server application order) while never producing more than `limit`
/// bytes, so a compression bomb costs at most `limit` of memory per stage. A failure after
/// partial output is tolerated only when the wire body itself was cut short.
pub(crate) fn decode_body(
    encodings: &[ContentEncoding],
    wire: Vec<u8>,
    limit: u64,
    wire_truncated: bool,
) -> Result<Decoded, DecodeFailure> {
    let mut bytes = wire;
    let mut truncated = false;
    for encoding in encodings.iter().rev() {
        let (output, stage_truncated, failure) = decode_stage(*encoding, &bytes, limit);
        if let Some(message) = failure
            && !(wire_truncated && !output.is_empty())
        {
            return Err(DecodeFailure(message));
        }
        bytes = output;
        truncated |= stage_truncated;
    }
    Ok(Decoded { bytes, truncated })
}

fn decode_stage(
    encoding: ContentEncoding,
    input: &[u8],
    limit: u64,
) -> (Vec<u8>, bool, Option<String>) {
    let mut output = Vec::new();
    let read_result = match encoding {
        ContentEncoding::Gzip => read_limited(GzDecoder::new(input), limit, &mut output),
        ContentEncoding::Deflate if looks_like_zlib(input) => {
            read_limited(ZlibDecoder::new(input), limit, &mut output)
        }
        ContentEncoding::Deflate => read_limited(DeflateDecoder::new(input), limit, &mut output),
        ContentEncoding::Brotli => read_limited(
            brotli::Decompressor::new(input, 16 * 1024),
            limit,
            &mut output,
        ),
        ContentEncoding::Zstd => match ruzstd::decoding::StreamingDecoder::new(input) {
            Ok(decoder) => read_limited(decoder, limit, &mut output),
            Err(error) => Err(std::io::Error::other(error.to_string())),
        },
    };
    let truncated = output.len() as u64 > limit;
    if truncated {
        output.truncate(limit as usize);
        output.shrink_to_fit();
    }
    let failure = match read_result {
        Err(error) if !truncated => Some(error.to_string()),
        _ => None,
    };
    (output, truncated, failure)
}

fn read_limited(decoder: impl Read, limit: u64, output: &mut Vec<u8>) -> std::io::Result<usize> {
    decoder.take(limit.saturating_add(1)).read_to_end(output)
}

fn looks_like_zlib(input: &[u8]) -> bool {
    match input {
        [first, second, ..] => {
            first & 0x0f == 8 && (u16::from(*first) << 8 | u16::from(*second)) % 31 == 0
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};

    use super::*;

    const SAMPLE: &[u8] = b"hello hello hello hello, compressible compressible compressible";

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn brotli_compress(data: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        let mut writer = brotli::CompressorWriter::new(&mut output, 4096, 5, 22);
        writer.write_all(data).unwrap();
        drop(writer);
        output
    }

    #[test]
    fn parses_known_tokens_in_order_and_rejects_unknown() {
        assert_eq!(
            parse_content_encodings("gzip, BR"),
            Some(vec![ContentEncoding::Gzip, ContentEncoding::Brotli])
        );
        assert_eq!(parse_content_encodings("identity"), Some(vec![]));
        assert_eq!(parse_content_encodings(""), Some(vec![]));
        assert_eq!(parse_content_encodings("gzip, compress"), None);
    }

    #[test]
    fn gzip_round_trip() {
        let decoded = decode_body(&[ContentEncoding::Gzip], gzip(SAMPLE), 1 << 20, false).unwrap();
        assert_eq!(
            decoded,
            Decoded {
                bytes: SAMPLE.to_vec(),
                truncated: false
            }
        );
    }

    #[test]
    fn deflate_accepts_zlib_wrapped_and_raw() {
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
        zlib.write_all(SAMPLE).unwrap();
        let mut raw = DeflateEncoder::new(Vec::new(), Compression::default());
        raw.write_all(SAMPLE).unwrap();
        for wire in [zlib.finish().unwrap(), raw.finish().unwrap()] {
            let decoded = decode_body(&[ContentEncoding::Deflate], wire, 1 << 20, false).unwrap();
            assert_eq!(decoded.bytes, SAMPLE);
        }
    }

    #[test]
    fn brotli_round_trip() {
        let wire = brotli_compress(SAMPLE);
        let decoded = decode_body(&[ContentEncoding::Brotli], wire, 1 << 20, false).unwrap();
        assert_eq!(decoded.bytes, SAMPLE);
    }

    #[test]
    fn stacked_encodings_are_undone_in_reverse() {
        let wire = brotli_compress(&gzip(SAMPLE));
        let decoded = decode_body(
            &[ContentEncoding::Gzip, ContentEncoding::Brotli],
            wire,
            1 << 20,
            false,
        )
        .unwrap();
        assert_eq!(decoded.bytes, SAMPLE);
    }

    #[test]
    fn output_is_capped_and_flagged() {
        let big = vec![b'a'; 100_000];
        let decoded = decode_body(&[ContentEncoding::Gzip], gzip(&big), 1_000, false).unwrap();
        assert_eq!(decoded.bytes.len(), 1_000);
        assert_eq!(
            decoded.bytes.capacity(),
            decoded.bytes.len(),
            "truncation gives the over-read memory back"
        );
        assert!(decoded.truncated);
    }

    #[test]
    fn corrupt_input_fails_unless_wire_was_truncated_with_partial_output() {
        assert!(decode_body(&[ContentEncoding::Gzip], b"not gzip".to_vec(), 100, false).is_err());
        let mut wire = gzip(&vec![b'z'; 50_000]);
        wire.truncate(wire.len() - 8);
        let decoded = decode_body(&[ContentEncoding::Gzip], wire, 1 << 20, true).unwrap();
        assert!(!decoded.bytes.is_empty());
    }

    #[test]
    fn no_encodings_pass_the_body_through() {
        let decoded = decode_body(&[], SAMPLE.to_vec(), 1 << 20, false).unwrap();
        assert_eq!(decoded.bytes, SAMPLE);
        assert!(!decoded.truncated);
    }
}
