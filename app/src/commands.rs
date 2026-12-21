//! The single registry of commands. Keyboard dispatch, the command palette and the cheat sheet
//! all read from `REGISTRY`, so a chord can never be listed without working, or vice versa.

use std::sync::OnceLock;

use rune::{KeyEvent, Keybind, Tx};

use crate::effects;
use crate::state::{Action, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandId {
    Send,
    Retry,
    PasteCurl,
    Cancel,
    FocusUrl,
    NextMethod,
    PrevMethod,
    CopyBody,
    CopyAsCurl,
    SaveBody,
    ImportPostman,
    ExportPostman,
    ToggleWrap,
    Find,
    FindNext,
    FindPrevious,
    Palette,
    /// The palette scoped to requests, for jumping straight to one.
    PaletteRequests,
    CheatSheet,
    ToggleSidebar,
    NewTab,
    CloseTab,
    DuplicateTab,
    /// Switches to tab `n`, counting from 1.
    SelectTab(usize),
    ReopenTab,
    SaveRequest,
    NextTab,
    PrevTab,
    FocusSidebar,
    NewRequest,
    NewFolder,
    RenameItem,
    DeleteItem,
    CopyItem,
    CutItem,
    PasteItem,
    DuplicateItem,
    CollapseAll,
    CollapseChildren,
    HistoryPrev,
    HistoryNext,
    Environments,
    OpenTrash,
    OpenRequestHistory,
    Preferences,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    AiToggle,
    AiCancel,
    AiNewChat,
    ResetRequestEditorHeight,
    ResetSidebarWidth,
    ResetAiPanelWidth,
    FoldAll,
    UnfoldAll,
    TogglePreviousResponse,
    FormatBody,
}

impl CommandId {
    /// Commands that belong to the AI feature, hidden when it is disabled.
    pub fn is_ai(self) -> bool {
        matches!(
            self,
            CommandId::AiToggle
                | CommandId::AiCancel
                | CommandId::AiNewChat
                | CommandId::ResetAiPanelWidth
        )
    }
}

/// What a command is about: the palette and the cheat sheet both group by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandGroup {
    Request,
    Response,
    Tabs,
    Navigation,
    Edit,
    Ai,
}

impl CommandGroup {
    /// Every group, in the order the cheat sheet and the palette show them.
    pub const ALL: [CommandGroup; 6] = [
        CommandGroup::Request,
        CommandGroup::Response,
        CommandGroup::Tabs,
        CommandGroup::Navigation,
        CommandGroup::Edit,
        CommandGroup::Ai,
    ];

    pub fn title(self) -> &'static str {
        match self {
            CommandGroup::Request => "Request",
            CommandGroup::Response => "Response",
            CommandGroup::Tabs => "Tabs",
            CommandGroup::Navigation => "Navigation",
            CommandGroup::Edit => "Edit",
            CommandGroup::Ai => "AI",
        }
    }
}

pub struct Command {
    pub id: CommandId,
    pub title: &'static str,
    pub group: CommandGroup,
    /// Alternatives separated by commas; the first one is the one shown first.
    pub keys: &'static str,
    pub enabled: fn(&State) -> bool,
    /// Overlay toggles stay live while an overlay is open; everything else waits behind it.
    pub works_in_overlay: bool,
    /// Only while the tree has focus or nothing does, so text fields keep their own chords.
    pub sidebar_only: bool,
}

fn always(_: &State) -> bool {
    true
}

fn can_save(s: &State) -> bool {
    s.open.is_some() || s.has_url()
}

fn can_send(s: &State) -> bool {
    !s.is_sending() && s.has_url()
}

fn is_sending(s: &State) -> bool {
    s.is_sending()
}

fn has_workspace(s: &State) -> bool {
    s.sidebar.loaded && !s.sidebar.tree.is_empty()
}

fn has_selection(s: &State) -> bool {
    s.sidebar.cursor().is_some()
}

/// The sidebar owns the keyboard, so ⌘C/⌘X/⌘V don't take plain text copy away.
fn tree_selected(s: &State) -> bool {
    s.sidebar.keys && has_selection(s)
}

