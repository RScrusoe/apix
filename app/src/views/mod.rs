//! Window composition and the small pieces several views share.

mod ai_panel;
mod body_viewer;
mod cheat_sheet;
mod confirm_delete;
mod empty;
mod environment;
mod error;
mod find;
mod headers;
mod history;
mod palette;
mod preferences;
mod request_editor;
mod request_history;
mod response;
mod sidebar;
mod tabs;
mod timing;
mod toast;
mod trash;
mod url_bar;

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};

use apix_core::Method;
use rune::{Align, Side};
use rune_kit::{PopupItem, PopupList};

use crate::commands::{self, CommandId};
use crate::effects;
use crate::state::{Action, State};
use crate::theme::{Theme, layout};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.theme;
    let [window_width, window_height] = cx
        .layout_size("root")
        .unwrap_or([layout::DEFAULT_WINDOW_WIDTH, layout::DEFAULT_WINDOW_HEIGHT]);
    // Overlays live inside the zoom frame, which is laid out at the window size divided by the
    // zoom, so their available height is the zoomed one.
    let frame_height = window_height / s.zoom;
    let panel_height = overlay_height(frame_height);
    // The band the traffic lights live in is in window points; keep it as tall as the zoomed
    // titlebar row so the controls stay centred on it.
    cx.titlebar_height(layout::TITLEBAR * s.zoom.max(1.0));
    let clearance = window_controls_clearance(cx, &s.theme, s.zoom);
    let sidebar_open = s.sidebar.pane.is_open();
    let main_clearance = Clearance {
        leading: if sidebar_open {
            t.spacing.large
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
        .child(tabs::view(s, main_clearance))
        .child(url_bar::view(s, main_clearance))
        .child(hairline(t))
        .child(request_editor::view(s, frame_height))
        .child(request_resize_grip(s))
        .child(response::view(s));
    let mut app = row()
        .key("app")
        .fill(t.bg)
        .child(sidebar::view(s, clearance))
        .child(main);
    if s.ai.open && !s.prefs.ai_disabled {
        app = app.child(ai_panel::view(s));
    }
    let base = app;

    let mut layers = Vec::new();
    if s.palette.is_some() {
        layers.extend(palette::view(s, panel_height));
    }
    if s.cheat_sheet {
        layers.extend(cheat_sheet::view(s, panel_height));
    }
    if s.preferences {
        layers.extend(preferences::view(s, panel_height));
    }
    if s.environment_editor {
        layers.extend(environment::view(s, panel_height));
    }
    if s.trash_open {
        layers.extend(trash::view(s, panel_height));
    }
    if s.request_history_open {
        layers.extend(request_history::view(s, panel_height));
    }
    if !s.sidebar.confirm_delete.is_empty() {
        layers.extend(confirm_delete::view(s, panel_height));
    }
    sidebar::context_menu_layer(s, &mut layers);
    if s.history_menu {
        let menu_height = (frame_height - layout::TITLEBAR - 74.0 - 24.0).max(160.0);
        layers.extend(history::menu(s, menu_height));
    }
    PopupList::new("method-menu", "method")
        .open(s.method_menu)
        .side(Side::Bottom)
        .align(Align::Start)
        .width(t.metrics.method_menu_width)
        .items(
            Method::COMMON
                .iter()
                .map(|method| PopupItem::new(method.as_str(), method.as_str())),
        )
        .active(Some(s.method_menu_active))
        .on_choose(|s: &mut State, id, tx| {
            effects::dispatch(s, Action::SetMethod(Method::parse(id)), tx)
        })
        .on_close(|s: &mut State| s.method_menu = false)
        .build(&s.kit, &mut layers);
    PopupList::new("body-mode-menu", "body-mode-select")
        .open(s.body_mode_menu)
        .side(Side::Bottom)
        .align(Align::Start)
        .width(180.0)
        .items(
            crate::request_editor::BodyMode::ALL
                .into_iter()
                .map(|mode| PopupItem::new(mode.label(), mode.label())),
        )
        .on_choose(|s: &mut State, id, tx| {
            let mode = crate::request_editor::BodyMode::ALL
                .into_iter()
                .find(|mode| mode.label() == id)
                .unwrap_or(crate::request_editor::BodyMode::None);
            effects::dispatch(s, Action::SetBodyMode(mode), tx)
        })
        .on_close(|s: &mut State| s.body_mode_menu = false)
        .build(&s.kit, &mut layers);
    const CONTENT_TYPES: [&str; 6] = [
        "application/json",
        "text/plain",
        "application/xml",
        "text/html",
        "application/x-www-form-urlencoded",
        "application/octet-stream",
    ];
    PopupList::new("content-type-menu", "body-content-type-select")
        .open(
            s.content_type_menu
                && matches!(
                    s.draft.body.mode,
                    crate::request_editor::BodyMode::Raw | crate::request_editor::BodyMode::Binary
                ),
        )
        .side(Side::Bottom)
        .align(Align::Start)
        .width(300.0)
        .items(
            CONTENT_TYPES
                .into_iter()
                .map(|kind| PopupItem::new(kind, kind)),
        )
        .on_choose(|s: &mut State, id, tx| {
            effects::dispatch(s, Action::SetContentType(id.to_owned()), tx)
        })
        .on_close(|s: &mut State| s.content_type_menu = false)
        .build(&s.kit, &mut layers);
    const AI_MODELS: [(&str, &str); 4] = [
        ("Default model", "default"),
        ("Sonnet", "sonnet"),
        ("Opus", "opus"),
        ("Haiku", "haiku"),
    ];
    let active_model =
        s.ai.model_choice
            .as_deref()
            .and_then(|choice| AI_MODELS.iter().position(|(_, value)| *value == choice));
    PopupList::new("ai-model-menu", "ai-model-chip")
        .open(s.ai.open && s.ai.model_menu && !s.prefs.ai_disabled)
        .side(Side::Top)
        .align(Align::Start)
        .width(200.0)
        .items(
            AI_MODELS
                .into_iter()
                .map(|(label, value)| PopupItem::new(value, label)),
        )
        .active(active_model)
        .on_choose(|s: &mut State, id, tx| {
            let choice = (id != "default").then(|| id.to_string());
            effects::dispatch(s, Action::AiModelSelect(choice), tx)
        })
        .on_close(|s: &mut State| s.ai.model_menu = false)
        .build(&s.kit, &mut layers);
    const HEADER_CONTENT_TYPES: [&str; 9] = [
        "application/json",
        "application/xml",
        "application/graphql-response+json",
        "application/x-www-form-urlencoded",
        "application/vnd.api+json",
        "application/problem+json",
        "text/plain",
        "text/html",
        "text/csv",
    ];
    for (index, header) in s.draft.headers.iter().enumerate() {
        if header.name.text.eq_ignore_ascii_case("content-type") {
            PopupList::new(
                format!("content-type-header-menu-{index}"),
                format!("header-content-type-suggest-{index}"),
            )
            .open(s.content_type_header_menu == Some(index))
            .side(Side::Bottom)
            .align(Align::Start)
            .width(crate::theme::request_editor::CONTENT_TYPE_MENU_WIDTH)
            .items(
                HEADER_CONTENT_TYPES
                    .into_iter()
                    .map(|kind| PopupItem::new(kind, kind)),
            )
            .on_choose(move |s: &mut State, id, tx| {
                effects::dispatch(
                    s,
                    Action::SetHeaderContentType {
                        index,
                        value: id.to_owned(),
                    },
                    tx,
                )
            })
            .on_close(|s: &mut State| s.content_type_header_menu = None)
            .build(&s.kit, &mut layers);
        }
    }
    if s.notice.is_some() {
        layers.push(toast::view(s));
    }
    if let Some(ghost) = sidebar::drag_ghost(s) {
        layers.push(ghost);
    }
    let root = el().key("root").w_full().h_full();
    if s.zoom == 1.0 {
        return root.child(base.w_full().h_full()).children(layers);
    }
    // `scale` draws bigger or smaller but keeps the layout size, so the frame is laid out at
    // the window size divided by the zoom: scaling it back fills the window exactly, and the
    // content reflows at the zoomed size instead of being clipped. It sits out of flow so
    // flexbox can't shrink a frame larger than the window when zooming out.
    let frame_width = window_width / s.zoom;
    let (left, top) = (
        (window_width - frame_width) / 2.0,
        (window_height - frame_height) / 2.0,
    );
    root.child(
        el().key("zoom-frame")
            .absolute(left, top)
            .w(frame_width)
            .h(frame_height)
            .scale(s.zoom)
            .child(base.w_full().h_full())
            .children(layers),
    )
}

fn request_resize_grip(s: &State) -> El {
    row()
        .key("request-response-resize-grip")
        .role("separator")
        .label("Resize request and response panels")
        .w_full()
        .h(crate::theme::request_editor::RESIZE_GRIP_HEIGHT)
        .justify_center()
        .cursor(Cursor::ResizeRow)
        .child(el().w_full().h(1.0).fill(s.theme.border))
        .on_drag(
            |s: &mut State, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                Phase::Down => drag.data = s.request_editor_height,
                Phase::Move => {
                    tx.instant();
                    effects::dispatch(s, Action::RequestEditorHeight(drag.data + drag.dy), tx);
                }
                Phase::Up => {
                    if drag.cancelled() {
                        effects::dispatch(s, Action::RequestEditorHeight(drag.data), tx);
                    } else {
                        effects::dispatch(s, Action::RequestEditorHeightSettled, tx);
                    }
                }
            },
        )
}

