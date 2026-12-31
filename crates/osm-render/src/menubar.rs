//! The editor's menu bar (stable's WinForms MenuStrip above the game): what's in it (`Item`, built by the editor each frame), and the
//! bar drawn in the window (`MenuBar`) where the platform shows no native one (`window::native_menu`): its top 24 px (at 96 DPI) with
//! the drop-downs over the game, in the look of WinForms' default menu renderer on Windows 10.
use crate::draw::{Canvas, Cmd};
use osm_assets::{Image, Resources};
use std::{collections::HashMap, sync::Arc};

/// A drop-down entry.
#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    Item(Item),
    Sep,
}

/// A menu item: a top-level menu (its drop-down in `sub`) or an entry of one. `id` comes back when it is picked (items with a
/// sub-menu are never picked); `shortcut`: the key text shown on its right; `checked`: a check item, and its state; `red`: drawn in red
/// while enabled (stable's `ForeColor = Red` on its destructive items).
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub id: u32,
    pub text: String,
    pub shortcut: &'static str,
    pub enabled: bool,
    pub checked: Option<bool>,
    pub red: bool,
    pub sub: Vec<Entry>,
}

impl Item {
    pub fn new(id: u32, text: impl Into<String>, shortcut: &'static str) -> Self {
        Self {
            id,
            text: text.into(),
            shortcut,
            enabled: true,
            checked: None,
            red: false,
            sub: vec![],
        }
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }
    pub fn red(mut self) -> Self {
        self.red = true;
        self
    }
    pub fn sub(mut self, sub: Vec<Entry>) -> Self {
        self.sub = sub;
        self
    }
}

impl From<Item> for Entry {
    fn from(i: Item) -> Self {
        Entry::Item(i)
    }
}

/// The bar's height at 96 DPI (`MenuStrip.Size` 800 x 24).
pub const HEIGHT: f32 = 24.0;
/// WinForms' delay before a hovered item's sub-menu opens (`SystemInformation.MenuShowDelay`, Windows' default).
const SHOW_DELAY: f64 = 400.0;

// colours of WinForms' professional renderer under Windows 10's visual style
const BAR: [f32; 3] = [240.0, 240.0, 240.0];
const DROP: [f32; 3] = [242.0, 242.0, 242.0];
const DROP_BORDER: [f32; 3] = [204.0, 204.0, 204.0];
const HOT: [f32; 3] = [204.0, 232.0, 255.0];
const HOT_BORDER: [f32; 3] = [153.0, 209.0, 255.0];
const SEP: [f32; 3] = [215.0, 215.0, 215.0];
const TEXT: [u8; 3] = [0, 0, 0];
const GREY_TEXT: [u8; 3] = [109, 109, 109];
const RED_TEXT: [u8; 3] = [255, 0, 0];

/// One frame's input, in frame px (the bar's top-left is (0, 0)).
#[derive(Default)]
pub struct In {
    pub mouse: (f32, f32),
    pub press: bool,
    pub release: bool,
    /// XNA key names pressed this frame
    pub keys: Vec<&'static str>,
}

/// What the bar did: an item was picked; it takes the input (a menu is open, or the mouse is on the bar).
#[derive(Default, Debug, PartialEq)]
pub struct Out {
    pub pick: Option<u32>,
    pub takes: bool,
}

/// An open drop-down: its items' rectangles (frame px) by index, the hovered one and when, its frame.
struct Drop {
    rect: [f32; 4],
    rows: Vec<(usize, [f32; 4])>,
    hover: Option<usize>,
    since: f64,
}

/// The drawn bar's state: the open top menu and the chain of open drop-downs.
pub struct MenuBar {
    font: Option<&'static fontdue::Font>,
    aller: Option<fontdue::Font>,
    text: HashMap<(String, u32), Option<Arc<Image>>>,
    open: Option<usize>,
    drops: Vec<Drop>,
    hover_top: Option<usize>,
    scale: f32,
}