fn can_paste(s: &State) -> bool {
    s.sidebar.keys && s.sidebar.clipboard.is_some()
}

fn has_older(s: &State) -> bool {
    s.history.can_step(true)
}

fn has_newer(s: &State) -> bool {
    s.history.can_step(false)
}

fn has_response(s: &State) -> bool {
    s.reply().is_some()
}

/// The last finished reply is kept for the disclosure under an error or a re-send.
fn has_previous_response(s: &State) -> bool {
    s.previous.is_some()
}

/// There is something for find to search: a response, or the request body being edited.
fn can_find(s: &State) -> bool {
    s.reply().is_some() || !s.draft.body.raw.text.trim().is_empty()
}

fn find_open(s: &State) -> bool {
    s.find.open
}

fn multiple_tabs(s: &State) -> bool {
    s.tabs.len() > 1
}

fn tab_exists<const N: usize>(s: &State) -> bool {
    s.tabs.len() >= N
}

fn has_closed_tabs(s: &State) -> bool {
    !s.closed_tabs.is_empty()
}

pub const REGISTRY: &[Command] = &[
    Command {
        id: CommandId::Send,
        group: CommandGroup::Request,
        title: "Send request",
        keys: "mod+enter",
        enabled: can_send,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Retry,
        group: CommandGroup::Request,
        title: "Retry request",
        keys: "mod+r",
        enabled: can_send,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PasteCurl,
        group: CommandGroup::Request,
        title: "Paste cURL",
        keys: "mod+shift+v",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Cancel,
        group: CommandGroup::Request,
        title: "Cancel request",
        keys: "mod+., escape",
        enabled: is_sending,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FocusUrl,
        group: CommandGroup::Navigation,
        title: "Focus URL",
        keys: "mod+l",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NextMethod,
        group: CommandGroup::Request,
        title: "Next method",
        keys: "mod+m",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PrevMethod,
        group: CommandGroup::Request,
        title: "Previous method",
        keys: "mod+shift+m",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CopyBody,
        group: CommandGroup::Response,
        title: "Copy response body",
        keys: "mod+shift+c",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CopyAsCurl,
        group: CommandGroup::Request,
        title: "Copy request as cURL (redacted)",
        keys: "alt+cmd+c",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SaveBody,
        group: CommandGroup::Response,
        title: "Save response body",
        keys: "mod+shift+s",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ImportPostman,
        group: CommandGroup::Edit,
        title: "Import Postman collection",
        keys: "mod+shift+i",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ExportPostman,
        group: CommandGroup::Edit,
        title: "Export Postman collection",
        keys: "mod+shift+e",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ToggleWrap,
        group: CommandGroup::Response,
        title: "Toggle line wrap",
        keys: "alt+cmd+z",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Find,
        group: CommandGroup::Response,
        title: "Find",
        keys: "mod+f",
        enabled: can_find,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FindNext,
        group: CommandGroup::Response,
        title: "Next match",
        keys: "mod+g",
        enabled: find_open,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FindPrevious,
        group: CommandGroup::Response,
        title: "Previous match",
        keys: "mod+shift+g",
        enabled: find_open,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Palette,
        group: CommandGroup::Navigation,
        title: "Command palette",
        keys: "mod+k",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PaletteRequests,
        group: CommandGroup::Navigation,
        title: "Jump to request",
        keys: "mod+p",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CheatSheet,
        group: CommandGroup::Navigation,
        title: "Keyboard shortcuts",
        keys: "mod+/",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ToggleSidebar,
        group: CommandGroup::Navigation,
        title: "Toggle sidebar",
        keys: "mod+b",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewTab,
        group: CommandGroup::Tabs,
        title: "New tab",
        keys: "mod+t",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CloseTab,
        group: CommandGroup::Tabs,
        title: "Close tab",
        keys: "mod+w",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::DuplicateTab,
        group: CommandGroup::Tabs,
        title: "Duplicate tab",
        keys: "mod+d",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(1),
        group: CommandGroup::Tabs,
        title: "Switch to tab 1",
        keys: "mod+1",
        enabled: tab_exists::<1>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(2),
        group: CommandGroup::Tabs,
        title: "Switch to tab 2",
        keys: "mod+2",
        enabled: tab_exists::<2>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(3),
        group: CommandGroup::Tabs,
        title: "Switch to tab 3",
        keys: "mod+3",
        enabled: tab_exists::<3>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(4),
        group: CommandGroup::Tabs,
        title: "Switch to tab 4",
        keys: "mod+4",
        enabled: tab_exists::<4>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(5),
        group: CommandGroup::Tabs,
        title: "Switch to tab 5",
        keys: "mod+5",
        enabled: tab_exists::<5>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(6),
        group: CommandGroup::Tabs,
        title: "Switch to tab 6",
        keys: "mod+6",
        enabled: tab_exists::<6>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(7),
        group: CommandGroup::Tabs,
        title: "Switch to tab 7",
        keys: "mod+7",
        enabled: tab_exists::<7>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(8),
        group: CommandGroup::Tabs,
        title: "Switch to tab 8",
        keys: "mod+8",
        enabled: tab_exists::<8>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SelectTab(9),
        group: CommandGroup::Tabs,
        title: "Switch to tab 9",
        keys: "mod+9",
        enabled: tab_exists::<9>,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ReopenTab,
        group: CommandGroup::Tabs,
        title: "Reopen closed tab",
        keys: "mod+shift+t",
        enabled: has_closed_tabs,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SaveRequest,
        group: CommandGroup::Request,
        title: "Save request",
        keys: "mod+s",
        enabled: can_save,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NextTab,
        group: CommandGroup::Tabs,
        title: "Next tab",
        keys: "ctrl+tab",
        enabled: multiple_tabs,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PrevTab,
        group: CommandGroup::Tabs,
        title: "Previous tab",
        keys: "ctrl+shift+tab",
        enabled: multiple_tabs,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FocusSidebar,
        group: CommandGroup::Navigation,
        title: "Focus sidebar",
        keys: "mod+shift+1",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewRequest,
        group: CommandGroup::Request,
        title: "New request",
        keys: "mod+n",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewFolder,
        group: CommandGroup::Edit,
        title: "New folder",
        keys: "mod+shift+n",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::RenameItem,
        group: CommandGroup::Edit,
        title: "Rename selected item",
        keys: "f2",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::DeleteItem,
        group: CommandGroup::Edit,
        title: "Delete selected item",
        keys: "mod+backspace",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CopyItem,
        group: CommandGroup::Edit,
        title: "Copy selected item",
        keys: "mod+c",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CutItem,
        group: CommandGroup::Edit,
        title: "Cut selected item",
        keys: "mod+x",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::PasteItem,
        group: CommandGroup::Edit,
        title: "Paste into selected folder",
        keys: "mod+v",
        enabled: can_paste,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::DuplicateItem,
        group: CommandGroup::Edit,
        title: "Duplicate selected item",
        keys: "mod+shift+d",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CollapseAll,
        group: CommandGroup::Edit,
        title: "Collapse all folders",
        keys: "alt+left",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CollapseChildren,
        group: CommandGroup::Edit,
        title: "Collapse selected and its children",
        keys: "alt+shift+left",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::HistoryPrev,
        group: CommandGroup::Response,
        title: "Older response",
        keys: "mod+[",
        enabled: has_older,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::HistoryNext,
        group: CommandGroup::Response,
        title: "Newer response",
        keys: "mod+]",
        enabled: has_newer,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Environments,
        group: CommandGroup::Navigation,
        title: "Environments",
        keys: "mod+e",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::OpenTrash,
        group: CommandGroup::Navigation,
        title: "Open Trash",
        keys: "mod+shift+backspace",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::OpenRequestHistory,
        group: CommandGroup::Navigation,
        title: "Request history",
        keys: "mod+shift+h",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Preferences,
        group: CommandGroup::Navigation,
        title: "Preferences",
        keys: "mod+comma",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomIn,
        group: CommandGroup::Navigation,
        title: "Zoom in",
        keys: "mod+plus, mod+equal",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomOut,
        group: CommandGroup::Navigation,
        title: "Zoom out",
        keys: "mod+minus",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomReset,
        group: CommandGroup::Navigation,
        title: "Reset zoom",
        keys: "mod+0",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::AiToggle,
        group: CommandGroup::Ai,
        title: "Toggle AI panel",
        keys: "mod+j",
        enabled: ai_enabled,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::AiCancel,
        group: CommandGroup::Ai,
        title: "Stop AI turn",
        keys: "mod+shift+j",
        enabled: |s: &State| ai_thinking(s) && ai_enabled(s),
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::AiNewChat,
        group: CommandGroup::Ai,
        title: "New chat",
        keys: "alt+cmd+j",
        enabled: ai_enabled,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ResetRequestEditorHeight,
        group: CommandGroup::Request,
        title: "Reset request pane height",
        keys: "mod+shift+r",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ResetSidebarWidth,
        group: CommandGroup::Navigation,
        title: "Reset sidebar width",
        keys: "alt+cmd+b",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ResetAiPanelWidth,
        group: CommandGroup::Ai,
        title: "Reset AI panel width",
        keys: "alt+shift+j",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FoldAll,
        group: CommandGroup::Response,
        title: "Fold all blocks",
        keys: "alt+shift+z",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::UnfoldAll,
        group: CommandGroup::Response,
        title: "Unfold all blocks",
        keys: "alt+shift+u",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::TogglePreviousResponse,
        group: CommandGroup::Response,
        title: "Show previous response",
        keys: "alt+shift+p",
        enabled: has_previous_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FormatBody,
        group: CommandGroup::Request,
        title: "Format body",
        keys: "mod+shift+f",
        enabled: has_formattable_body,
        works_in_overlay: false,
        sidebar_only: false,
    },
];

