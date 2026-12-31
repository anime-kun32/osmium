//! The account creation dialog (Options > General > "Create an account"): a pDialog titled "Account Creation" with three text boxes,
//! each with a label, a description and an error line, then two options: "Create my account!" (LimeGreen) and "Cancel" (LightGray).
//! Look (virtual units from the left edge, widescreen): from y 60, per box: label "<name>:" 16 white (shadowed) at (30, y), the box
//! (pTextBox 16, bold, 450 wide) at (150, y); y += 30; the description 12 white wrapped at 540 at (30, y); y += its height; the error
//! line 12 OrangeRed at (30, y); y += 20. The options start 10 below that. Everything but the options fades in over 300 ms.
//! Boxes: background (50,50,50) α 80, α 200 focused; 2-unit border (180,180,180), white focused, red when typing past the limit
//! (username 15, email 50, password 50 characters); the password shows as '*'. The caret hides at the limit.
//! Input: a click (on release) focuses a box, a press outside the focused one unfocuses it; Tab cycles username → email → password →
//! username; with a box focused Enter / Esc only leave it, else Enter creates the account, Esc cancels and 1 / 2 pick an option.
//! Every text or focus change runs a check of the values against the server 750 ms later (`check=1`, nothing is created); its errors show
//! under the boxes, flashing white → OrangeRed over 500 ms. "Create my account!" sends the real request behind a "Creating account..."
//! centre message; on success the game signs in with the new account and the dialog closes. A reply with a URL instead sends the user
//! to the web site to register.
use crate::collections::{boxed, cursor_bar, cursor_blink, text_cursor};
use crate::dialog::{button_caps, button_tint, draw_button, out_bounce, prog};
use crate::draw::Canvas;
use crate::skinned::{ease_out, Sp};
use crate::text_edit::{Edit, Key, TextEdit};
use crate::widgets::{put, Texts};
use osm_assets::{Resources, SkinLookup};

const LIME_GREEN: [u8; 3] = [50, 205, 50];
const LIGHT_GRAY: [u8; 3] = [211, 211, 211];
const ORANGE_RED: [u8; 3] = [255, 69, 0];
/// (label, description, length limit); box 2 is the password
const BOXES: [(&str, &str, usize); 3] = [
    ("Username", "Others will recognise you by this name. Make sure you are happy with it!", 15),
    ("Email Address", "Will be used for notifications, account verification and in the case you forget your password. No spam, ever. Make sure to get it right!", 50),
    ("Password", "At least 8 characters long. Choose something long but also something you will remember, like a line from your favourite song.", 50),
];
const OPTIONS: [(&str, [u8; 3]); 2] = [("Create my account!", LIME_GREEN), ("Cancel", LIGHT_GRAY)];
const USERNAME: usize = 0;
const EMAIL: usize = 1;
const PASSWORD: usize = 2;

/// The server's answer to a registration request.
#[derive(Debug, PartialEq, Clone)]
pub enum Reply {
    /// accepted (`None`), or refused with these errors
    Done(Option<Errors>),
    /// no usable answer (stable: "An unknown error occurred.")
    Failed,
    /// nothing was sent (no server is set)
    NotSent,
}

/// A refusal: each box's errors (joined), or a web page to register on instead, with a message.
#[derive(Debug, PartialEq, Clone, Default)]
pub struct Errors {
    pub username: Option<String>,
    pub email: Option<String>,
    pub password: Option<String>,
    pub redirect: Option<String>,
    pub message: Option<String>,
}

/// What the host should do.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// POST the registration (`check`: only validate) and hand the reply to `finish` with this `id`
    Request {
        id: u64,
        check: bool,
        username: String,
        email: String,
        password: String,
    },
    /// the centre message for `ms` ms
    Massive(String, f64),
    /// clear the centre message
    ClearMassive,
    /// a notification (stable's default: dark red, 100 ms per character)
    Notify(String),
    OpenUrl(String),
    /// sign in with the new account (stable's `Options.PerformLogin`)
    Login(String, String),
}

/// One frame of input: mouse in window px, buttons held, key presses for the focused box, keys pressed this frame.
pub struct In<'a> {
    pub mouse: (f32, f32),
    pub buttons: i32,
    pub edits: &'a [Edit],
    pub enter: bool,
    pub escape: bool,
    pub tab: bool,
    pub digit: Option<usize>,
}

