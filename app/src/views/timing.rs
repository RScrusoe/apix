//! Waterfall of where a request spent its time.

use std::time::Duration;

use apix_core::Timing;
use rune::{Color, El, col, el, row, text};

use crate::fmt;
use crate::state::State;
use crate::theme::{Theme, font, radius, space};

#[derive(Debug, PartialEq)]
pub struct Segment {
    pub label: &'static str,
    pub duration: Option<Duration>,
}

/// dns/connect/tls are `None` when a pooled connection was reused; tls is also `None` on plain http.
pub fn segments(timing: &Timing) -> Vec<Segment> {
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
    if timing.tls.is_some() || timing.connect.is_none() {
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

pub fn view(s: &State, timing: &Timing) -> El {
    let t = &s.theme;
    let parts = segments(timing);
    let mut bar = row().key("timing-bar").w_full().h(6.0).gap(2.0).radius(3.0);
    for part in parts.iter().filter(|p| p.duration.is_some()) {
        let micros = part.duration.map_or(0, |d| d.as_micros()).max(1) as f32;
        bar = bar.child(
            el().key(format!("timing-{}", part.label))
                .grow(micros)
                .h_full()
                .radius(radius::SM)
                .fill(color_of(t, part.label)),
        );
    }
    let legend = row().gap(space::LG).children(
        parts
            .iter()
            .map(|part| {
                let value = part
                    .duration
                    .map_or_else(|| "reused".to_string(), fmt::duration);
                row()
                    .key(format!("timing-legend-{}", part.label))
                    .gap(space::XS)
                    .center_y()
                    .child(
                        el().size(8.0, 8.0)
                            .radius(2.0)
                            .fill(color_of(t, part.label)),
                    )
                    .child(text(part.label).font(font::SMALL).color(t.text_muted))
                    .child(text(value).font(font::NUMERIC).color(t.text))
            })
            .collect::<Vec<_>>(),
    );
    col()
        .key("timing")
        .w_full()
        .gap(space::SM)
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
        let labels: Vec<_> = segments(&timing).iter().map(|p| p.label).collect();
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
        let all = segments(&timing);
        assert_eq!(all[0].duration, None);
        assert_eq!(all[1].duration, None);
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
        assert!(segments(&timing).iter().all(|p| p.label != "tls"));
    }
}