/// The body tab has text the formatter can rewrite.
fn has_formattable_body(s: &State) -> bool {
    match s.draft.body.mode {
        crate::request_editor::BodyMode::Raw => !s.draft.body.raw.text.trim().is_empty(),
        crate::request_editor::BodyMode::Graphql => {
            !s.draft.body.graphql_variables.text.trim().is_empty()
        }
        _ => false,
    }
}

fn ai_thinking(s: &State) -> bool {
    s.ai.is_thinking()
}

fn ai_enabled(s: &State) -> bool {
    !s.prefs.ai_disabled
}

pub fn command(id: CommandId) -> &'static Command {
    REGISTRY
        .iter()
        .find(|command| command.id == id)
        .expect("every CommandId is registered")
}

pub fn is_enabled(s: &State, id: CommandId) -> bool {
    (command(id).enabled)(s)
}

fn keybinds() -> &'static [Keybind] {
    static PARSED: OnceLock<Vec<Keybind>> = OnceLock::new();
    PARSED.get_or_init(|| {
        REGISTRY
            .iter()
            .map(|command| Keybind::new(command.keys))
            .collect()
    })
}

fn keybind(id: CommandId) -> &'static Keybind {
    let at = REGISTRY
        .iter()
        .position(|command| command.id == id)
        .expect("registered");
    &keybinds()[at]
}

