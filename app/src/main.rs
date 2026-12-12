mod commands;
mod effects;
mod fmt;
mod history;
mod paths;
mod prefs;
mod scenes;
mod sidebar;
mod startup;
mod state;
mod theme;
mod transport;
mod views;
mod workspace;

#[cfg(test)]
mod e2e;
#[cfg(test)]
mod fake_transport;
#[cfg(test)]
mod test_server;

use std::sync::Arc;

use rune::{App, AppSpec, Titlebar};

use crate::effects::{Job, Runner};
use crate::state::State;
use crate::transport::HttpTransport;

fn main() {
    startup::mark_process_start();
    rune::prewarm_gpu();
    let app = App::new(AppSpec {
        scenes: &[
            ("empty", scenes::empty),
            ("success", scenes::success),
            ("error", scenes::error),
            ("sidebar", scenes::sidebar),
            ("sidebar-collapsed", scenes::sidebar_collapsed),
            ("sidebar-empty", scenes::sidebar_empty),
            ("history-menu", scenes::history_menu),
            ("preferences", scenes::preferences),
            ("confirm-delete", scenes::confirm_delete),
        ],
        poll: Some(effects::poll),
        on_key: Some(on_key),
        min_size: Some((900.0, 560.0)),
        ..AppSpec::new("apix", (1280.0, 820.0), State::default, views::view)
    })
    .titlebar(Titlebar::new(theme::space::TITLEBAR));
    let handle = app.handle();
    let deliver: effects::Deliver =
        Arc::new(move |job: Job| handle.update(move |s, tx| job(s, tx)));
    let transport = Arc::new(HttpTransport::default());
    app.init(move || State {
        runner: Some(Runner { transport, deliver }),
        ..paths::Paths::system().map_or_else(State::default, State::with_paths)
    })
    .run();
}

fn on_key(s: &mut State, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    commands::dispatch(s, ev, tx)
}
