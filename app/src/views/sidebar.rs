//! The collapsible workspace sidebar: collections, folders and requests as a virtual tree.

use std::borrow::Cow;
use std::f32::consts::FRAC_PI_2;

use rune::{
    Cursor, Drag, El, GrowthSpec, Key, KeyEvent, Phase, ScrollSpec, Tx, col, el, icon, row, text,
    text_input,
};
use rune_kit::{MenuItem, TreeRow, context_menu as build_context_menu, glyphs};

use crate::commands::CommandId;
use crate::effects;
use crate::state::{Action, State};
use crate::theme::{alpha, layout, sidebar as sidebar_theme};

use crate::sidebar::DropSide;
use crate::workspace::{Node, TREE_KEY, label};

use super::{Clearance, keycaps};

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

pub fn context_menu_layer(s: &State, layers: &mut Vec<El>) {
    if let Some(point) = s.sidebar.context_point {
        // A collection can be duplicated, renamed and deleted, but not cut or copied.
        let collection = s
            .sidebar
            .context_target
            .as_deref()
            .and_then(|id| s.sidebar.tree.get(id))
            .is_some_and(|node| node.kind == crate::workspace::Kind::Collection);
        let trigger =
            build_context_menu("sidebar-request-context", el().size(0.0, 0.0), Some(point))
                .item(
                    MenuItem::new("Duplicate")
                        .shortcut(menu_shortcut(CommandId::DuplicateItem))
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::DuplicateContextRequest, tx)
                        }),
                )
                .separator()
                .item(
                    MenuItem::new("Cut")
                        .shortcut(menu_shortcut(CommandId::CutItem))
                        .disabled(collection)
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::CutItem, tx)
                        }),
                )
                .item(
                    MenuItem::new("Copy")
                        .shortcut(menu_shortcut(CommandId::CopyItem))
                        .disabled(collection)
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::CopyItem, tx)
                        }),
                )
                .item(
                    MenuItem::new("Paste")
                        .shortcut(menu_shortcut(CommandId::PasteItem))
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::PasteItem, tx)
                        }),
                )
                .separator()
                .item(
                    MenuItem::new("Rename")
                        .shortcut(menu_shortcut(CommandId::RenameItem))
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::RenameContextRequest, tx)
                        }),
                )
                .item(
                    MenuItem::new("Delete")
                        .shortcut(menu_shortcut(CommandId::DeleteItem))
                        .danger(true)
                        .on_select_tx(|s: &mut State, tx| {
                            effects::dispatch(s, Action::DeleteContextRequest, tx)
                        }),
                )
                .on_close(|s: &mut State| crate::sidebar::close_context_menu(s))
                .build(&s.kit, layers);
        layers.push(trigger);
    }
}

/// The chord a context menu row shows, read from the command registry so a row can never
/// advertise a shortcut that does not work.
fn menu_shortcut(id: CommandId) -> String {
    crate::commands::chord_labels(id)
        .into_iter()
        .next()
        .unwrap_or_default()
}

fn panel(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    let mut body = col()
        .key("sidebar")
        .role("navigation")
        .label("Workspace")
        .h_full()
        .fill(t.surface)
        // No divider under the header: the main column's hairline sits at the bottom of the
        // tab strip + URL bar, lower than this header, and two offset rules read as a glitch.
        .child(header(s, clearance));
    if s.sidebar.loaded && !crate::sidebar::is_empty(s) {
        body = body.child(filter_field(s));
    }
    body = body.child(tree(s));
    if !s.sidebar.loaded && s.paths.is_some() {
        body = body.child(loading_hint(s));
    } else if crate::sidebar::is_empty(s) && s.sidebar.loaded {
        body = body.child(empty_hint(s));
    }
    body
}

