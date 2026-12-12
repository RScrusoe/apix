use std::fmt::Write;
use std::ops::Range;

use crate::Token;

pub(crate) const MAX_DUMPED_BYTES: usize = 64 * 1024;
const BYTES_PER_ROW: usize = 16;
const OFFSET_DIGITS: usize = 8;

/// `hexdump -C` style rows for the first 64 KiB, then one summary line with the total size.
pub(crate) fn dump(bytes: &[u8]) -> String {
    let shown = &bytes[..bytes.len().min(MAX_DUMPED_BYTES)];
    let mut out = String::with_capacity(shown.len() / BYTES_PER_ROW * 80 + 96);
    for (row, chunk) in shown.chunks(BYTES_PER_ROW).enumerate() {
        write_row(&mut out, row * BYTES_PER_ROW, chunk);
    }
    if bytes.len() > shown.len() {
        let _ = write!(
            out,
            "-- {} bytes total, first {} shown --",
            bytes.len(),
            shown.len()
        );
    } else {
        let _ = write!(out, "-- {} bytes total --", bytes.len());
    }
    out
}

fn write_row(out: &mut String, offset: usize, chunk: &[u8]) {
    let _ = write!(out, "{offset:0width$x} ", width = OFFSET_DIGITS);
    for column in 0..BYTES_PER_ROW {
        if column == BYTES_PER_ROW / 2 {
            out.push(' ');
        }
        match chunk.get(column) {
            Some(byte) => {
                let _ = write!(out, " {byte:02x}");
            }
            None => out.push_str("   "),
        }
    }
    out.push_str("  |");
    out.extend(chunk.iter().map(|&byte| {
        if (0x20..0x7F).contains(&byte) {
            byte as char
        } else {
            '.'
        }
    }));
    out.push_str("|\n");
}

pub(crate) fn highlight_line(
    line: &str,
    is_summary: bool,
    emit: &mut impl FnMut(Range<usize>, Token),
) {
    if is_summary {
        emit(0..line.len(), Token::Comment);
        return;
    }
    let offset_end = OFFSET_DIGITS.min(line.len());
    emit(0..offset_end, Token::Comment);
    let ascii_start = line.find('|').unwrap_or(line.len()).max(offset_end);
    if ascii_start > offset_end {
        emit(offset_end..ascii_start, Token::Plain);
    }
    if ascii_start < line.len() {
        emit(ascii_start..line.len(), Token::String);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumps_partial_row_with_aligned_ascii_column() {
        let dump = dump(b"Hello world\n\x00\xff");
        let mut lines = dump.lines();
        assert_eq!(
            lines.next().unwrap(),
            "00000000  48 65 6c 6c 6f 20 77 6f  72 6c 64 0a 00 ff        |Hello world...|"
        );
        assert_eq!(lines.next().unwrap(), "-- 14 bytes total --");
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn full_rows_and_second_row_offset() {
        let bytes: Vec<u8> = (0..20).collect();
        let dump = dump(&bytes);
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].starts_with("00000000  00 01 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f  |")
        );
        assert!(lines[1].starts_with("00000010  10 11 12 13 "));
    }

    #[test]
    fn empty_input_has_only_summary() {
        assert_eq!(dump(b""), "-- 0 bytes total --");
    }

    #[test]
    fn truncates_after_64_kib() {
        let bytes = vec![7u8; MAX_DUMPED_BYTES + 100];
        let dump = dump(&bytes);
        assert_eq!(dump.lines().count(), MAX_DUMPED_BYTES / 16 + 1);
        assert!(dump.ends_with(&format!(
            "-- {} bytes total, first {} shown --",
            bytes.len(),
            MAX_DUMPED_BYTES
        )));
    }

    #[test]
    fn highlights_offset_hex_and_ascii_columns() {
        let dump = dump(b"abc");
        let row = dump.lines().next().unwrap();
        let mut spans = Vec::new();
        highlight_line(row, false, &mut |range, token| spans.push((range, token)));
        assert_eq!(spans[0], (0..8, Token::Comment));
        assert_eq!(spans[1].1, Token::Plain);
        assert_eq!(spans[2], (row.find('|').unwrap()..row.len(), Token::String));
    }
}