/// Space the window's own controls take at each end of the titlebar band. Whichever pane sits
/// left-most (the sidebar when open, else the top bar) pads its leading edge by `leading`.
#[derive(Clone, Copy)]
pub(crate) struct Clearance {
    pub leading: f32,
    pub trailing: f32,
}

pub(crate) fn window_controls_clearance(cx: &Cx<State>, t: &Theme, zoom: f32) -> Clearance {
    let insets = cx.chrome_insets();
    // The window's controls don't zoom, so the padding (in scaled layout points) divides by it.
    let edge = |controls: f32| {
        let points = if controls > 0.0 {
            controls + t.spacing.medium
        } else {
            t.spacing.large
        };
        points / zoom
    };
    Clearance {
        leading: edge(insets.leading),
        trailing: edge(insets.trailing),
    }
}

pub(crate) fn hairline(t: &Theme) -> El {
    el().h(1.0).w_full().fill(t.border)
}

/// Where overlays start below the top of the window, and the margin they keep from its edges.
const OVERLAY_TOP: f32 = 96.0;
const OVERLAY_MARGIN: f32 = 24.0;

/// The height an overlay panel may use: the window below the top offset, minus the margin, so a
/// panel never runs past the window edge whatever the window size or zoom.
pub(crate) fn overlay_height(window_height: f32) -> f32 {
    (window_height - OVERLAY_TOP - OVERLAY_MARGIN).max(240.0)
}

/// A dimmed overlay with a panel near the top, as palettes and sheets are placed.
pub(crate) fn overlay(t: &Theme, key: &str, panel: El, max_height: f32) -> [El; 2] {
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
        .pt(OVERLAY_TOP)
        .justify_center()
        .items_start()
        .child(panel.max_h(max_height));
    [scrim, layer]
}

fn keycap(t: &Theme, label: &str) -> El {
    row()
        .px(6.0)
        .h(20.0)
        .min_w(20.0)
        .center()
        .radius(t.radii.small)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(text(label).font(t.fonts.keycap).color(t.text_muted))
}

pub(crate) fn keycaps(t: &Theme, id: CommandId) -> El {
    row().gap(t.spacing.x_small).center_y().children(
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