/// The first frame or two, while the workspace is read on a worker: never a blank panel.
fn loading_hint(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-loading")
        .w_full()
        .px(t.spacing.large)
        .py(t.spacing.large)
        .gap(t.spacing.small)
        .center_y()
        .child(
            text("Loading collections…")
                .font(t.fonts.small)
                .color(t.text_faint),
        )
}

fn filter_field(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-filter-row")
        .w_full()
        .px(t.spacing.small)
        .pb(t.spacing.x_small)
        .child(
            row()
                .key("sidebar-search")
                .w_full()
                .h(sidebar_theme::SEARCH_HEIGHT)
                .px(t.spacing.small)
                .gap(sidebar_theme::SEARCH_GAP)
                .center_y()
                .radius(t.radii.small)
                .fill(t.bg)
                .border(
                    t.metrics.hairline_border_width,
                    if s.sidebar.filter.focused {
                        t.focus_ring
                    } else {
                        t.border
                    },
                )
                .child(icon(&glyphs::SEARCH, sidebar_theme::SEARCH_ICON).color(t.text_faint))
                .child(
                    text_input(&s.sidebar.filter, t.fonts.small)
                        .key("sidebar-filter")
                        .label("Search requests")
                        .placeholder("Search", t.text_faint)
                        .single_line()
                        .grow(1.0)
                        .min_w(0.0)
                        .color(t.text)
                        .caret(t.text, t.selection)
                        .on_edit(|s: &mut State| &mut s.sidebar.filter)
                        .on_input_change(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::SidebarFilter, tx)
                        })
                        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                            if ev.key != Key::Escape {
                                return false;
                            }
                            s.sidebar.filter = rune::TextEdit::new("");
                            s.sidebar.filter.focused = false;
                            s.sidebar.keys = true;
                            effects::dispatch(s, Action::SidebarFilter, tx);
                            true
                        }),
                ),
        )
}

