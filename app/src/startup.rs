//! Cold-start measurement hook for `scripts/measure.sh`, and the budget it is checked against.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

const EXIT_AFTER_FIRST_FRAME: &str = "APIX_EXIT_AFTER_FIRST_FRAME";

/// First frame must land within this of process start (AGENTS.md §7).
#[allow(dead_code)] // read by the ignored cold-start regression test
pub const BUDGET: Duration = Duration::from_millis(200);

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The number `scripts/measure.sh` reports, as a test: five cold runs of the app, and the
    /// median must stay within [`BUDGET`]. Ignored because it opens windows and only means
    /// something against a release build: `cargo test -p apix --release -- --ignored cold_start`.
    #[test]
    #[ignore]
    fn first_frame_stays_within_the_cold_start_budget() {
        let binary = app_binary();
        assert!(binary.exists(), "build the app first: {}", binary.display());
        let mut samples = Vec::new();
        for _ in 0..5 {
            let output = std::process::Command::new(&binary)
                .env(EXIT_AFTER_FIRST_FRAME, "1")
                .output()
                .expect("run apix");
            let ms: f64 = String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse()
                .expect("apix prints the first-frame milliseconds");
            samples.push(ms);
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let budget = BUDGET.as_millis() as f64;
        assert!(
            median <= budget,
            "cold start median {median:.1} ms exceeds the {budget:.0} ms budget: {samples:?}"
        );
    }

    /// The test binary sits in `target/<profile>/deps`; the app binary is two levels up.
    fn app_binary() -> std::path::PathBuf {
        let mut path = std::env::current_exe().expect("test executable");
        path.pop();
        path.pop();
        path.push("apix");
        path
    }
}