/// The items of a drop-down chain: the entries at `path` (top menu, then sub-menu indices).
fn entries<'a>(menu: &'a [Item], path: &[usize]) -> &'a [Entry] {
    let mut e: &[Entry] = &menu[path[0]].sub;
    for &i in &path[1..] {
        if let Some(Entry::Item(it)) = e.get(i) {
            e = &it.sub
        }
    }
    e
}

impl MenuBar {
    pub fn new(res: &[&Resources]) -> Self {
        // Segoe UI 9 pt (WinForms' default menu font), or the closest the system has, else the game's own face
        let aller = res
            .iter()
            .find_map(|r| r.bytes("Aller"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self {
            font: crate::select::system_font("Segoe UI", 'A'),
            aller,
            text: HashMap::new(),
            open: None,
            drops: vec![],
            hover_top: None,
            scale: 1.0,
        }
    }

    /// The bar's height in px at `scale` (the window's DPI / 96).
    pub fn height(scale: f32) -> usize {
        (HEIGHT * scale).round() as usize
    }

    /// A menu is open.
    pub fn active(&self) -> bool {
        self.open.is_some()
    }

    fn px(&self) -> f32 {
        12.0 * self.scale
    }

    fn font(&self) -> Option<&fontdue::Font> {
        self.font.or(self.aller.as_ref())
    }

    fn width(&self, s: &str) -> f32 {
        self.font()
            .map_or(0.0, |f| crate::select::width(f, s, self.px()))
    }

    fn text_img(&mut self, s: &str) -> Option<Arc<Image>> {
        let key = (s.to_string(), (self.px() * 16.0) as u32);
        if let Some(i) = self.text.get(&key) {
            return i.clone();
        }
        let img = self
            .font()
            .and_then(|f| crate::select::gdi_text_aligned(f, s, self.px(), false, false))
            .map(Arc::new);
        self.text.insert(key, img.clone());
        img
    }

    /// The top items' rectangles (from x 6, 20 high at y 2; each its text plus 7 on either side).
    fn tops(&self, menu: &[Item]) -> Vec<[f32; 4]> {
        let s = self.scale;
        let mut x = 6.0 * s;
        menu.iter()
            .map(|it| {
                let w = (self.width(&it.text) + 14.0 * s).round();
                let r = [x, 2.0 * s, x + w, 22.0 * s];
                x += w;
                r
            })
            .collect()
    }

    /// Lay out a drop-down of `items` with its top-left at (x, y): rows 22 high, separators 6, 2 px of padding at the top and bottom;
    /// the text from 33, the shortcuts in a column 37 past the widest text, 18 on the right for the sub-menu arrow.
    fn layout(&self, items: &[Entry], x: f32, y: f32) -> Drop {
        let s = self.scale;
        let text_w = items
            .iter()
            .filter_map(|e| {
                if let Entry::Item(i) = e {
                    Some(self.width(&i.text))
                } else {
                    None
                }
            })
            .fold(0.0, f32::max);
        let sc_w = items
            .iter()
            .filter_map(|e| {
                if let Entry::Item(i) = e {
                    Some(self.width(i.shortcut))
                } else {
                    None
                }
            })
            .fold(0.0, f32::max);
        let w =
            (33.0 * s + text_w + if sc_w > 0.0 { 37.0 * s + sc_w } else { 0.0 } + 18.0 * s).round();
        let mut yy = y + 2.0 * s;
        let rows = items
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let h = if matches!(e, Entry::Sep) { 6.0 } else { 22.0 } * s;
                let r = [x + 2.0 * s, yy, x + w - 2.0 * s, yy + h];
                yy += h;
                (i, r)
            })
            .collect();
        Drop {
            rect: [x, y, x + w, yy + 2.0 * s],
            rows,
            hover: None,
            since: 0.0,
        }
    }

