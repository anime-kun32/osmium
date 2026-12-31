// The window's platform-independent parts (stable's input options, key repeat and XNA key names), included by `window.rs` and
// `web/window.rs`: both have `State` (`keys`, `pressed`, `repeated`, `repeat_tick`, `last_update`, `focused`, `was_focused`, `edits`), `Window`
// and `KeyCode`.

/// Stable's mouse options, set each frame through `Window::set_input`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Input {
    /// RawInput, MouseSpeed, AbsoluteToOsuWindow
    pub raw: bool,
    pub sens: f32,
    pub abs_to_window: bool,
    /// ConfineMouse resolved: Always, or Fullscreen while fullscreen
    pub confine: bool,
    /// show the OS pointer over the window (hidden by default: the game draws its own cursor)
    pub os_cursor: bool,
    /// Tablet: pen / touch contact is the left button (stable's stylus handler; platforms that report pens as touches, e.g. Windows Ink)
    pub tablet: bool,
    /// touch screen fingers alternate left / right (stable: playing, not paused, not watching); else every finger is left
    pub alternate_touch: bool,
    /// osmium's touch aiming (while playing): the first finger down only moves the cursor, the other fingers press the buttons
    pub touch_aim: bool,
}
impl Default for Input {
    fn default() -> Self {
        Self {
            raw: false,
            sens: 1.0,
            abs_to_window: false,
            confine: true,
            os_cursor: false,
            tablet: false,
            alternate_touch: false,
            touch_aim: false,
        }
    }
}

impl State {
    /// Stable's key repeat (its input manager, not the OS): a new press, no keys held or an inactive window put the timer at −120 ms;
    /// while a non-modifier key is held, each update with the timer at ≥ 100 takes 100 off and repeats every held key once, then the
    /// update's elapsed ms are added. So the first repeat comes ~220 ms after the press, then one per 100 ms (at most one per update).
    fn step_repeat(&mut self, now: std::time::Instant) {
        let dt = self
            .last_update
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f64() * 1000.0);
        let active = std::mem::replace(&mut self.was_focused, self.focused);
        if !self.pressed.is_empty() || self.keys.is_empty() || !active {
            self.repeat_tick = -120.0
        }
        use KeyCode::*;
        if self.keys.iter().any(|k| {
            !matches!(
                k,
                ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight
            )
        }) {
            if self.repeat_tick >= 100.0 {
                self.repeat_tick -= 100.0;
                self.repeated.extend(self.keys.iter().copied())
            }
            self.repeat_tick += dt;
        } else {
            self.repeat_tick = -120.0
        }
    }
}

impl State {
    /// The OS's modifier state: a modifier it reports up is released here too. A release can go missing (it happened while another
    /// window or a global shortcut had the keyboard), and a Ctrl stuck down made the text boxes drop everything typed.
    #[cfg_attr(any(target_os = "wasi", target_os = "cafe"), allow(dead_code))]
    fn sync_modifiers(&mut self, ctrl: bool, shift: bool, alt: bool) {
        use KeyCode::*;
        if !ctrl {
            self.keys.remove(&ControlLeft);
            self.keys.remove(&ControlRight);
        }
        if !shift {
            self.keys.remove(&ShiftLeft);
            self.keys.remove(&ShiftRight);
        }
        // (not AltRight: as AltGr it is not the OS's Alt)
        if !alt {
            self.keys.remove(&AltLeft);
        }
    }

