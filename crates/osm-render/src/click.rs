//! Stable's "click handled" sprite: a mouse press that landed on something clickable stays handled until the next mouse press or
//! release (of any button, the middle one too), and while it is, no scroll area takes the wheel (it falls through to whatever is under
//! them: the song list, the volume). Game keys don't click sprites.

use std::cell::Cell;

// (per thread: input is handled on the game's update thread)
thread_local! {
    static LANDED: Cell<bool> = const { Cell::new(false) };
    static HELD: Cell<bool> = const { Cell::new(false) };
    static DOWN: Cell<u8> = const { Cell::new(0) };
    static GAME_DOWN: Cell<bool> = const { Cell::new(false) };
}

/// A press landed on something clickable (any layer).
pub fn landed() {
    LANDED.set(true)
}

/// A press on something clickable is held, as of this frame's start (stable reads the wheel before the frame's clicks).
pub fn held() -> bool {
    HELD.get()
}

/// Once per frame before any input is handled, with the mouse buttons held now and pressed this frame (bits: left, right, middle). The
/// frame's wheel still sees the old state (stable reads it before the buttons); any press or release then drops the handled click, and
/// this frame's press may land a new one (`landed`).
pub fn frame(down: u8, pressed: u8) {
    HELD.set(LANDED.get());
    let released = (DOWN.replace(down) | pressed) & !down;
    if pressed | released != 0 {
        LANDED.set(false)
    }
    if pressed & 3 != 0 {
        GAME_DOWN.set(true)
    }
}

/// While playing (not watching a replay), after `frame`: the game keys held / pressed this frame. They click sprites like the mouse
/// buttons, without dropping a handled click first; once neither they nor the mouse buttons are down, the handled click ends.
pub fn game(down: bool, pressed: bool) {
    if pressed {
        GAME_DOWN.set(true)
    }
    if !down && DOWN.get() & 3 == 0 && GAME_DOWN.replace(false) {
        LANDED.set(false)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn held_from_the_frame_after_the_press_through_the_release_frame() {
        use super::{frame, held, landed};
        frame(1, 1);
        landed();
        assert!(!held());
        frame(1, 0);
        assert!(held());
        // the right button going down and up again ends it (a press on nothing clickable lands nothing)
        frame(3, 2);
        assert!(held());
        frame(1, 0);
        assert!(!held());
        // a new press on something clickable, released
        frame(0, 0);
        frame(1, 1);
        landed();
        frame(0, 0);
        assert!(held());
        frame(0, 0);
        assert!(!held());
    }

    #[test]
    fn a_game_key_click_lasts_until_the_keys_and_buttons_are_up() {
        use super::{frame, game, held, landed};
        frame(0, 0);
        game(true, true);
        landed();
        frame(0, 0);
        assert!(held());
        game(true, false);
        frame(0, 0);
        assert!(held());
        // the key comes up: over for the next frame
        game(false, false);
        frame(0, 0);
        assert!(!held());
    }
}