    fn open_top(&mut self, menu: &[Item], k: usize, tops: &[[f32; 4]]) {
        self.open = Some(k);
        self.drops = vec![self.layout(&menu[k].sub, tops[k][0], tops[k][3])];
    }

    fn close(&mut self) {
        self.open = None;
        self.drops.clear()
    }

    /// The entries of drop-down `d` of the open chain.
    fn chain_path(&self, d: usize) -> Vec<usize> {
        let mut p = vec![self.open.unwrap_or(0)];
        for k in 0..d {
            if let Some(h) = self.drops[k].hover {
                p.push(h)
            }
        }
        p
    }

    /// Opens the sub-menu of the hovered item of drop-down `d` (closing deeper ones).
    fn open_sub(&mut self, menu: &[Item], d: usize) {
        self.drops.truncate(d + 1);
        let path = self.chain_path(d + 1);
        let Some(h) = self.drops[d].hover else { return };
        let Some(Entry::Item(it)) = entries(menu, &path[..path.len() - 1]).get(h) else {
            return;
        };
        if it.sub.is_empty() || !it.enabled {
            return;
        }
        let r = self.drops[d]
            .rows
            .iter()
            .find(|r| r.0 == h)
            .map(|r| r.1)
            .unwrap_or_default();
        let next = self.layout(
            &it.sub,
            self.drops[d].rect[2] - 3.0 * self.scale,
            r[1] - 3.0 * self.scale,
        );
        self.drops.push(next);
    }

    pub fn update(&mut self, menu: &[Item], now: f64, i: &In, scale: f32) -> Out {
        self.scale = scale;
        let m = i.mouse;
        let tops = self.tops(menu);
        let inside = |r: &[f32; 4]| m.0 >= r[0] && m.0 < r[2] && m.1 >= r[1] && m.1 < r[3];
        let on_bar = m.1 >= 0.0 && m.1 < Self::height(scale) as f32;
        self.hover_top = tops.iter().position(inside);
        let mut out = Out {
            pick: None,
            takes: on_bar || self.active(),
        };
        // the top items: a press opens / closes a menu; with one open, hovering another switches to it
        if let Some(k) = self.hover_top {
            if i.press {
                if self.open == Some(k) {
                    self.close()
                } else {
                    self.open_top(menu, k, &tops)
                }
                return out;
            }
            if self.open.is_some_and(|o| o != k) {
                self.open_top(menu, k, &tops)
            }
        }
        if self.open.is_none() {
            return out;
        }
        // hovering in the drop-downs (the deepest one under the mouse); a sub-menu opens after the show delay
        if let Some(d) = (0..self.drops.len())
            .rev()
            .find(|&d| inside(&self.drops[d].rect))
        {
            let path = self.chain_path(d);
            let items = entries(menu, &path);
            let row = self.drops[d]
                .rows
                .iter()
                .find(|r| inside(&r.1))
                .map(|r| r.0)
                .filter(|&k| matches!(items.get(k), Some(Entry::Item(_))));
            if row != self.drops[d].hover {
                self.drops[d].hover = row;
                self.drops[d].since = now;
                self.drops.truncate(d + 1);
            }
            let item = row.and_then(|k| {
                if let Some(Entry::Item(it)) = items.get(k) {
                    Some(it.clone())
                } else {
                    None
                }
            });
            if let Some(it) = item {
                if !it.sub.is_empty()
                    && self.drops.len() == d + 1
                    && (now - self.drops[d].since >= SHOW_DELAY || i.press)
                {
                    self.open_sub(menu, d)
                }
                // (items pick on the button's release)
                if i.release && it.sub.is_empty() && it.enabled {
                    out.pick = Some(it.id);
                    self.close()
                }
            }
        } else if i.press && self.hover_top.is_none() {
            // a press anywhere else closes the menus (and goes no further)
            self.close();
        }
        // keys: Esc closes one level, Up / Down move through the enabled items, Right / Left open / close sub-menus or move to the
        // next / previous menu, Enter picks
        for &k in &i.keys {
            let Some(top) = self.open else { break };
            let d = self.drops.len() - 1;
            let path = self.chain_path(d);
            let items = entries(menu, &path).to_vec();
            let enabled = |k: usize| matches!(items.get(k), Some(Entry::Item(it)) if it.enabled);
            let n = items.len();
            match k {
                "Escape" => {
                    if d == 0 {
                        self.close()
                    } else {
                        self.drops.pop();
                    }
                }
                "Down" | "Up" if n > 0 => {
                    let mut h = self.drops[d]
                        .hover
                        .map_or(if k == "Down" { n - 1 } else { 0 }, |h| h);
                    for _ in 0..n {
                        h = if k == "Down" {
                            (h + 1) % n
                        } else {
                            (h + n - 1) % n
                        };
                        if enabled(h) {
                            break;
                        }
                    }
                    (self.drops[d].hover, self.drops[d].since) = (Some(h), now);
                }
                "Right" => {
                    let has_sub = self.drops[d].hover.and_then(|h| {
                        if let Some(Entry::Item(it)) = items.get(h) {
                            Some(!it.sub.is_empty() && it.enabled)
                        } else {
                            None
                        }
                    }) == Some(true);
                    if has_sub {
                        self.open_sub(menu, d)
                    } else {
                        self.open_top(menu, (top + 1) % menu.len(), &tops)
                    }
                }
                "Left" => {
                    if d > 0 {
                        self.drops.pop();
                    } else {
                        self.open_top(menu, (top + menu.len() - 1) % menu.len(), &tops)
                    }
                }
                "Enter" => {
                    if let Some(Entry::Item(it)) = self.drops[d].hover.and_then(|h| items.get(h)) {
                        if !it.sub.is_empty() {
                            self.open_sub(menu, d)
                        } else if it.enabled {
                            out.pick = Some(it.id);
                            self.close()
                        }
                    }
                }
                _ => {}
            }
        }
        out.takes = out.takes || out.pick.is_some();
        out
    }

