//! Dialog windows drawn by the game, for the ones stable opens as Windows forms (the editor's Song Setup, Timing Setup, Rotate by ...):
//! laid out in 96-DPI px like a form (`Form::add` with the control's place), in the look and behaviour of Windows 10's controls.
//! `Form::update` takes a frame's input and returns what happened (`Ev`), by control id; the owner reads and sets the controls.
use crate::draw::{Canvas, Cmd};
use crate::text_edit::{Edit, TextEdit};
use osm_assets::{Image, Resources};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub type Id = u16;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Style {
    Regular,
    Bold,
    Italic,
}

/// A row of a `Table`: its cells and which bullet (0 red, 1 green) stands before the first.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub cells: Vec<String>,
    pub bullet: usize,
}

/// A details list: (title, width, right-aligned) columns, full-row multiple selection.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Table {
    pub cols: Vec<(&'static str, f32, bool)>,
    pub rows: Vec<Row>,
    pub sel: Vec<bool>,
    pub top: usize,
    pub anchor: usize,
    pub cursor: usize,
}

impl Table {
    pub fn selected(&self) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| self.sel.get(i) == Some(&true))
            .collect()
    }
    /// Select exactly `which`.
    pub fn select(&mut self, which: &[usize]) {
        self.sel = (0..self.rows.len()).map(|i| which.contains(&i)).collect();
        if let Some(&k) = which.first() {
            (self.anchor, self.cursor) = (k, k)
        }
    }
}

pub enum Kind {
    Label {
        style: Style,
        right: bool,
        wrap: bool,
        red: bool,
    },
    Link,
    Button,
    /// a button showing a picture only (a tool strip's)
    Tool(Option<Arc<Image>>),
    /// a colour button (`flat`: a plain square of it, the colour window's)
    Swatch {
        col: [u8; 3],
        flat: bool,
    },
    /// None: neither on nor off
    Check(Option<bool>),
    /// one of the radio buttons in the same container
    Radio(bool),
    Group,
    Panel,
    Text(String),
    Num {
        v: f64,
        min: f64,
        max: f64,
        step: f64,
        dec: usize,
        typed: Option<String>,
    },
    /// a list of values stepped through with arrows (the first at the top: the down arrow goes to the next)
    Domain {
        items: Vec<String>,
        sel: usize,
    },
    Track {
        v: i32,
        min: i32,
        max: i32,
        tick: i32,
        large: i32,
    },
    List {
        items: Vec<String>,
        sel: Option<usize>,
        top: usize,
    },
    /// a drop-down list; `typed`: its text can be typed too
    Combo {
        items: Vec<String>,
        sel: Option<usize>,
        typed: Option<String>,
    },
    Tabs {
        names: Vec<String>,
        sel: usize,
    },
    /// page `n` of the tabs `tabs`
    Page {
        tabs: Id,
        n: usize,
    },
    Table(Table),
    /// a picture clicked / dragged on, with a mark at a fraction of it
    Area {
        img: Option<Arc<Image>>,
        mark: (f32, f32),
    },
}

pub struct Ctl {
    pub id: Id,
    parent: Option<usize>,
    /// x, y, width, height in the client area (96-DPI px)
    pub rect: [f32; 4],
    pub text: String,
    pub kind: Kind,
    pub enabled: bool,
    pub visible: bool,
    /// the text shown while the mouse rests on it
    pub tip: String,
}

