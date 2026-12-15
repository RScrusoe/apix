//! The single registry of commands. Keyboard dispatch, the command palette and the cheat sheet
//! all read from `REGISTRY`, so a chord can never be listed without working, or vice versa.

use std::sync::OnceLock;

use rune::{KeyEvent, Keybind, Tx};

use crate::effects;
use crate::state::{Action, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandId {
    Send,
    Cancel,
    FocusUrl,
    NextMethod,
    PrevMethod,
    CopyBody,
    CopyAsCurl,
    ImportPostman,
    ExportPostman,
    ToggleWrap,
    Find,
    Palette,
    CheatSheet,
    ToggleSidebar,
    NewTab,
    CloseTab,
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
}

impl CommandId {
    /// Commands that belong to the AI feature, hidden when it is disabled.
    pub fn is_ai(self) -> bool {
        matches!(self, CommandId::AiToggle | CommandId::AiCancel)
    }
}

pub struct Command {
    pub id: CommandId,
    pub title: &'static str,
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
    s.sidebar.loaded && s.sidebar.pane.is_open() && !s.sidebar.tree.is_empty()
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

fn multiple_tabs(s: &State) -> bool {
    s.tabs.len() > 1
}

pub const REGISTRY: &[Command] = &[
    Command {
        id: CommandId::Send,
        title: "Send request",
        keys: "mod+enter",
        enabled: can_send,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Cancel,
        title: "Cancel request",
        keys: "mod+., escape",
        enabled: is_sending,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FocusUrl,
        title: "Focus URL",
        keys: "mod+l, mod+2",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NextMethod,
        title: "Next method",
        keys: "mod+m",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PrevMethod,
        title: "Previous method",
        keys: "mod+shift+m",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CopyBody,
        title: "Copy response body",
        keys: "mod+shift+c",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CopyAsCurl,
        title: "Copy request as curl",
        keys: "alt+c",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ImportPostman,
        title: "Import Postman collection",
        keys: "mod+shift+i",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ExportPostman,
        title: "Export Postman collection",
        keys: "mod+shift+e",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ToggleWrap,
        title: "Toggle line wrap",
        keys: "alt+z",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Find,
        title: "Find in response",
        keys: "mod+f",
        enabled: has_response,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Palette,
        title: "Command palette",
        keys: "mod+k",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CheatSheet,
        title: "Keyboard shortcuts",
        keys: "mod+/",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ToggleSidebar,
        title: "Toggle sidebar",
        keys: "mod+b",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewTab,
        title: "New tab",
        keys: "mod+t",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::CloseTab,
        title: "Close tab",
        keys: "mod+w",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::SaveRequest,
        title: "Save request",
        keys: "mod+s",
        enabled: can_save,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NextTab,
        title: "Next tab",
        keys: "ctrl+tab",
        enabled: multiple_tabs,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::PrevTab,
        title: "Previous tab",
        keys: "ctrl+shift+tab",
        enabled: multiple_tabs,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::FocusSidebar,
        title: "Focus sidebar",
        keys: "mod+1",
        enabled: always,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewRequest,
        title: "New request",
        keys: "mod+n",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::NewFolder,
        title: "New folder",
        keys: "mod+shift+n",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::RenameItem,
        title: "Rename selected item",
        keys: "f2",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::DeleteItem,
        title: "Delete selected item",
        keys: "mod+backspace",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CopyItem,
        title: "Copy selected item",
        keys: "mod+c",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CutItem,
        title: "Cut selected item",
        keys: "mod+x",
        enabled: tree_selected,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::PasteItem,
        title: "Paste into selected folder",
        keys: "mod+v",
        enabled: can_paste,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::DuplicateItem,
        title: "Duplicate selected item",
        keys: "mod+d",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CollapseAll,
        title: "Collapse all folders",
        keys: "alt+left",
        enabled: has_workspace,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::CollapseChildren,
        title: "Collapse selected and its children",
        keys: "alt+shift+left",
        enabled: has_selection,
        works_in_overlay: false,
        sidebar_only: true,
    },
    Command {
        id: CommandId::HistoryPrev,
        title: "Older response",
        keys: "mod+[",
        enabled: has_older,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::HistoryNext,
        title: "Newer response",
        keys: "mod+]",
        enabled: has_newer,
        works_in_overlay: false,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Environments,
        title: "Environments",
        keys: "mod+e",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::OpenTrash,
        title: "Open Trash",
        keys: "mod+shift+backspace",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::OpenRequestHistory,
        title: "Request history",
        keys: "mod+shift+h",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::Preferences,
        title: "Preferences",
        keys: "mod+comma",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomIn,
        title: "Zoom in",
        keys: "mod+plus, mod+equal",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomOut,
        title: "Zoom out",
        keys: "mod+minus",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::ZoomReset,
        title: "Reset zoom",
        keys: "mod+0",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::AiToggle,
        title: "Toggle AI panel",
        keys: "mod+j",
        enabled: ai_enabled,
        works_in_overlay: true,
        sidebar_only: false,
    },
    Command {
        id: CommandId::AiCancel,
        title: "Stop AI turn",
        keys: "mod+shift+j",
        enabled: |s: &State| ai_thinking(s) && ai_enabled(s),
        works_in_overlay: true,
        sidebar_only: false,
    },
];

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
    let overlay_open = s.overlay_open();
    let tree_has_focus = matches!(tx.focused(), None | Some(crate::workspace::TREE_KEY));
    let hit = REGISTRY.iter().find(|command| {
        (!overlay_open || command.works_in_overlay)
            && (!command.sidebar_only || tree_has_focus)
            && (command.enabled)(s)
            && keybind(command.id).matches_tx(ev, tx)
    });
    if let Some(command) = hit {
        effects::dispatch(s, Action::Run(command.id), tx);
        return true;
    }
    route_to_sidebar(s, ev, tx)
}

/// ⌘1 cannot move rune's focus onto the tree, so while nothing else has focus the sidebar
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
        .filter_map(|command| fuzzy_score(query, command.title).map(|score| (score, command)))
        .collect();
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    scored.into_iter().map(|(_, command)| command).collect()
}