    /// The bar and the open drop-downs, in a frame of `w` x `h` px.
    pub fn draw(&mut self, menu: &[Item], (w, h): (usize, usize)) -> Canvas {
        let s = self.scale;
        let mut cv = Canvas::new(w, h, 0);
        cv.rect(0.0, 0.0, w as f32, Self::height(s) as f32, BAR, 1.0, false);
        let tops = self.tops(menu);
        for (k, r) in tops.iter().enumerate() {
            if self.open == Some(k) {
                box_(&mut cv, *r, DROP, DROP_BORDER, s)
            } else if self.hover_top == Some(k) {
                box_(&mut cv, *r, HOT, HOT_BORDER, s)
            }
            self.text_at(
                &mut cv,
                &menu[k].text,
                r[0] + 7.0 * s,
                (r[1] + r[3]) / 2.0,
                TEXT,
            );
        }
        for d in 0..self.drops.len() {
            let path = self.chain_path(d);
            let items = entries(menu, &path).to_vec();
            let dr = &self.drops[d];
            let (rect, rows, hover) = (dr.rect, dr.rows.clone(), dr.hover);
            box_(&mut cv, rect, DROP, DROP_BORDER, s);
            let sc_x = rect[0]
                + 33.0 * s
                + items
                    .iter()
                    .filter_map(|e| {
                        if let Entry::Item(i) = e {
                            Some(self.width(&i.text))
                        } else {
                            None
                        }
                    })
                    .fold(0.0, f32::max)
                + 37.0 * s;
            for (k, r) in rows {
                match &items[k] {
                    Entry::Sep => cv.rect(
                        r[0] + 30.0 * s,
                        ((r[1] + r[3]) / 2.0).floor(),
                        r[2] - 1.0 * s,
                        ((r[1] + r[3]) / 2.0).floor() + s.max(1.0),
                        SEP,
                        1.0,
                        false,
                    ),
                    Entry::Item(it) => {
                        if hover == Some(k) && it.enabled {
                            box_(&mut cv, r, HOT, HOT_BORDER, s)
                        }
                        let col = if !it.enabled {
                            GREY_TEXT
                        } else if it.red {
                            RED_TEXT
                        } else {
                            TEXT
                        };
                        let cy = (r[1] + r[3]) / 2.0;
                        if it.checked == Some(true) {
                            box_(
                                &mut cv,
                                [
                                    r[0] + 2.0 * s,
                                    r[1] + 1.0 * s,
                                    r[0] + 22.0 * s,
                                    r[3] - 1.0 * s,
                                ],
                                HOT,
                                HOT_BORDER,
                                s,
                            );
                            let (cx, c) = (r[0] + 12.0 * s, col.map(|v| v as f32));
                            thick(
                                &mut cv,
                                (cx - 4.0 * s, cy),
                                (cx - 1.0 * s, cy + 3.0 * s),
                                1.5 * s,
                                c,
                            );
                            thick(
                                &mut cv,
                                (cx - 1.0 * s, cy + 3.0 * s),
                                (cx + 4.0 * s, cy - 3.0 * s),
                                1.5 * s,
                                c,
                            );
                        }
                        self.text_at(&mut cv, &it.text, rect[0] + 33.0 * s, cy, col);
                        if !it.shortcut.is_empty() {
                            self.text_at(&mut cv, it.shortcut, sc_x, cy, col)
                        }
                        if !it.sub.is_empty() {
                            let (ax, c) = (r[2] - 10.0 * s, col.map(|v| v as f32));
                            cv.cmds.push(Cmd::Tris {
                                pts: vec![
                                    (ax - 2.0 * s, cy - 4.0 * s),
                                    (ax + 2.0 * s, cy),
                                    (ax - 2.0 * s, cy + 4.0 * s),
                                ],
                                rgb: c,
                                alpha: 1.0,
                                additive: false,
                            });
                        }
                    }
                }
            }
        }
        cv
    }

