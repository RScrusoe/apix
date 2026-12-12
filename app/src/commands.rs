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
    ToggleWrap,
    Find,
    Palette,
    CheatSheet,
    ToggleSidebar,
    FocusSidebar,
    NewRequest,
    NewFolder,
    RenameItem,
    DeleteItem,
    HistoryPrev,
    HistoryNext,
    Preferences,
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

fn has_older(s: &State) -> bool {
    s.history.can_step(true)
}

fn has_newer(s: &State) -> bool {
    s.history.can_step(false)
}

fn has_response(s: &State) -> bool {
    s.reply().is_some()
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
        id: CommandId::Preferences,
        title: "Preferences",
        keys: "mod+comma",
        enabled: always,
        works_in_overlay: true,
        sidebar_only: false,
    },
];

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
    match s.sidebar.tree.handle_key(ev, crate::workspace::label, tx) {
        rune_kit::TreeKey::Ignored => false,
        rune_kit::TreeKey::Handled => true,
        rune_kit::TreeKey::Open(id) => {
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
            CommandId::ToggleWrap,
            CommandId::Find,
            CommandId::Palette,
            CommandId::CheatSheet,
            CommandId::ToggleSidebar,
            CommandId::FocusSidebar,
            CommandId::NewRequest,
            CommandId::NewFolder,
            CommandId::RenameItem,
            CommandId::DeleteItem,
            CommandId::HistoryPrev,
            CommandId::HistoryNext,
            CommandId::Preferences,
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
}
