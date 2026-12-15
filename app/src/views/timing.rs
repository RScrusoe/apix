//! Waterfall of where a request spent its time.

use std::time::Duration;

use apix_core::Timing;
use rune::{Color, El, col, el, row, text};

use crate::fmt;
use crate::state::State;
use crate::theme::Theme;

#[derive(Debug, PartialEq)]
pub struct Segment {
    pub label: &'static str,
    pub duration: Option<Duration>,
}

/// dns/connect/tls are `None` when a pooled connection was reused; plain http never has a tls
/// phase, so it is hidden there rather than shown as "reused".
pub fn segments(timing: &Timing, secure: bool) -> Vec<Segment> {
    let mut all = vec![
        Segment {
            label: "dns",
            duration: timing.dns,
        },
        Segment {
            label: "connect",
            duration: timing.connect,
        },
    ];
    if secure {
        all.push(Segment {
            label: "tls",
            duration: timing.tls,
        });
    }
    all.push(Segment {
        label: "ttfb",
        duration: Some(timing.ttfb),
    });
    all.push(Segment {
        label: "download",
        duration: Some(timing.download),
    });
    all
}

fn color_of(t: &Theme, label: &str) -> Color {
    match label {
        "dns" => t.timing.dns,
        "connect" => t.timing.connect,
        "tls" => t.timing.tls,
        "ttfb" => t.timing.ttfb,
        _ => t.timing.download,
    }
}

pub fn view(s: &State, timing: &Timing, secure: bool) -> El {
    let t = &s.theme;
    let parts = segments(timing, secure);
    let mut bar = row().key("timing-bar").w_full().h(6.0).gap(2.0).radius(3.0);
    for part in parts.iter().filter(|p| p.duration.is_some()) {
        let micros = part.duration.map_or(0, |d| d.as_micros()).max(1) as f32;
        bar = bar.child(
            el().key(format!("timing-{}", part.label))
                .grow(micros)
                .h_full()
                .radius(t.radii.small)
                .fill(color_of(t, part.label)),
        );
    }
    let legend = row().gap(t.spacing.large).children(
        parts
            .iter()
            .map(|part| {
                let value = part
                    .duration
                    .map_or_else(|| "reused".to_string(), fmt::duration);
                row()
                    .key(format!("timing-legend-{}", part.label))
                    .gap(t.spacing.x_small)
                    .center_y()
                    .child(
                        el().size(8.0, 8.0)
                            .radius(2.0)
                            .fill(color_of(t, part.label)),
                    )
                    .child(text(part.label).font(t.fonts.small).color(t.text_muted))
                    .child(text(value).font(t.fonts.numeric).color(t.text))
            })
            .collect::<Vec<_>>(),
    );
    col()
        .key("timing")
        .w_full()
        .gap(t.spacing.small)
        .child(bar)
        .child(legend)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn fresh_https_connection_has_every_phase() {
        let timing = Timing {
            dns: Some(ms(5)),
            connect: Some(ms(10)),
            tls: Some(ms(20)),
            ttfb: ms(30),
            download: ms(4),
            total: ms(69),
        };
        let labels: Vec<_> = segments(&timing, true).iter().map(|p| p.label).collect();
        assert_eq!(labels, ["dns", "connect", "tls", "ttfb", "download"]);
    }

    #[test]
    fn reused_connection_marks_early_phases_absent() {
        let timing = Timing {
            dns: None,
            connect: None,
            tls: None,
            ttfb: ms(30),
            download: ms(4),
            total: ms(34),
        };
        let all = segments(&timing, true);
        assert!(all[..3].iter().all(|p| p.duration.is_none()));
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn plain_http_has_no_tls_segment() {
        let timing = Timing {
            dns: Some(ms(5)),
            connect: Some(ms(10)),
            tls: None,
            ttfb: ms(30),
            download: ms(4),
            total: ms(49),
        };
        assert!(segments(&timing, false).iter().all(|p| p.label != "tls"));
    }
}
