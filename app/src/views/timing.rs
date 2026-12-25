//! Waterfall of where a request spent its time: an inline bar in the status row, and the
//! per-phase breakdown it opens on hover.

use std::time::Duration;

use apix_core::Timing;
use rune::{Align, Color, Cursor, El, Key, KeyEvent, Side, Tx, col, el, row, text};

use crate::effects;
use crate::fmt;
use crate::state::{Action, State};
use crate::theme::{Theme, timing as timing_theme};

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

/// The label the breakdown shows: the wire names phase, the reader's name for it.
fn display_label(label: &str) -> &'static str {
    match label {
        "dns" => "DNS",
        "connect" => "TCP",
        "tls" => "TLS",
        "ttfb" => "TTFB",
        _ => "Download",
    }
}

/// The 120 x 6 px waterfall that sits in the response status row. Hovering or pressing it
/// opens the breakdown; the state flags are read by `breakdown_layer`.
pub fn inline_bar(s: &State, timing: &Timing, secure: bool) -> El {
    let t = &s.theme;
    let mut bar = row()
        .key("timing-bar")
        .role("button")
        .label("Timing breakdown")
        .w(timing_theme::BAR_WIDTH)
        .h(timing_theme::BAR_HEIGHT)
        .gap(timing_theme::BAR_GAP)
        .shrink()
        .radius(t.radii.small)
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .on_hover_change(|s: &mut State, inside, _: &mut Tx| {
            s.timing_hover = inside;
        })
        .on_press_tx(|s, tx| effects::dispatch(s, Action::TimingToggle, tx))
        .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                effects::dispatch(s, Action::Dismiss, tx);
                return true;
            }
            if ev.key != Key::Enter {
                return false;
            }
            effects::dispatch(s, Action::TimingToggle, tx);
            true
        });
    for part in segments(timing, secure)
        .iter()
        .filter(|part| part.duration.is_some())
    {
        let micros = part.duration.map_or(0, |d| d.as_micros()).max(1) as f32;
        bar = bar.child(
            el().key(format!("timing-{}", part.label))
                .grow(micros)
                .h_full()
                .radius(t.radii.small)
                .fill(color_of(t, part.label)),
        );
    }
    bar
}

/// The hover or pinned breakdown, as a layer anchored under the inline bar.
pub fn breakdown_layer(s: &State, layers: &mut Vec<El>) {
    if !(s.timing_hover || s.timing_open) {
        return;
    }
    let Some(reply) = s.shown_reply() else {
        return;
    };
    let t = &s.theme;
    let parts = segments(&reply.response.timing, reply.secure);
    let total = parts
        .iter()
        .filter_map(|part| part.duration)
        .map(|duration| duration.as_micros())
        .sum::<u128>()
        .max(1);
    let rows = parts
        .iter()
        .map(|part| {
            let micros = part.duration.map_or(0, |duration| duration.as_micros());
            let value = part
                .duration
                .map_or_else(|| "reused".to_string(), fmt::duration);
            row()
                .key(format!("timing-phase-{}", part.label))
                .h(timing_theme::CARD_ROW_HEIGHT)
                .gap(t.spacing.small)
                .center_y()
                .child(
                    text(display_label(part.label))
                        .w(timing_theme::CARD_LABEL_WIDTH)
                        .font(t.fonts.small)
                        .color(t.text_muted),
                )
                .child(text(value).font(t.fonts.numeric).color(t.text))
                .child(
                    row()
                        .w(timing_theme::CARD_BAR_WIDTH)
                        .h(timing_theme::CARD_BAR_HEIGHT)
                        .shrink()
                        .child(
                            el().grow(micros.max(1) as f32)
                                .h_full()
                                .radius(t.radii.small)
                                .fill(color_of(t, part.label)),
                        )
                        .child(
                            el().grow(total.saturating_sub(micros).max(1) as f32)
                                .h_full(),
                        ),
                )
        })
        .collect::<Vec<_>>();
    let card = col()
        .key("timing-breakdown")
        .w(timing_theme::CARD_WIDTH)
        .gap(t.spacing.x_small)
        .px(t.spacing.medium)
        .py(t.spacing.small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(t.metrics.hairline_border_width, t.border)
        .children(rows);
    layers.push(card.anchored("timing-bar", Side::Bottom, Align::End, t.spacing.small));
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
        let shown: Vec<_> = labels.iter().map(|label| display_label(label)).collect();
        assert_eq!(shown, ["DNS", "TCP", "TLS", "TTFB", "Download"]);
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
