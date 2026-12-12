//! Window composition and the small pieces several views share.

mod body_viewer;
mod cheat_sheet;
mod confirm_delete;
mod empty;
mod error;
mod headers;
mod history;
mod palette;
mod preferences;
mod response;
mod sidebar;
mod timing;
mod url_bar;

use rune::{Cx, El, col, el, row, text};

use crate::commands::{self, CommandId};
use crate::state::State;
use crate::theme::{Theme, font, radius, space};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let clearance = window_controls_clearance(cx);
    let sidebar_open = s.sidebar.pane.is_open();
    let main_clearance = Clearance {
        leading: if sidebar_open {
            space::LG
        } else {
            clearance.leading
        },
        trailing: clearance.trailing,
    };
    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(url_bar::view(s, main_clearance))
        .child(hairline(t))
        .child(response::view(s));
    let base = row()
        .key("app")
        .fill(t.bg)
        .child(sidebar::view(s, clearance))
        .child(main);

    let mut layers = Vec::new();
    if s.palette.is_some() {
        layers.extend(palette::view(s));
    }
    if s.cheat_sheet {
        layers.extend(cheat_sheet::view(s));
    }
    if s.preferences {
        layers.extend(preferences::view(s));
    }
    if s.sidebar.confirm_delete.is_some() {
        layers.extend(confirm_delete::view(s));
    }
    if s.history_menu {
        layers.extend(history::menu(s));
    }
    el().key("root")
        .w_full()
        .h_full()
        .child(base.w_full().h_full())
        .children(layers)
}

/// Space the window's own controls take at each end of the titlebar band. Whichever pane sits
/// left-most (the sidebar when open, else the top bar) pads its leading edge by `leading`.
#[derive(Clone, Copy)]
pub(crate) struct Clearance {
    pub leading: f32,
    pub trailing: f32,
}

pub(crate) fn window_controls_clearance(cx: &Cx<State>) -> Clearance {
    let insets = cx.chrome_insets();
    let edge = |controls: f32| {
        if controls > 0.0 {
            controls + space::MD
        } else {
            space::LG
        }
    };
    Clearance {
        leading: edge(insets.leading),
        trailing: edge(insets.trailing),
    }
}

pub(crate) fn hairline(t: &Theme) -> El {
    el().h(1.0).w_full().fill(t.border)
}

/// A dimmed overlay with a panel near the top, as palettes and sheets are placed.
pub(crate) fn overlay(t: &Theme, key: &str, panel: El) -> [El; 2] {
    let scrim = el()
        .key(format!("{key}-scrim"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(t.scrim)
        .a11y_hidden();
    let layer = row()
        .key(format!("{key}-layer"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pt(96.0)
        .justify_center()
        .items_start()
        .child(panel);
    [scrim, layer]
}

fn keycap(t: &Theme, label: &str) -> El {
    row()
        .px(6.0)
        .h(20.0)
        .min_w(20.0)
        .center()
        .radius(radius::SM)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(text(label).font(font::KEYCAP).color(t.text_muted))
}

pub(crate) fn keycaps(t: &Theme, id: CommandId) -> El {
    row().gap(space::XS).center_y().children(
        commands::chord_labels(id)
            .iter()
            .map(|label| keycap(t, label))
            .collect::<Vec<_>>(),
    )
}

/// Esc and outside clicks close whichever overlay is open.
pub(crate) fn dismiss(s: &mut State) {
    crate::state::apply(s, crate::state::Action::Dismiss);
}
