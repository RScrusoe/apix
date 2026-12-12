//! The collapsible workspace sidebar: collections, folders and requests as a virtual tree.

use std::borrow::Cow;
use std::f32::consts::FRAC_PI_2;

use rune::{
    Cursor, Drag, El, GrowthSpec, Key, KeyEvent, Phase, ScrollSpec, Tx, col, el, icon, row, text,
    text_input,
};
use rune_kit::TreeRow;

use crate::commands::CommandId;
use crate::effects;
use crate::state::{Action, State};
use crate::theme::{font, radius, space};
use crate::workspace::{Node, TREE_KEY, label};

use super::{Clearance, hairline, keycaps};

const ROW_HEIGHT: f32 = 28.0;
const INDENT: f32 = 14.0;
const CHEVRON_LANE: f32 = 16.0;
const TAG_WIDTH: f32 = 38.0;
const GRIP_WIDTH: f32 = 6.0;

/// The pane and its resize grip, sized by the spring-driven `shown_width`.
pub fn view(s: &State, clearance: Clearance) -> El {
    let pane = &s.sidebar.pane;
    let slot = col()
        .key("sidebar-slot")
        .w(pane.shown_width())
        .h_full()
        .motion(s.kit.motion.disclosure)
        .clip_soft(0.0)
        .child(panel(s, clearance).w(pane.width()));
    let mut shell = row().key("sidebar-shell").h_full().child(slot);
    if pane.is_open() {
        shell = shell.child(grip(s));
    }
    shell
}

fn panel(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    let mut body = col()
        .key("sidebar")
        .role("navigation")
        .label("Workspace")
        .h_full()
        .fill(t.surface)
        .child(header(s, clearance))
        .child(hairline(t))
        .child(tree(s));
    if crate::sidebar::is_empty(s) && s.sidebar.loaded {
        body = body.child(empty_hint(s));
    }
    body
}

fn header(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-header")
        .w_full()
        .h(space::TITLEBAR)
        .pl(clearance.leading)
        .pr(space::SM)
        .center_y()
        .window_drag()
        .child(
            text("Collections")
                .font(font::SMALL_MEDIUM)
                .color(t.text_muted)
                .grow(1.0),
        )
        .child(
            row()
                .key("sidebar-new-request")
                .role("button")
                .label("New request")
                .help("New request (⌘N)")
                .size(28.0, 28.0)
                .center()
                .radius(radius::SM)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(2.0, 0.0, t.focus_ring)
                .child(text("+").font(font::TITLE).color(t.text_muted))
                .on_press_tx(|s, tx| effects::dispatch(s, Action::Run(CommandId::NewRequest), tx)),
        )
}

fn grip(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-grip")
        .role("separator")
        .label("Resize sidebar")
        .w(GRIP_WIDTH)
        .h_full()
        .justify_center()
        .cursor(Cursor::ResizeColumn)
        .child(el().w(1.0).h_full().fill(t.border))
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => d.data = s.sidebar.pane.width(),
            Phase::Move => {
                tx.instant();
                effects::dispatch(s, Action::SidebarWidth(d.data + d.dx), tx);
            }
            Phase::Up => {
                if d.cancelled() {
                    effects::dispatch(s, Action::SidebarWidth(d.data), tx);
                } else {
                    effects::dispatch(s, Action::SidebarWidthSettled, tx);
                }
            }
        })
        .on_double_press_tx(|s, tx| effects::dispatch(s, Action::SidebarWidthReset, tx))
}

fn tree(s: &State) -> El {
    let model = &s.sidebar.tree;
    let count = model.visible_len();
    let rows = col()
        .key("rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            ROW_HEIGHT,
            |s: &State, i| Cow::Borrowed(s.sidebar.tree.visible_id(i).unwrap_or_default()),
            build_row,
        );
    let viewport = col()
        .key("viewport")
        .w_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .padding(space::SM)
        .child(rows);
    let viewport = if crate::sidebar::is_empty(s) {
        viewport.h(count as f32 * ROW_HEIGHT + 2.0 * space::SM)
    } else {
        viewport.grow(1.0)
    };
    let mut root = col()
        .key(TREE_KEY)
        .role("tree")
        .label("Collections")
        .focusable(true)
        .w_full()
        .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            match s.sidebar.tree.handle_key(ev, label, tx) {
                rune_kit::TreeKey::Ignored => false,
                rune_kit::TreeKey::Handled => true,
                rune_kit::TreeKey::Open(id) => {
                    effects::dispatch(s, Action::TreeKey(id), tx);
                    true
                }
            }
        })
        .child(viewport);
    if !crate::sidebar::is_empty(s) {
        root = root.grow(1.0).min_h(0.0);
    }
    if let Some(id) = model.cursor() {
        root = root.active_descendant(id.to_string());
    }
    root
}