    /// A key press or OS auto-repeat (held keys already include it) for the text boxes, with its text; true: it pastes (Ctrl+V,
    /// Shift+Insert), the caller puts the clipboard's text in. AltGr counts as Ctrl+Alt, as on Windows.
    fn push_edit(&mut self, k: KeyCode, text: String) -> bool {
        use crate::text_edit::{Edit, Key};
        use KeyCode::*;
        let held = |a: &[KeyCode]| a.iter().any(|k| self.keys.contains(k));
        let (ctrl, alt, shift) = (
            held(&[ControlLeft, ControlRight, AltRight]),
            held(&[AltLeft, AltRight]),
            held(&[ShiftLeft, ShiftRight]),
        );
        let key = match k {
            Enter | NumpadEnter => Key::Enter,
            Escape => Key::Escape,
            ArrowUp => Key::Up,
            ArrowDown => Key::Down,
            F5 => Key::F5,
            F10 => Key::F10,
            F12 => Key::F12,
            Tab => Key::Tab,
            ShiftLeft | ShiftRight => Key::Shift,
            ControlLeft | ControlRight => Key::Ctrl,
            AltLeft | AltRight => Key::Alt,
            ArrowLeft => Key::Left,
            ArrowRight => Key::Right,
            Backspace => Key::Back,
            Delete => Key::Delete,
            Home => Key::Home,
            End => Key::End,
            Insert => Key::Insert,
            Digit0 | Digit1 | Digit2 | Digit3 | Digit4 | Digit5 | Digit6 | Digit7 | Digit8
            | Digit9 => Key::Digit,
            KeyA => Key::A,
            KeyC => Key::C,
            KeyO => Key::O,
            KeyV => Key::V,
            KeyX => Key::X,
            KeyZ => Key::Z,
            _ => Key::Other,
        };
        // Ctrl+key types a control character on Windows (nothing), though some platforms report the letter
        let text = if ctrl && !alt { String::new() } else { text };
        self.edits.push(Edit {
            key,
            ctrl,
            shift,
            alt,
            text,
        });
        ctrl && !alt && key == Key::V || shift && !ctrl && key == Key::Insert
    }
}

/// How the window shows the game (stable's screen setup): a bordered window with this client size, borderless over the whole monitor,
/// or exclusive fullscreen in this video mode.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Display {
    Windowed(u32, u32),
    Borderless,
    Exclusive(u32, u32),
}

/// XNA `Keys` name (`bindings::KEYS`) ↔ physical key.
const XNA: &[(&str, KeyCode)] = {
    use KeyCode::*;
    &[
        ("A", KeyA),
        ("B", KeyB),
        ("C", KeyC),
        ("D", KeyD),
        ("E", KeyE),
        ("F", KeyF),
        ("G", KeyG),
        ("H", KeyH),
        ("I", KeyI),
        ("J", KeyJ),
        ("K", KeyK),
        ("L", KeyL),
        ("M", KeyM),
        ("N", KeyN),
        ("O", KeyO),
        ("P", KeyP),
        ("Q", KeyQ),
        ("R", KeyR),
        ("S", KeyS),
        ("T", KeyT),
        ("U", KeyU),
        ("V", KeyV),
        ("W", KeyW),
        ("X", KeyX),
        ("Y", KeyY),
        ("Z", KeyZ),
        ("D0", Digit0),
        ("D1", Digit1),
        ("D2", Digit2),
        ("D3", Digit3),
        ("D4", Digit4),
        ("D5", Digit5),
        ("D6", Digit6),
        ("D7", Digit7),
        ("D8", Digit8),
        ("D9", Digit9),
        ("NumPad0", Numpad0),
        ("NumPad1", Numpad1),
        ("NumPad2", Numpad2),
        ("NumPad3", Numpad3),
        ("NumPad4", Numpad4),
        ("NumPad5", Numpad5),
        ("NumPad6", Numpad6),
        ("NumPad7", Numpad7),
        ("NumPad8", Numpad8),
        ("NumPad9", Numpad9),
        ("F1", F1),
        ("F2", F2),
        ("F3", F3),
        ("F4", F4),
        ("F5", F5),
        ("F6", F6),
        ("F7", F7),
        ("F8", F8),
        ("F9", F9),
        ("F10", F10),
        ("F11", F11),
        ("F12", F12),
        ("F13", F13),
        ("F14", F14),
        ("F15", F15),
        ("F16", F16),
        ("F17", F17),
        ("F18", F18),
        ("F19", F19),
        ("F20", F20),
        ("F21", F21),
        ("F22", F22),
        ("F23", F23),
        ("F24", F24),
        ("Escape", Escape),
        ("Space", Space),
        ("Enter", Enter),
        ("Enter", NumpadEnter),
        ("Tab", Tab),
        ("Back", Backspace),
        ("Left", ArrowLeft),
        ("Right", ArrowRight),
        ("Up", ArrowUp),
        ("Down", ArrowDown),
        ("Insert", Insert),
        ("Delete", Delete),
        ("Home", Home),
        ("End", End),
        ("PageUp", PageUp),
        ("PageDown", PageDown),
        ("CapsLock", CapsLock),
        ("NumLock", NumLock),
        ("Scroll", ScrollLock),
        ("PrintScreen", PrintScreen),
        ("Pause", Pause),
        ("LeftShift", ShiftLeft),
        ("RightShift", ShiftRight),
        ("LeftControl", ControlLeft),
        ("RightControl", ControlRight),
        ("LeftAlt", AltLeft),
        ("RightAlt", AltRight),
        ("LeftWindows", SuperLeft),
        ("RightWindows", SuperRight),
        ("Apps", ContextMenu),
        ("OemTilde", Backquote),
        ("OemMinus", Minus),
        ("OemPlus", Equal),
        ("OemOpenBrackets", BracketLeft),
        ("OemCloseBrackets", BracketRight),
        ("OemPipe", Backslash),
        ("OemSemicolon", Semicolon),
        ("OemQuotes", Quote),
        ("OemComma", Comma),
        ("OemPeriod", Period),
        ("OemQuestion", Slash),
        ("OemBackslash", IntlBackslash),
        ("Multiply", NumpadMultiply),
        ("Add", NumpadAdd),
        ("Subtract", NumpadSubtract),
        ("Decimal", NumpadDecimal),
        ("Divide", NumpadDivide),
    ]
};

