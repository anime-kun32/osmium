//! Text box editing. Stable's text boxes type into a hidden Windows edit control, so they edit like one: a caret, a selection (never
//! drawn), Home / End, Ctrl+Left / Right by words, Ctrl+A / C / X / V / Z, Ctrl+Insert / Shift+Insert, plus stable's own Ctrl+Backspace
//! (deletes the word before the caret). Each key press (and OS auto-repeat) the box sees plays a typing sound.

use std::sync::Mutex;

/// A key as the text box sees it (the ones that matter to it; `Text`: text without a key press, like an IME commit; `Replace`: the
/// whole text replaced by the edit's, as a console's software keyboard returns it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Text,
    Replace,
    Enter,
    Escape,
    Up,
    Down,
    F5,
    F10,
    F12,
    Tab,
    Shift,
    Ctrl,
    Alt,
    Left,
    Right,
    Back,
    Delete,
    Home,
    End,
    Insert,
    Digit,
    A,
    C,
    O,
    V,
    X,
    Z,
    Other,
}

/// One key press or OS auto-repeat, the modifiers held then, and the text it typed (Ctrl+V / Shift+Insert: the clipboard's).
#[derive(Clone, PartialEq, Debug)]
pub struct Edit {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub text: String,
}

impl Edit {
    pub fn key(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            text: String::new(),
        }
    }
    /// A plain key typing `s`.
    pub fn typed(s: &str) -> Self {
        Self {
            text: s.into(),
            ..Self::key(Key::Other)
        }
    }
    /// The box's whole text becomes `s` (one undo step).
    pub fn replace(s: &str) -> Self {
        Self {
            text: s.into(),
            ..Self::key(Key::Replace)
        }
    }
}

/// The text boxes drawn this frame, for the window to collect at present (`take_text_boxes`): the browser build brings up a touch
/// screen's keyboard for a tap on one, the Wii U its software keyboard.
static BOXES: Mutex<Vec<TextBox>> = Mutex::new(Vec::new());
/// A text box (virtual units × `r` = px) taking typing where it is drawn (recorded by the browser, Wii U and Android builds only).
/// `text`: what the box holds (the Wii U's keyboard starts from it), `password`: shown masked.
pub fn text_box([x0, y0, x1, y1]: [f32; 4], r: f32, text: &str, password: bool) {
    if cfg!(any(
        target_os = "wasi",
        target_os = "cafe",
        target_os = "android"
    )) {
        BOXES.lock().unwrap().push(TextBox {
            rect: [x0 * r, y0 * r, x1 * r, y1 * r],
            text: text.into(),
            password,
        })
    }
}
pub fn take_text_boxes() -> Vec<TextBox> {
    std::mem::take(&mut *BOXES.lock().unwrap())
}

/// A text box drawn this frame: where (window px: x0, y0, x1, y1), its text, whether that is a password.
#[derive(Clone, PartialEq, Debug)]
pub struct TextBox {
    pub rect: [f32; 4],
    pub text: String,
    pub password: bool,
}

/// Text copied (Ctrl+C / X / Insert) for the window to put on the clipboard.
static COPIED: Mutex<Option<String>> = Mutex::new(None);
pub fn take_copied() -> Option<String> {
    COPIED.lock().unwrap().take()
}
/// Put `s` on the clipboard at the next window update.
#[cfg(feature = "window")]
pub fn copy_text(s: String) {
    *COPIED.lock().unwrap() = Some(s)
}

/// One box's caret, selection anchor (char indices) and undo state, kept next to its text.
#[derive(Default)]
pub struct TextEdit {
    caret: usize,
    anchor: usize,
    /// the edit control's single undo step: text and caret before it
    undo: Option<(String, usize)>,
    run: Run,
    /// the text as last left here: a change from outside puts the caret at the end
    seen: String,
}

/// The kind of the last change: typing or deleting more of the same joins one undo step.
#[derive(Default, Clone, Copy, PartialEq)]
enum Run {
    #[default]
    None,
    Insert,
    Delete,
}