fn build_row(s: &State, i: usize) -> El {
    let Some((node, r)) = s.sidebar.tree.row(i) else {
        return el();
    };
    let t = &s.theme;
    let id = r.id.to_string();
    let renaming = s.sidebar.rename.as_deref() == Some(r.id);
    let active = s.open.as_ref().is_some_and(|open| open.id() == id);
    let fill = if active {
        t.selection
    } else if r.cursor && s.sidebar.keys {
        t.hover
    } else {
        t.surface.alpha(0.0)
    };

    let mut line = row()
        .key(id.clone())
        .role("treeitem")
        .label(node.name.clone())
        .w_full()
        .h(ROW_HEIGHT)
        .pl(r.depth as f32 * INDENT + space::XS)
        .pr(space::SM)
        .gap(space::XS)
        .center_y()
        .radius(radius::SM)
        .fill(fill)
        .hover(if active { t.selection } else { t.hover })
        .child(chevron(s, &r))
        .child(lead(s, node));
    line = if renaming {
        line.child(rename_input(s))
    } else {
        line.child(
            text(node.name.clone())
                .font(if node.is_request() {
                    font::UI
                } else {
                    font::UI_MEDIUM
                })
                .color(if active { t.text } else { t.text_muted })
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
    };
    line.on_press_tx(move |s: &mut State, tx: &mut Tx| {
        effects::dispatch(s, Action::ClickNode(id.clone()), tx)
    })
}

fn chevron(s: &State, r: &TreeRow<'_>) -> El {
    let lane = el().size(CHEVRON_LANE, CHEVRON_LANE).center().a11y_hidden();
    match r.expanded {
        Some(open) => lane.child(
            icon(s.kit.glyph.chevron_down, 14.0)
                .color(s.theme.text_faint)
                .icon_rotation(if open { 0.0 } else { -FRAC_PI_2 })
                .motion(s.kit.motion.control),
        ),
        None => lane,
    }
}

fn lead(s: &State, node: &Node) -> El {
    let t = &s.theme;
    match node.method() {
        Some(method) => {
            let color = t.method_color(method);
            row()
                .w(TAG_WIDTH)
                .h(18.0)
                .center()
                .radius(radius::SM)
                .fill(color.alpha(0.14))
                .child(
                    text(short_method(method.as_str()))
                        .font(font::TAG)
                        .color(color),
                )
        }
        None => el().w(0.0),
    }
}

fn short_method(name: &str) -> String {
    match name {
        "DELETE" => "DEL".into(),
        "OPTIONS" => "OPT".into(),
        "PATCH" => "PTCH".into(),
        other => other.chars().take(4).collect(),
    }
}

fn rename_input(s: &State) -> El {
    let t = &s.theme;
    text_input(&s.sidebar.rename_edit, font::UI)
        .key("rename-input")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .radius(radius::SM)
        .fill(t.bg)
        .border(1.0, t.focus_ring)
        .on_edit(|s: &mut State| &mut s.sidebar.rename_edit)
        .on_submit(|s: &mut State, tx: &mut Tx| effects::dispatch(s, Action::RenameCommit, tx))
        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                effects::dispatch(s, Action::RenameCancel, tx);
                return true;
            }
            false
        })
}

fn empty_hint(s: &State) -> El {
    let t = &s.theme;
    let tip = |label: &'static str, id: CommandId| {
        row()
            .w_full()
            .h(26.0)
            .center_y()
            .child(text(label).font(font::SMALL).color(t.text_muted).grow(1.0))
            .child(keycaps(t, id))
    };
    col()
        .key("sidebar-empty")
        .w_full()
        .px(space::LG)
        .py(space::LG)
        .gap(space::XS)
        .child(text("No requests yet").font(font::UI_MEDIUM).color(t.text))
        .child(
            text("Create one to get started.")
                .font(font::SMALL)
                .color(t.text_faint)
                .pb(space::SM),
        )
        .child(tip("New request", CommandId::NewRequest))
        .child(tip("New folder", CommandId::NewFolder))
        .child(tip("Toggle sidebar", CommandId::ToggleSidebar))
}

#[cfg(test)]
mod tests {
    use super::short_method;

    #[test]
    fn long_method_names_shorten_to_fit_the_tag() {
        assert_eq!(short_method("GET"), "GET");
        assert_eq!(short_method("DELETE"), "DEL");
        assert_eq!(short_method("OPTIONS"), "OPT");
        assert_eq!(short_method("PATCH"), "PTCH");
        assert_eq!(short_method("PROPFIND"), "PROP");
    }
}
