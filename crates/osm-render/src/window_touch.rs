// Stable's touch screen handling, and osmium's touch aiming, included by `web/window.rs` and `window.rs`: both have `State` (`mouse`,
// `buttons`, `clicked`, `input`, `touch`).

// touch event kinds (also the browser page's event numbers): [x, y, pointer id]
const TOUCH_DOWN: u32 = 14;
const TOUCH_MOVE: u32 = 15;
const TOUCH_UP: u32 = 16;

/// Stable's touch screen handler: the cursor follows the newest finger still down; the first two fingers press a button, alternating
/// left / right while playing (always left elsewhere); further fingers only move the cursor.
///
/// Touch aiming (`Input::touch_aim`, osmium's own): the first finger of a gesture moves the cursor and presses nothing; every other
/// finger presses a button (left / right in turn, the free one when the other is held) and leaves the cursor where it is. Once the aiming
/// finger lifts, the oldest finger still down aims. The mode is picked as a gesture's first finger lands.
#[derive(Default)]
struct Touch {
    down: Vec<u32>,
    right_next: bool,
    aiming: bool,
    /// touch aiming: the fingers pressing a button, and which
    taps: Vec<(u32, MouseButton)>,
}

impl State {
    fn touch_event(&mut self, kind: u32, at: (f32, f32), id: u32) {
        if kind == TOUCH_DOWN && self.touch.down.is_empty() {
            self.touch.aiming = self.input.touch_aim
        }
        if self.touch.aiming {
            return self.aim_touch(kind, at, id);
        }
        if kind == TOUCH_DOWN && !self.touch.down.contains(&id) {
            if self.touch.down.len() < 2 {
                self.touch_button(true)
            }
            self.touch.down.push(id);
        }
        if self.touch.down.last() == Some(&id) {
            self.mouse = at
        }
        if kind != TOUCH_UP {
            return;
        }
        let Some(i) = self.touch.down.iter().position(|&d| d == id) else {
            return;
        };
        match self.touch.down.len() {
            1 => {
                self.buttons.remove(&MouseButton::Left);
                self.buttons.remove(&MouseButton::Right);
                self.touch.right_next = false
            }
            2 => self.touch_button(false),
            _ => {}
        }
        self.touch.down.remove(i);
    }

    fn aim_touch(&mut self, kind: u32, at: (f32, f32), id: u32) {
        match kind {
            TOUCH_DOWN if !self.touch.down.contains(&id) => {
                self.touch.down.push(id);
                if self.touch.down.len() == 1 {
                    self.mouse = at;
                    return;
                }
                let next = if self.touch.right_next {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                let other = if next == MouseButton::Left {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                let Some(b) = [next, other]
                    .into_iter()
                    .find(|b| !self.touch.taps.iter().any(|t| t.1 == *b))
                else {
                    return;
                };
                if self.buttons.insert(b) {
                    self.clicked.push(b)
                }
                self.touch.taps.push((id, b));
                self.touch.right_next = b == MouseButton::Left;
            }
            TOUCH_MOVE if self.touch.down.first() == Some(&id) => self.mouse = at,
            TOUCH_UP => {
                if let Some(i) = self.touch.taps.iter().position(|t| t.0 == id) {
                    let (_, b) = self.touch.taps.remove(i);
                    self.buttons.remove(&b);
                }
                self.touch.down.retain(|&d| d != id);
            }
            _ => {}
        }
    }

    /// Presses / releases the button the alternation points at; a press moves it on (stable releases that same next button, not the
    /// lifted finger's).
    fn touch_button(&mut self, press: bool) {
        if press && !self.input.alternate_touch {
            self.touch.right_next = false
        }
        let b = if self.touch.right_next {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        if !press {
            self.buttons.remove(&b);
            return;
        }
        if self.buttons.insert(b) {
            self.clicked.push(b)
        }
        self.touch.right_next = !self.touch.right_next;
    }
}

#[cfg(test)]
mod touch_tests {
    use super::*;
    fn st(alternate: bool) -> State {
        State {
            input: Input {
                alternate_touch: alternate,
                ..Input::default()
            },
            ..State::default()
        }
    }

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
    fn aim_with_one_finger_tap_with_others() {
        let mut s = State {
            input: Input {
                alternate_touch: true,
                touch_aim: true,
                ..Input::default()
            },
            ..State::default()
        };
        // the first finger aims and presses nothing
        s.touch_event(TOUCH_DOWN, (1.0, 1.0), 1);
        assert!(s.clicked.is_empty() && s.mouse == (1.0, 1.0));
        // the others tap, left then right, and leave the cursor alone
        s.touch_event(TOUCH_DOWN, (50.0, 50.0), 2);
        s.touch_event(TOUCH_DOWN, (60.0, 60.0), 3);
        assert_eq!(
            (s.clicked.as_slice(), s.mouse),
            (
                [MouseButton::Left, MouseButton::Right].as_slice(),
                (1.0, 1.0)
            )
        );
        s.touch_event(TOUCH_MOVE, (51.0, 51.0), 2);
        s.touch_event(TOUCH_MOVE, (3.0, 3.0), 1);
        assert_eq!(s.mouse, (3.0, 3.0));
        // a third tapping finger finds both buttons held: nothing
        s.touch_event(TOUCH_DOWN, (70.0, 70.0), 4);
        assert_eq!(s.clicked.len(), 2);
        // lifting a tapping finger releases its own button
        s.touch_event(TOUCH_UP, (60.0, 60.0), 3);
        assert!(s.buttons.contains(&MouseButton::Left) && !s.buttons.contains(&MouseButton::Right));
        s.touch_event(TOUCH_UP, (51.0, 51.0), 2);
        s.touch_event(TOUCH_UP, (70.0, 70.0), 4);
        s.touch_event(TOUCH_UP, (3.0, 3.0), 1);
        assert!(s.buttons.is_empty() && s.touch.down.is_empty());
        // a new gesture outside play: stable's handler again (the first finger presses)
        s.input.touch_aim = false;
        s.touch_event(TOUCH_DOWN, (5.0, 5.0), 9);
        assert!(s.buttons.contains(&MouseButton::Left));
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