fn fuzzy_score(query: &str, title: &str) -> Option<i32> {
    let wanted: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if wanted.is_empty() {
        return Some(0);
    }
    let title: Vec<char> = title.chars().flat_map(char::to_lowercase).collect();
    let mut score = 0;
    let mut next = 0;
    let mut previous_hit: Option<usize> = None;
    for &letter in &wanted {
        let at = (next..title.len()).find(|&at| title[at] == letter)?;
        let starts_word = at == 0 || title[at - 1] == ' ';
        score += 10;
        if starts_word {
            score += 15;
        }
        if previous_hit.is_some_and(|prev| prev + 1 == at) {
            score += 8;
        }
        score -= at as i32 / 4;
        previous_hit = Some(at);
        next = at + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_id_is_registered_exactly_once() {
        let ids = [
            CommandId::Send,
            CommandId::Cancel,
            CommandId::FocusUrl,
            CommandId::NextMethod,
            CommandId::PrevMethod,
            CommandId::CopyBody,
            CommandId::CopyAsCurl,
            CommandId::ImportPostman,
            CommandId::ExportPostman,
            CommandId::ToggleWrap,
            CommandId::Find,
            CommandId::Palette,
            CommandId::CheatSheet,
            CommandId::ToggleSidebar,
            CommandId::NewTab,
            CommandId::CloseTab,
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
        ];
        for id in ids {
            assert_eq!(
                REGISTRY.iter().filter(|command| command.id == id).count(),
                1,
                "{id:?}"
            );
        }
        assert_eq!(REGISTRY.len(), ids.len());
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
    fn fuzzy_matching_is_a_case_insensitive_subsequence() {
        let ids: Vec<_> = ranked("CPB").iter().map(|command| command.id).collect();
        assert_eq!(ids, vec![CommandId::CopyBody]);
        assert!(ranked("zzz").is_empty());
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
            crate::history::Entry {
                at: 1,
                reply: crate::scenes::reply_with_body("{}"),
                truncated: false,
            },
            5,
        );
        assert!(!is_enabled(&s, CommandId::HistoryPrev), "nothing older yet");
        assert!(!is_enabled(&s, CommandId::HistoryNext), "already newest");
        s.history.push(
            crate::history::Entry {
                at: 2,
                reply: crate::scenes::reply_with_body("{}"),
                truncated: false,
            },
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
