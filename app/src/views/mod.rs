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
mod icons;
mod palette;
mod preferences;
mod request_editor;
mod request_history;
mod response;
mod sidebar;
mod tab_row;
mod tabs;
mod timing;
mod toast;
mod trash;
mod url_bar;

use rune::{Cursor, Cx, Drag, El, Key, KeyEvent, Phase, Tx, col, el, row, text};

use apix_core::Method;
use rune::{Align, Side};
use rune_kit::{PopupItem, PopupList};

use crate::ai::{AI_MODELS, AiState};
use crate::commands::{self, CommandId};
use crate::effects;
use crate::request_editor::CONTENT_TYPES;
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
    // The band the traffic lights live in is in window points; keep it symmetric around the
    // one titlebar centre line, zoomed with the row so the controls stay centred on it.
    cx.titlebar_height(2.0 * layout::TITLEBAR_CENTER_Y * s.zoom.max(1.0));
    let clearance = window_controls_clearance(cx, &s.theme, s.zoom);
    let ai_open = s.ai.open && !s.prefs.ai_disabled;
    let sidebar_width = s.sidebar.pane.shown_width();
    // The AI panel gives way first, then the sidebar: both are derived from the window width
    // for this frame only, so widening the window brings them back without touching the saved
    // sidebar preference.
    let sidebar_visible = s.sidebar.pane.is_open()
        && (!ai_open || AiState::sidebar_fits(window_width, sidebar_width));
    let ai_width = AiState::clamp_width(s.ai.width, window_width, sidebar_width);
    let main_clearance = Clearance {
        leading: if sidebar_visible {
            t.spacing.large
        } else {
            clearance.leading
        },
        trailing: clearance.trailing,
    };
    // The URL bar sits below the tab strip, so the traffic lights never overlap it.
    let url_bar_clearance = Clearance {
        leading: t.spacing.large,
        trailing: clearance.trailing,
    };
    let main_width = window_width / s.zoom
        - if sidebar_visible { sidebar_width } else { 0.0 }
        - if ai_open { ai_width } else { 0.0 };
    let compact_url_bar = main_width < layout::COMPACT_URL_BAR_WIDTH;
    // The pane and its resize grip share one height: recomputing it would scan the body twice.
    let request_editor_height = request_editor::height(s, frame_height, main_width);
    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(tabs::view(s, main_clearance))
        .child(url_bar::view(s, url_bar_clearance, compact_url_bar))
        .child(hairline(t))
        .child(request_editor::view(s, request_editor_height, main_width))
        .child(request_resize_grip(s, request_editor_height))
        .child(response::view(s));
    let mut app = row().key("app").fill(t.bg);
    if !(s.sidebar.pane.is_open() && !sidebar_visible) {
        app = app.child(sidebar::view(s, clearance));
    }
    app = app.child(main);
    if ai_open {
        app = app.child(ai_panel::view(s, ai_width));
    }
    let base = app;

    let mut layers = Vec::new();
    if s.find.open {
        layers.push(find::view(s));
    }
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
    if s.empty_trash_confirm {
        layers.extend(confirm_delete::view(s, panel_height));
    }
    sidebar::context_menu_layer(s, &mut layers);
    environment::menu_layer(s, &mut layers);
    headers::menu_layer(s, &mut layers);
    timing::breakdown_layer(s, &mut layers);
    response::truncation_layer(s, &mut layers);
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
        .active(Some(s.popup_active))
        .on_choose(|s: &mut State, id, tx| {
            let mode = crate::request_editor::BodyMode::ALL
                .into_iter()
                .find(|mode| mode.label() == id)
                .unwrap_or(crate::request_editor::BodyMode::None);
            effects::dispatch(s, Action::SetBodyMode(mode), tx)
        })
        .on_close(|s: &mut State| s.body_mode_menu = false)
        .build(&s.kit, &mut layers);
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
        .width(crate::theme::request_editor::CONTENT_TYPE_MENU_WIDTH)
        .items(
            CONTENT_TYPES
                .into_iter()
                .map(|kind| PopupItem::new(kind, kind)),
        )
        .active(Some(s.popup_active))
        .on_choose(|s: &mut State, id, tx| {
            effects::dispatch(s, Action::SetContentType(id.to_owned()), tx)
        })
        .on_close(|s: &mut State| s.content_type_menu = false)
        .build(&s.kit, &mut layers);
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
        .active(Some(s.popup_active))
        .on_choose(|s: &mut State, id, tx| {
            let choice = (id != "default").then(|| id.to_string());
            effects::dispatch(s, Action::AiModelSelect(choice), tx)
        })
        .on_close(|s: &mut State| s.ai.model_menu = false)
        .build(&s.kit, &mut layers);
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
                CONTENT_TYPES
                    .into_iter()
                    .map(|kind| PopupItem::new(kind, kind)),
            )
            .active(Some(s.popup_active))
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
        layers.push(toast::view(s, if ai_open { ai_width } else { 0.0 }));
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

fn request_resize_grip(s: &State, height: f32) -> El {
    let t = &s.theme;
    let step = t.metrics.resize_step;
    let min = crate::theme::request_editor::MIN_HEIGHT;
    let max = crate::theme::request_editor::MAX_HEIGHT;
    row()
        .key("request-response-resize-grip")
        .role("separator")
        .label("Resize request and response panels")
        .description("Up and Down resize; Enter or Home resets")
        .a11y_value(format!("{:.0} px", height.clamp(min, max)))
        .range_value(
            f64::from(height.clamp(min, max)),
            f64::from(min),
            f64::from(max),
        )
        .range_step(f64::from(step))
        .w_full()
        .h(crate::theme::request_editor::RESIZE_GRIP_HEIGHT)
        .justify_center()
        .cursor(Cursor::ResizeRow)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(el().w_full().h(1.0).fill(s.theme.border))
        .on_drag(
            move |s: &mut State, drag: &mut Drag, tx: &mut Tx| match drag.phase {
                Phase::Down => drag.data = height,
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
        .on_step(move |s: &mut State, delta: i32, tx: &mut Tx| {
            // Up moves the divider up, shrinking the request pane above it.
            let next = height - delta as f32 * step;
            effects::dispatch(s, Action::RequestEditorHeight(next), tx);
            effects::dispatch(s, Action::RequestEditorHeightSettled, tx);
        })
        .on_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if !matches!(ev.key, Key::Enter | Key::Home) {
                return false;
            }
            effects::dispatch(s, Action::RequestEditorHeightReset, tx);
            true
        })
        .on_double_press_tx(|s, tx| effects::dispatch(s, Action::RequestEditorHeightReset, tx))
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
