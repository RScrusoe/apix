//! Human-readable durations and sizes, and the body formatter behind ⌘⇧F.

use std::time::Duration;

use apix_core::Size;

/// Pretty-print `text` for `content_type` when the formatter knows it and changes something;
/// otherwise the text is returned untouched.
pub fn format_body(text: &str, content_type: &str) -> String {
    if text.len() > crate::theme::request_editor::MAX_BODY_FORMAT_BYTES {
        return text.to_owned();
    }
    let document = apix_format::Document::prepare(Some(content_type), text.as_bytes());
    if document.kind() == apix_format::Kind::Json && document.text() != text {
        document.text().to_owned()
    } else {
        text.to_owned()
    }
}

pub fn duration(value: Duration) -> String {
    let micros = value.as_micros();
    if micros < 1_000 {
        format!("{micros} µs")
    } else if micros < 1_000_000 {
        format!("{} ms", (micros as f64 / 1_000.0).round() as u64)
    } else if value.as_secs() < 60 {
        format!("{:.2} s", value.as_secs_f64())
    } else {
        format!("{}m {:02}s", value.as_secs() / 60, value.as_secs() % 60)
    }
}

/// "just now", "5m ago", "2h ago", "3d ago".
pub fn ago(now: u64, at: u64) -> String {
    let secs = now.saturating_sub(at);
    match secs {
        0..=44 => "just now".into(),
        45..=3_599 => format!("{}m ago", (secs / 60).max(1)),
        3_600..=86_399 => format!("{}h ago", secs / 3_600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

pub fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if count < 1024 {
        return format!("{count} B");
    }
    let mut value = count as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// "1.2 KB body · 312 B headers", noting the wire size when content encoding shrank the body.
pub fn size_summary(size: &Size) -> String {
    let mut summary = format!("{} body", bytes(size.body_decoded));
    if size.body_wire != size.body_decoded {
        summary.push_str(&format!(" ({} on wire)", bytes(size.body_wire)));
    }
    summary.push_str(&format!(" · {} headers", bytes(size.headers)));
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_pick_the_unit_that_keeps_three_digits() {
        assert_eq!(duration(Duration::from_micros(250)), "250 µs");
        assert_eq!(duration(Duration::from_millis(42)), "42 ms");
        assert_eq!(duration(Duration::from_millis(1_234)), "1.23 s");
        assert_eq!(duration(Duration::from_secs(65)), "1m 05s");
    }

    #[test]
    fn size_summary_mentions_wire_size_only_when_it_differs() {
        let plain = Size {
            headers: 300,
            body_wire: 2048,
            body_decoded: 2048,
        };
        assert_eq!(size_summary(&plain), "2.0 KB body · 300 B headers");
        let compressed = Size {
            body_wire: 1024,
            ..plain
        };
        assert_eq!(
            size_summary(&compressed),
            "2.0 KB body (1.0 KB on wire) · 300 B headers"
        );
    }

    #[test]
    fn formatting_pretty_prints_json_and_leaves_other_types_alone() {
        assert_eq!(
            format_body(r#"{"a":1,"b":[2]}"#, "application/json"),
            "{\n  \"a\": 1,\n  \"b\": [\n    2\n  ]\n}"
        );
        assert_eq!(format_body("a=1&b=2", "text/plain"), "a=1&b=2");
        assert_eq!(format_body("  kept  ", "application/json"), "  kept  ");
    }

    #[test]
    fn sizes_scale_by_powers_of_1024() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(2048), "2.0 KB");
        assert_eq!(bytes(50 * 1024 * 1024), "50.0 MB");
    }
}

#[cfg(test)]
mod ago_tests {
    use super::ago;

    #[test]
    fn relative_ages_step_through_the_units() {
        assert_eq!(ago(100, 100), "just now");
        assert_eq!(ago(144, 100), "just now");
        assert_eq!(ago(100 + 45, 100), "1m ago");
        assert_eq!(ago(100 + 3 * 60, 100), "3m ago");
        assert_eq!(ago(100 + 2 * 3_600, 100), "2h ago");
        assert_eq!(ago(100 + 3 * 86_400, 100), "3d ago");
        assert_eq!(
            ago(50, 100),
            "just now",
            "a clock behind the entry never underflows"
        );
    }
}