    /// Text with its left edge at `x`, centred on `cy`.
    fn text_at(&mut self, cv: &mut Canvas, s: &str, x: f32, cy: f32, col: [u8; 3]) {
        let Some(img) = self.text_img(s) else { return };
        let (iw, ih) = (img.w as f32, img.h as f32);
        let pad = (self.px() / 6.0).floor();
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x - pad).round() + iw / 2.0,
            cy: (cy - ih / 2.0).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: col.map(|v| v as f32 / 255.0),
            alpha: 1.0,
            additive: false,
        });
    }
}

/// The strip a drawn bar takes at the top of the frame (each `Window` keeps one): the game gets the rest, moved down by it, and the
/// bar's canvas (`chrome`, frame-sized) goes over the composed frame.
#[derive(Default)]
pub struct Inset {
    pub px: usize,
    pub chrome: Option<Canvas>,
}

impl Inset {
    /// The game's size in a frame of `f`.
    pub fn game(&self, f: (usize, usize)) -> (usize, usize) {
        (f.0, f.1.saturating_sub(self.px))
    }

    /// The frame: the game's canvas moved down by the strip, the bar's canvas over it.
    pub fn compose(&mut self, mut cv: Canvas) -> Canvas {
        let chrome = self.chrome.take();
        if self.px == 0 {
            return cv;
        }
        crate::draw::shift_from(&mut cv, 0, (0.0, self.px as f32));
        cv.h += self.px;
        if let Some(mut c) = chrome {
            cv.upload.append(&mut c.upload);
            cv.cmds.append(&mut c.cmds)
        }
        cv
    }
}

/// A filled rectangle with a 1 px border.
fn box_(cv: &mut Canvas, r: [f32; 4], fill: [f32; 3], border: [f32; 3], s: f32) {
    let b = s.max(1.0).round();
    cv.rect(r[0], r[1], r[2], r[3], border, 1.0, false);
    cv.rect(r[0] + b, r[1] + b, r[2] - b, r[3] - b, fill, 1.0, false);
}