/// Every chord of a command as it is drawn on screen, e.g. "⌘." and "⎋".
pub fn chord_labels(id: CommandId) -> Vec<String> {
    keybind(id)
        .chords()
        .iter()
        .map(|chord| chord.label())
        .collect()
}

/// Runs the command bound to `ev`, if any is enabled. Returns whether the key was consumed.
pub fn dispatch(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.method_menu {
        let handled = match (&ev.key, ev.mods.alt, ev.mods.cmd) {
            (rune::Key::Up, false, false) => {
                effects::dispatch(s, Action::MethodMenuMove(-1), tx);
                true
            }
            (rune::Key::Down, false, false) => {
                effects::dispatch(s, Action::MethodMenuMove(1), tx);
                true
            }
            (rune::Key::Enter, false, false) => {
                effects::dispatch(s, Action::MethodMenuChoose, tx);
                true
            }
            (rune::Key::Escape, _, _) => {
                effects::dispatch(s, Action::MethodMenu(false), tx);
                true
            }
            _ => false,
        };
        if handled {
            return true;
        }
    }
    if route_popup(s, ev, tx) {
        return true;
    }
    let overlay_open = s.overlay_open();
    let tree_has_focus = matches!(tx.focused(), None | Some(crate::workspace::TREE_KEY));
    let hit = REGISTRY.iter().find(|command| {
        (!overlay_open || command.works_in_overlay)
            && (!command.sidebar_only || tree_has_focus)
            && (command.enabled)(s)
            && keybind(command.id).matches_tx(ev, tx)
    });
    if let Some(command) = hit {
        if command.id == CommandId::Find && !s.find.open {
            let focused = tx.focused().map(str::to_string);
            s.find.return_to = focused.clone();
            effects::dispatch(s, Action::FindOpen { focused }, tx);
            return true;
        }
        effects::dispatch(s, Action::Run(command.id), tx);
        return true;
    }
    route_to_sidebar(s, ev, tx)
}

