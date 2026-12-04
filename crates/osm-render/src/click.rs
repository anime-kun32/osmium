//! Stable's "click handled" sprite: a press that landed on something clickable stays handled until every mouse button is up, and
//! while it is, no scroll area takes the wheel (it falls through to whatever is under them: the song list, the volume).

use std::cell::Cell;

// (per thread: input is handled on the game's update thread)
thread_local! { static LANDED: Cell<bool> = const { Cell::new(false) }; static HELD: Cell<bool> = const { Cell::new(false) }; }

/// A press landed on something clickable (any layer).
pub fn landed() { LANDED.set(true) }

/// A press on something clickable is held, as of this frame's start (stable reads the wheel before the frame's clicks).
pub fn held() -> bool { HELD.get() }

/// Once per frame before any input is handled, with whether a mouse button is down now (a release still counts for this frame's wheel).
pub fn frame(buttons_down: bool) {
    HELD.set(LANDED.get());
    if !buttons_down { LANDED.set(false) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn held_from_the_frame_after_the_press_through_the_release_frame() {
        super::frame(true);
        super::landed();
        assert!(!super::held());
        super::frame(true);
        assert!(super::held());
        super::frame(false);
        assert!(super::held());
        super::frame(false);
        assert!(!super::held());
    }
}