fn header(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-header")
        .w_full()
        .h(layout::TITLEBAR)
        .pl(clearance.leading)
        .pr(t.spacing.small)
        .center_y()
        .window_drag()
        .gap(sidebar_theme::HEADER_ACTION_GAP)
        .child(
            text("Collections")
                .font(t.fonts.small_medium)
                .color(t.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(header_action(
            s,
            "sidebar-import",
            "Import",
            "Import…",
            &IMPORT,
            CommandId::ImportPostman,
        ))
        .child(header_action(
            s,
            "sidebar-new-folder",
            "New folder",
            "New folder (⌘⇧N)",
            &FOLDER_PLUS,
            CommandId::NewFolder,
        ))
        .child(header_action(
            s,
            "sidebar-new-request",
            "New request",
            "New request (⌘N)",
            &PLUS,
            CommandId::NewRequest,
        ))
}

/// One header action button: the same square, radius, hover, focus ring and glyph size for
/// every action, so the set reads as one control group.
fn header_action(
    s: &State,
    key: &str,
    label: &'static str,
    help: &'static str,
    glyph: &'static rune::Icon,
    id: CommandId,
) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .help(help)
        .size(sidebar_theme::HEADER_ACTION, sidebar_theme::HEADER_ACTION)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(icon(glyph, sidebar_theme::HEADER_ACTION_ICON).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}

// The header's icons share one 16 pt grid and one stroke weight, so they match.

/// Import: an arrow dropping into a tray.
static IMPORT: rune::Icon = rune::Icon {
    name: "import",
    view: 16.0,
    body: r#"<path d="M8 2.5v6.5M8 9 5.75 6.75M8 9l2.25-2.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3 10.5v1.75c0 .41.34.75.75.75h8.5c.41 0 .75-.34.75-.75V10.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#,
};

/// A folder with a plus.
static FOLDER_PLUS: rune::Icon = rune::Icon {
    name: "folder-plus",
    view: 16.0,
    body: r#"<path d="M2.5 5c0-.83.67-1.5 1.5-1.5H6l1.5 1.5h6c.83 0 1.5.67 1.5 1.5v5c0 .83-.67 1.5-1.5 1.5h-9C3.17 13 2.5 12.33 2.5 11.5V5z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/><path d="M8 7.25v3.5M6.25 9h3.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};

/// A plain plus, drawn like the other icons instead of a heavier text glyph.
static PLUS: rune::Icon = rune::Icon {
    name: "plus",
    view: 16.0,
    body: r#"<path d="M8 3.5v9M3.5 8h9" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
};

/// The row following the pointer while a request is dragged.
pub fn drag_ghost(s: &State) -> Option<El> {
    let [x, y] = s.sidebar.drag_point?;
    let source = s.sidebar.drag_source.as_deref()?;
    let node = s.sidebar.tree.get(source)?;
    let t = &s.theme;
    Some(
        row()
            .key("sidebar-drag-ghost")
            .absolute(x / s.zoom + 14.0, y / s.zoom + 6.0)
            .h(t.metrics.sidebar_row_height)
            .px(t.spacing.small)
            .gap(t.spacing.x_small)
            .center_y()
            .radius(t.radii.small)
            .fill(t.surface_raised)
            .border(1.0, t.border)
            .opacity(0.94)
            .a11y_hidden()
            .child(lead(s, node))
            .child(
                text(node.name.clone())
                    .font(t.fonts.ui_medium)
                    .color(t.text)
                    .truncate(),
            ),
    )
}

fn grip(s: &State) -> El {
    let t = &s.theme;
    let width = s.sidebar.pane.width();
    let min = s.sidebar.pane.min_width();
    let max = s.sidebar.pane.max_width();
    let step = t.metrics.resize_step;
    row()
        .key("sidebar-grip")
        .role("separator")
        .label("Resize sidebar")
        .description("Left and Right resize; Enter or Home resets")
        .a11y_value(format!("{width:.0} px"))
        .range_value(f64::from(width), f64::from(min), f64::from(max))
        .range_step(f64::from(step))
        .w(t.metrics.sidebar_grip_width)
        .h_full()
        .justify_center()
        .cursor(Cursor::ResizeColumn)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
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
        .on_step(move |s: &mut State, delta: i32, tx: &mut Tx| {
            let next = s.sidebar.pane.width() + delta as f32 * step;
            effects::dispatch(s, Action::SidebarWidth(next), tx);
            effects::dispatch(s, Action::SidebarWidthSettled, tx);
        })
        .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if !matches!(ev.key, Key::Enter | Key::Home) {
                return false;
            }
            effects::dispatch(s, Action::SidebarWidthReset, tx);
            true
        })
        .on_double_press_tx(|s, tx| effects::dispatch(s, Action::SidebarWidthReset, tx))
}

fn tree(s: &State) -> El {
    let t = &s.theme;
    let model = &s.sidebar.tree;
    let count = model.visible_len();
    let rows = col()
        .key("rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            t.metrics.sidebar_row_height,
            |s: &State, i| Cow::Borrowed(s.sidebar.tree.visible_id(i).unwrap_or_default()),
            build_row,
        );
    let mut viewport = col()
        .key("viewport")
        .w_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .padding(t.spacing.small)
        .child(rows);
    let no_matches = model.is_filtering() && count == 0;
    if let Some(line) = drop_indicator(s, t) {
        viewport = viewport.child(line);
    }
    let viewport = if crate::sidebar::is_empty(s) {
        viewport.h(count as f32 * t.metrics.sidebar_row_height + 2.0 * t.spacing.small)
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
            // Focus on the tree is what lets the row highlight and the sidebar chords show;
            // Tab is the one key that leaves it.
            s.sidebar.keys = ev.key != Key::Tab;
            match s.sidebar.tree.handle_key(ev, label, tx) {
                rune_kit::TreeKey::Ignored => false,
                rune_kit::TreeKey::Handled => true,
                rune_kit::TreeKey::Open(id) => {
                    effects::dispatch(s, Action::TreeKey(id), tx);
                    true
                }
            }
        });
    if no_matches {
        root = root.child(
            text("No matches")
                .key("sidebar-filter-empty")
                .font(t.fonts.small)
                .color(t.text_faint)
                .px(t.spacing.small)
                .pb(t.spacing.x_small),
        );
    }
    root = root.child(viewport);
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
    let drag_target = s.sidebar.drag_target.as_deref() == Some(id.as_str())
        && s.sidebar.drag_source.as_deref() != Some(id.as_str());
    let into_target = drag_target && s.sidebar.drag_side == DropSide::Into;
    let marked = s.sidebar.marked.iter().any(|marked| marked == &id);
    let fill = if active {
        t.selection
    } else if marked {
        t.selection.alpha(alpha::MARKED_ROW)
    } else if into_target {
        t.accent.alpha(alpha::DROP_TARGET)
    } else if drag_target || (r.cursor && s.sidebar.keys) {
        t.hover
    } else {
        t.surface.alpha(alpha::TRANSPARENT)
    };

    let mut line = row()
        .key(id.clone())
        .role("treeitem")
        .label(node.name.clone())
        .w_full()
        .h(t.metrics.sidebar_row_height)
        .pl(r.depth as f32 * t.metrics.sidebar_indent + t.spacing.x_small)
        .pr(t.spacing.small)
        .gap(t.spacing.x_small)
        .center_y()
        .radius(t.radii.small)
        .fill(fill)
        .hover(if active { t.selection } else { t.hover })
        .child(chevron(s, &r))
        .child(lead(s, node));
    if into_target {
        line = line.border(t.metrics.hairline_border_width, t.accent);
    }
    line = if renaming {
        line.child(rename_input(s))
    } else {
        line.child(
            text(node.name.clone())
                .font(if node.is_request() {
                    t.fonts.ui
                } else {
                    t.fonts.ui_medium
                })
                .color(t.text)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
    };
    let click_id = id.clone();
    line = line.on_press_tx(move |s: &mut State, tx: &mut Tx| {
        effects::dispatch(s, Action::ClickNode(click_id.clone()), tx)
    });
    let context_id = id.clone();
    line = line.on_secondary_press(move |s: &mut State, point, tx: &mut Tx| {
        effects::dispatch(
            s,
            Action::SidebarContextMenu {
                id: context_id.clone(),
                point,
            },
            tx,
        )
    });
    if node.is_draggable() {
        let drag_id = id;
        let row_height = t.metrics.sidebar_row_height;
        let dragging = s.sidebar.drag_source.as_deref() == Some(drag_id.as_str());
        line = line
            .opacity(if dragging { 0.4 } else { 1.0 })
            .cursor(Cursor::Grab)
            .on_drag(
                move |s: &mut State, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                    Phase::Down => {
                        effects::dispatch(s, Action::ItemDragStart(drag_id.clone()), tx);
                        effects::dispatch(s, Action::ItemDragPoint(drag.window_point()), tx);
                    }
                    Phase::Move => {
                        effects::dispatch(s, Action::ItemDragPoint(drag.window_point()), tx);
                        let position = i as f32 + drag.y / row_height;
                        let rows = s.sidebar.tree.visible_len();
                        let outside = rows == 0
                            || drag.x < -s.theme.spacing.small
                            || drag.x > s.sidebar.pane.width()
                            || position < -0.5
                            || position >= rows as f32;
                        if outside {
                            effects::dispatch(
                                s,
                                Action::ItemDragTarget {
                                    id: None,
                                    row: None,
                                    side: DropSide::default(),
                                },
                                tx,
                            );
                            return;
                        }
                        let target_row = position.floor().clamp(0.0, (rows - 1) as f32) as usize;
                        let fraction = (position - target_row as f32).clamp(0.0, 1.0);
                        let target = s.sidebar.tree.visible_id(target_row).map(str::to_string);
                        let side = target
                            .as_deref()
                            .and_then(|id| s.sidebar.tree.get(id))
                            .map_or(DropSide::default(), |node| {
                                crate::sidebar::drop_side(fraction, node)
                            });
                        effects::dispatch(
                            s,
                            Action::ItemDragTarget {
                                id: target,
                                row: Some(target_row),
                                side,
                            },
                            tx,
                        );
                    }
                    Phase::Up => effects::dispatch(s, Action::ItemDragEnd(drag.cancelled()), tx),
                },
            );
    }
    line
}