/// The key code a punctuation key reports, from the character it types unshifted on the active layout. Windows' virtual keys for
/// + - , . (XNA OemPlus/OemMinus/OemComma/OemPeriod) are whichever keys type them on the layout (on Portuguese, + is beside P and - beside
/// right Shift), so those go to the US slots (Equal/Minus/Comma/Period). A key pushed out of one of those slots takes the slot the key that
/// moved there left (Portuguese « → BracketRight, as Windows), learned in `swaps`; until then F35 (no XNA name), never a false Oem key.
/// Other keys keep their physical code.
// shortcut: letters keep US positions (Windows' A..Z virtual keys follow the layout: AZERTY/QWERTZ binds differ from stable), fix with a
// full layout map
pub(crate) fn layout_key(
    k: KeyCode,
    unshifted: Option<&str>,
    swaps: &mut std::collections::HashMap<KeyCode, KeyCode>,
) -> KeyCode {
    use KeyCode::*;
    if !matches!(
        k,
        Backquote
            | Minus
            | Equal
            | BracketLeft
            | BracketRight
            | Backslash
            | Semicolon
            | Quote
            | Comma
            | Period
            | Slash
            | IntlBackslash
    ) {
        return k;
    }
    let slot = match unshifted {
        Some("+" | "=") => Some(Equal),
        Some("-") => Some(Minus),
        Some(",") => Some(Comma),
        Some(".") => Some(Period),
        _ => None,
    };
    match slot {
        Some(s) => {
            if s != k {
                swaps.insert(s, k);
            }
            s
        }
        None if matches!(k, Minus | Equal | Comma | Period) => {
            swaps.get(&k).copied().unwrap_or(F35)
        }
        None => k,
    }
}

#[test]
fn layout_key_follows_the_layout() {
    use KeyCode::*;
    let mut s = std::collections::HashMap::new();
    // US: unchanged
    assert_eq!(
        (
            layout_key(Equal, Some("="), &mut s),
            layout_key(Minus, Some("-"), &mut s),
            layout_key(KeyA, Some("q"), &mut s)
        ),
        (Equal, Minus, KeyA)
    );
    assert!(s.is_empty());
    // Portuguese: + beside P, - beside right Shift, « where US = is, ' where US - is
    assert_eq!(layout_key(Equal, Some("«"), &mut s), F35);
    assert_eq!(layout_key(BracketRight, Some("+"), &mut s), Equal);
    assert_eq!(layout_key(Slash, Some("-"), &mut s), Minus);
    assert_eq!(
        (
            layout_key(Equal, Some("«"), &mut s),
            layout_key(Minus, Some("'"), &mut s)
        ),
        (BracketRight, Slash)
    );
}

/// The XNA name of a physical key (US-layout positions, like XNA's virtual keys on a US layout).
pub fn xna_name(k: KeyCode) -> Option<&'static str> {
    XNA.iter().find(|x| x.1 == k).map(|x| x.0)
}