/// How many rows the open popup list has, if one is open and takes plain arrow keys. Mirrors
/// the conditions the views use, so a menu that is not drawn never swallows keys.
fn popup_len(s: &State) -> Option<usize> {
    use crate::request_editor::{BodyMode, CONTENT_TYPES};
    if s.body_mode_menu {
        Some(BodyMode::ALL.len())
    } else if (s.content_type_menu && matches!(s.draft.body.mode, BodyMode::Raw | BodyMode::Binary))
        || s.content_type_header_menu.is_some_and(|index| {
            s.draft
                .headers
                .get(index)
                .is_some_and(|header| header.name.text.eq_ignore_ascii_case("content-type"))
        })
    {
        Some(CONTENT_TYPES.len())
    } else if s.ai.open && s.ai.model_menu && !s.prefs.ai_disabled {
        Some(crate::ai::AI_MODELS.len())
    } else if s.history_menu && !s.history.is_empty() {
        Some(s.history.entries().len())
    } else {
        None
    }
}

fn close_popup(s: &mut State) {
    s.close_popups();
}

/// Runs the highlighted popup row through the same action its press runs.
fn choose_popup(s: &mut State, tx: &mut Tx) {
    use crate::request_editor::{BodyMode, CONTENT_TYPES};
    let active = s.popup_active;
    if s.body_mode_menu {
        effects::dispatch(s, Action::SetBodyMode(BodyMode::ALL[active]), tx);
    } else if s.content_type_menu {
        effects::dispatch(
            s,
            Action::SetContentType(CONTENT_TYPES[active].to_owned()),
            tx,
        );
    } else if let Some(index) = s.content_type_header_menu {
        effects::dispatch(
            s,
            Action::SetHeaderContentType {
                index,
                value: CONTENT_TYPES[active].to_owned(),
            },
            tx,
        );
    } else if s.ai.model_menu {
        let value = crate::ai::AI_MODELS[active].1;
        let choice = (value != "default").then(|| value.to_string());
        effects::dispatch(s, Action::AiModelSelect(choice), tx);
    } else if s.history_menu {
        effects::dispatch(s, Action::HistorySelect(active), tx);
    }
}

/// The trigger key and element-key prefix of the open popup, if one is open.
fn popup_keys(s: &State) -> Option<(String, &'static str)> {
    if s.body_mode_menu {
        Some(("body-mode-select".into(), "body-mode-menu"))
    } else if s.content_type_menu {
        Some(("body-content-type-select".into(), "content-type-menu"))
    } else if let Some(index) = s.content_type_header_menu {
        Some((
            format!("header-content-type-suggest-{index}"),
            "content-type-header-menu",
        ))
    } else if s.ai.model_menu {
        Some(("ai-model-chip".into(), "ai-model-menu"))
    } else if s.history_menu {
        Some(("history-chip".into(), "history-menu"))
    } else {
        None
    }
}