/// The insertion line between rows while an item is dragged, indented to the row's depth.
/// Dropping onto a folder or collection highlights it instead, so no line is drawn there.
fn drop_indicator(s: &State, t: &crate::theme::Theme) -> Option<El> {
    let row = s.sidebar.drag_row?;
    let source = s.sidebar.drag_source.as_deref()?;
    let target = s.sidebar.drag_target.as_deref()?;
    if source == target
        || s.sidebar.drag_side == DropSide::Into
        || !crate::sidebar::drop_is_valid(&s.sidebar.tree, source, target, s.sidebar.drag_side)
    {
        return None;
    }
    let (_, r) = s.sidebar.tree.row(row)?;
    let x = t.spacing.small + t.spacing.x_small + r.depth as f32 * t.metrics.sidebar_indent;
    let y = t.spacing.small
        + row as f32 * t.metrics.sidebar_row_height
        + if s.sidebar.drag_side == DropSide::After {
            t.metrics.sidebar_row_height
        } else {
            0.0
        };
    Some(
        el().key("sidebar-drop-indicator")
            .pin(Some(x), Some(y - 1.0), Some(0.0), None)
            .h(2.0)
            .fill(t.accent)
            .radius(1.0)
            .a11y_hidden(),
    )
}

fn chevron(s: &State, r: &TreeRow<'_>) -> El {
    let t = &s.theme;
    let lane = el()
        .size(
            t.metrics.sidebar_chevron_lane,
            t.metrics.sidebar_chevron_lane,
        )
        .center()
        .a11y_hidden();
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
                .w(t.metrics.sidebar_tag_width)
                .h(18.0)
                .center()
                .radius(t.radii.small)
                .fill(color.alpha(alpha::METHOD_TAG))
                .child(text(method.as_str()).font(t.fonts.tag).color(color))
        }
        None => el().w(0.0),
    }
}