impl TextEdit {
    /// The text before the caret (where the box draws its cursor).
    pub fn before_caret<'a>(&self, text: &'a str) -> &'a str {
        if text != self.seen {
            return text;
        }
        text.char_indices()
            .nth(self.caret)
            .map_or(text, |(i, _)| &text[..i])
    }

    /// Applies a frame's key presses to `text` and returns the typing sounds. `arrows`: Left / Right move the caret (stable's search
    /// boxes take them for the game and keep the caret at the end), `limit`: the most characters (0: none; a change past it is undone,
    /// the caret going to the end).
    pub fn apply(
        &mut self,
        text: &mut String,
        edits: &[Edit],
        arrows: bool,
        limit: usize,
    ) -> Vec<&'static str> {
        // setting the text from outside clears the undo step and puts the caret at the end, like setting the control's text
        if *text != self.seen {
            self.reset(text)
        }
        let mut sounds = vec![];
        for e in edits {
            let mut v: Vec<char> = text.chars().collect();
            let before = v.clone();
            let (sound, typing) = self.key(&mut v, e, arrows);
            sounds.extend(sound);
            // a single-line control keeps a pasted text's first line
            let ins: Vec<char> = e
                .text
                .chars()
                .take_while(|c| !matches!(c, '\r' | '\n'))
                .filter(|c| !c.is_control())
                .collect();
            if typing && !ins.is_empty() {
                self.insert(&mut v, &ins)
            }
            *text = v.iter().collect();
            if limit > 0 && v.len() > limit {
                *text = before.iter().collect();
                self.reset(text)
            }
            if !arrows {
                self.caret = text.chars().count();
                self.anchor = self.caret
            }
        }
        self.seen = text.clone();
        sounds
    }

    /// (caret, selection start, selection length) in characters of `text` (a text set from outside: caret at its end).
    pub fn selection(&self, text: &str) -> (usize, usize, usize) {
        if text != self.seen {
            let n = text.chars().count();
            return (n, n, 0);
        }
        (
            self.caret,
            self.caret.min(self.anchor),
            self.caret.abs_diff(self.anchor),
        )
    }

    /// Put the caret at `at` (characters), nothing selected.
    pub fn set_caret(&mut self, text: &str, at: usize) {
        self.reset(text);
        self.caret = at.min(text.chars().count());
        self.anchor = self.caret
    }

    /// Select the characters from `anchor` to the caret `at`.
    pub(crate) fn select(&mut self, text: &str, anchor: usize, at: usize) {
        self.set_caret(text, at);
        self.anchor = anchor.min(text.chars().count())
    }

    /// The caret goes to `at`, the selection reaching from where it was started (a mouse drag).
    pub(crate) fn extend(&mut self, text: &str, at: usize) {
        if text == self.seen {
            self.caret = at.min(text.chars().count());
            self.run = Run::None
        }
    }

    fn reset(&mut self, text: &str) {
        self.caret = text.chars().count();
        (self.anchor, self.undo, self.run, self.seen) =
            (self.caret, None, Run::None, text.to_string());
    }

    /// The key press itself: its sound, and whether its text is typed.
    fn key(&mut self, v: &mut Vec<char>, e: &Edit, arrows: bool) -> (Option<&'static str>, bool) {
        use Key::*;
        // Alt shortcuts belong to the game; Ctrl+Alt+digit and Ctrl+O are suppressed by stable, as is Shift+Delete (cut)
        if e.alt && !e.ctrl {
            return (None, false);
        }
        if e.ctrl && e.alt && e.key == Digit {
            return (None, true);
        }
        if e.ctrl && e.key == Back {
            // stable's own: back over whitespace, then over the word before it (only without a selection)
            if self.caret == self.anchor && !v.is_empty() {
                let end = self.caret.min(v.len());
                let mut at = end;
                while at > 0 && v[at - 1].is_whitespace() {
                    at -= 1
                }
                while at > 0 && !v[at - 1].is_whitespace() {
                    at -= 1
                }
                v.drain(at..end);
                (self.caret, self.anchor, self.undo, self.run) = (at, at, None, Run::None);
            }
            return (None, false);
        }
        if e.ctrl && e.key == O || e.shift && e.key == Delete {
            return (None, false);
        }
        match e.key {
            Left | Right if !arrows => return (None, false),
            Left | Right => {
                self.step(v, e.key == Right, e.ctrl, e.shift);
                return (Some("key-movement"), true);
            }
            Enter | Escape | Up | Down | F5 | F10 | F12 | Tab => return (None, false),
            _ => {}
        }
        let len = v.len();
        match e.key {
            Back | Delete if self.caret != self.anchor => self.delete(v, self.sel()),
            Back if self.caret > 0 => self.delete(v, self.caret - 1..self.caret),
            Delete if self.caret < len => self.delete(v, self.caret..self.caret + 1),
            Home | End => {
                self.caret = if e.key == Home { 0 } else { len };
                if !e.shift {
                    self.anchor = self.caret
                }
                self.run = Run::None
            }
            A if e.ctrl => (self.anchor, self.caret, self.run) = (0, len, Run::None),
            // all selected, so the text is typed over it; an empty text deletes it
            Replace => {
                (self.anchor, self.caret, self.run) = (0, len, Run::None);
                if e.text.is_empty() {
                    self.delete(v, 0..len)
                }
            }
            C | Insert if e.ctrl => self.copy(v),
            X if e.ctrl => {
                self.copy(v);
                if self.caret != self.anchor {
                    self.delete(v, self.sel())
                }
            }
            Z if e.ctrl => {
                if let Some((t, c)) = self.undo.take() {
                    self.undo = Some((v.iter().collect(), self.caret));
                    *v = t.chars().collect();
                    (self.caret, self.anchor, self.run) = (c, c, Run::None);
                }
            }
            _ => {}
        }
        match e.key {
            Back | Delete => (Some("key-delete"), true),
            Shift | Ctrl | Text | Replace => (None, true),
            _ => {
                let n = osm_beatmap::random::shared().next_range(1, 5) as usize - 1;
                (
                    Some(
                        if april_first() {
                            ["key-smash-1", "key-smash-2", "key-smash-3", "key-smash-4"]
                        } else {
                            ["key-press-1", "key-press-2", "key-press-3", "key-press-4"]
                        }[n],
                    ),
                    true,
                )
            }
        }
    }

    fn sel(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// Left / Right: by a character or (Ctrl) to a word start; Shift extends the selection, else a selection collapses to that side.
    fn step(&mut self, v: &[char], right: bool, word: bool, extend: bool) {
        let (n, mut at) = (v.len(), self.caret);
        if !extend && !word && self.caret != self.anchor {
            at = if right {
                self.sel().end
            } else {
                self.sel().start
            };
        } else if right && word {
            while at < n && !v[at].is_whitespace() {
                at += 1
            }
            while at < n && v[at].is_whitespace() {
                at += 1
            }
        } else if word {
            while at > 0 && v[at - 1].is_whitespace() {
                at -= 1
            }
            while at > 0 && !v[at - 1].is_whitespace() {
                at -= 1
            }
        } else if right {
            at = (at + 1).min(n)
        } else {
            at = at.saturating_sub(1)
        }
        self.caret = at;
        if !extend {
            self.anchor = at
        }
        self.run = Run::None;
    }

    /// Saves the undo step unless this change continues the last one of its kind.
    fn save(&mut self, v: &[char], run: Run) {
        if run == Run::None || run != self.run {
            self.undo = Some((v.iter().collect(), self.caret))
        }
        self.run = run;
    }

    fn delete(&mut self, v: &mut Vec<char>, r: std::ops::Range<usize>) {
        self.save(
            v,
            if r.len() == 1 && self.caret == self.anchor {
                Run::Delete
            } else {
                Run::None
            },
        );
        self.caret = r.start;
        self.anchor = r.start;
        v.drain(r);
    }

    fn insert(&mut self, v: &mut Vec<char>, s: &[char]) {
        let typing = s.len() == 1 && self.caret == self.anchor;
        self.save(v, if typing { Run::Insert } else { Run::None });
        let r = self.sel();
        v.splice(r.clone(), s.iter().copied());
        self.caret = r.start + s.len();
        self.anchor = self.caret;
        if !typing {
            self.run = Run::None
        }
    }

    fn copy(&self, v: &[char]) {
        if self.caret != self.anchor {
            *COPIED.lock().unwrap() = Some(v[self.sel()].iter().collect())
        }
    }
}