impl Window {
    /// The XNA names of the keys held now and of those pressed by the last `update` (add-ons' input).
    pub fn xna_keys(&self) -> (Vec<&'static str>, Vec<&'static str>) {
        (
            XNA.iter()
                .filter(|x| self.is_key_down(x.1))
                .map(|x| x.0)
                .collect(),
            XNA.iter()
                .filter(|x| self.is_key_pressed(x.1))
                .map(|x| x.0)
                .collect(),
        )
    }
    /// A binding's key is held (`bindings::Bindings::key`; "" = unbound).
    pub fn is_xna_down(&self, name: &str) -> bool {
        XNA.iter().any(|&(n, k)| n == name && self.is_key_down(k))
    }
    pub fn is_xna_pressed(&self, name: &str) -> bool {
        XNA.iter()
            .any(|&(n, k)| n == name && self.is_key_pressed(k))
    }
    /// Presses + auto-repeats of a binding's key this `update`.
    pub fn xna_hits(&self, name: &str) -> (bool, usize) {
        XNA.iter()
            .filter(|x| x.0 == name)
            .fold((false, 0), |(p, r), &(_, k)| {
                (p || self.is_key_pressed(k), r + self.key_repeats(k))
            })
    }
    /// First key pressed (not repeated) by the last `update`, as its XNA name.
    pub fn first_xna_pressed(&self) -> Option<&'static str> {
        self.st.pressed.iter().find_map(|&k| xna_name(k))
    }
    /// Key presses and OS auto-repeats for the text boxes since the last `update`, in order.
    pub fn edits(&self) -> &[crate::text_edit::Edit] {
        &self.st.edits
    }
    /// The text on the clipboard (a round trip to its owner on X11: only when it is needed; None in the browser build and on the Wii U).
    #[cfg(not(any(target_arch = "wasm32", target_os = "cafe")))]
    pub fn clipboard_text(&self) -> Option<String> {
        self.sh.lock().unwrap().clipboard()?.get_text().ok()
    }
    #[cfg(any(target_arch = "wasm32", target_os = "cafe"))]
    pub fn clipboard_text(&self) -> Option<String> {
        None
    }
}

#[test]
fn xna_table_covers_bindings() {
    for k in crate::bindings::KEYS {
        assert!(XNA.iter().any(|x| x.0 == *k), "{k}")
    }
    for (_, _, d) in crate::bindings::LIST {
        assert!(d.is_empty() || crate::bindings::KEYS.contains(&d), "{d}")
    }
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn a_stuck_modifier_is_released_with_the_os_state() {
        let mut st = State::default();
        st.keys
            .extend([KeyCode::ControlLeft, KeyCode::ShiftRight, KeyCode::KeyA]);
        st.sync_modifiers(false, true, false);
        assert!(
            !st.keys.contains(&KeyCode::ControlLeft)
                && st.keys.contains(&KeyCode::ShiftRight)
                && st.keys.contains(&KeyCode::KeyA)
        );
        // the next key types again
        st.push_edit(KeyCode::KeyB, "b".into());
        assert_eq!(st.edits.last().map(|e| e.text.as_str()), Some("b"));
    }

    #[test]
    fn keys_repeat_on_stables_timer() {
        let mut st = State {
            focused: true,
            ..Default::default()
        };
        let t0 = std::time::Instant::now();
        let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
        st.step_repeat(at(0));
        // Down pressed at 16 ms and held for a second, 60 updates a second
        let mut times = vec![];
        for i in 1..=63u64 {
            st.repeated.clear();
            st.pressed.clear();
            if i == 1 {
                st.pressed.push(KeyCode::ArrowDown);
                st.keys.insert(KeyCode::ArrowDown);
            }
            st.step_repeat(at(i * 16));
            if st.repeated.contains(&KeyCode::ArrowDown) {
                times.push(i * 16)
            }
        }
        // first ~220 ms after the press, then every ~100 ms (on 16 ms updates)
        assert_eq!(times.first(), Some(&240));
        assert!(
            times
                .windows(2)
                .all(|w| (96..=112).contains(&(w[1] - w[0]))),
            "{times:?}"
        );
        assert_eq!(times.len(), 8);
        // a modifier alone doesn't repeat
        st.keys.clear();
        st.keys.insert(KeyCode::ShiftLeft);
        for i in 64..100u64 {
            st.repeated.clear();
            st.step_repeat(at(i * 16));
            assert!(st.repeated.is_empty())
        }
    }
}