fn rename_input(s: &State) -> El {
    let t = &s.theme;
    text_input(&s.sidebar.rename_edit, t.fonts.ui)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("rename-input")
        .label("Rename")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .radius(t.radii.small)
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
    col()
        .key("sidebar-empty")
        .w_full()
        .px(t.spacing.large)
        .py(t.spacing.large)
        .gap(t.spacing.small)
        .child(
            text("No requests yet")
                .font(t.fonts.ui_medium)
                .color(t.text),
        )
        .child(
            text("Create one to get started.")
                .font(t.fonts.small)
                .color(t.text_faint)
                .pb(t.spacing.small),
        )
        .child(hint_action(
            s,
            "sidebar-empty-new-request",
            "New request",
            CommandId::NewRequest,
        ))
        .child(hint_action(
            s,
            "sidebar-empty-new-folder",
            "New folder",
            CommandId::NewFolder,
        ))
}

/// An action row in the empty hint: a real button with its keycap, not just a tip.
fn hint_action(s: &State, key: &str, label: &'static str, id: CommandId) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .h(t.metrics.sidebar_row_height)
        .px(t.spacing.small)
        .center_y()
        .gap(t.spacing.small)
        .radius(t.radii.small)
        .fill(t.surface_raised)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(
            text(label)
                .font(t.fonts.small_medium)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(keycaps(t, id))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}

#[cfg(test)]
mod tests {
    // The old short-method test moved with the behaviour: badges now show the full method
    // name from AX-07, so there is nothing left to shorten.
}