/// What happened in a form.
#[derive(Clone, PartialEq, Debug)]
pub enum Ev {
    Click(Id),
    /// the user changed its value (a number: once typed and left, or stepped)
    Change(Id),
    /// a table row was double-clicked (or Enter pressed on it)
    Activate(Id),
    /// a key a table doesn't handle itself: (id, XNA key name, Ctrl held)
    Key(Id, &'static str, bool),
    /// right-clicked: the owner may open a menu (`Form::open_menu`)
    Context(Id),
    /// an entry of the open menu was picked
    Menu(u32),
    /// pressed / dragged on an area, at this fraction of it
    Drag(Id, f32, f32),
    /// a slider was let go of
    Release(Id),
    /// Esc or the close button
    Cancel,
}

/// One frame's input; positions in frame px.
#[derive(Default)]
pub struct In {
    pub mouse: (f32, f32),
    pub down: bool,
    pub right: bool,
    pub wheel: f32,
    /// (XNA key name, first press) for each press and auto-repeat
    pub keys: Vec<(&'static str, bool)>,
    pub edits: Vec<Edit>,
    pub shift: bool,
    pub ctrl: bool,
    pub now: f64,
    pub frame: (f32, f32),
    /// the window's DPI / 96
    pub scale: f32,
    /// the clipboard's text, on a frame with Ctrl+V or a right click
    pub clip: Option<String>,
}

/// The keys a form reads.
pub const KEYS: &[&str] = &[
    "Tab", "Enter", "Escape", "Space", "Left", "Right", "Up", "Down", "Home", "End", "PageUp",
    "PageDown", "Delete", "A", "C", "V", "X",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Whole,
    Up,
    Down,
    Thumb(f32),
    Channel,
    Scroll(f32),
    Text,
}

/// An open menu at (x, y) client px: (id, text, shortcut, enabled); None: a separator.
struct Menu {
    at: (f32, f32),
    items: Vec<Option<(u32, String, &'static str, bool)>>,
    w: f32,
}

/// The text faces and drawn texts, shared by the forms.
struct Fonts {
    faces: [Option<&'static fontdue::Font>; 3],
    aller: Option<fontdue::Font>,
    cache: HashMap<(String, Style, u32, u32), Option<Arc<Image>>>,
    round: HashMap<(u32, [u8; 3], [u8; 3]), Arc<Image>>,
    /// stable's colour button gloss and list bullets
    glass: Option<Arc<Image>>,
    bullets: [Option<Arc<Image>>; 2],
}
thread_local! { static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) } }

impl Fonts {
    fn new() -> Self {
        let res: Vec<Resources> = osm_assets::builtin();
        let aller = res
            .iter()
            .find_map(|r| r.bytes("Aller"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let f = |n| crate::select::system_font(n, 'A');
        Self {
            faces: [f("Segoe UI"), f("Segoe UI:bold"), f("Segoe UI:italic")],
            aller,
            cache: HashMap::new(),
            round: HashMap::new(),
            glass: picture("glassbutton"),
            bullets: [picture("redbullet"), picture("greenbullet")],
        }
    }
    fn face(&self, s: Style) -> Option<&fontdue::Font> {
        self.faces[s as usize].or(self.aller.as_ref())
    }
}

fn fonts<T>(f: impl FnOnce(&mut Fonts) -> T) -> T {
    FONTS.with(|c| f(c.borrow_mut().get_or_insert_with(Fonts::new)))
}

/// A picture of the game's forms (read from the user's osu!.exe); None where the assets don't have it.
pub fn picture(name: &str) -> Option<Arc<Image>> {
    std::fs::read(osm_assets::local::dir().join(format!("{name}.png")))
        .ok()
        .and_then(|b| osm_assets::decode_png(&b))
        .map(Arc::new)
}

fn text_width(s: &str, style: Style, px: f32) -> f32 {
    fonts(|f| {
        f.face(style)
            .map_or(0.0, |x| crate::select::width(x, s, px))
    })
}

const TITLE: f32 = 30.0;
const WHITE: [f32; 3] = [255.0; 3];
const FACE: [f32; 3] = [240.0; 3];
const ACCENT: [f32; 3] = [0.0, 120.0, 215.0];
const BLACK: [u8; 3] = [0; 3];
const GREY: [u8; 3] = [109; 3];
const ROW: f32 = 15.0;
const TABLE_ROW: f32 = 17.0;
const HEAD: f32 = 24.0;
const BAR: f32 = 17.0;

pub struct Form {
    pub title: String,
    size: (f32, f32),
    pub ctls: Vec<Ctl>,
    /// the buttons Enter and Esc press
    pub accept: Id,
    pub cancel: Id,
    /// where its frame's top-left is (frame px); None: in the middle
    pub pos: Option<(f32, f32)>,
    open: Vec<(usize, (f32, f32))>,
    focus: Option<usize>,
    hot: Option<usize>,
    press: Option<(usize, Part)>,
    repeat: f64,
    was_down: bool,
    was_right: bool,
    drag: Option<(f32, f32)>,
    edit: TextEdit,
    mouse: (f32, f32),
    close_hot: bool,
    close_press: bool,
    combo: Option<(usize, usize)>,
    menu: Option<Menu>,
    cues: bool,
    blink: f64,
    hover_since: f64,
    last_click: (f64, (f32, f32)),
    scale: f32,
    org: (f32, f32),
    frame: (f32, f32),
    now: f64,
}

impl Form {
    pub fn new(title: &str, w: f32, h: f32) -> Self {
        Self {
            title: title.into(),
            size: (w, h),
            ctls: vec![],
            accept: 0,
            cancel: 0,
            pos: None,
            open: vec![],
            focus: None,
            hot: None,
            press: None,
            repeat: 0.0,
            was_down: true,
            was_right: true,
            drag: None,
            edit: TextEdit::default(),
            mouse: (-1.0, -1.0),
            close_hot: false,
            close_press: false,
            combo: None,
            menu: None,
            cues: false,
            blink: 0.0,
            hover_since: 0.0,
            last_click: (f64::MIN, (0.0, 0.0)),
            scale: 1.0,
            org: (0.0, 0.0),
            frame: (0.0, 0.0),
            now: 0.0,
        }
    }

    // ---- building ----

    /// A control at `r` (x, y, width, height) in the container being filled.
    pub fn add(&mut self, id: Id, kind: Kind, r: [f32; 4], text: &str) -> &mut Ctl {
        let (parent, o) = self
            .open
            .last()
            .map_or((None, (0.0, 0.0)), |&(p, o)| (Some(p), o));
        let mut rect = [r[0] + o.0, r[1] + o.1, r[2], r[3]];
        // (single-line boxes are as high as their font makes them)
        if matches!(
            kind,
            Kind::Text(_) | Kind::Num { .. } | Kind::Domain { .. } | Kind::Combo { .. }
        ) {
            rect[3] = 23.0
        }
        self.ctls.push(Ctl {
            id,
            parent,
            rect,
            text: text.into(),
            kind,
            enabled: true,
            visible: true,
            tip: String::new(),
        });
        self.ctls.last_mut().unwrap()
    }

    /// A container (group box, panel, tab page), filled by `f`; places in it are from its top-left corner.
    pub fn within(
        &mut self,
        id: Id,
        kind: Kind,
        r: [f32; 4],
        text: &str,
        f: impl FnOnce(&mut Self),
    ) {
        self.add(id, kind, r, text);
        let k = self.ctls.len() - 1;
        self.open
            .push((k, (self.ctls[k].rect[0], self.ctls[k].rect[1])));
        f(self);
        self.open.pop();
    }

    pub fn group(&mut self, id: Id, r: [f32; 4], text: &str, f: impl FnOnce(&mut Self)) {
        self.within(id, Kind::Group, r, text, f)
    }
    /// Page `n` of the tabs `tabs` at `r` (the tabs' rectangle).
    pub fn page(&mut self, tabs: Id, n: usize, r: [f32; 4], f: impl FnOnce(&mut Self)) {
        self.within(
            0,
            Kind::Page { tabs, n },
            [r[0] + 4.0, r[1] + 22.0, r[2] - 8.0, r[3] - 26.0],
            "",
            f,
        )
    }
    pub fn label(&mut self, x: f32, y: f32, text: &str) {
        self.styled(x, y, text, Style::Regular)
    }
    pub fn bold(&mut self, x: f32, y: f32, text: &str) {
        self.styled(x, y, text, Style::Bold)
    }
    pub fn styled(&mut self, x: f32, y: f32, text: &str, style: Style) {
        self.add(
            0,
            Kind::Label {
                style,
                right: false,
                wrap: false,
                red: false,
            },
            [x, y, 0.0, 15.0],
            text,
        );
    }
    /// Right-aligned in `w` from `x`.
    pub fn label_right(&mut self, x: f32, y: f32, w: f32, text: &str, style: Style) {
        self.add(
            0,
            Kind::Label {
                style,
                right: true,
                wrap: false,
                red: false,
            },
            [x, y, w, 15.0],
            text,
        );
    }
    /// Word-wrapped in a box.
    pub fn note(&mut self, r: [f32; 4], text: &str) -> &mut Ctl {
        self.add(
            0,
            Kind::Label {
                style: Style::Regular,
                right: false,
                wrap: true,
                red: false,
            },
            r,
            text,
        )
    }
    pub fn button(&mut self, id: Id, r: [f32; 4], text: &str) {
        self.add(id, Kind::Button, r, text);
    }
    pub fn link(&mut self, id: Id, x: f32, y: f32, text: &str) {
        let w = text_width(text, Style::Regular, 12.0) + 4.0;
        self.add(id, Kind::Link, [x, y, w, 15.0], text);
    }
    pub fn check(&mut self, id: Id, x: f32, y: f32, on: bool, text: &str) -> &mut Ctl {
        let w = text_width(text, Style::Regular, 12.0) + 22.0;
        self.add(id, Kind::Check(Some(on)), [x, y, w, 19.0], text)
    }
    pub fn radio(&mut self, id: Id, x: f32, y: f32, on: bool, text: &str) {
        let w = text_width(text, Style::Regular, 12.0) + 22.0;
        self.add(id, Kind::Radio(on), [x, y, w, 19.0], text);
    }
    pub fn text_box(&mut self, id: Id, x: f32, y: f32, w: f32, text: &str) -> &mut Ctl {
        self.add(id, Kind::Text(text.into()), [x, y, w, 23.0], "")
    }
    #[allow(clippy::too_many_arguments)]
    pub fn num(
        &mut self,
        id: Id,
        x: f32,
        y: f32,
        w: f32,
        v: f64,
        (min, max): (f64, f64),
        step: f64,
        dec: usize,
    ) -> &mut Ctl {
        self.add(
            id,
            Kind::Num {
                v: v.clamp(min, max),
                min,
                max,
                step,
                dec,
                typed: None,
            },
            [x, y, w, 23.0],
            "",
        )
    }
    pub fn track(
        &mut self,
        id: Id,
        r: [f32; 4],
        v: i32,
        (min, max): (i32, i32),
        tick: i32,
    ) -> &mut Ctl {
        self.add(
            id,
            Kind::Track {
                v: v.clamp(min, max),
                min,
                max,
                tick,
                large: 5,
            },
            r,
            "",
        )
    }

    // ---- the controls by id ----

    fn at(&self, id: Id) -> usize {
        self.ctls
            .iter()
            .position(|c| c.id == id)
            .unwrap_or_else(|| panic!("form control {id}"))
    }
    pub fn get(&self, id: Id) -> &Ctl {
        &self.ctls[self.at(id)]
    }
    pub fn get_mut(&mut self, id: Id) -> &mut Ctl {
        let k = self.at(id);
        &mut self.ctls[k]
    }
    pub fn enable(&mut self, id: Id, on: bool) {
        self.get_mut(id).enabled = on
    }
    pub fn show(&mut self, id: Id, on: bool) {
        self.get_mut(id).visible = on
    }
    /// A check box / radio button is on.
    pub fn on(&self, id: Id) -> bool {
        matches!(
            self.get(id).kind,
            Kind::Check(Some(true)) | Kind::Radio(true)
        )
    }
    pub fn set_on(&mut self, id: Id, on: bool) {
        match &mut self.get_mut(id).kind {
            Kind::Check(c) => *c = Some(on),
            Kind::Radio(r) => *r = on,
            _ => {}
        }
    }
    /// The text of a box (typed or picked).
    pub fn text(&self, id: Id) -> &str {
        match &self.get(id).kind {
            Kind::Text(t) => t,
            Kind::Combo { items, sel, typed } => typed
                .as_deref()
                .unwrap_or_else(|| sel.map_or("", |k| items[k].as_str())),
            _ => &self.get(id).text,
        }
    }
    pub fn set_text(&mut self, id: Id, s: &str) {
        let c = self.get_mut(id);
        match &mut c.kind {
            Kind::Text(t) | Kind::Combo { typed: Some(t), .. } => *t = s.into(),
            _ => c.text = s.into(),
        }
    }
    /// The value of a number box or a slider.
    pub fn val(&self, id: Id) -> f64 {
        match self.get(id).kind {
            Kind::Num { v, .. } => v,
            Kind::Track { v, .. } => v as f64,
            _ => 0.0,
        }
    }
    pub fn set_val(&mut self, id: Id, x: f64) {
        match &mut self.get_mut(id).kind {
            Kind::Num {
                v, min, max, typed, ..
            } => {
                *v = x.clamp(*min, *max);
                *typed = None
            }
            Kind::Track { v, min, max, .. } => *v = (x.round() as i32).clamp(*min, *max),
            _ => {}
        }
    }
    pub fn set_range(&mut self, id: Id, lo: f64, hi: f64) {
        match &mut self.get_mut(id).kind {
            Kind::Num { v, min, max, .. } => {
                (*min, *max) = (lo, hi);
                *v = v.clamp(lo, hi)
            }
            Kind::Track { v, min, max, .. } => {
                (*min, *max) = (lo as i32, hi as i32);
                *v = (*v).clamp(*min, *max)
            }
            _ => {}
        }
    }
    /// The picked entry of a list, drop-down, tab control ...
    pub fn sel(&self, id: Id) -> Option<usize> {
        match &self.get(id).kind {
            Kind::List { sel, .. } | Kind::Combo { sel, .. } => *sel,
            Kind::Domain { sel, .. } | Kind::Tabs { sel, .. } => Some(*sel),
            _ => None,
        }
    }
    pub fn set_sel(&mut self, id: Id, s: Option<usize>) {
        match &mut self.get_mut(id).kind {
            Kind::List { sel, .. } | Kind::Combo { sel, .. } => *sel = s,
            Kind::Domain { sel, .. } | Kind::Tabs { sel, .. } => *sel = s.unwrap_or(0),
            _ => {}
        }
    }
    pub fn table(&mut self, id: Id) -> &mut Table {
        match &mut self.get_mut(id).kind {
            Kind::Table(t) => t,
            _ => panic!("form control {id} is no table"),
        }
    }
    pub fn swatch(&self, id: Id) -> [u8; 3] {
        match self.get(id).kind {
            Kind::Swatch { col, .. } => col,
            _ => [0; 3],
        }
    }
    pub fn set_swatch(&mut self, id: Id, c: [u8; 3]) {
        if let Kind::Swatch { col, .. } = &mut self.get_mut(id).kind {
            *col = c
        }
    }

    /// The keyboard goes to `id`, its text all selected.
    pub fn focus(&mut self, id: Id) {
        let k = self.at(id);
        self.set_focus(Some(k), &mut vec![]);
        self.select_all()
    }
    pub fn focused(&self) -> Option<Id> {
        self.focus.map(|k| self.ctls[k].id)
    }

    /// Scroll a table so row `k` shows.
    pub fn ensure_visible(&mut self, id: Id, k: usize) {
        let i = self.at(id);
        self.scroll_to(i, k)
    }

    /// A menu at the mouse; `Ev::Menu` gives what is picked.
    pub fn open_menu(&mut self, items: Vec<Option<(u32, String, &'static str, bool)>>) {
        let w = items
            .iter()
            .flatten()
            .map(|i| text_width(&i.1, Style::Regular, 12.0) + text_width(i.2, Style::Regular, 12.0))
            .fold(0.0, f32::max)
            + 33.0
            + 37.0
            + 18.0;
        self.menu = Some(Menu {
            at: self.mouse,
            items,
            w,
        });
    }

    /// A number typed but not left yet takes effect (as reading it does in Windows).
    pub fn commit(&mut self, evs: &mut Vec<Ev>) {
        let Some(k) = self.focus else { return };
        let id = self.ctls[k].id;
        if let Kind::Num {
            v, min, max, typed, ..
        } = &mut self.ctls[k].kind
        {
            // (an empty box keeps its value and stays empty)
            if typed.as_deref().is_some_and(|t| matches!(t, "" | "-")) {
                return;
            }
            if let Some(t) = typed.take() {
                if let Ok(n) = t.trim().replace(',', "").parse::<f64>() {
                    let n = n.clamp(*min, *max);
                    if n != *v {
                        *v = n;
                        evs.push(Ev::Change(id))
                    }
                }
            }
        }
    }

    // ---- state of the controls ----

    fn shown(&self, k: usize) -> bool {
        let c = &self.ctls[k];
        let page = match c.kind {
            Kind::Page { tabs, n } => self.sel(tabs) == Some(n),
            _ => true,
        };
        c.visible && page && c.parent.is_none_or(|p| self.shown(p))
    }
    fn live(&self, k: usize) -> bool {
        self.ctls[k].enabled && self.ctls[k].parent.is_none_or(|p| self.live(p))
    }
    fn can_focus(&self, k: usize) -> bool {
        self.shown(k)
            && self.live(k)
            && !matches!(
                self.ctls[k].kind,
                Kind::Label { .. }
                    | Kind::Group
                    | Kind::Panel
                    | Kind::Page { .. }
                    | Kind::Area { .. }
                    | Kind::Tool(_)
            )
    }
    fn index(&self, id: Id) -> Option<usize> {
        (id != 0)
            .then(|| self.ctls.iter().position(|c| c.id == id))
            .flatten()
            .filter(|&k| self.shown(k) && self.live(k))
    }

    fn text_of(&self, k: usize) -> Option<String> {
        match &self.ctls[k].kind {
            Kind::Text(t) | Kind::Combo { typed: Some(t), .. } => Some(t.clone()),
            Kind::Num { v, dec, typed, .. } => {
                Some(typed.clone().unwrap_or_else(|| format!("{v:.dec$}")))
            }
            _ => None,
        }
    }

    fn select_all(&mut self) {
        let Some(mut t) = self.focus.and_then(|k| self.text_of(k)) else {
            return;
        };
        self.edit.apply(
            &mut t,
            &[Edit {
                ctrl: true,
                ..Edit::key(crate::text_edit::Key::A)
            }],
            true,
            0,
        );
    }

    fn set_focus(&mut self, k: Option<usize>, evs: &mut Vec<Ev>) {
        if self.focus == k {
            return;
        }
        self.commit(evs);
        self.focus = k;
        self.edit = TextEdit::default();
        self.blink = self.now;
    }

    fn tab(&mut self, back: bool, evs: &mut Vec<Ev>) {
        let n = self.ctls.len();
        let mut k = self.focus.unwrap_or(if back { 0 } else { n - 1 });
        for _ in 0..n {
            k = if back { (k + n - 1) % n } else { (k + 1) % n };
            // (of a set of radio buttons Tab reaches the one that is on)
            let off_radio = matches!(self.ctls[k].kind, Kind::Radio(false))
                && self.ctls.iter().enumerate().any(|(j, c)| {
                    self.ctls[k].parent == c.parent
                        && matches!(c.kind, Kind::Radio(true))
                        && self.shown(j)
                });
            if self.can_focus(k) && !off_radio {
                self.set_focus(Some(k), evs);
                self.select_all();
                self.cues = true;
                return;
            }
        }
    }

    fn click(&mut self, k: usize, evs: &mut Vec<Ev>) {
        let (id, parent) = (self.ctls[k].id, self.ctls[k].parent);
        match &mut self.ctls[k].kind {
            Kind::Check(c) => {
                *c = Some(*c == Some(false));
                evs.push(Ev::Change(id))
            }
            Kind::Radio(on) => {
                if *on {
                    return;
                }
                for c in &mut self.ctls {
                    if c.parent == parent {
                        if let Kind::Radio(r) = &mut c.kind {
                            *r = c.id == id
                        }
                    }
                }
                evs.push(Ev::Change(id));
            }
            _ => evs.push(if id == self.cancel {
                Ev::Cancel
            } else {
                Ev::Click(id)
            }),
        }
    }

    /// Step a number or a domain (`up`: the up arrow).
    fn step(&mut self, k: usize, up: bool, evs: &mut Vec<Ev>) {
        self.commit(evs);
        let id = self.ctls[k].id;
        let changed = match &mut self.ctls[k].kind {
            Kind::Num {
                v, min, max, step, ..
            } => {
                let n = (((*v + if up { *step } else { -*step }) * 1e9).round() / 1e9)
                    .clamp(*min, *max);
                let c = n != *v;
                *v = n;
                c
            }
            Kind::Domain { items, sel } => {
                let n = if up {
                    sel.saturating_sub(1)
                } else {
                    (*sel + 1).min(items.len() - 1)
                };
                let c = n != *sel;
                *sel = n;
                c
            }
            _ => false,
        };
        if changed {
            evs.push(Ev::Change(id))
        }
        self.select_all();
    }

    fn slide(&mut self, k: usize, to: i32, evs: &mut Vec<Ev>) {
        let id = self.ctls[k].id;
        if let Kind::Track { v, min, max, .. } = &mut self.ctls[k].kind {
            let n = to.clamp(*min, *max);
            if n != *v {
                *v = n;
                evs.push(Ev::Change(id))
            }
        }
    }

    /// (rows, rows that fit, first shown, row height, top of the rows) of a list or table.
    fn rows(&self, k: usize) -> (usize, usize, usize, f32, f32) {
        let r = self.ctls[k].rect;
        match &self.ctls[k].kind {
            Kind::List { items, top, .. } => (
                items.len(),
                ((r[3] - 2.0) / ROW) as usize,
                *top,
                ROW,
                r[1] + 1.0,
            ),
            Kind::Table(t) => (
                t.rows.len(),
                ((r[3] - HEAD) / TABLE_ROW) as usize,
                t.top,
                TABLE_ROW,
                r[1] + HEAD,
            ),
            _ => (0, 0, 0, 1.0, 0.0),
        }
    }
    fn set_top(&mut self, k: usize, to: usize) {
        let (n, fit, ..) = self.rows(k);
        let to = to.min(n.saturating_sub(fit));
        match &mut self.ctls[k].kind {
            Kind::List { top, .. } => *top = to,
            Kind::Table(t) => t.top = to,
            _ => {}
        }
    }
    fn scroll_to(&mut self, k: usize, row: usize) {
        let (_, fit, top, ..) = self.rows(k);
        if row < top {
            self.set_top(k, row)
        } else if row >= top + fit.max(1) {
            self.set_top(k, row + 1 - fit.max(1))
        } else {
            self.set_top(k, top)
        }
    }
    /// The scroll bar's thumb: (y, height) in its track, when the rows don't all fit.
    fn thumb(&self, k: usize) -> Option<(f32, f32, f32, f32)> {
        let (n, fit, top, ..) = self.rows(k);
        if n <= fit {
            return None;
        }
        let r = self.ctls[k].rect;
        let (y0, len) = (r[1] + BAR, r[3] - 2.0 * BAR);
        let h = (len * fit as f32 / n as f32).max(17.0);
        Some((
            y0 + (len - h) * top as f32 / (n - fit) as f32,
            h,
            y0,
            len - h,
        ))
    }

    /// Row `row` of a list or table clicked or reached with the keys.
    fn pick_row(&mut self, k: usize, row: usize, ctrl: bool, shift: bool, evs: &mut Vec<Ev>) {
        let id = self.ctls[k].id;
        match &mut self.ctls[k].kind {
            Kind::List { sel, .. } => {
                if *sel != Some(row) {
                    *sel = Some(row);
                    evs.push(Ev::Change(id))
                }
            }
            Kind::Table(t) => {
                let old = t.sel.clone();
                t.sel.resize(t.rows.len(), false);
                if shift {
                    let (a, b) = (t.anchor.min(row), t.anchor.max(row));
                    for (j, s) in t.sel.iter_mut().enumerate() {
                        *s = (a..=b).contains(&j) || (ctrl && *s)
                    }
                } else if ctrl {
                    t.sel[row] = !t.sel[row];
                    t.anchor = row
                } else {
                    for (j, s) in t.sel.iter_mut().enumerate() {
                        *s = j == row
                    }
                    t.anchor = row
                }
                t.cursor = row;
                if t.sel != old {
                    evs.push(Ev::Change(id))
                }
            }
            _ => {}
        }
        self.scroll_to(k, row);
    }

    // ---- input ----

    /// A point of the frame in the client area's px.
    fn local(&self, m: (f32, f32)) -> (f32, f32) {
        (
            (m.0 - self.org.0) / self.scale,
            (m.1 - self.org.1) / self.scale - TITLE,
        )
    }

    fn layout(&mut self, frame: (f32, f32), scale: f32) {
        let (w, h) = (self.size.0 + 2.0, self.size.1 + TITLE + 1.0);
        // (a window smaller than the form shows it smaller)
        self.scale = scale.min(frame.0 / w).min(frame.1 / h).max(0.1);
        self.frame = frame;
        let (pw, ph) = (w * self.scale, h * self.scale);
        let p = self
            .pos
            .unwrap_or(((frame.0 - pw) / 2.0, (frame.1 - ph) / 2.0));
        self.org = (
            p.0.clamp(0.0, (frame.0 - pw).max(0.0)).round(),
            p.1.clamp(0.0, (frame.1 - ph).max(0.0)).round(),
        );
    }

    /// The frame point is on the form (a menu or drop-down hanging out of it too).
    pub fn contains(&self, m: (f32, f32)) -> bool {
        let p = self.local(m);
        self.combo.is_some()
            || self.menu.is_some()
            || self.drag.is_some()
            || self.press.is_some()
            || (p.0 >= 0.0 && p.0 < self.size.0 && p.1 >= -TITLE && p.1 < self.size.1)
    }

    pub fn update(&mut self, i: &In) -> Vec<Ev> {
        let mut evs = vec![];
        self.now = i.now;
        if let Some(d) = self.drag {
            if i.down {
                self.pos = Some((i.mouse.0 - d.0, i.mouse.1 - d.1))
            } else {
                self.drag = None
            }
        }
        self.layout(i.frame, i.scale);
        let m = self.local(i.mouse);
        if (m.0 - self.mouse.0).hypot(m.1 - self.mouse.1) > 0.5 {
            self.hover_since = i.now
        }
        self.mouse = m;
        let press = i.down && !self.was_down;
        let release = !i.down && self.was_down;
        let right = i.right && !self.was_right;
        (self.was_down, self.was_right) = (i.down, i.right);
        let inside =
            |r: [f32; 4]| m.0 >= r[0] && m.0 < r[0] + r[2] && m.1 >= r[1] && m.1 < r[1] + r[3];
        // an open menu or drop-down list takes the mouse (a press anywhere else closes it)
        if let Some(menu) = &self.menu {
            let mut y = menu.at.1 + 2.0;
            let mut on = None;
            for it in &menu.items {
                let h = if it.is_some() { 22.0 } else { 6.0 };
                if inside([menu.at.0, y, menu.w, h]) {
                    on = it.as_ref()
                }
                y += h
            }
            if let Some(it) = on.filter(|it| release && it.3) {
                evs.push(Ev::Menu(it.0));
                self.menu = None
            } else if (press && on.is_none()) || i.keys.iter().any(|k| k.0 == "Escape") {
                self.menu = None
            }
            return evs;
        }
        if let Some((k, hover)) = self.combo {
            let r = self.ctls[k].rect;
            let id = self.ctls[k].id;
            let Kind::Combo { items, sel, typed } = &mut self.ctls[k].kind else {
                self.combo = None;
                return evs;
            };
            let list = [r[0], r[1] + r[3], r[2], items.len() as f32 * ROW + 2.0];
            let mut hover = if inside(list) {
                (((m.1 - list[1] - 1.0) / ROW).max(0.0) as usize).min(items.len() - 1)
            } else {
                hover
            };
            let mut done = press && !inside(list);
            let mut pick = release && inside(list);
            for &(key, _) in &i.keys {
                match key {
                    "Down" => hover = (hover + 1).min(items.len() - 1),
                    "Up" => hover = hover.saturating_sub(1),
                    "Enter" => pick = true,
                    "Escape" => done = true,
                    _ => {}
                }
            }
            if pick {
                done = true;
                let changed =
                    *sel != Some(hover) || typed.as_ref().is_some_and(|t| *t != items[hover]);
                *sel = Some(hover);
                if let Some(t) = typed {
                    *t = items[hover].clone()
                }
                if changed {
                    evs.push(Ev::Change(id))
                }
            }
            self.combo = (!done).then_some((k, hover));
            return evs;
        }
        // the title bar: the close button, else it drags the window
        let close = [self.size.0 - 45.0, -TITLE, 45.0, TITLE - 1.0];
        self.close_hot = inside(close) && self.press.is_none();
        if press && inside(close) {
            self.close_press = true
        }
        if release {
            if std::mem::take(&mut self.close_press) && inside(close) {
                evs.push(Ev::Cancel);
                return evs;
            }
        }
        if press && !inside(close) && m.1 < 0.0 && m.1 >= -TITLE && m.0 >= 0.0 && m.0 < self.size.0
        {
            self.drag = Some((i.mouse.0 - self.org.0, i.mouse.1 - self.org.1))
        }
        // what the mouse is on (the last drawn first)
        let under = (0..self.ctls.len()).rev().find(|&k| {
            self.shown(k)
                && !matches!(
                    self.ctls[k].kind,
                    Kind::Label { .. } | Kind::Group | Kind::Panel | Kind::Page { .. }
                )
                && match &self.ctls[k].kind {
                    Kind::Tabs { .. } => inside([
                        self.ctls[k].rect[0],
                        self.ctls[k].rect[1],
                        self.ctls[k].rect[2],
                        22.0,
                    ]),
                    _ => inside(self.ctls[k].rect),
                }
        });
        let under = under.filter(|&k| self.live(k));
        self.hot = under.filter(|_| self.press.is_none_or(|p| Some(p.0) == under));
        if press {
            if let Some(k) = under {
                self.press_on(k, m, i, &mut evs)
            }
        }
        if right {
            if let Some(k) = under {
                if self.can_focus(k) {
                    self.set_focus(Some(k), &mut evs)
                }
                if let Some(row) = self.row_at(k, m) {
                    let on = matches!(&self.ctls[k].kind, Kind::Table(t) if t.sel.get(row) == Some(&true));
                    if !on {
                        self.pick_row(k, row, false, false, &mut evs)
                    }
                }
                evs.push(Ev::Context(self.ctls[k].id))
            }
        }
        if i.down {
            self.hold(m, i.now, press, &mut evs)
        }
        if release {
            if let Some((k, part)) = self.press.take() {
                if part == Part::Whole && under == Some(k) {
                    self.click(k, &mut evs)
                }
                if matches!(self.ctls[k].kind, Kind::Track { .. } | Kind::Area { .. }) {
                    evs.push(Ev::Release(self.ctls[k].id))
                }
            }
        }
        if i.wheel != 0.0 {
            if let Some(k) = self.focus {
                self.wheel(k, i.wheel > 0.0, &mut evs)
            }
        }
        self.keys(i, &mut evs);
        evs
    }

    fn row_at(&self, k: usize, m: (f32, f32)) -> Option<usize> {
        let (n, _, top, rh, y0) = self.rows(k);
        if m.1 < y0
            || self.thumb(k).is_some() && m.0 >= self.ctls[k].rect[0] + self.ctls[k].rect[2] - BAR
        {
            return None;
        }
        let row = top + ((m.1 - y0) / rh) as usize;
        (row < n).then_some(row)
    }

    fn track_x(r: [f32; 4], v: i32, min: i32, max: i32) -> f32 {
        r[0] + 13.5 + (r[2] - 27.0) * (v - min) as f32 / (max - min).max(1) as f32
    }

    fn press_on(&mut self, k: usize, m: (f32, f32), i: &In, evs: &mut Vec<Ev>) {
        let double = i.now - self.last_click.0 < 500.0
            && (m.0 - self.last_click.1 .0).hypot(m.1 - self.last_click.1 .1) < 4.0;
        self.last_click = (if double { f64::MIN } else { i.now }, m);
        self.cues = false;
        if self.can_focus(k) {
            self.set_focus(Some(k), evs)
        }
        let (id, r) = (self.ctls[k].id, self.ctls[k].rect);
        self.repeat = i.now + 400.0;
        let part = match &self.ctls[k].kind {
            Kind::Num { .. } | Kind::Domain { .. } if m.0 >= r[0] + r[2] - 18.0 => {
                let up = m.1 < r[1] + r[3] / 2.0;
                self.step(k, up, evs);
                if up {
                    Part::Up
                } else {
                    Part::Down
                }
            }
            Kind::Combo { typed, sel, .. } if typed.is_none() || m.0 >= r[0] + r[2] - 18.0 => {
                self.combo = Some((k, sel.unwrap_or(0)));
                return;
            }
            Kind::Text(_) | Kind::Num { .. } | Kind::Combo { .. } => {
                let at = self.caret_at(k, m.0);
                if let Some(t) = self.text_of(k) {
                    if double {
                        let (a, b) = word(&t, at);
                        self.edit.select(&t, a, b);
                        return;
                    }
                    self.edit.select(&t, at, at)
                }
                self.blink = i.now;
                Part::Text
            }
            Kind::Tabs { names, sel } => {
                let mut x = r[0] + 2.0;
                let hit = names.iter().position(|n| {
                    let w = tab_width(n);
                    let on = m.0 >= x && m.0 < x + w;
                    x += w;
                    on
                });
                if let Some(n) = hit.filter(|n| n != sel) {
                    self.set_sel(id, Some(n));
                    evs.push(Ev::Change(id))
                }
                return;
            }
            Kind::Track { v, min, max, .. } => {
                let x = Self::track_x(r, *v, *min, *max);
                if (m.0 - x).abs() <= 6.0 {
                    Part::Thumb(m.0 - x)
                } else {
                    self.repeat = i.now;
                    Part::Channel
                }
            }
            Kind::List { .. } | Kind::Table(_) => {
                if let Some((y, h, _, _)) = self.thumb(k).filter(|_| m.0 >= r[0] + r[2] - BAR) {
                    if m.1 >= y && m.1 < y + h {
                        Part::Scroll(m.1 - y)
                    } else {
                        self.repeat = i.now;
                        if m.1 < y {
                            Part::Up
                        } else {
                            Part::Down
                        }
                    }
                } else {
                    if let Some(row) = self.row_at(k, m) {
                        self.pick_row(k, row, i.ctrl, i.shift, evs);
                        if double {
                            evs.push(Ev::Activate(id))
                        }
                    } else if let Kind::Table(t) = &mut self.ctls[k].kind {
                        if t.sel.contains(&true) && m.1 >= r[1] + HEAD {
                            t.sel.fill(false);
                            evs.push(Ev::Change(id))
                        }
                    }
                    return;
                }
            }
            _ => Part::Whole,
        };
        self.press = Some((k, part));
    }

    /// The button is held on a control: sliders and scroll bars follow, arrows repeat.
    fn hold(&mut self, m: (f32, f32), now: f64, first: bool, evs: &mut Vec<Ev>) {
        let Some((k, part)) = self.press else { return };
        let (id, r) = (self.ctls[k].id, self.ctls[k].rect);
        let due = now >= self.repeat;
        match (part, &self.ctls[k].kind) {
            (Part::Thumb(d), &Kind::Track { min, max, .. }) => {
                let v = min
                    + ((m.0 - d - r[0] - 13.5) / (r[2] - 27.0) * (max - min) as f32).round() as i32;
                self.slide(k, v, evs)
            }
            (
                Part::Channel,
                &Kind::Track {
                    v, min, max, large, ..
                },
            ) if due => {
                let x = Self::track_x(r, v, min, max);
                self.repeat = now + if first { 400.0 } else { 50.0 };
                if m.0 < x - 6.0 {
                    self.slide(k, v - large, evs)
                } else if m.0 > x + 6.0 {
                    self.slide(k, v + large, evs)
                }
            }
            (Part::Up | Part::Down, Kind::Num { .. } | Kind::Domain { .. }) if due => {
                self.repeat = now + 50.0;
                self.step(k, part == Part::Up, evs)
            }
            (Part::Up | Part::Down, _) if due => {
                self.repeat = now + if first { 400.0 } else { 50.0 };
                let (_, fit, top, ..) = self.rows(k);
                // the arrows go by a row, the track by a page
                let n = if m.1 < r[1] + BAR || m.1 >= r[1] + r[3] - BAR {
                    1
                } else {
                    fit.max(1)
                };
                self.set_top(
                    k,
                    if part == Part::Up {
                        top.saturating_sub(n)
                    } else {
                        top + n
                    },
                );
            }
            (Part::Scroll(d), _) => {
                if let Some((_, _, y0, room)) = self.thumb(k) {
                    let (n, fit, ..) = self.rows(k);
                    self.set_top(
                        k,
                        ((m.1 - d - y0) / room.max(1.0) * (n - fit) as f32)
                            .round()
                            .max(0.0) as usize,
                    )
                }
            }
            (Part::Text, _) => {
                let at = self.caret_at(k, m.0);
                if let Some(t) = self.text_of(k) {
                    self.edit.extend(&t, at)
                }
            }
            (Part::Whole, Kind::Area { .. }) => evs.push(Ev::Drag(
                id,
                ((m.0 - r[0]) / r[2]).clamp(0.0, 1.0),
                ((m.1 - r[1]) / r[3]).clamp(0.0, 1.0),
            )),
            _ => {}
        }
    }

    fn wheel(&mut self, k: usize, up: bool, evs: &mut Vec<Ev>) {
        let by = if up { 3 } else { -3 };
        match &self.ctls[k].kind {
            Kind::Track { v, .. } => {
                let to = v + by;
                self.slide(k, to, evs)
            }
            Kind::Num { .. } | Kind::Domain { .. } => {
                for _ in 0..3 {
                    self.step(k, up, evs)
                }
            }
            Kind::List { .. } | Kind::Table(_) => {
                let (_, _, top, ..) = self.rows(k);
                self.set_top(k, if up { top.saturating_sub(3) } else { top + 3 })
            }
            _ => {}
        }
    }

    fn keys(&mut self, i: &In, evs: &mut Vec<Ev>) {
        for &(key, first) in &i.keys {
            let f = self.focus.filter(|&k| self.can_focus(k));
            let typing = f.is_some_and(|k| self.text_of(k).is_some());
            match key {
                "Tab" => {
                    self.tab(i.shift, evs);
                    continue;
                }
                "Escape" if first => {
                    evs.push(Ev::Cancel);
                    continue;
                }
                "Enter" if first => {
                    if let Some(k) = f.filter(|&k| matches!(self.ctls[k].kind, Kind::Table(_))) {
                        evs.push(Ev::Activate(self.ctls[k].id));
                        continue;
                    }
                    self.commit(evs);
                    let k = f
                        .filter(|&k| {
                            matches!(
                                self.ctls[k].kind,
                                Kind::Button | Kind::Swatch { .. } | Kind::Link
                            )
                        })
                        .or(self.index(self.accept));
                    if let Some(k) = k {
                        self.click(k, evs)
                    }
                    continue;
                }
                _ => {}
            }
            let Some(k) = f else { continue };
            let id = self.ctls[k].id;
            match (&self.ctls[k].kind, key) {
                (Kind::Num { .. } | Kind::Domain { .. }, "Up" | "Down") => {
                    self.step(k, key == "Up", evs)
                }
                _ if typing => {}
                (Kind::Button | Kind::Check(_) | Kind::Radio(_) | Kind::Swatch { .. }, "Space")
                    if first =>
                {
                    self.click(k, evs)
                }
                (Kind::Radio(_), "Left" | "Up" | "Right" | "Down") => {
                    let set: Vec<usize> = (0..self.ctls.len())
                        .filter(|&j| {
                            self.ctls[j].parent == self.ctls[k].parent
                                && matches!(self.ctls[j].kind, Kind::Radio(_))
                                && self.can_focus(j)
                        })
                        .collect();
                    let at = set.iter().position(|&j| j == k).unwrap_or(0);
                    let to = set[if matches!(key, "Right" | "Down") {
                        (at + 1) % set.len()
                    } else {
                        (at + set.len() - 1) % set.len()
                    }];
                    self.set_focus(Some(to), evs);
                    self.click(to, evs);
                }
                (
                    Kind::Track {
                        v, min, max, large, ..
                    },
                    _,
                ) => {
                    let to = match key {
                        "Left" | "Up" => v - 1,
                        "Right" | "Down" => v + 1,
                        "PageUp" => v - large,
                        "PageDown" => v + large,
                        "Home" => *min,
                        "End" => *max,
                        _ => continue,
                    };
                    self.slide(k, to, evs);
                }
                (Kind::Tabs { names, sel }, "Left" | "Right") => {
                    let to = if key == "Left" {
                        sel.saturating_sub(1)
                    } else {
                        (*sel + 1).min(names.len() - 1)
                    };
                    if to != *sel {
                        self.set_sel(id, Some(to));
                        evs.push(Ev::Change(id))
                    }
                }
                (Kind::Combo { items, sel, .. }, "Up" | "Down") => {
                    let at = sel.unwrap_or(0);
                    let to = if key == "Up" {
                        at.saturating_sub(1)
                    } else {
                        (at + 1).min(items.len() - 1)
                    };
                    if Some(to) != *sel {
                        self.set_sel(id, Some(to));
                        evs.push(Ev::Change(id))
                    }
                }
                (
                    Kind::List { .. } | Kind::Table(_),
                    "Up" | "Down" | "Home" | "End" | "PageUp" | "PageDown",
                ) => {
                    let (n, fit, ..) = self.rows(k);
                    if n == 0 {
                        continue;
                    }
                    let at = match &self.ctls[k].kind {
                        Kind::List { sel, .. } => sel.unwrap_or(0),
                        Kind::Table(t) => t.cursor,
                        _ => 0,
                    };
                    let to = match key {
                        "Up" => at.saturating_sub(1),
                        "Down" => at + 1,
                        "Home" => 0,
                        "End" => n - 1,
                        "PageUp" => at.saturating_sub(fit),
                        _ => at + fit,
                    }
                    .min(n - 1);
                    self.pick_row(k, to, false, i.shift, evs);
                }
                (Kind::Table(_), _) if first => evs.push(Ev::Key(id, key, i.ctrl)),
                _ => {}
            }
        }
        // typing
        let Some(k) = self.focus.filter(|&k| self.can_focus(k)) else {
            return;
        };
        if i.edits.is_empty() {
            return;
        }
        let Some(old) = self.text_of(k) else { return };
        let number = matches!(self.ctls[k].kind, Kind::Num { .. });
        let mut t = old.clone();
        let edits: Vec<Edit> = i
            .edits
            .iter()
            .cloned()
            .map(|mut e| {
                if number {
                    e.text
                        .retain(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | ','))
                }
                e
            })
            .collect();
        self.edit.apply(&mut t, &edits, true, 0);
        self.blink = i.now;
        if t == old {
            return;
        }
        let id = self.ctls[k].id;
        match &mut self.ctls[k].kind {
            Kind::Text(x) => {
                *x = t;
                evs.push(Ev::Change(id))
            }
            Kind::Combo {
                typed: Some(x),
                sel,
                items,
            } => {
                *sel = items.iter().position(|i| *i == t);
                *x = t;
                evs.push(Ev::Change(id))
            }
            Kind::Num { typed, .. } => *typed = Some(t),
            _ => {}
        }
    }

    /// The character the caret goes before at client x `x`.
    fn caret_at(&self, k: usize, x: f32) -> usize {
        let Some(t) = self.text_of(k) else { return 0 };
        let x = x - self.ctls[k].rect[0] - 4.0 + self.text_shift(k, &t);
        let mut at = 0.0;
        for (n, c) in t.chars().enumerate() {
            let w = text_width(&c.to_string(), Style::Regular, 12.0);
            if x < at + w / 2.0 {
                return n;
            }
            at += w
        }
        t.chars().count()
    }

    /// How far a focused box's text is scrolled so the caret shows.
    fn text_shift(&self, k: usize, t: &str) -> f32 {
        if self.focus != Some(k) {
            return 0.0;
        }
        let room = self.ctls[k].rect[2]
            - if matches!(self.ctls[k].kind, Kind::Text(_)) {
                8.0
            } else {
                26.0
            };
        (text_width(self.edit.before_caret(t), Style::Regular, 12.0) - room).max(0.0)
    }

    // ---- drawing ----

    /// The form over the frame's canvas.
    pub fn draw(&self, cv: &mut Canvas) {
        let s = self.scale;
        let p = Pen {
            s,
            o: (self.org.0, self.org.1 + TITLE * s),
        };
        let (w, h) = self.size;
        // the window: its shadow, border, title bar and close button
        for k in 1..=6 {
            let d = k as f32 * 2.0;
            cv.rect(
                self.org.0 - d * s,
                self.org.1 - (d - 4.0) * s,
                self.org.0 + (w + d) * s,
                self.org.1 + (h + TITLE + d + 2.0) * s,
                [0.0; 3],
                0.03,
                false,
            )
        }
        p.frame(
            cv,
            [-1.0, -TITLE - 1.0, w + 2.0, h + TITLE + 2.0],
            WHITE,
            [112.0; 3],
        );
        p.fill(cv, [0.0, 0.0, w, h], FACE);
        p.text(cv, &self.title, Style::Regular, 6.0, -TITLE + 7.0, BLACK);
        if self.close_hot {
            p.fill(
                cv,
                [w - 45.0, -TITLE, 45.0, TITLE - 1.0],
                if self.close_press {
                    [241.0, 112.0, 122.0]
                } else {
                    [232.0, 17.0, 35.0]
                },
            )
        }
        let c = if self.close_hot { WHITE } else { [0.0; 3] };
        let (cx, cy) = (w - 22.5, -TITLE / 2.0 - 0.5);
        p.line(cv, (cx - 5.0, cy - 5.0), (cx + 5.0, cy + 5.0), 1.0, c);
        p.line(cv, (cx - 5.0, cy + 5.0), (cx + 5.0, cy - 5.0), 1.0, c);
        for k in 0..self.ctls.len() {
            if self.shown(k) {
                self.draw_ctl(cv, &p, k)
            }
        }
        if let Some((k, hover)) = self.combo {
            let (c, Kind::Combo { items, .. }) = (&self.ctls[k], &self.ctls[k].kind) else {
                return;
            };
            let r = [
                c.rect[0],
                c.rect[1] + c.rect[3],
                c.rect[2],
                items.len() as f32 * ROW + 2.0,
            ];
            p.frame(cv, r, WHITE, ACCENT);
            for (n, t) in items.iter().enumerate() {
                let y = r[1] + 1.0 + n as f32 * ROW;
                if n == hover {
                    p.fill(cv, [r[0] + 1.0, y, r[2] - 2.0, ROW], ACCENT)
                }
                p.text(
                    cv,
                    t,
                    Style::Regular,
                    r[0] + 1.0,
                    y - 1.0,
                    if n == hover { [255; 3] } else { BLACK },
                )
            }
        }
        if let Some(menu) = &self.menu {
            let h: f32 = menu
                .items
                .iter()
                .map(|i| if i.is_some() { 22.0 } else { 6.0 })
                .sum::<f32>()
                + 4.0;
            p.frame(
                cv,
                [menu.at.0, menu.at.1, menu.w, h],
                [242.0; 3],
                [204.0; 3],
            );
            let mut y = menu.at.1 + 2.0;
            for it in &menu.items {
                let Some((_, t, sc, on)) = it else {
                    p.fill(
                        cv,
                        [menu.at.0 + 32.0, y + 3.0, menu.w - 34.0, 1.0],
                        [215.0; 3],
                    );
                    y += 6.0;
                    continue;
                };
                let r = [menu.at.0 + 2.0, y, menu.w - 4.0, 22.0];
                if *on
                    && self.mouse.0 >= r[0]
                    && self.mouse.0 < r[0] + r[2]
                    && self.mouse.1 >= y
                    && self.mouse.1 < y + 22.0
                {
                    p.frame(cv, r, [204.0, 232.0, 255.0], [153.0, 209.0, 255.0])
                }
                p.text(
                    cv,
                    t,
                    Style::Regular,
                    menu.at.0 + 31.0,
                    y + 3.0,
                    if *on { BLACK } else { GREY },
                );
                let sw = text_width(sc, Style::Regular, 12.0);
                p.text(
                    cv,
                    sc,
                    Style::Regular,
                    menu.at.0 + menu.w - 20.0 - sw,
                    y + 3.0,
                    if *on { BLACK } else { GREY },
                );
                y += 22.0;
            }
        }
        // a tip after the mouse rested half a second; a slider shows its own while held
        let held = self
            .press
            .map(|p| p.0)
            .filter(|&k| matches!(self.ctls[k].kind, Kind::Track { .. }));
        let k = held.or(self.hot.filter(|_| {
            self.press.is_none()
                && self.combo.is_none()
                && self.menu.is_none()
                && self.now - self.hover_since > 500.0
                && self.now - self.hover_since < 5500.0
        }));
        if let Some(c) = k.map(|k| &self.ctls[k]).filter(|c| {
            !c.tip.is_empty() && (held.is_some() || !matches!(c.kind, Kind::Track { .. }))
        }) {
            let tw = text_width(&c.tip, Style::Regular, 12.0) + 10.0;
            let (x, y) = if held.is_some() {
                (c.rect[0] + c.rect[2] + 2.0, c.rect[1] + 4.0)
            } else {
                (self.mouse.0, self.mouse.1 + 20.0)
            };
            // (kept in the frame)
            let x = x.min((self.frame.0 - self.org.0) / s - tw - 2.0);
            p.frame(cv, [x, y, tw, 19.0], WHITE, [118.0; 3]);
            p.text(cv, &c.tip, Style::Regular, x + 3.0, y + 1.0, [87; 3]);
        }
    }

    fn draw_ctl(&self, cv: &mut Canvas, p: &Pen, k: usize) {
        let c = &self.ctls[k];
        let r = c.rect;
        let (live, hot) = (self.live(k), self.hot == Some(k));
        let down = hot && self.press.is_some_and(|q| q.0 == k);
        let focus = self.focus == Some(k);
        let ink = if live { BLACK } else { GREY };
        let cue = |cv: &mut Canvas, r: [f32; 4]| {
            if focus && self.cues {
                p.dots(cv, r)
            }
        };
        match &c.kind {
            Kind::Panel => {}
            Kind::Page { .. } => p.fill(cv, r, WHITE),
            Kind::Label {
                style,
                right,
                wrap,
                red,
            } => {
                let ink = if live && *red { [255, 0, 0] } else { ink };
                if *wrap {
                    p.wrapped(cv, &c.text, r, ink)
                } else if *right {
                    let w = text_width(&c.text, *style, 12.0) + 4.0;
                    p.text(cv, &c.text, *style, r[0] + r[2] - w, r[1], ink)
                } else {
                    p.text(cv, &c.text, *style, r[0], r[1], ink)
                }
            }
            Kind::Link => {
                p.text(
                    cv,
                    &c.text,
                    Style::Regular,
                    r[0],
                    r[1],
                    if down {
                        [0, 120, 215]
                    } else if live {
                        [0, 102, 204]
                    } else {
                        GREY
                    },
                );
                p.fill(
                    cv,
                    [r[0] + 2.0, r[1] + 13.0, r[2] - 4.0, 1.0],
                    if live {
                        [0.0, 102.0, 204.0]
                    } else {
                        [109.0; 3]
                    },
                );
            }
            Kind::Group => {
                let (b, w) = ([220.0; 3], text_width(&c.text, Style::Regular, 12.0));
                let (x0, y0, x1, y1) = (r[0], r[1] + 7.0, r[0] + r[2] - 1.0, r[1] + r[3] - 1.0);
                let gap = if c.text.is_empty() {
                    (x0, x0)
                } else {
                    (x0 + 8.0, x0 + 11.0 + w)
                };
                p.fill(cv, [x0, y0, gap.0 - x0, 1.0], b);
                p.fill(cv, [gap.1, y0, x1 + 1.0 - gap.1, 1.0], b);
                p.fill(cv, [x0, y0, 1.0, y1 - y0], b);
                p.fill(cv, [x1, y0, 1.0, y1 - y0], b);
                p.fill(cv, [x0, y1, x1 - x0 + 1.0, 1.0], b);
                p.text(cv, &c.text, Style::Regular, x0 + 7.0, r[1] - 1.0, ink);
            }
            Kind::Button => {
                let default = live
                    && (focus
                        || (c.id == self.accept
                            && !self
                                .focus
                                .is_some_and(|f| matches!(self.ctls[f].kind, Kind::Button))));
                let (fill, border) = if !live {
                    ([204.0; 3], [191.0; 3])
                } else if down {
                    ([204.0, 228.0, 247.0], [0.0, 84.0, 153.0])
                } else if hot {
                    ([229.0, 241.0, 251.0], ACCENT)
                } else if default {
                    ([225.0; 3], ACCENT)
                } else {
                    ([225.0; 3], [173.0; 3])
                };
                p.frame(
                    cv,
                    [r[0] + 1.0, r[1] + 1.0, r[2] - 2.0, r[3] - 2.0],
                    fill,
                    border,
                );
                if default && !hot {
                    p.frame(
                        cv,
                        [r[0] + 2.0, r[1] + 2.0, r[2] - 4.0, r[3] - 4.0],
                        fill,
                        border,
                    )
                }
                let w = text_width(&c.text, Style::Regular, 12.0) + 4.0;
                p.text(
                    cv,
                    &c.text,
                    Style::Regular,
                    (r[0] + (r[2] - w) / 2.0).round(),
                    (r[1] + r[3] / 2.0 - 8.5).round(),
                    if live { BLACK } else { [131; 3] },
                );
                cue(cv, [r[0] + 4.0, r[1] + 4.0, r[2] - 8.0, r[3] - 8.0]);
            }
            Kind::Tool(img) => {
                if hot && live {
                    p.frame(
                        cv,
                        r,
                        if down {
                            [204.0, 228.0, 247.0]
                        } else {
                            [229.0, 241.0, 251.0]
                        },
                        [204.0, 232.0, 255.0],
                    )
                }
                let m = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
                match img {
                    Some(i) => p.image(
                        cv,
                        i,
                        [m.0 - 8.0, m.1 - 8.0, 16.0, 16.0],
                        [1.0; 3],
                        if live { 1.0 } else { 0.35 },
                    ),
                    None => {
                        let g = if live { [60.0; 3] } else { [160.0; 3] };
                        p.fill(cv, [m.0 - 5.0, m.1 - 1.0, 10.0, 2.0], g);
                        if c.text == "+" {
                            p.fill(cv, [m.0 - 1.0, m.1 - 5.0, 2.0, 10.0], g)
                        }
                    }
                }
            }
            Kind::Swatch { col, flat } => {
                let f = col.map(|v| v as f32);
                if *flat {
                    p.frame(cv, r, f, [105.0; 3]);
                    if focus {
                        p.dots(cv, [r[0] - 2.0, r[1] - 2.0, r[2] + 4.0, r[3] + 4.0])
                    }
                } else {
                    let (x, y, w, h) = (r[0], r[1], r[2], r[3]);
                    for q in [
                        [x + 3.0, y + 1.0, w - 6.0, 1.0],
                        [x + 2.0, y + 2.0, w - 4.0, 1.0],
                        [x + 1.0, y + 3.0, w - 2.0, h - 6.0],
                        [x + 2.0, y + h - 3.0, w - 4.0, 1.0],
                        [x + 3.0, y + h - 2.0, w - 6.0, 1.0],
                    ] {
                        p.fill(cv, q, f)
                    }
                    for _ in 0..if hot { 2 } else { 1 } {
                        p.glass(cv, r)
                    }
                    let tw = text_width(&c.text, Style::Bold, 16.0);
                    for (dy, ink) in [(1.0, BLACK), (0.0, [255; 3])] {
                        p.sized(
                            cv,
                            &c.text,
                            Style::Bold,
                            16.0,
                            (x + (w - tw) / 2.0 - 16.0 / 6.0).round(),
                            (y + h / 2.0 - 11.0 + dy).round(),
                            ink,
                        )
                    }
                }
            }
            Kind::Check(on) => {
                let b = [r[0], r[1] + 3.0, 13.0, 13.0];
                p.frame(
                    cv,
                    b,
                    if down { [204.0, 228.0, 247.0] } else { WHITE },
                    if !live {
                        [204.0; 3]
                    } else if hot {
                        ACCENT
                    } else {
                        [51.0; 3]
                    },
                );
                let i = if !live {
                    [204.0; 3]
                } else if hot {
                    ACCENT
                } else {
                    [0.0; 3]
                };
                match on {
                    Some(true) => {
                        p.line(
                            cv,
                            (b[0] + 2.5, b[1] + 6.5),
                            (b[0] + 5.0, b[1] + 9.0),
                            1.6,
                            i,
                        );
                        p.line(
                            cv,
                            (b[0] + 5.0, b[1] + 9.0),
                            (b[0] + 10.5, b[1] + 3.5),
                            1.6,
                            i,
                        )
                    }
                    None => p.fill(cv, [b[0] + 3.0, b[1] + 3.0, 7.0, 7.0], i),
                    _ => {}
                }
                p.text(cv, &c.text, Style::Regular, r[0] + 14.0, r[1] + 1.0, ink);
                cue(cv, [r[0] + 15.0, r[1] + 1.0, r[2] - 17.0, r[3] - 2.0]);
            }
            Kind::Radio(on) => {
                let (x, y) = (r[0], r[1] + 3.0);
                let edge = if !live {
                    [204; 3]
                } else if hot {
                    [0, 120, 215]
                } else {
                    [51; 3]
                };
                p.disc(
                    cv,
                    [x, y, 13.0, 13.0],
                    if down { [204, 228, 247] } else { [255; 3] },
                    edge,
                );
                if *on {
                    p.disc(cv, [x + 3.5, y + 3.5, 6.0, 6.0], edge, edge)
                }
                p.text(cv, &c.text, Style::Regular, r[0] + 14.0, r[1] + 1.0, ink);
                cue(cv, [r[0] + 15.0, r[1] + 1.0, r[2] - 17.0, r[3] - 2.0]);
            }
            Kind::Text(_) => self.draw_box(cv, p, k, r[2]),
            Kind::Num { .. } | Kind::Domain { .. } => {
                self.draw_box(cv, p, k, r[2]);
                for up in [true, false] {
                    let b = [
                        r[0] + r[2] - 17.0,
                        if up { r[1] + 1.0 } else { r[1] + r[3] / 2.0 },
                        16.0,
                        r[3] / 2.0 - 1.0,
                    ];
                    let on = hot
                        && live
                        && self.mouse.0 >= b[0]
                        && (self.mouse.1 < r[1] + r[3] / 2.0) == up;
                    p.frame(
                        cv,
                        b,
                        if !live {
                            [204.0; 3]
                        } else if on && down {
                            [204.0, 228.0, 247.0]
                        } else if on {
                            [229.0, 241.0, 251.0]
                        } else {
                            FACE
                        },
                        if on { ACCENT } else { [172.0; 3] },
                    );
                    let (cx, cy, d) = (b[0] + 8.0, b[1] + b[3] / 2.0, if up { -1.5 } else { 1.5 });
                    p.tri(
                        cv,
                        [(cx - 3.0, cy - d), (cx + 3.0, cy - d), (cx, cy + d)],
                        if live { [60.0; 3] } else { [160.0; 3] },
                    );
                }
            }
            Kind::Combo { typed, sel, items } => {
                if typed.is_some() {
                    self.draw_box(cv, p, k, r[2])
                } else {
                    let (fill, border) = if !live {
                        ([204.0; 3], [191.0; 3])
                    } else if hot {
                        ([229.0, 241.0, 251.0], ACCENT)
                    } else {
                        ([225.0; 3], [173.0; 3])
                    };
                    p.frame(cv, r, fill, border);
                    if let Some(k) = sel {
                        p.text(cv, &items[*k], Style::Regular, r[0] + 2.0, r[1] + 3.0, ink)
                    }
                }
                let (cx, cy, g) = (
                    r[0] + r[2] - 9.0,
                    r[1] + r[3] / 2.0,
                    if live { [60.0; 3] } else { [160.0; 3] },
                );
                p.line(cv, (cx - 3.5, cy - 2.0), (cx, cy + 1.5), 1.2, g);
                p.line(cv, (cx, cy + 1.5), (cx + 3.5, cy - 2.0), 1.2, g);
            }
            Kind::Track {
                v, min, max, tick, ..
            } => {
                p.frame(
                    cv,
                    [r[0] + 8.0, r[1] + 10.0, r[2] - 16.0, 4.0],
                    [231.0, 234.0, 234.0],
                    [214.0; 3],
                );
                let mut t = *min;
                while *tick > 0 && t < *max {
                    p.fill(
                        cv,
                        [
                            Self::track_x(r, t, *min, *max).round(),
                            r[1] + 25.0,
                            1.0,
                            4.0,
                        ],
                        [196.0; 3],
                    );
                    t += *tick
                }
                p.fill(
                    cv,
                    [
                        Self::track_x(r, *max, *min, *max).round(),
                        r[1] + 25.0,
                        1.0,
                        4.0,
                    ],
                    [196.0; 3],
                );
                let x = Self::track_x(r, *v, *min, *max) - 5.5;
                let g = if !live {
                    [204.0; 3]
                } else if self.press.is_some_and(|q| q.0 == k) {
                    [204.0; 3]
                } else if hot && (self.mouse.0 - x - 5.5).abs() <= 6.0 {
                    [23.0; 3]
                } else {
                    [0.0, 122.0, 217.0]
                };
                p.fill(cv, [x, r[1] + 2.0, 11.0, 14.0], g);
                p.tri(
                    cv,
                    [
                        (x, r[1] + 16.0),
                        (x + 11.0, r[1] + 16.0),
                        (x + 5.5, r[1] + 21.0),
                    ],
                    g,
                );
                cue(cv, r);
            }
            Kind::Tabs { names, sel } => {
                p.frame(
                    cv,
                    [r[0], r[1] + 20.0, r[2], r[3] - 20.0],
                    WHITE,
                    [217.0; 3],
                );
                let mut x = r[0] + 2.0;
                let mut front = None;
                for (n, t) in names.iter().enumerate() {
                    let w = tab_width(t);
                    let on = hot && self.mouse.0 >= x && self.mouse.0 < x + w;
                    if n == *sel {
                        front = Some((x, w, t))
                    } else {
                        p.frame(
                            cv,
                            [x, r[1] + 2.0, w + 1.0, 19.0],
                            if on { [216.0, 234.0, 249.0] } else { FACE },
                            [217.0; 3],
                        );
                        p.text(cv, t, Style::Regular, x + 4.0, r[1] + 3.0, ink)
                    }
                    x += w;
                }
                if let Some((x, w, t)) = front {
                    p.frame(cv, [x - 2.0, r[1], w + 4.0, 21.0], WHITE, [217.0; 3]);
                    p.fill(cv, [x - 1.0, r[1] + 19.0, w + 2.0, 3.0], WHITE);
                    p.text(cv, t, Style::Regular, x + 4.0, r[1] + 1.0, ink);
                    if focus && self.cues {
                        p.dots(cv, [x + 1.0, r[1] + 3.0, w - 2.0, 15.0])
                    }
                }
            }
            Kind::List { items, sel, top } => {
                p.frame(
                    cv,
                    r,
                    if live { WHITE } else { FACE },
                    [130.0, 135.0, 144.0],
                );
                let (_, fit, ..) = self.rows(k);
                let w = r[2]
                    - if self.thumb(k).is_some() {
                        BAR + 1.0
                    } else {
                        2.0
                    };
                p.clip(cv, [r[0] + 1.0, r[1] + 1.0, w, r[3] - 2.0]);
                for (n, t) in items.iter().enumerate().skip(*top).take(fit + 1) {
                    let y = r[1] + 1.0 + (n - top) as f32 * ROW;
                    let on = *sel == Some(n);
                    if on {
                        p.fill(
                            cv,
                            [r[0] + 1.0, y, w, ROW],
                            if live { ACCENT } else { [204.0; 3] },
                        )
                    }
                    p.text(
                        cv,
                        t,
                        Style::Regular,
                        r[0],
                        y - 1.0,
                        if on && live { [255; 3] } else { ink },
                    );
                }
                cv.cmds.push(Cmd::Clip(None));
                self.draw_scroll(cv, p, k);
            }
            Kind::Table(t) => {
                p.fill(cv, r, WHITE);
                let (_, fit, ..) = self.rows(k);
                let right = r[0] + r[2] - if self.thumb(k).is_some() { BAR } else { 0.0 };
                let cols = t.cols.clone();
                p.clip(cv, [r[0], r[1], right - r[0], r[3]]);
                for (n, row) in t.rows.iter().enumerate().skip(t.top).take(fit + 1) {
                    let y = r[1] + HEAD + (n - t.top) as f32 * TABLE_ROW;
                    let on = t.sel.get(n) == Some(&true);
                    let hover = hot
                        && self.mouse.0 < right
                        && self.mouse.1 >= y
                        && self.mouse.1 < y + TABLE_ROW;
                    if n % 2 == 1 {
                        p.fill(cv, [r[0], y, right - r[0], TABLE_ROW], [247.0; 3])
                    }
                    if on {
                        p.frame(
                            cv,
                            [r[0], y, right - r[0], TABLE_ROW],
                            if focus {
                                [204.0, 232.0, 255.0]
                            } else {
                                [217.0; 3]
                            },
                            if hover {
                                [153.0, 209.0, 255.0]
                            } else if focus {
                                [204.0, 232.0, 255.0]
                            } else {
                                [217.0; 3]
                            },
                        )
                    } else if hover {
                        p.fill(
                            cv,
                            [r[0], y, right - r[0], TABLE_ROW],
                            [229.0, 243.0, 255.0],
                        )
                    }
                    p.bullet(cv, row.bullet, r[0] + 4.0, y);
                    let mut x = r[0];
                    for (j, (_, w, ra)) in cols.iter().enumerate() {
                        if let Some(s) = row.cells.get(j) {
                            let tw = text_width(s, Style::Regular, 12.0) + 4.0;
                            p.text(
                                cv,
                                s,
                                Style::Regular,
                                if *ra { x + w - tw - 4.0 } else { x + 4.0 },
                                y,
                                BLACK,
                            )
                        }
                        x += w;
                    }
                }
                let mut x = r[0];
                p.fill(cv, [r[0], r[1], right - r[0], HEAD], WHITE);
                for (name, w, ra) in cols {
                    let tw = text_width(name, Style::Regular, 12.0) + 4.0;
                    p.text(
                        cv,
                        name,
                        Style::Regular,
                        if ra { x + w - tw - 4.0 } else { x + 4.0 },
                        r[1] + 4.0,
                        [76; 3],
                    );
                    x += w;
                    p.fill(cv, [x - 1.0, r[1], 1.0, HEAD], [229.0; 3])
                }
                cv.cmds.push(Cmd::Clip(None));
                self.draw_scroll(cv, p, k);
            }
            Kind::Area { img, mark } => {
                if let Some(i) = img {
                    p.image(cv, i, r, [1.0; 3], 1.0)
                }
                let (x, y) = (r[0] + mark.0 * r[2], r[1] + mark.1 * r[3]);
                if r[2] < 30.0 {
                    p.tri(
                        cv,
                        [
                            (r[0] + r[2] + 2.0, y),
                            (r[0] + r[2] + 8.0, y - 5.0),
                            (r[0] + r[2] + 8.0, y + 5.0),
                        ],
                        [0.0; 3],
                    )
                } else {
                    for q in [
                        [x - 9.0, y - 1.0, 6.0, 3.0],
                        [x + 4.0, y - 1.0, 6.0, 3.0],
                        [x - 1.0, y - 9.0, 3.0, 6.0],
                        [x - 1.0, y + 4.0, 3.0, 6.0],
                    ] {
                        p.fill(cv, q, [0.0; 3])
                    }
                }
            }
        }
    }

    /// A box's frame and text, with the caret and selection while it has the keyboard.
    fn draw_box(&self, cv: &mut Canvas, p: &Pen, k: usize, w: f32) {
        let r = self.ctls[k].rect;
        let (live, focus) = (self.live(k), self.focus == Some(k));
        p.frame(
            cv,
            [r[0], r[1], w, r[3]],
            if live { WHITE } else { FACE },
            if !live {
                [204.0; 3]
            } else if focus {
                ACCENT
            } else if self.hot == Some(k) {
                [23.0; 3]
            } else {
                [122.0; 3]
            },
        );
        let t = match &self.ctls[k].kind {
            Kind::Domain { items, sel } => items[*sel].clone(),
            _ => self.text_of(k).unwrap_or_default(),
        };
        let button = if matches!(self.ctls[k].kind, Kind::Text(_)) {
            2.0
        } else {
            18.0
        };
        let shift = self.text_shift(k, &t);
        let (x, y) = (r[0] + 2.0 - shift, r[1] + 3.0);
        p.clip(cv, [r[0] + 1.0, r[1] + 1.0, w - button, r[3] - 2.0]);
        p.text(
            cv,
            &t,
            Style::Regular,
            x,
            y,
            if live { BLACK } else { GREY },
        );
        if focus && live && self.text_of(k).is_some() {
            let (caret, from, len) = self.edit.selection(&t);
            let upto =
                |n: usize| text_width(&t.chars().take(n).collect::<String>(), Style::Regular, 12.0);
            if len > 0 {
                let (a, b) = (upto(from), upto(from + len));
                p.fill(cv, [x + 2.0 + a, r[1] + 3.0, b - a, r[3] - 6.0], ACCENT);
                // (the text again in white, over the selection only)
                p.clip(
                    cv,
                    [
                        (x + 2.0 + a).max(r[0] + 1.0),
                        r[1] + 1.0,
                        (b - a).min(w - button),
                        r[3] - 2.0,
                    ],
                );
                p.text(cv, &t, Style::Regular, x, y, [255; 3]);
            } else if ((self.now - self.blink) / 530.0) as i64 % 2 == 0 {
                p.fill(
                    cv,
                    [x + 2.0 + upto(caret), r[1] + 3.0, 1.0, r[3] - 6.0],
                    [0.0; 3],
                )
            }
        }
        cv.cmds.push(Cmd::Clip(None));
        let b = p.rect(r);
        if live && focus && self.text_of(k).is_some() {
            crate::text_edit::text_box(b, 1.0, &t, false)
        }
    }

    fn draw_scroll(&self, cv: &mut Canvas, p: &Pen, k: usize) {
        let Some((y, h, ..)) = self.thumb(k) else {
            return;
        };
        let r = self.ctls[k].rect;
        let x = r[0] + r[2] - BAR;
        p.fill(cv, [x, r[1], BAR, r[3]], FACE);
        let held = self
            .press
            .is_some_and(|q| q.0 == k && matches!(q.1, Part::Scroll(_)));
        p.fill(
            cv,
            [x, y, BAR, h],
            if held {
                [96.0; 3]
            } else if self.hot == Some(k)
                && self.mouse.0 >= x
                && self.mouse.1 >= y
                && self.mouse.1 < y + h
            {
                [166.0; 3]
            } else {
                [205.0; 3]
            },
        );
        for (cy, d) in [(r[1] + 8.5, -1.75), (r[1] + r[3] - 8.5, 1.75)] {
            p.tri(
                cv,
                [(x + 5.0, cy - d), (x + 12.0, cy - d), (x + 8.5, cy + d)],
                [96.0; 3],
            )
        }
    }
}

/// The word (and what follows it up to the next) around character `at`.
fn word(t: &str, at: usize) -> (usize, usize) {
    let c: Vec<char> = t.chars().collect();
    let at = at.min(c.len().saturating_sub(1));
    let a = (0..at)
        .rev()
        .find(|&i| c[i].is_whitespace())
        .map_or(0, |i| i + 1);
    let b = (at..c.len())
        .find(|&i| c[i].is_whitespace())
        .unwrap_or(c.len());
    (a.min(b), b)
}

fn tab_width(t: &str) -> f32 {
    (text_width(t, Style::Regular, 12.0) + 12.0).round()
}

/// Draws in client px on the frame.
struct Pen {
    s: f32,
    o: (f32, f32),
}

impl Pen {
    fn rect(&self, r: [f32; 4]) -> [f32; 4] {
        let f = |v: f32, o: f32| (o + v * self.s).round();
        [
            f(r[0], self.o.0),
            f(r[1], self.o.1),
            f(r[0] + r[2], self.o.0),
            f(r[1] + r[3], self.o.1),
        ]
    }
    fn fill(&self, cv: &mut Canvas, r: [f32; 4], c: [f32; 3]) {
        if r[2] <= 0.0 || r[3] <= 0.0 {
            return;
        }
        let q = self.rect(r);
        cv.rect(
            q[0],
            q[1],
            q[2].max(q[0] + 1.0),
            q[3].max(q[1] + 1.0),
            c,
            1.0,
            false,
        )
    }
    fn frame(&self, cv: &mut Canvas, r: [f32; 4], fill: [f32; 3], border: [f32; 3]) {
        let (q, b) = (self.rect(r), self.s.round().max(1.0));
        cv.rect(q[0], q[1], q[2], q[3], border, 1.0, false);
        cv.rect(q[0] + b, q[1] + b, q[2] - b, q[3] - b, fill, 1.0, false);
    }
    fn clip(&self, cv: &mut Canvas, r: [f32; 4]) {
        cv.cmds.push(Cmd::Clip(Some(self.rect(r))))
    }
    fn tri(&self, cv: &mut Canvas, t: [(f32, f32); 3], c: [f32; 3]) {
        cv.cmds.push(Cmd::Tris {
            pts: t
                .map(|q| (self.o.0 + q.0 * self.s, self.o.1 + q.1 * self.s))
                .to_vec(),
            rgb: c,
            alpha: 1.0,
            additive: false,
        })
    }
    fn line(&self, cv: &mut Canvas, a: (f32, f32), b: (f32, f32), t: f32, c: [f32; 3]) {
        let f = |q: (f32, f32)| (self.o.0 + q.0 * self.s, self.o.1 + q.1 * self.s);
        crate::menubar::thick(cv, f(a), f(b), (t * self.s).max(1.0), c)
    }
    /// A focus rectangle: a dotted line.
    fn dots(&self, cv: &mut Canvas, r: [f32; 4]) {
        let q = self.rect(r);
        let mut x = q[0];
        while x < q[2] {
            for y in [q[1], q[3] - 1.0] {
                cv.rect(x, y, x + 1.0, y + 1.0, [0.0; 3], 1.0, false)
            }
            x += 2.0
        }
        let mut y = q[1];
        while y < q[3] {
            for x in [q[0], q[2] - 1.0] {
                cv.rect(x, y, x + 1.0, y + 1.0, [0.0; 3], 1.0, false)
            }
            y += 2.0
        }
    }
    fn image(&self, cv: &mut Canvas, i: &Arc<Image>, r: [f32; 4], tint: [f32; 3], alpha: f32) {
        let q = self.rect(r);
        cv.cmds.push(Cmd::Sprite {
            img: i.clone(),
            cx: (q[0] + q[2]) / 2.0,
            cy: (q[1] + q[3]) / 2.0,
            w: q[2] - q[0],
            h: q[3] - q[1],
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint,
            alpha,
            additive: false,
        });
    }
    fn bullet(&self, cv: &mut Canvas, n: usize, x: f32, y: f32) {
        match fonts(|f| f.bullets[n].clone()) {
            Some(i) => self.image(cv, &i, [x, y, 16.0, 16.0], [1.0; 3], 1.0),
            None => {
                let c = [[220, 50, 40], [60, 170, 50]][n];
                self.disc(cv, [x + 4.0, y + 4.0, 8.0, 8.0], c, c)
            }
        }
    }
    /// The colour buttons' gloss: the picture's corners and edges around the button (11 px of its 32 each).
    fn glass(&self, cv: &mut Canvas, r: [f32; 4]) {
        let (w, h) = (r[2] as usize, r[3] as usize);
        let img = fonts(|f| {
            let g = f.glass.as_ref()?;
            let key = (String::from("\0glass"), Style::Regular, w as u32, h as u32);
            Some(
                f.cache
                    .entry(key)
                    .or_insert_with(|| {
                        let mut rgba = vec![0u8; w * h * 4];
                        let from = |v: usize, n: usize| {
                            if v < 11 {
                                v
                            } else if v >= n - 11 {
                                21 + v - (n - 11)
                            } else {
                                11 + (v - 11) * 10 / (n - 22).max(1)
                            }
                        };
                        for y in 0..h {
                            for x in 0..w {
                                // (the middle stays the colour alone)
                                if (11..w - 11).contains(&x) && (11..h - 11).contains(&y) {
                                    continue;
                                }
                                let q = (from(y, h) * g.w as usize + from(x, w)) * 4;
                                rgba[(y * w + x) * 4..][..4].copy_from_slice(&g.rgba[q..q + 4]);
                            }
                        }
                        Some(Arc::new(Image {
                            w: w as u32,
                            h: h as u32,
                            rgba,
                        }))
                    })
                    .clone()
                    .unwrap(),
            )
        });
        if let Some(i) = img {
            self.image(cv, &i, r, [1.0; 3], 1.0)
        }
    }
    /// A filled circle with a 1 px edge.
    fn disc(&self, cv: &mut Canvas, r: [f32; 4], fill: [u8; 3], edge: [u8; 3]) {
        let d = (r[2] * self.s).round().max(3.0);
        let img = fonts(|f| {
            f.round
                .entry((d as u32, fill, edge))
                .or_insert_with(|| {
                    let n = d as usize;
                    let mut rgba = vec![0u8; n * n * 4];
                    let b = self.s.round().max(1.0);
                    for y in 0..n {
                        for x in 0..n {
                            let l = (x as f32 + 0.5 - d / 2.0).hypot(y as f32 + 0.5 - d / 2.0);
                            let (out, inn) = (
                                (d / 2.0 - l + 0.5).clamp(0.0, 1.0),
                                (d / 2.0 - b - l + 0.5).clamp(0.0, 1.0),
                            );
                            for c in 0..3 {
                                rgba[(y * n + x) * 4 + c] =
                                    (edge[c] as f32 * (1.0 - inn) + fill[c] as f32 * inn) as u8
                            }
                            rgba[(y * n + x) * 4 + 3] = (out * 255.0) as u8;
                        }
                    }
                    Arc::new(Image {
                        w: n as u32,
                        h: n as u32,
                        rgba,
                    })
                })
                .clone()
        });
        let (x, y) = (
            (self.o.0 + r[0] * self.s).round(),
            (self.o.1 + r[1] * self.s).round(),
        );
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: x + d / 2.0,
            cy: y + d / 2.0,
            w: d,
            h: d,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        });
    }
    /// 9 pt text whose box starts at (x, y) (the text itself 2 px in).
    fn text(&self, cv: &mut Canvas, s: &str, style: Style, x: f32, y: f32, c: [u8; 3]) {
        self.sized(cv, s, style, 12.0, x, y, c)
    }
    fn sized(&self, cv: &mut Canvas, s: &str, style: Style, px: f32, x: f32, y: f32, c: [u8; 3]) {
        self.put(cv, s, style, px, 0, x, y, c)
    }
    fn wrapped(&self, cv: &mut Canvas, s: &str, r: [f32; 4], c: [u8; 3]) {
        self.put(
            cv,
            s,
            Style::Regular,
            12.0,
            (r[2] * self.s) as u32,
            r[0],
            r[1],
            c,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn put(
        &self,
        cv: &mut Canvas,
        s: &str,
        style: Style,
        px: f32,
        wrap: u32,
        x: f32,
        y: f32,
        c: [u8; 3],
    ) {
        if s.is_empty() {
            return;
        }
        let size = px * self.s;
        let img = fonts(|f| {
            if f.cache.len() > 2000 {
                f.cache.clear()
            }
            let key = (s.to_string(), style, (size * 16.0) as u32, wrap);
            if let Some(i) = f.cache.get(&key) {
                return i.clone();
            }
            let i = f
                .face(style)
                .and_then(|x| {
                    if wrap > 0 {
                        crate::select::wrapped_text(x, s, size, Some(wrap as f32))
                    } else {
                        crate::select::gdi_text_aligned(x, s, size, false, false)
                    }
                })
                .map(Arc::new);
            f.cache.insert(key, i.clone());
            i
        });
        let Some(img) = img else { return };
        let (w, h) = (img.w as f32, img.h as f32);
        let (x, y) = (
            (self.o.0 + x * self.s).round(),
            (self.o.1 + y * self.s).round(),
        );
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: x + w / 2.0,
            cy: y + h / 2.0,
            w,
            h,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: c.map(|v| v as f32 / 255.0),
            alpha: 1.0,
            additive: false,
        });
    }
}

/// Stable's message box (Windows'): the text over a strip with the buttons (`names`: ids 1 .., the first the default; `cancel`: the one
/// Esc and the close button mean, 0: Esc does nothing but close like the last).
pub fn message(title: &str, text: &str, names: &[&str], cancel: Id) -> Form {
    let lines = fonts(|f| {
        f.face(Style::Regular).map_or(vec![text.to_string()], |x| {
            crate::select::wrap_lines(x, text, 12.0, Some(400.0))
        })
    });
    let w = lines
        .iter()
        .map(|l| text_width(l, Style::Regular, 12.0))
        .fold(0.0, f32::max);
    let bw = names.len() as f32 * 83.0 + 20.0;
    let (w, h) = (
        (w + 60.0).max(bw + 12.0).max(130.0).round(),
        lines.len() as f32 * 15.0 + 52.0,
    );
    let mut f = Form::new(title, w, h + 41.0);
    f.within(0, Kind::Page { tabs: 0, n: 0 }, [0.0, 0.0, w, h], "", |f| {
        f.label(10.0, 26.0, &lines.join("\n"))
    });
    for (k, n) in names.iter().enumerate() {
        f.button(
            k as Id + 1,
            [
                w - 10.0 - (names.len() - k) as f32 * 83.0 + 8.0 - 8.0,
                h + 9.0,
                75.0,
                23.0,
            ],
            n,
        )
    }
    (f.accept, f.cancel) = (1, cancel);
    f.focus(1);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        let mut f = Form::new("t", 200.0, 200.0);
        f.num(1, 10.0, 10.0, 60.0, 5.0, (0.0, 10.0), 1.0, 0);
        f.check(2, 10.0, 40.0, false, "c");
        f.group(0, [0.0, 60.0, 200.0, 60.0], "g", |f| {
            f.radio(3, 10.0, 15.0, true, "a");
            f.radio(4, 10.0, 35.0, false, "b")
        });
        f.track(5, [10.0, 120.0, 127.0, 45.0], 0, (0, 100), 10);
        f.button(6, [10.0, 170.0, 80.0, 25.0], "OK");
        (f.accept, f.cancel) = (6, 7);
        f
    }
    /// One frame at scale 1 in a 600 x 600 frame: the mouse at client (x, y).
    fn step(
        f: &mut Form,
        m: (f32, f32),
        down: bool,
        keys: &[&'static str],
        edits: Vec<Edit>,
    ) -> Vec<Ev> {
        f.layout((600.0, 600.0), 1.0);
        let at = (f.org.0 + m.0, f.org.1 + TITLE + m.1);
        f.update(&In {
            mouse: at,
            down,
            keys: keys.iter().map(|&k| (k, true)).collect(),
            edits,
            frame: (600.0, 600.0),
            scale: 1.0,
            ..Default::default()
        })
    }
    fn click(f: &mut Form, m: (f32, f32)) -> Vec<Ev> {
        step(f, m, false, &[], vec![]);
        let mut e = step(f, m, true, &[], vec![]);
        e.extend(step(f, m, false, &[], vec![]));
        e
    }

    #[test]
    fn controls_answer_the_mouse_and_keys() {
        let mut f = form();
        assert_eq!(click(&mut f, (15.0, 48.0)), [Ev::Change(2)]);
        assert!(f.on(2));
        // a radio button turns the others in its group off
        assert_eq!(click(&mut f, (15.0, 103.0)), [Ev::Change(4)]);
        assert!(f.on(4) && !f.on(3));
        // the number: its up arrow, then typed over and left with Enter, which also presses the default button
        assert_eq!(click(&mut f, (65.0, 14.0)), [Ev::Change(1)]);
        assert_eq!(f.val(1), 6.0);
        assert!(step(&mut f, (0.0, 0.0), false, &[], vec![Edit::typed("42")]).is_empty());
        assert_eq!(
            step(&mut f, (0.0, 0.0), false, &["Enter"], vec![]),
            [Ev::Change(1), Ev::Click(6)]
        );
        assert_eq!(f.val(1), 10.0); // clamped
                                    // the slider's thumb, dragged to the middle
        step(&mut f, (23.5, 130.0), true, &[], vec![]);
        assert_eq!(
            step(&mut f, (73.5, 130.0), true, &[], vec![]),
            [Ev::Change(5)]
        );
        assert_eq!(f.val(5), 50.0);
        step(&mut f, (73.5, 130.0), false, &[], vec![]);
        // a disabled button does nothing, Esc cancels
        f.enable(6, false);
        assert!(click(&mut f, (20.0, 180.0)).is_empty());
        assert_eq!(
            step(&mut f, (0.0, 0.0), false, &["Escape"], vec![]),
            [Ev::Cancel]
        );
    }

    #[test]
    fn a_table_selects_rows() {
        let mut f = Form::new("t", 200.0, 200.0);
        let rows = (0..20)
            .map(|k| Row {
                cells: vec![k.to_string()],
                bullet: 0,
            })
            .collect();
        f.add(
            1,
            Kind::Table(Table {
                cols: vec![("a", 100.0, false)],
                rows,
                sel: vec![false; 20],
                ..Default::default()
            }),
            [0.0, 0.0, 200.0, 24.0 + 17.0 * 5.0],
            "",
        );
        f.focus(1);
        step(&mut f, (0.0, 0.0), false, &[], vec![]);
        assert_eq!(click(&mut f, (20.0, 24.0 + 17.0 * 2.5)), [Ev::Change(1)]);
        assert_eq!(f.table(1).selected(), [2]);
        for _ in 0..4 {
            step(&mut f, (20.0, 60.0), false, &["Down"], vec![]);
        }
        assert_eq!((f.table(1).selected(), f.table(1).top), (vec![6], 2));
        assert_eq!(
            step(&mut f, (20.0, 60.0), false, &["Delete"], vec![]),
            [Ev::Key(1, "Delete", false)]
        );
    }
}