pub struct AccountDialog {
    texts: Texts,
    caps: Option<(Sp, Sp, Sp)>,
    /// opened at; closing (at, clicked option: it fades out over 600 ms instead of 120)
    at: f64,
    closed: Option<(f64, Option<usize>)>,
    open: bool,
    fields: [String; 3],
    focus: Option<usize>,
    focus_at: f64,
    edit: TextEdit,
    /// a box's border is red: the last change went past its limit
    red: [bool; 3],
    errors: [String; 3],
    flash_at: f64,
    opt_hover: [(bool, f64); 2],
    flash: [f64; 2],
    pressed: Option<(Press, (f32, f32))>,
    prev_buttons: i32,
    /// the pending value check's time; a request is out (`isRunning`); the dialog's id (a reply for an older one only signs in)
    check_at: Option<f64>,
    running: bool,
    id: u64,
    events: Vec<Event>,
    /// the cursor of a box that lost the focus, fading out over 50 ms: (box, text before it, since, alpha then)
    cursor_out: Option<(usize, String, f64, f32)>,
    /// value checks still due for earlier dialogs (stable's scheduler runs them on the old dialog): (at, dialog id, values)
    orphans: Vec<(f64, u64, [String; 3])>,
    /// sounds made outside `update` (a box unfocused by the dialog closing), played with the next frame's
    out: Vec<&'static str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Press {
    Opt(usize),
    Box(usize),
}