/// Whether the focused control belongs to the open popup (its trigger or its own layer):
/// only then do plain arrows and Enter belong to the menu. After Cmd-L or Tab moves focus to
/// a field, they belong to the field again.
fn popup_owns_focus(s: &State, focused: Option<&str>) -> bool {
    let Some(focused) = focused else {
        return false;
    };
    popup_keys(s).is_some_and(|(trigger, prefix)| focused == trigger || focused.starts_with(prefix))
}

/// Up/Down/Home/End move the highlighted row of an open popup list, Enter runs it and Escape
/// closes it. Returns whether the key was taken.
fn route_popup(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(len) = popup_len(s).filter(|&len| len > 0) else {
        return false;
    };
    if matches!(ev.key, rune::Key::Escape) {
        close_popup(s);
        return true;
    }
    if !popup_owns_focus(s, tx.focused()) {
        return false;
    }
    // A command chord (or Tab) takes the keyboard away from the menu: close it and let the
    // key run, so Cmd-L reaches the URL field instead of the next Enter choosing a row.
    if ev.mods.cmd || matches!(ev.key, rune::Key::Tab) {
        close_popup(s);
        return false;
    }
    match (&ev.key, ev.mods.alt, ev.mods.cmd, ev.mods.shift) {
        (rune::Key::Up, false, false, _) => s.popup_active = (s.popup_active + len - 1) % len,
        (rune::Key::Down, false, false, _) => s.popup_active = (s.popup_active + 1) % len,
        (rune::Key::Home, false, false, _) => s.popup_active = 0,
        (rune::Key::End, false, false, _) => s.popup_active = len - 1,
        (rune::Key::Enter, false, false, false) => choose_popup(s, tx),
        _ => return false,
    }
    true
}

/// ⇧⌘1 cannot move rune's focus onto the tree, so while nothing else has focus the sidebar
/// takes the keys itself.
fn route_to_sidebar(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.sidebar.keys || s.overlay_open() || s.sidebar.rename.is_some() || tx.focused().is_some() {
        return false;
    }
    let shifting = ev.mods.shift && matches!(ev.key, rune::Key::Up | rune::Key::Down);
    let before = s.sidebar.tree.cursor().map(str::to_string);
    match s.sidebar.tree.handle_key(ev, crate::workspace::label, tx) {
        rune_kit::TreeKey::Ignored => false,
        rune_kit::TreeKey::Handled => {
            if shifting {
                crate::sidebar::extend_selection(s, before);
            } else if matches!(ev.key, rune::Key::Up | rune::Key::Down) {
                s.sidebar.marked.clear();
            }
            true
        }
        rune_kit::TreeKey::Open(id) => {
            s.sidebar.marked.clear();
            effects::dispatch(s, Action::OpenNode(id), tx);
            true
        }
    }
}

/// Commands whose title contains the query as a subsequence, best match first; registry order
/// when the query is empty.
pub fn ranked(query: &str) -> Vec<&'static Command> {
    let mut scored: Vec<(i32, &'static Command)> = REGISTRY
        .iter()
        .filter_map(|command| match_score(query, command.title).map(|score| (score, command)))
        .collect();
    // Stable: equal scores keep the registry order.
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, command)| command).collect()
}