/// Today is April 1st (local time).
fn april_first() -> bool {
    month_day(crate::select::now_ticks()) == (4, 1)
}

/// (month, day) of .NET ticks (proleptic Gregorian).
fn month_day(ticks: i64) -> (i64, i64) {
    // days since 0000-03-01
    let z = ticks.div_euclid(864_000_000_000) - 719_162 + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    (
        if mp < 10 { mp + 3 } else { mp - 9 },
        doy - (153 * mp + 2) / 5 + 1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(key: Key, ctrl: bool, shift: bool) -> Edit {
        Edit {
            ctrl,
            shift,
            ..Edit::key(key)
        }
    }

    #[test]
    fn replace_takes_the_whole_text_in_either_kind_of_box() {
        for arrows in [true, false] {
            let (mut t, mut e) = ("old text".to_string(), TextEdit::default());
            e.apply(&mut t, &[k(Key::Home, false, false)], arrows, 0);
            let s = e.apply(&mut t, &[Edit::replace("new")], arrows, 0);
            assert!(s.is_empty());
            assert_eq!((t.as_str(), e.before_caret(&t)), ("new", "new"));
            e.apply(&mut t, &[Edit::replace("")], arrows, 0);
            assert_eq!(t, "");
            // one undo step back to the text before
            e.apply(&mut t, &[k(Key::Z, true, false)], arrows, 0);
            assert_eq!(t, "new");
        }
    }

    #[test]
    fn edits_like_an_edit_control() {
        let (mut t, mut e) = (String::new(), TextEdit::default());
        let s = e.apply(
            &mut t,
            &[
                Edit::typed("a"),
                Edit::typed("c"),
                k(Key::Left, false, false),
                Edit::typed("b"),
            ],
            true,
            0,
        );
        assert_eq!((t.as_str(), e.before_caret(&t)), ("abc", "ab"));
        assert_eq!(s[2], "key-movement");
        // Home + Shift+End selects all; typing replaces it; Ctrl+Z brings it back, a second Ctrl+Z redoes
        e.apply(
            &mut t,
            &[
                k(Key::Home, false, false),
                k(Key::End, false, true),
                Edit::typed("x"),
            ],
            true,
            0,
        );
        assert_eq!(t, "x");
        e.apply(&mut t, &[k(Key::Z, true, false)], true, 0);
        assert_eq!(t, "abc");
        e.apply(&mut t, &[k(Key::Z, true, false)], true, 0);
        assert_eq!(t, "x");
        // stable's Ctrl+Backspace: the whitespace and word before the caret, silently
        t = "one two  ".into();
        let s = e.apply(&mut t, &[k(Key::Back, true, false)], true, 0);
        assert!(t == "one " && s.is_empty());
        // Ctrl+Left to the word start, Delete there; Ctrl+A + Ctrl+X copies and empties
        t = "ab cd".into();
        let s = e.apply(
            &mut t,
            &[k(Key::Left, true, false), k(Key::Delete, false, false)],
            true,
            0,
        );
        assert_eq!((t.as_str(), s[1]), ("ab d", "key-delete"));
        e.apply(
            &mut t,
            &[k(Key::A, true, false), k(Key::X, true, false)],
            true,
            0,
        );
        assert_eq!((t.as_str(), take_copied().as_deref()), ("", Some("ab d")));
        // a paste keeps the first line; Alt shortcuts and Enter type nothing
        let paste = Edit {
            text: "p\nq".into(),
            ..k(Key::V, true, false)
        };
        let s = e.apply(
            &mut t,
            &[
                paste,
                Edit {
                    alt: true,
                    ..Edit::typed("z")
                },
                Edit {
                    text: "\r".into(),
                    ..Edit::key(Key::Enter)
                },
            ],
            true,
            0,
        );
        assert!(t == "p" && s.len() == 1);
    }

    #[test]
    fn search_boxes_keep_the_caret_at_the_end_and_limit_the_length() {
        let (mut t, mut e) = ("abc".to_string(), TextEdit::default());
        let s = e.apply(
            &mut t,
            &[
                k(Key::Left, false, false),
                Edit::typed("d"),
                k(Key::Home, false, false),
                Edit::typed("e"),
            ],
            false,
            5,
        );
        assert_eq!((t.as_str(), s.len()), ("abcde", 3));
        e.apply(&mut t, &[Edit::typed("f")], false, 5);
        assert_eq!(t, "abcde");
        // changed from outside: the caret goes to the end
        t = "xy".into();
        e.apply(&mut t, &[Edit::typed("z")], true, 0);
        assert_eq!(t, "xyz");
    }

    #[test]
    fn dates_from_ticks() {
        // 2024-04-01 and 2024-02-29 (a leap day), as .NET ticks
        let day = |d: i64| (719_162 + d) * 864_000_000_000;
        assert_eq!(month_day(day(19_814)), (4, 1));
        assert_eq!(month_day(day(19_782)), (2, 29));
    }
}
