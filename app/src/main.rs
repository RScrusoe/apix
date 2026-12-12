mod commands;
mod effects;
mod fmt;
mod lines;
mod scenes;
mod state;
mod theme;
mod transport;
mod views;

#[cfg(test)]
mod e2e;
#[cfg(test)]
mod fake_transport;

use std::sync::Arc;

use rune::{App, AppSpec};

use crate::effects::{Job, Runner};
use crate::state::State;
use crate::transport::HttpTransport;

fn main() {
    rune::prewarm_gpu();
    let app = App::new(AppSpec {
        scenes: &[
            ("empty", scenes::empty),
            ("success", scenes::success),
            ("error", scenes::error),
        ],
        poll: Some(effects::poll),
        on_key: Some(on_key),
        min_size: Some((900.0, 560.0)),
        ..AppSpec::new("apix", (1280.0, 820.0), State::default, views::view)
    });
    let handle = app.handle();
    let deliver: effects::Deliver =
        Arc::new(move |job: Job| handle.update(move |s, tx| job(s, tx)));
    let transport = Arc::new(HttpTransport::default());
    app.init(move || State {
        runner: Some(Runner { transport, deliver }),
        ..State::default()
    })
    .run();
}

fn on_key(s: &mut State, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    commands::dispatch(s, ev, tx)
}