/// How well `query` names `title`, or `None` when it does not.
///
/// Exact prefix beats a word-start match, which beats the initials of the title's words
/// ("crq" for "Copy Request Query"). A loose subsequence is deliberately not a match:
/// "send" must never match "Collapse selected and its children".
pub fn match_score(query: &str, title: &str) -> Option<i32> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let title_lower = title.to_lowercase();
    if title_lower.starts_with(&query) {
        return Some(1_000);
    }
    let words: Vec<&str> = title_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let query_words: Vec<&str> = query.split_whitespace().collect();
    let first = query_words.first()?;
    if let Some(start) = words.iter().position(|word| word.starts_with(first)) {
        let mut at = start + 1;
        let mut all = true;
        for wanted in &query_words[1..] {
            match words.get(at..).and_then(|rest| {
                rest.iter()
                    .position(|word| word.starts_with(wanted))
                    .map(|offset| at + offset)
            }) {
                Some(found) => at = found + 1,
                None => {
                    all = false;
                    break;
                }
            }
        }
        if all {
            return Some(500 - start as i32);
        }
    }
    let initials: String = words
        .iter()
        .filter_map(|word| word.chars().next())
        .collect();
    let mut remaining = initials.chars();
    let is_initials = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|wanted| remaining.any(|have| have == wanted));
    is_initials.then_some(100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_id_is_registered_exactly_once() {
        let mut ids = vec![
            CommandId::Send,
            CommandId::Retry,
            CommandId::PasteCurl,
            CommandId::Cancel,
            CommandId::FocusUrl,
            CommandId::NextMethod,
            CommandId::PrevMethod,
            CommandId::CopyBody,
            CommandId::CopyAsCurl,
            CommandId::SaveBody,
            CommandId::ImportPostman,
            CommandId::ExportPostman,
            CommandId::ToggleWrap,
            CommandId::Find,
            CommandId::FindNext,
            CommandId::FindPrevious,
            CommandId::Palette,
            CommandId::PaletteRequests,
            CommandId::CheatSheet,
            CommandId::ToggleSidebar,
            CommandId::NewTab,
            CommandId::CloseTab,
            CommandId::DuplicateTab,
            CommandId::SaveRequest,
            CommandId::NextTab,
            CommandId::PrevTab,
            CommandId::FocusSidebar,
            CommandId::NewRequest,
            CommandId::NewFolder,
            CommandId::RenameItem,
            CommandId::DeleteItem,
            CommandId::CopyItem,
            CommandId::CutItem,
            CommandId::PasteItem,
            CommandId::DuplicateItem,
            CommandId::CollapseAll,
            CommandId::CollapseChildren,
            CommandId::HistoryPrev,
            CommandId::HistoryNext,
            CommandId::Environments,
            CommandId::OpenTrash,
            CommandId::OpenRequestHistory,
            CommandId::Preferences,
            CommandId::ZoomIn,
            CommandId::ZoomOut,
            CommandId::ZoomReset,
            CommandId::AiToggle,
            CommandId::AiCancel,
            CommandId::AiNewChat,
            CommandId::ResetRequestEditorHeight,
            CommandId::ResetSidebarWidth,
            CommandId::ResetAiPanelWidth,
            CommandId::FoldAll,
            CommandId::UnfoldAll,
            CommandId::TogglePreviousResponse,
            CommandId::FormatBody,
        ];
        ids.extend((1..=9).map(CommandId::SelectTab));
        ids.push(CommandId::ReopenTab);
        assert_eq!(REGISTRY.len(), ids.len());
        for id in ids {
            assert_eq!(
                REGISTRY.iter().filter(|command| command.id == id).count(),
                1,
                "{id:?}"
            );
        }
    }

    #[test]
    fn every_chord_in_the_registry_parses_and_is_unique() {
        let mut seen = Vec::new();
        for command in REGISTRY {
            let labels = chord_labels(command.id);
            assert!(!labels.is_empty(), "{} has no chord", command.title);
            for label in labels {
                assert!(!seen.contains(&label), "duplicate chord {label}");
                seen.push(label);
            }
        }
    }

    #[test]
    fn chords_render_in_mac_notation() {
        assert_eq!(chord_labels(CommandId::CopyBody), vec!["⇧⌘C"]);
        assert_eq!(chord_labels(CommandId::Send), vec!["⌘↩"]);
    }

    #[test]
    fn an_empty_query_lists_everything_in_registry_order() {
        let ids: Vec<_> = ranked("").iter().map(|command| command.id).collect();
        let registry: Vec<_> = REGISTRY.iter().map(|command| command.id).collect();
        assert_eq!(ids, registry);
    }

    #[test]
    fn matching_is_case_insensitive_but_never_a_loose_subsequence() {
        // "crb" is the initials of "Copy response body"; "CPB" only fits if scattered
        // letters count, which the stricter scorer no longer allows.
        assert!(
            ranked("crb")
                .iter()
                .any(|command| command.id == CommandId::CopyBody)
        );
        assert!(ranked("CPB").is_empty());
        assert!(ranked("zzz").is_empty());
    }

    #[test]
    fn send_ranks_send_request_first() {
        assert_eq!(ranked("send")[0].id, CommandId::Send);
    }

    #[test]
    fn send_does_not_match_collapse_selected() {
        let ids: Vec<_> = ranked("send").iter().map(|command| command.id).collect();
        assert!(ids.contains(&CommandId::Send));
        assert!(!ids.contains(&CommandId::CollapseAll));
        assert!(!ids.contains(&CommandId::CollapseChildren));
    }

    #[test]
    fn word_starts_outrank_scattered_matches() {
        let ids: Vec<_> = ranked("meth").iter().map(|command| command.id).collect();
        assert!(ids.contains(&CommandId::NextMethod) && ids.contains(&CommandId::PrevMethod));
        let first = ranked("fi")[0].id;
        assert!(matches!(first, CommandId::Find), "got {first:?}");
    }

    #[test]
    fn enabled_rules_follow_the_state() {
        let mut s = State::default();
        assert!(!is_enabled(&s, CommandId::Send), "no URL yet");
        assert!(!is_enabled(&s, CommandId::Cancel));
        assert!(!is_enabled(&s, CommandId::CopyBody));
        s.url = rune::TextEdit::new("http://a.test");
        assert!(is_enabled(&s, CommandId::Send));
    }

    #[test]
    fn command_lookup_returns_the_registered_row_for_every_id() {
        for command in REGISTRY {
            let found = super::command(command.id);
            assert_eq!(found.id, command.id);
            assert_eq!(found.title, command.title);
        }
    }

    #[test]
    fn zoom_and_preferences_commands_are_always_available() {
        let s = State::default();
        for id in [
            CommandId::ZoomIn,
            CommandId::ZoomOut,
            CommandId::ZoomReset,
            CommandId::Preferences,
            CommandId::Palette,
            CommandId::PaletteRequests,
            CommandId::CheatSheet,
        ] {
            assert!(is_enabled(&s, id), "{id:?}");
        }
    }

    #[test]
    fn history_navigation_commands_follow_the_history_stack() {
        let mut s = State::default();
        assert!(!is_enabled(&s, CommandId::HistoryPrev));
        assert!(!is_enabled(&s, CommandId::HistoryNext));
        s.history.push(
            crate::history::Entry::new(1, crate::scenes::reply_with_body("{}"), false),
            5,
        );
        assert!(!is_enabled(&s, CommandId::HistoryPrev), "nothing older yet");
        assert!(!is_enabled(&s, CommandId::HistoryNext), "already newest");
        s.history.push(
            crate::history::Entry::new(2, crate::scenes::reply_with_body("{}"), false),
            5,
        );
        assert!(is_enabled(&s, CommandId::HistoryPrev));
        assert!(!is_enabled(&s, CommandId::HistoryNext));
    }

    #[test]
    fn every_command_has_a_non_empty_title_and_a_chord() {
        for command in REGISTRY {
            assert!(!command.title.trim().is_empty(), "{:?}", command.id);
            assert!(!command.keys.trim().is_empty(), "{:?}", command.id);
            assert!(
                !ranked(command.title).is_empty(),
                "the palette can find {:?} by its own title",
                command.id
            );
        }
    }

    #[test]
    fn ranked_matches_are_stable_and_best_first() {
        let first = ranked("request").iter().map(|c| c.id).collect::<Vec<_>>();
        let second = ranked("request").iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(first, second);
        assert_eq!(ranked("send")[0].id, CommandId::Send);
        assert_eq!(ranked("zoom in")[0].id, CommandId::ZoomIn);
    }
}
