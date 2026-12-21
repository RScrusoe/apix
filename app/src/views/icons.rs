//! The app's own 16 pt line icons, all on one grid and one 1.25 stroke, so every toolbar
//! reads as one set instead of mixing SVG and text glyphs of different weights.

use rune::Icon;

/// A line that runs off the edge, bends back and ends in an arrow.
pub static WRAP: Icon = Icon {
    name: "wrap",
    view: 16.0,
    body: r#"<path d="M2.5 4h11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/><path d="M2.5 8h8.75a2.25 2.25 0 0 1 0 4.5H8" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/><path d="M10 10.25 7.75 12.5l2.25 2" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Two sheets: the front one offset.
pub static COPY: Icon = Icon {
    name: "copy",
    view: 16.0,
    body: r#"<path d="M5.5 5.5V3.25c0-.41.34-.75.75-.75h6.5c.41 0 .75.34.75.75v6.5c0 .41-.34.75-.75.75H10.5" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/><path d="M3.25 5.5h7c.41 0 .75.34.75.75v6.5c0 .41-.34.75-.75.75h-7a.75.75 0 0 1-.75-.75v-6.5c0-.41.34-.75.75-.75z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/>"#,
};

/// An arrow into a tray.
pub static SAVE: Icon = Icon {
    name: "save",
    view: 16.0,
    body: r#"<path d="M8 2.75v7.5M8 10.25 5.5 7.75M8 10.25l2.5-2.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M2.75 11v1.5c0 .41.34.75.75.75h9c.41 0 .75-.34.75-.75V11" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#,
};

pub static CHEVRON_LEFT: Icon = Icon {
    name: "chevron-left",
    view: 16.0,
    body: r#"<path d="M9.75 3.75 5.5 8l4.25 4.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static CHEVRON_RIGHT: Icon = Icon {
    name: "chevron-right",
    view: 16.0,
    body: r#"<path d="M6.25 3.75 10.5 8l-4.25 4.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// A terminal window with a prompt: the copy-as-cURL action.
pub static TERMINAL: Icon = Icon {
    name: "terminal",
    view: 16.0,
    body: r#"<path d="M3.25 3.5h9.5c.41 0 .75.34.75.75v7.5c0 .41-.34.75-.75.75h-9.5a.75.75 0 0 1-.75-.75v-7.5c0-.41.34-.75.75-.75z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/><path d="m5 6.5 2 1.75L5 10M8.5 10h2.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static ARROW_UP: Icon = Icon {
    name: "arrow-up",
    view: 16.0,
    body: r#"<path d="M8 13V3.5M8 3.5 4.75 6.75M8 3.5l3.25 3.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static ARROW_DOWN: Icon = Icon {
    name: "arrow-down",
    view: 16.0,
    body: r#"<path d="M8 3v9.5M8 12.5l-3.25-3.25M8 12.5l3.25-3.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static CLOSE: Icon = Icon {
    name: "close",
    view: 16.0,
    body: r#"<path d="m4.5 4.5 7 7M11.5 4.5l-7 7" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#,
};

pub static PLUS: Icon = Icon {
    name: "plus",
    view: 16.0,
    body: r#"<path d="M8 3.5v9M3.5 8h9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_on_the_same_grid_and_stroke() {
        for icon in [
            &WRAP,
            &COPY,
            &SAVE,
            &CHEVRON_LEFT,
            &CHEVRON_RIGHT,
            &TERMINAL,
            &ARROW_UP,
            &ARROW_DOWN,
            &CLOSE,
            &PLUS,
        ] {
            assert_eq!(icon.view, 16.0, "{} is off the 16 pt grid", icon.name);
            assert!(
                !icon.body.contains("stroke-width=\"1\""),
                "{} mixes stroke weights",
                icon.name
            );
        }
    }
}