/// A line `t` px thick.
pub(crate) fn thick(cv: &mut Canvas, a: (f32, f32), b: (f32, f32), t: f32, rgb: [f32; 3]) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy).max(0.001);
    let (nx, ny) = (-dy / l * t / 2.0, dx / l * t / 2.0);
    let p = [
        (a.0 + nx, a.1 + ny),
        (b.0 + nx, b.1 + ny),
        (b.0 - nx, b.1 - ny),
        (a.0 - nx, a.1 - ny),
    ];
    cv.cmds.push(Cmd::Tris {
        pts: vec![p[0], p[1], p[2], p[0], p[2], p[3]],
        rgb,
        alpha: 1.0,
        additive: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Vec<Item> {
        vec![
            Item::new(0, "File", "").sub(vec![
                Item::new(1, "Save", "Ctrl+S").into(),
                Entry::Sep,
                Item::new(2, "Off", "").enabled(false).into(),
                Item::new(0, "More", "")
                    .sub(vec![Item::new(3, "Deep", "").into()])
                    .into(),
            ]),
            Item::new(0, "Edit", "").sub(vec![Item::new(4, "Undo", "Ctrl+Z").into()]),
        ]
    }

    #[test]
    fn opens_picks_and_closes() {
        let (m, mut b) = (
            menu(),
            MenuBar {
                font: None,
                aller: None,
                text: HashMap::new(),
                open: None,
                drops: vec![],
                hover_top: None,
                scale: 1.0,
            },
        );
        let at = |b: &MenuBar, d: usize, k: usize| {
            let r = b.drops[d].rows.iter().find(|r| r.0 == k).unwrap().1;
            ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
        };
        // (no font: every text is 0 wide, the tops 14 px)
        let o = b.update(
            &m,
            0.0,
            &In {
                mouse: (8.0, 10.0),
                press: true,
                ..Default::default()
            },
            1.0,
        );
        assert!(o.takes && b.active());
        // a disabled item doesn't pick, an enabled one does on release
        let p = at(&b, 0, 2);
        assert_eq!(
            b.update(
                &m,
                10.0,
                &In {
                    mouse: p,
                    release: true,
                    ..Default::default()
                },
                1.0
            )
            .pick,
            None
        );
        let p = at(&b, 0, 0);
        assert_eq!(
            b.update(
                &m,
                20.0,
                &In {
                    mouse: p,
                    release: true,
                    ..Default::default()
                },
                1.0
            )
            .pick,
            Some(1)
        );
        assert!(!b.active());
        // a sub-menu opens after the delay; keys reach into it
        b.update(
            &m,
            30.0,
            &In {
                mouse: (8.0, 10.0),
                press: true,
                ..Default::default()
            },
            1.0,
        );
        let p = at(&b, 0, 3);
        b.update(
            &m,
            40.0,
            &In {
                mouse: p,
                ..Default::default()
            },
            1.0,
        );
        assert_eq!(b.drops.len(), 1);
        b.update(
            &m,
            40.0 + SHOW_DELAY,
            &In {
                mouse: p,
                ..Default::default()
            },
            1.0,
        );
        assert_eq!(b.drops.len(), 2);
        assert_eq!(
            b.update(
                &m,
                500.0,
                &In {
                    mouse: p,
                    keys: vec!["Down", "Enter"],
                    ..Default::default()
                },
                1.0
            )
            .pick,
            Some(3)
        );
        assert!(!b.active());
        // Esc closes; a press outside closes too
        b.update(
            &m,
            600.0,
            &In {
                mouse: (8.0, 10.0),
                press: true,
                ..Default::default()
            },
            1.0,
        );
        b.update(
            &m,
            610.0,
            &In {
                mouse: (8.0, 10.0),
                keys: vec!["Escape"],
                ..Default::default()
            },
            1.0,
        );
        assert!(!b.active());
    }
}
