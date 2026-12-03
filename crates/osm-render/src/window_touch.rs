// Stable's touch screen handling, included by `web/window.rs` and `window.rs` (Android): both have `State` (`mouse`, `buttons`, `clicked`,
// `input`, `touch`).

// touch event kinds (also the browser page's event numbers): [x, y, pointer id]
const TOUCH_DOWN: u32 = 14;
const TOUCH_MOVE: u32 = 15;
const TOUCH_UP: u32 = 16;

/// Stable's touch screen handler: the cursor follows the newest finger still down; the first two fingers press a button, alternating
/// left / right while playing (always left elsewhere); further fingers only move the cursor.
#[derive(Default)]
struct Touch { down: Vec<u32>, right_next: bool }

impl State {
    fn touch_event(&mut self, kind: u32, at: (f32, f32), id: u32) {
        if kind == TOUCH_DOWN && !self.touch.down.contains(&id) {
            if self.touch.down.len() < 2 { self.touch_button(true) }
            self.touch.down.push(id);
        }
        if self.touch.down.last() == Some(&id) { self.mouse = at }
        if kind != TOUCH_UP { return }
        let Some(i) = self.touch.down.iter().position(|&d| d == id) else { return };
        match self.touch.down.len() {
            1 => { self.buttons.remove(&MouseButton::Left); self.buttons.remove(&MouseButton::Right); self.touch.right_next = false }
            2 => self.touch_button(false),
            _ => {}
        }
        self.touch.down.remove(i);
    }

    /// Presses / releases the button the alternation points at; a press moves it on (stable releases that same next button, not the
    /// lifted finger's).
    fn touch_button(&mut self, press: bool) {
        if press && !self.input.alternate_touch { self.touch.right_next = false }
        let b = if self.touch.right_next { MouseButton::Right } else { MouseButton::Left };
        if !press { self.buttons.remove(&b); return }
        if self.buttons.insert(b) { self.clicked.push(b) }
        self.touch.right_next = !self.touch.right_next;
    }
}

#[cfg(test)]
mod touch_tests {
    use super::*;
    fn st(alternate: bool) -> State { State { input: Input { alternate_touch: alternate, ..Input::default() }, ..State::default() } }

    #[test]
    fn two_fingers_alternate_in_play() {
        let mut s = st(true);
        s.touch_event(TOUCH_DOWN, (1.0, 1.0), 7);
        s.touch_event(TOUCH_DOWN, (5.0, 5.0), 8);
        assert_eq!(s.clicked, [MouseButton::Left, MouseButton::Right]);
        // the cursor stays on the newest finger
        s.touch_event(TOUCH_MOVE, (2.0, 2.0), 7);
        assert_eq!(s.mouse, (5.0, 5.0));
        // a third finger presses nothing but takes the cursor
        s.touch_event(TOUCH_DOWN, (9.0, 9.0), 9);
        assert_eq!((s.clicked.len(), s.mouse), (2, (9.0, 9.0)));
        s.touch_event(TOUCH_UP, (9.0, 9.0), 9);
        s.touch_event(TOUCH_MOVE, (6.0, 6.0), 8);
        assert_eq!(s.mouse, (6.0, 6.0));
        s.touch_event(TOUCH_UP, (6.0, 6.0), 8);
        s.touch_event(TOUCH_UP, (2.0, 2.0), 7);
        assert!(s.buttons.is_empty() && s.touch.down.is_empty());
    }

    #[test]
    fn always_left_outside_play() {
        let mut s = st(false);
        s.touch_event(TOUCH_DOWN, (1.0, 1.0), 1);
        s.touch_event(TOUCH_DOWN, (2.0, 2.0), 2);
        assert_eq!(s.clicked, [MouseButton::Left]);
        assert!(!s.buttons.contains(&MouseButton::Right));
    }
}
