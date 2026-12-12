//! Cold-start measurement hook for `scripts/measure.sh`.

use std::sync::OnceLock;
use std::time::Instant;

const EXIT_AFTER_FIRST_FRAME: &str = "APIX_EXIT_AFTER_FIRST_FRAME";

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

/// Call first thing in `main`, so the measured time includes GPU and window setup.
pub fn mark_process_start() {
    PROCESS_START.get_or_init(Instant::now);
}

/// Called at the start of every frame; the first one means the window is up and drawing.
/// Prints the elapsed milliseconds and exits only when the env var is set.
pub fn report_first_frame_if_requested() {
    static REPORTED: OnceLock<()> = OnceLock::new();
    if REPORTED.set(()).is_err() || std::env::var_os(EXIT_AFTER_FIRST_FRAME).is_none() {
        return;
    }
    if let Some(start) = PROCESS_START.get() {
        println!("{:.1}", start.elapsed().as_secs_f64() * 1000.0);
    }
    std::process::exit(0);
}
