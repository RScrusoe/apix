//! Human-readable durations and sizes.

use std::time::Duration;

use apix_core::Size;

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
    fn sizes_scale_by_powers_of_1024() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(2048), "2.0 KB");
        assert_eq!(bytes(50 * 1024 * 1024), "50.0 MB");
    }
}