impl AccountDialog {
    pub fn reskin(&mut self, skin: &SkinLookup) {
        self.caps = button_caps(skin)
    }
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        Self {
            texts: Texts::new(res),
            caps: button_caps(skin),
            ..Self::new_bare()
        }
    }

    /// A fresh dialog (stable makes a new one each time: empty boxes, nothing running).
    pub fn show(&mut self, now: f64) {
        // the old dialog's requests and messages still go out
        let (texts, caps, id) = (
            std::mem::replace(&mut self.texts, Texts::empty()),
            self.caps.take(),
            self.id + 1,
        );
        let mut orphans = std::mem::take(&mut self.orphans);
        if let Some(t) = self.check_at.filter(|_| !self.running) {
            orphans.push((t, self.id, self.fields.clone()))
        }
        let (events, out) = (
            std::mem::take(&mut self.events),
            std::mem::take(&mut self.out),
        );
        *self = Self {
            texts,
            caps,
            at: now,
            open: true,
            id,
            orphans,
            events,
            out,
            ..Self::new_bare()
        };
    }
    fn new_bare() -> Self {
        Self {
            texts: Texts::empty(),
            caps: None,
            at: 0.0,
            closed: None,
            open: false,
            fields: Default::default(),
            focus: None,
            focus_at: 0.0,
            edit: TextEdit::default(),
            red: [false; 3],
            errors: Default::default(),
            flash_at: f64::MIN,
            opt_hover: [(false, f64::MIN); 2],
            flash: [f64::MIN; 2],
            pressed: None,
            prev_buttons: 0,
            check_at: None,
            running: false,
            id: 0,
            events: vec![],
            out: vec![],
            cursor_out: None,
            orphans: vec![],
        }
    }

    /// On screen (or fading out).
    pub fn active(&self) -> bool {
        self.open
    }
    pub fn taking_input(&self) -> bool {
        self.open && self.closed.is_none()
    }
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn close(&mut self, now: f64, clicked: Option<usize>) {
        if self.closed.is_some() {
            return;
        }
        // the boxes' disposal unfocuses them (with the commit sound)
        if let Some(f) = self.focus.take() {
            self.unfocused(f, now);
            self.out.push("key-confirm")
        }
        self.closed = Some((now, clicked));
    }

    /// The text box's text or a focus changed: the values are checked 750 ms after the last one.
    fn changed(&mut self, now: f64) {
        self.check_at = Some(now + 750.0)
    }

    fn focus_got(&mut self, f: usize, now: f64) {
        if self.focus == Some(f) {
            return;
        }
        (self.focus, self.focus_at, self.edit) = (Some(f), now, TextEdit::default());
        self.red[f] = false;
        self.changed(now);
    }
    fn focus_lost(&mut self, f: usize, now: f64, sounds: &mut Vec<&'static str>) {
        if self.focus != Some(f) {
            return;
        }
        self.focus = None;
        self.unfocused(f, now);
        self.red[f] = false;
        sounds.push("key-confirm");
        self.changed(now);
    }

    /// Box `f` lost the focus: its cursor fades out from where it is (it isn't drawn at the length limit).
    fn unfocused(&mut self, f: usize, now: f64) {
        let n = self.fields[f].chars().count();
        self.cursor_out = (n != BOXES[f].2).then(|| {
            let pre = self.edit.before_caret(&self.fields[f]).to_string();
            (
                f,
                if f == PASSWORD {
                    "*".repeat(pre.chars().count())
                } else {
                    pre
                },
                now,
                cursor_blink(self.focus_at, now),
            )
        });
    }

    /// A mode change (stable closes its mode-specific dialogs, this one included, without the cancel action).
    pub fn mode_changed(&mut self, now: f64) {
        if self.taking_input() {
            self.close(now, None)
        }
    }

    /// Every frame, open or not: the value checks that are due (stable's scheduler runs them even after the dialog closed).
    pub fn tick(&mut self, now: f64) {
        if self.check_at.is_some_and(|t| now >= t) {
            self.check_at = None;
            self.perform(true, now)
        }
        let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.orphans)
            .into_iter()
            .partition(|o| now >= o.0);
        self.orphans = rest;
        // an old dialog's check: its empty values only touch its own (gone) error lines
        for (_, id, [username, email, password]) in due {
            if [&username, &email, &password].iter().all(|v| !v.is_empty()) {
                self.events.push(Event::Request {
                    id,
                    check: true,
                    username,
                    email,
                    password,
                })
            }
        }
    }

    fn set_errors(&mut self, [u, e, p]: [Option<String>; 3], now: f64) {
        for (k, v) in [(USERNAME, u), (EMAIL, e), (PASSWORD, p)] {
            if let Some(v) = v {
                self.errors[k] = v
            }
        }
        self.flash_at = now;
    }

    /// Sends the values (`check`: only to validate them); an empty box stops it with its error (unless all are empty).
    fn perform(&mut self, check: bool, now: f64) {
        if self.running {
            return;
        }
        if self.fields.iter().any(String::is_empty) {
            self.errors = Default::default();
            if self.fields.iter().any(|f| !f.is_empty()) {
                let need = |k: usize, t: &str| self.fields[k].is_empty().then(|| t.to_string());
                let errs = [
                    need(USERNAME, "Please enter a username"),
                    need(EMAIL, "Please enter an email"),
                    need(PASSWORD, "Please enter a password"),
                ];
                self.set_errors(errs, now);
            }
            return;
        }
        if !check {
            self.events
                .push(Event::Massive("Creating account...".into(), 90000.0))
        }
        self.running = true;
        let [username, email, password] = self.fields.clone();
        self.events.push(Event::Request {
            id: self.id,
            check,
            username,
            email,
            password,
        });
    }

    /// The reply to `Event::Request` `id`.
    pub fn finish(
        &mut self,
        id: u64,
        check: bool,
        username: &str,
        email: &str,
        password: &str,
        reply: Reply,
        now: f64,
    ) {
        let current = id == self.id;
        match reply {
            Reply::Failed => self
                .events
                .push(Event::Notify("An unknown error occurred.".into())),
            Reply::NotSent => {}
            Reply::Done(None) => {
                if current {
                    self.errors = Default::default()
                }
                if !check {
                    self.events
                        .push(Event::Login(username.into(), password.into()));
                    if current {
                        self.close(now, None)
                    }
                }
            }
            Reply::Done(Some(e)) => {
                if current {
                    self.errors = Default::default();
                    self.set_errors([e.username, e.email, e.password], now);
                }
                if let Some(url) = e.redirect.filter(|u| !u.is_empty()) {
                    self.events
                        .push(Event::Notify(e.message.unwrap_or_else(|| {
                            "Please register via the web site!".into()
                        })));
                    self.events.push(Event::OpenUrl(format!(
                        "{url}?username={username}&email={email}"
                    )));
                    if current {
                        self.close(now, None)
                    }
                }
            }
        }
        if current {
            self.running = false
        }
        self.events.push(Event::ClearMassive);
    }

    fn pick(&mut self, k: usize, now: f64, sounds: &mut Vec<&'static str>) {
        sounds.push("!click-short-confirm");
        self.flash[k] = now;
        if k == 0 {
            self.perform(false, now)
        } else {
            self.cancel(now)
        }
    }
    fn cancel(&mut self, now: f64) {
        self.close(now, None);
        self.events.push(Event::ClearMassive);
    }

    /// Element positions for a window height: each box's y, the options' y, the box height.
    fn layout(&mut self, h: f32) -> ([f32; 3], f32, f32) {
        let r = h / 480.0;
        let mut y = 60.0;
        let mut ys = [0.0; 3];
        for (k, (_, desc, _)) in BOXES.iter().enumerate() {
            ys[k] = y;
            y += 30.0;
            y += self
                .texts
                .img_wrapped(desc, 12.0, 0, true, h, Some(540.0))
                .map_or(0.0, |i| i.h as f32 / r);
            y += 20.0;
        }
        let bh = self
            .texts
            .img("Ag", 16.0, 1, false, h)
            .map_or(16.0, |i| i.h as f32 / r);
        (ys, y + 10.0, bh)
    }
    fn opt_xy(&self, i: usize, vw: f32, top: f32, now: f64) -> (f32, f32) {
        let s = if i.is_multiple_of(2) { 40.0 } else { -40.0 };
        (
            crate::half_width_scaled(vw) - 230.0
                + s * (1.0 - out_bounce(prog(now, self.at + 60.0 * i as f64, 800.0))),
            top + 50.0 * i as f32,
        )
    }

    pub fn update(&mut self, now: f64, i: &In, (w, h): (usize, usize)) -> Vec<&'static str> {
        let mut sounds = std::mem::take(&mut self.out);
        if let Some((t, _)) = self.closed {
            if now - t >= 600.0 {
                self.open = false
            }
        }
        if !self.taking_input() {
            self.prev_buttons = i.buttons;
            return sounds;
        }
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let m = (i.mouse.0 / r, i.mouse.1 / r);
        let inside = |[x0, y0, x1, y1]: [f32; 4]| m.0 >= x0 && m.0 < x1 && m.1 >= y0 && m.1 < y1;
        let press = i.buttons & !self.prev_buttons & 3 != 0;
        let release = self.prev_buttons & !i.buttons & 3 != 0;
        self.prev_buttons = i.buttons;
        let (ys, top, bh) = self.layout(h as f32);
        let box_rect = |k: usize| [150.0, ys[k], 600.0, ys[k] + bh];
        for k in 0..2 {
            let (x, y) = self.opt_xy(k, vw, top, now);
            let on = inside([x, y, x + 460.0, y + 40.0]);
            if on != self.opt_hover[k].0 {
                self.opt_hover[k] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        let on_opt = (0..2).find(|&k| self.opt_hover[k].0);
        let on_box = (0..3).find(|&k| inside(box_rect(k)));
        if press {
            if let Some(f) = self.focus.filter(|&f| !inside(box_rect(f))) {
                self.focus_lost(f, now, &mut sounds)
            }
            self.pressed = on_opt
                .map(Press::Opt)
                .or(on_box.map(Press::Box))
                .map(|p| (p, m));
        }
        if release {
            match self
                .pressed
                .take()
                .filter(|&(_, at)| (at.0 - m.0).hypot(at.1 - m.1) < 10.0)
                .map(|p| p.0)
            {
                Some(Press::Opt(k)) if on_opt == Some(k) => self.pick(k, now, &mut sounds),
                Some(Press::Box(k)) if on_box == Some(k) => self.focus_got(k, now),
                _ => {}
            }
        }
        if !self.taking_input() {
            return sounds;
        }
        if let Some(f) = self.focus {
            // the password box can't be copied from
            let edits: Vec<Edit> = i
                .edits
                .iter()
                .filter(|e| {
                    f != PASSWORD || !(e.ctrl && matches!(e.key, Key::C | Key::X | Key::Insert))
                })
                .cloned()
                .collect();
            let before = self.fields[f].clone();
            sounds.extend(
                self.edit
                    .apply(&mut self.fields[f], &edits, true, BOXES[f].2),
            );
            if self.fields[f] != before {
                self.red[f] = false;
                self.changed(now)
            }
            // a change the limit undid
            else if edits.iter().any(|e| !e.text.is_empty()) {
                self.red[f] = true
            }
        }
        // Tab goes past the box to the dialog: username → email → password → username
        if i.tab {
            let next = match self.focus {
                Some(USERNAME) => EMAIL,
                Some(EMAIL) => PASSWORD,
                _ => USERNAME,
            };
            if let Some(f) = self.focus {
                self.focus_lost(f, now, &mut sounds)
            }
            self.focus_got(next, now);
        } else if let Some(f) = self.focus {
            if i.enter || i.escape {
                self.focus_lost(f, now, &mut sounds)
            }
        } else if i.enter {
            self.perform(false, now);
        } else if i.escape {
            self.cancel(now);
        } else if let Some(d) = i.digit.filter(|&d| (1..=2).contains(&d)) {
            self.pick(d - 1, now, &mut sounds);
        }
        sounds
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        if !self.open {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = w / r;
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let closed = self.closed;
        let close_k = |clicked: Option<usize>| {
            closed.map_or(1.0, |(t, c)| {
                1.0 - prog(
                    now,
                    t,
                    if clicked.is_some() && clicked == c {
                        600.0
                    } else {
                        120.0
                    },
                )
            })
        };
        let a = prog(now, self.at, 300.0) * close_k(None);
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 240.0 / 255.0 * a, false);
        if let Some(t) =
            self.texts
                .img_wrapped("Account Creation", 24.0, 0, true, h, Some(vw - 2.0))
        {
            put(cv, &t, (2.0, 2.0), (0.0, 0.0), [255; 3], a)
        }
        let (ys, top, bh) = self.layout(h);
        let flash = prog(now, self.flash_at, 500.0);
        let err_tint: [u8; 3] =
            std::array::from_fn(|j| (255.0 + (ORANGE_RED[j] as f32 - 255.0) * flash).round() as u8);
        for (k, &(label, desc, limit)) in BOXES.iter().enumerate() {
            let y = ys[k];
            if let Some(t) = self.texts.img(&format!("{label}:"), 16.0, 0, true, h) {
                put(cv, &t, (30.0, y), (0.0, 0.0), [255; 3], a)
            }
            let focused = self.focus == Some(k);
            let border = if self.red[k] {
                [255, 0, 0]
            } else if focused {
                [255; 3]
            } else {
                [180; 3]
            };
            boxed(
                cv,
                [150.0, y, 450.0, bh],
                [50; 3],
                if focused { 200.0 } else { 80.0 } / 255.0 * a,
                border,
                2.0,
                a,
                r,
            );
            if closed.is_none() {
                crate::text_edit::text_box(
                    [150.0, y, 600.0, y + bh],
                    r,
                    &self.fields[k],
                    k == PASSWORD,
                )
            }
            let shown = if k == PASSWORD {
                "*".repeat(self.fields[k].chars().count())
            } else {
                self.fields[k].clone()
            };
            if let Some(t) = self.texts.img(&shown, 16.0, 1, false, h) {
                put(cv, &t, (150.0, y), (0.0, 0.0), [255; 3], a)
            }
            if focused && self.fields[k].chars().count() != limit {
                let pre = self.edit.before_caret(&self.fields[k]).to_string();
                let pre = if k == PASSWORD {
                    "*".repeat(pre.chars().count())
                } else {
                    pre
                };
                text_cursor(
                    cv,
                    &mut self.texts,
                    &pre,
                    16.0,
                    (150.0, y),
                    self.focus_at,
                    now,
                    a,
                );
            }
            let dy = y + 30.0;
            let dh = self
                .texts
                .img_wrapped(desc, 12.0, 0, true, h, Some(540.0))
                .map(|t| {
                    put(cv, &t, (30.0, dy), (0.0, 0.0), [255; 3], a);
                    t.h as f32 / r
                })
                .unwrap_or(0.0);
            let err = self.errors[k].clone();
            if let Some(t) = self.texts.img(&err, 12.0, 0, true, h) {
                put(cv, &t, (30.0, dy + dh), (0.0, 0.0), err_tint, a)
            }
        }
        if let Some((k, pre, t, a0)) = self.cursor_out.clone() {
            let ka = a0 * (1.0 - prog(now, t, 50.0));
            if ka > 0.0 {
                cursor_bar(cv, &mut self.texts, &pre, 16.0, (150.0, ys[k]), ka)
            } else {
                self.cursor_out = None
            }
        }
        for (k, &(label, colour)) in OPTIONS.iter().enumerate() {
            let ka = ease_out(prog(now, self.at + 60.0 * k as f64, 800.0)) * close_k(Some(k));
            if ka <= 0.0 {
                continue;
            }
            let (x, y) = self.opt_xy(k, vw, top, now);
            if let Some(caps) = &self.caps {
                draw_button(
                    cv,
                    caps,
                    x,
                    y,
                    button_tint(colour, self.opt_hover[k], self.flash[k], now),
                    ka,
                    r,
                )
            }
            if let Some(t) = self.texts.img(
                &format!("{}. {label}", k + 1),
                14.0 * 40.0 / 18.0,
                3,
                true,
                h,
            ) {
                put(cv, &t, (x + 230.0, y + 20.0), (0.5, 0.5), [255; 3], ka)
            }
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

/// The registration POST's form (stable's web request body: multipart, one part per value, in this order).
pub fn form(username: &str, email: &str, password: &str, check: bool) -> Vec<u8> {
    let mut out = String::new();
    for (name, value) in [
        ("user[username]", username),
        ("user[user_email]", email),
        ("user[password]", password),
        ("check", if check { "1" } else { "0" }),
    ] {
        out += &format!(
            "--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n",
            crate::submit::BOUNDARY
        );
    }
    out += &format!("--{}--\r\n", crate::submit::BOUNDARY);
    out.into_bytes()
}

/// A refused request's body: its `form_error` (`{"user": {"username": [..], "user_email": [..], "password": [..]}}`, each list joined),
/// else a `url` (and `error` message) to register on the web site; `None`: neither (an unknown error).
/// A `form_error` of null counts as accepted, like stable's.
pub fn parse_refusal(body: &str) -> Option<Option<Errors>> {
    let Json::Obj(root) = Json::parse(body)? else {
        return None;
    };
    let get = |o: &[(String, Json)], k: &str| {
        o.iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.clone())
    };
    let joined = |v: Option<Json>| -> Result<Option<String>, ()> {
        match v {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Arr(a)) => a
                .into_iter()
                .map(|s| if let Json::Str(s) = s { Ok(s) } else { Err(()) })
                .collect::<Result<Vec<_>, _>>()
                .map(|v| Some(v.concat())),
            _ => Err(()),
        }
    };
    let text = |v: Option<Json>| -> Result<Option<String>, ()> {
        match v {
            None | Some(Json::Null) => Ok(None),
            Some(Json::Str(s)) => Ok(Some(s)),
            _ => Err(()),
        }
    };
    let form = |v: Json| -> Result<Option<Errors>, ()> {
        let o = match v {
            Json::Null => return Ok(None),
            Json::Obj(o) => o,
            _ => return Err(()),
        };
        let mut e = Errors {
            message: text(get(&o, "message"))?,
            redirect: text(get(&o, "redirect"))?,
            ..Default::default()
        };
        match get(&o, "user") {
            None | Some(Json::Null) => {}
            Some(Json::Obj(u)) => {
                (e.username, e.email, e.password) = (
                    joined(get(&u, "username"))?,
                    joined(get(&u, "user_email"))?,
                    joined(get(&u, "password"))?,
                )
            }
            _ => return Err(()),
        }
        Ok(Some(e))
    };
    if let Some(Ok(r)) = get(&root, "form_error").map(form) {
        return Some(r);
    }
    match (get(&root, "url"), get(&root, "error")) {
        (Some(Json::Str(url)), msg) if !url.is_empty() => Some(Some(Errors {
            redirect: Some(url),
            message: if let Some(Json::Str(m)) = msg {
                Some(m)
            } else {
                None
            },
            ..Default::default()
        })),
        _ => None,
    }
}

/// Just enough JSON for the replies.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub(crate) fn parse(s: &str) -> Option<Json> {
        let c: Vec<char> = s.chars().collect();
        let mut i = 0;
        let v = Self::value(&c, &mut i)?;
        Self::ws(&c, &mut i);
        (i == c.len()).then_some(v)
    }
    fn ws(c: &[char], i: &mut usize) {
        while c.get(*i).is_some_and(|c| c.is_whitespace()) {
            *i += 1
        }
    }
    fn value(c: &[char], i: &mut usize) -> Option<Json> {
        Self::ws(c, i);
        let lit = |i: &mut usize, w: &str, v: Json| {
            let n = w.chars().count();
            (c.get(*i..*i + n)?.iter().copied().eq(w.chars())).then(|| {
                *i += n;
                v
            })
        };
        match *c.get(*i)? {
            'n' => lit(i, "null", Json::Null),
            't' => lit(i, "true", Json::Bool(true)),
            'f' => lit(i, "false", Json::Bool(false)),
            '"' => Self::string(c, i).map(Json::Str),
            '[' => {
                *i += 1;
                let mut v = vec![];
                Self::ws(c, i);
                if c.get(*i) == Some(&']') {
                    *i += 1;
                    return Some(Json::Arr(v));
                }
                loop {
                    v.push(Self::value(c, i)?);
                    Self::ws(c, i);
                    match c.get(*i)? {
                        ',' => *i += 1,
                        ']' => {
                            *i += 1;
                            return Some(Json::Arr(v));
                        }
                        _ => return None,
                    }
                }
            }
            '{' => {
                *i += 1;
                let mut v = vec![];
                Self::ws(c, i);
                if c.get(*i) == Some(&'}') {
                    *i += 1;
                    return Some(Json::Obj(v));
                }
                loop {
                    Self::ws(c, i);
                    let k = Self::string(c, i)?;
                    Self::ws(c, i);
                    if c.get(*i) != Some(&':') {
                        return None;
                    }
                    *i += 1;
                    v.push((k, Self::value(c, i)?));
                    Self::ws(c, i);
                    match c.get(*i)? {
                        ',' => *i += 1,
                        '}' => {
                            *i += 1;
                            return Some(Json::Obj(v));
                        }
                        _ => return None,
                    }
                }
            }
            _ => {
                let start = *i;
                while c
                    .get(*i)
                    .is_some_and(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                {
                    *i += 1
                }
                c[start..*i]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .ok()
                    .map(Json::Num)
            }
        }
    }
    fn string(c: &[char], i: &mut usize) -> Option<String> {
        if c.get(*i) != Some(&'"') {
            return None;
        }
        *i += 1;
        let mut s = String::new();
        loop {
            match *c.get(*i)? {
                '"' => {
                    *i += 1;
                    return Some(s);
                }
                '\\' => {
                    *i += 1;
                    match *c.get(*i)? {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        'r' => s.push('\r'),
                        'b' => s.push('\u{8}'),
                        'f' => s.push('\u{c}'),
                        'u' => {
                            let hex = |i: usize| {
                                u32::from_str_radix(
                                    &c.get(i..i + 4)?.iter().collect::<String>(),
                                    16,
                                )
                                .ok()
                            };
                            let mut u = hex(*i + 1)?;
                            *i += 4;
                            // a surrogate pair
                            if (0xd800..0xdc00).contains(&u)
                                && c.get(*i + 1) == Some(&'\\')
                                && c.get(*i + 2) == Some(&'u')
                            {
                                if let Some(lo) =
                                    hex(*i + 3).filter(|l| (0xdc00..0xe000).contains(l))
                                {
                                    u = 0x10000 + ((u - 0xd800) << 10) + (lo - 0xdc00);
                                    *i += 6
                                }
                            }
                            s.push(char::from_u32(u).unwrap_or('\u{fffd}'));
                        }
                        x => s.push(x),
                    }
                    *i += 1;
                }
                x => {
                    s.push(x);
                    *i += 1
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dlg() -> AccountDialog {
        let mut d = AccountDialog::new_bare();
        d.show(0.0);
        d
    }
    fn key(d: &mut AccountDialog, now: f64, f: impl FnOnce(&mut In)) -> Vec<&'static str> {
        let mut i = In {
            mouse: (-100.0, -100.0),
            buttons: 0,
            edits: &[],
            enter: false,
            escape: false,
            tab: false,
            digit: None,
        };
        f(&mut i);
        d.tick(now);
        d.update(now, &i, (640, 480))
    }
    fn typed(d: &mut AccountDialog, now: f64, s: &str) {
        let e = [Edit::typed(s)];
        d.update(
            now,
            &In {
                mouse: (-100.0, -100.0),
                buttons: 0,
                edits: &e,
                enter: false,
                escape: false,
                tab: false,
                digit: None,
            },
            (640, 480),
        );
    }

    #[test]
    fn tab_cycles_and_typing_respects_the_limit() {
        let mut d = dlg();
        key(&mut d, 1.0, |i| i.tab = true);
        assert_eq!(d.focus, Some(USERNAME));
        typed(&mut d, 2.0, "abcdefghijklmnopq");
        // past 15 characters the change is undone and the border goes red
        assert_eq!(d.fields[USERNAME], "");
        assert!(d.red[USERNAME]);
        typed(&mut d, 3.0, "peppy");
        assert_eq!(
            (d.fields[USERNAME].as_str(), d.red[USERNAME]),
            ("peppy", false)
        );
        let s = key(&mut d, 4.0, |i| i.tab = true);
        assert_eq!((d.focus, s), (Some(EMAIL), vec!["key-confirm"]));
        key(&mut d, 5.0, |i| i.tab = true);
        key(&mut d, 6.0, |i| i.tab = true);
        assert_eq!(d.focus, Some(USERNAME));
        // Enter with a box focused only leaves it
        key(&mut d, 7.0, |i| i.enter = true);
        assert_eq!(d.focus, None);
        assert!(d.take_events().is_empty());
    }

    #[test]
    fn check_runs_after_the_debounce_and_shows_missing_values() {
        let mut d = dlg();
        key(&mut d, 0.0, |i| i.tab = true);
        typed(&mut d, 10.0, "peppy");
        key(&mut d, 700.0, |_| {});
        assert!(d.errors.iter().all(String::is_empty));
        key(&mut d, 760.0, |_| {});
        assert_eq!(
            d.errors,
            [
                "".to_string(),
                "Please enter an email".into(),
                "Please enter a password".into()
            ]
        );
        assert!(d.take_events().is_empty());
        // all filled in: a check request
        d.fields = ["peppy".into(), "a@b.c".into(), "hunter22".into()];
        d.changed(1000.0);
        key(&mut d, 1750.0, |_| {});
        assert_eq!(
            d.take_events(),
            vec![Event::Request {
                id: d.id,
                check: true,
                username: "peppy".into(),
                email: "a@b.c".into(),
                password: "hunter22".into()
            }]
        );
        assert!(d.running);
        let e = Errors {
            username: Some("Username is taken.".into()),
            ..Default::default()
        };
        d.finish(
            d.id,
            true,
            "peppy",
            "a@b.c",
            "hunter22",
            Reply::Done(Some(e)),
            1800.0,
        );
        assert_eq!(d.errors[USERNAME], "Username is taken.");
        assert!(!d.running && d.taking_input());
    }

    #[test]
    fn create_signs_in_on_success_and_escape_cancels() {
        let mut d = dlg();
        d.fields = ["peppy".into(), "a@b.c".into(), "hunter22".into()];
        key(&mut d, 1000.0, |i| i.enter = true);
        let ev = d.take_events();
        assert_eq!(ev[0], Event::Massive("Creating account...".into(), 90000.0));
        assert!(matches!(ev[1], Event::Request { check: false, .. }));
        // a second create while the first is out does nothing
        key(&mut d, 1001.0, |i| i.digit = Some(1));
        assert!(d.take_events().is_empty());
        d.finish(
            d.id,
            false,
            "peppy",
            "a@b.c",
            "hunter22",
            Reply::Done(None),
            1100.0,
        );
        assert_eq!(
            d.take_events(),
            vec![
                Event::Login("peppy".into(), "hunter22".into()),
                Event::ClearMassive
            ]
        );
        assert!(!d.taking_input());
        let mut d = dlg();
        key(&mut d, 1.0, |i| i.escape = true);
        assert_eq!(d.take_events(), vec![Event::ClearMassive]);
        assert!(!d.taking_input());
    }

    #[test]
    fn checks_outlive_the_dialog_and_mode_changes_close_it() {
        let mut d = dlg();
        d.fields = ["peppy".into(), "a@b.c".into(), "hunter22".into()];
        d.changed(0.0);
        d.mode_changed(10.0);
        assert!(!d.taking_input() && d.take_events().is_empty());
        // the check still runs after the close, and after a new dialog opens
        let old = d.id;
        d.show(20.0);
        assert!(d.fields.iter().all(String::is_empty));
        d.tick(749.0);
        assert!(d.take_events().is_empty());
        d.tick(750.0);
        assert!(
            matches!(&d.take_events()[..], [Event::Request { id, check: true, .. }] if *id == old)
        );
        // its reply only clears the centre message
        d.finish(
            old,
            true,
            "peppy",
            "a@b.c",
            "hunter22",
            Reply::Done(Some(Errors {
                username: Some("taken".into()),
                ..Default::default()
            })),
            800.0,
        );
        assert!(d.errors.iter().all(String::is_empty));
        assert_eq!(d.take_events(), vec![Event::ClearMassive]);
    }

    #[test]
    fn unfocusing_fades_the_cursor_from_its_alpha() {
        let mut d = dlg();
        key(&mut d, 0.0, |i| i.tab = true);
        typed(&mut d, 1.0, "ab");
        key(&mut d, 500.0, |i| i.escape = true);
        let (k, pre, t, a0) = d.cursor_out.clone().unwrap();
        assert_eq!((k, pre.as_str(), t), (USERNAME, "ab", 500.0));
        assert!((a0 - cursor_blink(0.0, 500.0)).abs() < 1e-6 && a0 < 1.0);
    }

    #[test]
    fn refusals_parse() {
        let body = r#"{"form_error":{"user":{"username":["Username is taken.","Too short."],"user_email":null,"password":["Too short."]}}}"#;
        assert_eq!(
            parse_refusal(body),
            Some(Some(Errors {
                username: Some("Username is taken.Too short.".into()),
                password: Some("Too short.".into()),
                ..Default::default()
            }))
        );
        assert_eq!(
            parse_refusal(r#"{"url":"https://osu.example/home","error":"Use the site"}"#),
            Some(Some(Errors {
                redirect: Some("https://osu.example/home".into()),
                message: Some("Use the site".into()),
                ..Default::default()
            }))
        );
        assert_eq!(parse_refusal(r#"{"form_error":null}"#), Some(None));
        assert_eq!(parse_refusal("<html>"), None);
        assert_eq!(parse_refusal(r#"{"error":"x"}"#), None);
        assert_eq!(
            Json::parse(r#"["é😀", 1.5, true]"#),
            Some(Json::Arr(vec![
                Json::Str("é😀".into()),
                Json::Num(1.5),
                Json::Bool(true)
            ]))
        );
        let f = String::from_utf8(form("a", "b", "c", true)).unwrap();
        assert!(f.starts_with("-------------------------------28947758029299\r\nContent-Disposition: form-data; name=\"user[username]\"\r\n\r\na\r\n"));
        assert!(f.ends_with(
            "name=\"check\"\r\n\r\n1\r\n-------------------------------28947758029299--\r\n"
        ));
    }
}
