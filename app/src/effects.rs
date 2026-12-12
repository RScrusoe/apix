//! Runs the side effects `apply` asks for: sending, cancelling, clipboard and the flight timer.
//! This is the only module that talks to a `Transport`.

use std::sync::Arc;

use rune::Tx;

use crate::state::{Action, Effect, State, apply};
use crate::transport::Transport;

pub type Job = Box<dyn FnOnce(&mut State, &mut Tx) + Send>;
/// Hands a job to the UI thread; in the app this is `AppHandle::update`.
pub type Deliver = Arc<dyn Fn(Job) + Send + Sync>;

#[derive(Clone)]
pub struct Runner {
    pub transport: Arc<dyn Transport>,
    pub deliver: Deliver,
}

pub fn dispatch(s: &mut State, action: Action, tx: &mut Tx) {
    let effects = apply(s, action);
    run(s, effects, tx);
}

pub fn run(s: &mut State, effects: Vec<Effect>, tx: &mut Tx) {
    for effect in effects {
        match effect {
            Effect::Send { id, request } => start_send(s, id, request),
            Effect::Cancel => {
                if let Some(cancel) = s.cancel.take() {
                    cancel();
                }
            }
            Effect::Copy(text) => tx.copy(text),
            Effect::WakeAfter(delay) => tx.wake_after(delay),
        }
    }
}

fn start_send(s: &mut State, id: u64, request: apix_core::Request) {
    let Some(runner) = s.runner.clone() else {
        return;
    };
    let deliver = runner.deliver.clone();
    let cancel = runner.transport.send(
        request,
        Box::new(move |result| {
            deliver(Box::new(move |s, tx| {
                dispatch(s, Action::Completed { id, result }, tx)
            }));
        }),
    );
    s.cancel = Some(cancel);
}

/// The frame-start hook: advances the elapsed clock. Returns whether the screen needs a redraw,
/// which is only ever true while a request is in flight.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    crate::startup::report_first_frame_if_requested();
    let was_sending = s.is_sending();
    let loading = s.paths.is_some() && !s.sidebar.loaded;
    if loading && s.sidebar.armed {
        dispatch(s, Action::LoadWorkspace, tx);
    }
    s.sidebar.armed = true;
    dispatch(s, Action::Tick(now), tx);
    was_sending || loading
}
