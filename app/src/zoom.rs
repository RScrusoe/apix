//! App zoom: one factor scales every size in the window, as ⌘+ / ⌘− / ⌘0 change it.

pub const DEFAULT: f32 = 1.0;
pub const MIN: f32 = 0.8;
pub const MAX: f32 = 1.6;
pub const STEP: f32 = 0.1;

/// `current` moved by `steps` of [`STEP`], snapped to the step grid and clamped to
/// [`MIN`]..=[`MAX`] so repeated presses never drift off a clean percentage.
pub fn stepped(current: f32, steps: i32) -> f32 {
    let snapped = (current / STEP).round() + steps as f32;
    (snapped * STEP).clamp(MIN, MAX)
}

pub fn reset() -> f32 {
    DEFAULT
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn steps_move_by_one_tenth_and_clamp_at_both_ends() {
        assert!(close(stepped(DEFAULT, 1), 1.1));
        assert!(close(stepped(1.1, 1), 1.2));
        assert!(close(stepped(1.1, -1), 1.0));
        assert_eq!(stepped(MAX, 1), MAX);
        assert_eq!(stepped(MIN, -1), MIN);
        assert_eq!(stepped(MAX, -50), MIN);
    }

    #[test]
    fn repeated_steps_do_not_drift_the_grid() {
        let mut zoom = DEFAULT;
        for _ in 0..40 {
            zoom = stepped(zoom, 1);
        }
        assert_eq!(zoom, MAX);
        for _ in 0..40 {
            zoom = stepped(zoom, -1);
        }
        assert_eq!(zoom, MIN);
    }

    #[test]
    fn reset_returns_to_the_default() {
        assert_eq!(reset(), DEFAULT);
    }
}
