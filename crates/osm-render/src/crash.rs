//! stable's crash window ("oh no!"): a 364x561 fixed dialog with "osu! crashed" over the game's crash picture, which reveals the error
//! text when clicked (a borderless read-only multi-line edit control in its place, hidden again once the pointer leaves the window; a
//! click on it selects all of it unless something is selected), and "restart osu!" / "report an issue..." on a dark panel below.
//! Closing it ends the game. Sizes are WinForms client px (the form doesn't scale with DPI); font sizes in points are × 96/72.
//! Text is drawn like GDI: whole-px advances and line heights, ClearType (RGB stripes) on the known background colour.
use crate::draw::{Canvas, Cmd};
use crate::select::system_font;
use crate::window::{KeyCode, MouseButton, Window};
use osm_assets::{Image, Resources};
use std::collections::HashMap;
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc};

/// How the window was left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice { Restart, Close }

static CRASHED: AtomicBool = AtomicBool::new(false);
/// The game crashed: its window stops at its next update (stable shows the crash window on the game's own thread).
pub fn mark_crashed() { CRASHED.store(true, Relaxed) }
pub(crate) fn crashed() -> bool { CRASHED.load(Relaxed) }

const SIZE: (usize, usize) = (364, 561);
/// x, y, w, h. The picture box (the picture drawn at its top-left, unscaled), the text box over it, the title label docked at the top,
/// the panel docked at the bottom and its buttons.
const PICTURE: [i32; 4] = [-7, 87, 375, 374];
const DETAILS: [i32; 4] = [0, 87, 364, 374];
const LABEL: [i32; 4] = [0, 0, 364, 88];
const PANEL: [i32; 4] = [0, 461, 364, 100];
const BUTTONS: [[i32; 4]; 2] = [[7, 475, 350, 35], [7, 518, 350, 35]];
const BUTTON_TEXT: [&str; 2] = ["restart osu!", "report an issue..."];
/// Flat buttons on the (85,85,85) panel: idle, hovered, pressed. "restart osu!" sets its hover and press colours; "report an issue..."
/// gets WinForms' own for that back colour (hover: each channel × 1.2, pressed: the 3D highlight (170) × 0.9).
const BUTTON_RGB: [[[u8; 3]; 3]; 2] = [[[85; 3], [50, 127, 161], [61, 172, 220]], [[85; 3], [102; 3], [153; 3]]];
/// the focus rectangle of a button on a dark face (its 3D highlight × 0.9), 3 px inside it
const FOCUS_RGB: [u8; 3] = [153; 3];
const PANEL_RGB: [u8; 3] = [85; 3];
const WHITE: [u8; 3] = [255; 3];
const TITLE_RGB: [u8; 3] = [40, 106, 151];
/// the text box's grey text, and the selection (Windows' highlight colours)
const DETAILS_RGB: [u8; 3] = [128; 3];
const SELECTION_RGB: [u8; 3] = [0, 120, 215];
/// px: the title (Segoe UI Semilight 26.25 pt), the buttons (Segoe UI 11.25 pt), the text box (the form's message box font, Segoe UI 9 pt)
const TITLE_PX: f32 = 35.0;
const BUTTON_PX: f32 = 15.0;
const DETAILS_PX: f32 = 12.0;
/// Windows' defaults: lines per wheel notch, caret blink (ms), double-click time (ms) and distance (px)
const WHEEL_LINES: f32 = 3.0;
const BLINK_MS: f64 = 530.0;
const DOUBLE_CLICK_MS: f64 = 500.0;
const DOUBLE_CLICK_PX: f32 = 4.0;

fn inside(r: [i32; 4], p: (f32, f32)) -> bool { p.0 >= r[0] as f32 && p.0 < (r[0] + r[2]) as f32 && p.1 >= r[1] as f32 && p.1 < (r[1] + r[3]) as f32 }

/// A font file from the Windows font folder: the system's, else the one of the Wine prefix osu! is installed in.
fn windows_font(file: &str) -> Option<Vec<u8>> {
    let system = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"));
    let wine = osm_assets::local::find_install().ok().and_then(|i| i.ancestors().find(|a| a.file_name().is_some_and(|n| n == "drive_c")).map(|d| d.join("windows/Fonts")));
    [system, wine].into_iter().flatten().find_map(|dir| {
        let entries = std::fs::read_dir(&dir).ok()?;
        entries.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(file)).and_then(|e| std::fs::read(e.path()).ok())
    })
}

/// The Windows font `file`, else fontconfig's pick for `pattern` (closest installed), else the game's `fallback` face.
fn font(file: &str, pattern: &str, fallback: &str, res: &[&Resources]) -> Option<&'static fontdue::Font> {
    let leak = |b: Vec<u8>| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok().map(|f| &*Box::leak(Box::new(f)));
    windows_font(file).and_then(leak)
        .or_else(|| (!cfg!(windows)).then(|| system_font(pattern, 'o')).flatten())
        .or_else(|| res.iter().find_map(|r| r.bytes(fallback)).map(<[u8]>::to_vec).and_then(leak))
}

/// A GDI font at a size: whole-px ascent and height (tmAscent, tmHeight) and whole-px advances.
struct Face { font: &'static fontdue::Font, px: f32, ascent: i32, height: i32 }

impl Face {
    fn new(font: &'static fontdue::Font, px: f32) -> Self {
        let (a, d) = font.horizontal_line_metrics(px).map_or((px, 0.0), |m| (m.ascent, -m.descent));
        Self { font, px, ascent: a.round() as i32, height: (a.round() + d.round()) as i32 }
    }
    fn advance(&self, c: char) -> i32 { self.font.metrics(c, self.px).advance_width.round() as i32 }
    fn width(&self, s: &[char]) -> i32 { s.iter().map(|&c| self.advance(c)).sum() }
    /// GdiGetCharDimensions: the average width of the 52 letters.
    fn average_width(&self) -> i32 {
        let letters: Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        (self.width(&letters) / 26 + 1) / 2
    }

    /// `s` as GDI draws it with ClearType: opaque, height `height`, each pixel's colours `fg_bg(x)` (text, background) for its column.
    /// shortcut: blends in sRGB without ClearType's gamma / contrast tuning and draws unhinted outlines; measure against Windows if text weight differs
    fn render(&self, s: &[char], fg_bg: impl Fn(i32) -> ([u8; 3], [u8; 3])) -> Image {
        // room for glyphs overhanging their cell on either side
        let w = (self.width(s) + 2).max(1) as usize;
        let h = self.height.max(1) as usize;
        let sw = w * 3;
        let mut sub = vec![0u16; sw * h];
        let mut x = 0;
        for &c in s {
            let (m, cov) = self.font.rasterize_subpixel(c, self.px);
            let (gx, gy) = (x + m.xmin, self.ascent - m.ymin - m.height as i32);
            for yy in 0..m.height { for xx in 0..m.width { for k in 0..3 {
                let (px, py) = (gx + xx as i32, gy + yy as i32);
                if px < 0 || py < 0 || px as usize >= w || py as usize >= h { continue }
                let i = py as usize * sw + px as usize * 3 + k;
                sub[i] = (sub[i] + cov[(yy * m.width + xx) * 3 + k] as u16).min(255);
            } } }
            x += self.advance(c);
        }
        let mut rgba = vec![255u8; w * h * 4];
        for y in 0..h {
            let row = &sub[y * sw..][..sw];
            // ClearType's colour filter: each subpixel spread over its neighbours (1 2 3 2 1)/9
            let at = |i: isize| if i < 0 || i as usize >= sw { 0.0 } else { row[i as usize] as f32 };
            for px in 0..w {
                let (fg, bg) = fg_bg(px as i32);
                for k in 0..3 {
                    let i = (px * 3 + k) as isize;
                    let cov = (at(i - 2) + 2.0 * at(i - 1) + 3.0 * at(i) + 2.0 * at(i + 1) + at(i + 2)) / 9.0 / 255.0;
                    rgba[(y * w + px) * 4 + k] = (bg[k] as f32 + (fg[k] as f32 - bg[k] as f32) * cov.min(1.0)).round() as u8;
                }
            }
        }
        Image { w: w as u32, h: h as u32, rgba }
    }
}

fn sprite(cv: &mut Canvas, img: &Arc<Image>, x: i32, y: i32) {
    let (w, h) = (img.w as f32, img.h as f32);
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: x as f32 + w / 2.0, cy: y as f32 + h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
}

fn rect(cv: &mut Canvas, r: [i32; 4], rgb: [u8; 3]) {
    cv.rect(r[0] as f32, r[1] as f32, (r[0] + r[2]) as f32, (r[1] + r[3]) as f32, rgb.map(f32::from), 1.0, false)
}

/// A 1 px outline inside `r` (GDI's Rectangle with no fill).
fn outline(cv: &mut Canvas, r: [i32; 4], rgb: [u8; 3]) {
    let [x, y, w, h] = r;
    for e in [[x, y, w, 1], [x, y + h - 1, w, 1], [x, y, 1, h], [x + w - 1, y, 1, h]] { rect(cv, e, rgb) }
}

/// The edit control's lines for `text` in a `room` px wide format rect: char ranges, broken at line breaks, then before a word that
/// doesn't fit (its spaces stay on the line before), and inside a word wider than a line where it fills it.
fn wrap(face: &Face, text: &[char], room: i32) -> Vec<std::ops::Range<usize>> {
    let mut lines = vec![];
    let mut start = 0;
    let n = text.len();
    let mut i = 0;
    loop {
        // one paragraph: start .. its line break
        let end = (i..n).find(|&k| text[k] == '\n').unwrap_or(n);
        let para_end = if end > start && text[end - 1] == '\r' { end - 1 } else { end };
        let mut line = start;
        let mut k = start;
        while k < para_end {
            let word_end = (k..para_end).find(|&j| text[j] == ' ').unwrap_or(para_end);
            let spaces_end = (word_end..para_end).find(|&j| text[j] != ' ').unwrap_or(para_end);
            if k > line && face.width(&text[line..word_end]) > room { lines.push(line..k); line = k }
            // a word wider than the line on its own
            while face.width(&text[line..word_end]) > room {
                let mut cut = line + 1;
                while cut < word_end && face.width(&text[line..cut + 1]) <= room { cut += 1 }
                lines.push(line..cut);
                line = cut;
            }
            k = spaces_end;
        }
        lines.push(line..para_end);
        if end >= n { break }
        i = end + 1;
        start = i;
    }
    lines
}

/// Where the keyboard is: a button, or the text box.
#[derive(Clone, Copy, PartialEq)]
enum Focus { Button(usize), Details }

/// The read-only multi-line edit control: lines, scroll, caret and selection (char indices into the text).
struct Details { text: Vec<char>, lines: Vec<std::ops::Range<usize>>, face: Face, margin: i32, visible_lines: usize, top: usize,
    caret: usize, anchor: usize, goal_x: Option<i32>, blink_from: f64, images: HashMap<(usize, usize, usize), Arc<Image>> }

impl Details {
    fn new(text: &str, face: Face) -> Self {
        let text: Vec<char> = text.chars().collect();
        // EC_USEFONTINFO margins for a TrueType font: half the average character width on each side
        let margin = face.average_width() / 2;
        let lines = wrap(&face, &text, DETAILS[2] - 2 * margin);
        let visible_lines = (DETAILS[3] / face.height).max(1) as usize;
        Self { text, lines, face, margin, visible_lines, top: 0, caret: 0, anchor: 0, goal_x: None, blink_from: 0.0, images: HashMap::new() }
    }
    fn selection(&self) -> std::ops::Range<usize> { self.caret.min(self.anchor)..self.caret.max(self.anchor) }
    fn line_of(&self, at: usize) -> usize { self.lines.iter().rposition(|l| l.start <= at).unwrap_or(0) }
    fn x_of(&self, at: usize) -> i32 { let l = &self.lines[self.line_of(at)]; self.face.width(&self.text[l.start..at.min(l.end)]) }
    /// The char boundary nearest to `x` on line `line`.
    fn at_x(&self, line: usize, x: i32) -> usize {
        let l = self.lines[line].clone();
        let mut acc = 0;
        for i in l.clone() {
            let a = self.face.advance(self.text[i]);
            if x < acc + a / 2 { return i }
            acc += a;
        }
        l.end
    }
    /// The char under window point `p`.
    fn hit(&self, p: (f32, f32)) -> usize {
        let row = ((p.1 - DETAILS[1] as f32) / self.face.height as f32).floor() as isize;
        let line = (self.top as isize + row).clamp(0, self.lines.len() as isize - 1) as usize;
        self.at_x(line, (p.0 - (DETAILS[0] + self.margin) as f32).round() as i32)
    }
    fn max_top(&self) -> usize { self.lines.len().saturating_sub(self.visible_lines) }
    fn scroll_to_caret(&mut self) {
        let l = self.line_of(self.caret);
        if l < self.top { self.top = l } else if l >= self.top + self.visible_lines { self.top = l + 1 - self.visible_lines }
    }
    fn move_to(&mut self, at: usize, extend: bool, now: f64) {
        self.caret = at.min(self.text.len());
        if !extend { self.anchor = self.caret }
        self.blink_from = now;
        self.scroll_to_caret();
    }
    fn word_at(&self, at: usize) -> std::ops::Range<usize> {
        let space = |i: usize| self.text[i].is_whitespace();
        if at >= self.text.len() || space(at) { return at..at }
        let mut a = at;
        while a > 0 && !space(a - 1) { a -= 1 }
        let mut b = at;
        while b < self.text.len() && !space(b) { b += 1 }
        a..b
    }
    fn word_left(&self, mut at: usize) -> usize {
        while at > 0 && self.text[at - 1].is_whitespace() { at -= 1 }
        while at > 0 && !self.text[at - 1].is_whitespace() { at -= 1 }
        at
    }
    fn word_right(&self, mut at: usize) -> usize {
        let n = self.text.len();
        while at < n && !self.text[at].is_whitespace() { at += 1 }
        while at < n && self.text[at].is_whitespace() { at += 1 }
        at
    }

    /// The keys a focused edit control takes (`count`: presses and repeats of a key this update).
    fn keys(&mut self, count: impl Fn(KeyCode) -> usize, ctrl: bool, shift: bool, now: f64) {
        use KeyCode::*;
        let n = self.text.len();
        for _ in 0..count(ArrowLeft) { let to = if ctrl { self.word_left(self.caret) } else if !shift && self.caret != self.anchor { self.selection().start } else { self.caret.saturating_sub(1) }; self.goal_x = None; self.move_to(to, shift, now) }
        for _ in 0..count(ArrowRight) { let to = if ctrl { self.word_right(self.caret) } else if !shift && self.caret != self.anchor { self.selection().end } else { (self.caret + 1).min(n) }; self.goal_x = None; self.move_to(to, shift, now) }
        for (key, step) in [(ArrowUp, -1isize), (ArrowDown, 1), (PageUp, -(self.visible_lines as isize)), (PageDown, self.visible_lines as isize)] {
            for _ in 0..count(key) {
                let x = *self.goal_x.get_or_insert(self.x_of(self.caret));
                let line = (self.line_of(self.caret) as isize + step).clamp(0, self.lines.len() as isize - 1) as usize;
                if matches!(key, PageUp | PageDown) { self.top = (self.top as isize + step).clamp(0, self.max_top() as isize) as usize }
                let to = self.at_x(line, x);
                self.move_to(to, shift, now);
            }
        }
        for _ in 0..count(Home) { let to = if ctrl { 0 } else { self.lines[self.line_of(self.caret)].start }; self.goal_x = None; self.move_to(to, shift, now) }
        for _ in 0..count(End) { let to = if ctrl { n } else { self.lines[self.line_of(self.caret)].end }; self.goal_x = None; self.move_to(to, shift, now) }
        if ctrl && count(KeyA) > 0 { (self.anchor, self.caret) = (0, n) }
        if ctrl && (count(KeyC) > 0 || count(Insert) > 0) && self.caret != self.anchor {
            crate::text_edit::copy_text(self.text[self.selection()].iter().collect());
        }
    }

    fn draw(&mut self, cv: &mut Canvas, focused: bool, now: f64) {
        let [x, y, w, h] = DETAILS;
        rect(cv, DETAILS, WHITE);
        // whole lines only (the format rect is a whole number of lines tall)
        cv.cmds.push(Cmd::Clip(Some([x as f32, y as f32, (x + w) as f32, (y + h.min(self.visible_lines as i32 * self.face.height)) as f32])));
        // the selection shows only while the box has focus
        let sel = if focused { self.selection() } else { 0..0 };
        for (row, li) in (self.top..self.lines.len()).take(self.visible_lines).enumerate() {
            let l = self.lines[li].clone();
            let (s0, s1) = (sel.start.clamp(l.start, l.end) - l.start, sel.end.clamp(l.start, l.end) - l.start);
            let face = &self.face;
            let chars = &self.text[l.clone()];
            let img = self.images.entry((li, s0, s1)).or_insert_with(|| {
                let (x0, x1) = (face.width(&chars[..s0]), face.width(&chars[..s1]));
                Arc::new(face.render(chars, |px| if px >= x0 && px < x1 { (WHITE, SELECTION_RGB) } else { (DETAILS_RGB, WHITE) }))
            }).clone();
            sprite(cv, &img, x + self.margin, y + row as i32 * self.face.height);
        }
        // the caret: 1 px, inverting (black on the white box), blinking
        let cl = self.line_of(self.caret);
        if focused && ((now - self.blink_from) / BLINK_MS) as i64 % 2 == 0 && cl >= self.top && cl < self.top + self.visible_lines {
            let cx = x + self.margin + self.x_of(self.caret);
            // over the selection's first character (the caret at its start) it inverts the highlight
            let in_sel = self.caret == self.selection().start && self.caret < self.selection().end;
            rect(cv, [cx, y + (cl - self.top) as i32 * self.face.height, 1, self.face.height], if in_sel { [255 - SELECTION_RGB[0], 255 - SELECTION_RGB[1], 255 - SELECTION_RGB[2]] } else { [0; 3] });
        }
        cv.cmds.push(Cmd::Clip(None));
    }
}

/// Shows the window until it is closed or "restart osu!" is clicked; "report an issue..." calls `report`. `error`: the text behind the
/// picture; `picture`: the game's crash picture.
pub fn show(error: &str, picture: Option<Image>, res: &[&Resources], mut report: impl FnMut()) -> Result<Choice, String> {
    let mut win = Window::dialog("oh no!", SIZE.0, SIZE.1, res)?;
    let title = Face::new(font("segoeuisl.ttf", "Segoe UI:semilight", "Aller_Lt", res).ok_or("no font")?, TITLE_PX);
    let ui = font("segoeui.ttf", "Segoe UI", "Aller", res).ok_or("no font")?;
    let button_face = Face::new(ui, BUTTON_PX);
    let mut details = Details::new(error, Face::new(ui, DETAILS_PX));
    let title_chars: Vec<char> = "osu! crashed".chars().collect();
    let title_img = Arc::new(title.render(&title_chars, |_| (TITLE_RGB, WHITE)));
    let button_imgs: Vec<Vec<Arc<Image>>> = (0..2).map(|b| {
        let chars: Vec<char> = BUTTON_TEXT[b].chars().collect();
        BUTTON_RGB[b].iter().map(|&bg| Arc::new(button_face.render(&chars, |_| (WHITE, bg)))).collect()
    }).collect();
    let picture = picture.map(Arc::new);
    let t0 = std::time::Instant::now();
    let (mut shown, mut focus, mut cues) = (false, Focus::Button(0), false);
    // the control the left button went down on (0 text box, 1 picture, 2.. buttons), the last click (time, place), a double click
    // in progress, Space held on a button
    let (mut pressed_on, mut last_click, mut double, mut space_on): (Option<usize>, (f64, (f32, f32)), bool, Option<usize>) = (None, (f64::MIN, (0.0, 0.0)), false, None);
    let mut was_down = false;
    loop {
        win.update();
        if !win.is_open() { return Ok(Choice::Close) }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let mouse = win.get_mouse_pos();
        let down = win.get_mouse_down(MouseButton::Left);
        let over = if !win.mouse_inside() { None } else if shown && inside(DETAILS, mouse) { Some(0) } else if let Some(b) = BUTTONS.iter().position(|&r| inside(r, mouse)) { Some(2 + b) }
            else if inside(PICTURE, mouse) && mouse.1 >= LABEL[3] as f32 { Some(1) } else { None };
        // the text box hides once the pointer is outside the window; a hidden control's focus moves on to the next one
        if shown && !win.mouse_inside() && !down { shown = false; if focus == Focus::Details { focus = Focus::Button(0) } }
        let (ctrl, shift) = (win.is_key_down(KeyCode::ControlLeft) || win.is_key_down(KeyCode::ControlRight), win.is_key_down(KeyCode::ShiftLeft) || win.is_key_down(KeyCode::ShiftRight));
        if win.is_mouse_pressed(MouseButton::Left) {
            pressed_on = over;
            match over {
                Some(0) => {
                    focus = Focus::Details;
                    let at = details.hit(mouse);
                    double = now - last_click.0 < DOUBLE_CLICK_MS && (mouse.0 - last_click.1.0).abs() <= DOUBLE_CLICK_PX && (mouse.1 - last_click.1.1).abs() <= DOUBLE_CLICK_PX;
                    if double { let w = details.word_at(at); (details.anchor, details.caret) = (w.start, w.end); details.blink_from = now }
                    else { details.goal_x = None; details.move_to(at, shift, now) }
                    last_click = if double { (f64::MIN, mouse) } else { (now, mouse) };
                }
                Some(b @ 2..) => focus = Focus::Button(b - 2),
                _ => {}
            }
        }
        // dragging selects (the box scrolls while the pointer is above or below it)
        if down && pressed_on == Some(0) && !double {
            let at = details.hit(mouse);
            details.goal_x = None;
            details.move_to(at, true, now);
        }
        if was_down && !down {
            match pressed_on.filter(|&c| Some(c) == over || c == 0) {
                // the text box's click: everything selected unless something is (a double click is no click)
                Some(0) if !double && details.caret == details.anchor => { (details.anchor, details.caret) = (0, details.text.len()) }
                Some(1) => { shown = !shown; if !shown && focus == Focus::Details { focus = Focus::Button(0) } }
                Some(2) => return Ok(Choice::Restart),
                Some(3) => report(),
                _ => {}
            }
            (pressed_on, double) = (None, false);
        }
        was_down = down;

        // keyboard: Tab / Shift+Tab through the tab order (the panel's buttons, then the text box), arrows between the buttons,
        // Enter / Space click the focused button; any of them shows the focus cues
        let count = |k: KeyCode| win.is_key_pressed(k) as usize + win.key_repeats(k);
        let order: Vec<Focus> = [Focus::Button(0), Focus::Button(1)].into_iter().chain(shown.then_some(Focus::Details)).collect();
        for _ in 0..count(KeyCode::Tab) {
            let i = order.iter().position(|&f| f == focus).unwrap_or(0);
            focus = order[if shift { (i + order.len() - 1) % order.len() } else { (i + 1) % order.len() }];
            cues = true;
        }
        match focus {
            Focus::Details => details.keys(count, ctrl, shift, now),
            Focus::Button(b) => {
                let arrows = [KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight].iter().map(|&k| count(k)).sum::<usize>();
                if arrows > 0 { focus = Focus::Button((b + arrows) % 2); cues = true }
                if win.is_key_pressed(KeyCode::Enter) || win.is_key_pressed(KeyCode::NumpadEnter) {
                    if b == 0 { return Ok(Choice::Restart) } else { report() }
                }
                if win.is_key_pressed(KeyCode::Space) { space_on = Some(b) }
            }
        }
        if let Some(b) = space_on.filter(|_| !win.is_key_down(KeyCode::Space)) {
            space_on = None;
            if focus == Focus::Button(b) { if b == 0 { return Ok(Choice::Restart) } else { report() } }
        }
        if shown && over == Some(0) {
            let notches = win.wheel();
            details.top = (details.top as f32 - notches * WHEEL_LINES).clamp(0.0, details.max_top() as f32) as usize;
        }

        let mut cv = Canvas::new(SIZE.0, SIZE.1, 0xffffff);
        if let Some(p) = &picture {
            // under the title label, which paints the form's white over its first row
            cv.cmds.push(Cmd::Clip(Some([0.0, LABEL[3] as f32, SIZE.0 as f32, PANEL[1] as f32])));
            sprite(&mut cv, p, PICTURE[0], PICTURE[1]);
            cv.cmds.push(Cmd::Clip(None));
        }
        // TextRenderer, centred both ways in the label
        sprite(&mut cv, &title_img, LABEL[0] + (LABEL[2] - title.width(&title_chars)) / 2, LABEL[1] + (LABEL[3] - title.height) / 2);
        rect(&mut cv, PANEL, PANEL_RGB);
        for (b, r) in BUTTONS.into_iter().enumerate() {
            let id = 2 + b;
            let pressed = (down && pressed_on == Some(id) && over == Some(id)) || space_on == Some(b);
            let state = if pressed { 2 } else if over == Some(id) && (pressed_on.is_none() || pressed_on == Some(id)) { 1 } else { 0 };
            rect(&mut cv, r, BUTTON_RGB[b][state]);
            // the flat button's text box: 2 px border and padding, 2 px more inset, the measured text (GDI's em/6 padding each side)
            // centred in it, a pressed button's 1 px down and right
            let chars: Vec<char> = BUTTON_TEXT[b].chars().collect();
            let pad = (button_face.height as f32 / 6.0).ceil() as i32;
            let (tw, th) = (button_face.width(&chars) + 2 * pad, button_face.height);
            let (bx, by, bw, bh) = (r[0] + 4, r[1] + 4, r[2] - 8, r[3] - 8);
            let off = pressed as i32;
            sprite(&mut cv, &button_imgs[b][state], bx + (bw - tw) / 2 + pad + off, by + (bh - th) / 2 + off);
            if cues && focus == Focus::Button(b) { outline(&mut cv, [r[0] + 3, r[1] + 3, r[2] - 6, r[3] - 6], FOCUS_RGB) }
        }
        if shown { details.draw(&mut cv, focus == Focus::Details, now) }
        win.present(&cv);
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face() -> Option<Face> {
        let res = osm_assets::builtin();
        let f = res.iter().find_map(|r| r.bytes("Aller")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())?;
        Some(Face::new(Box::leak(Box::new(f)), 12.0))
    }

    #[test]
    fn lines_wrap_like_the_edit_control() {
        let Some(f) = face() else { return };
        let t = |s: &str| s.chars().collect::<Vec<char>>();
        let room = f.width(&t("abcdefghij"));
        let text = t("ab cd\r\nabcdefghijabcdefghijk");
        let lines: Vec<String> = wrap(&f, &text, room).into_iter().map(|r| text[r].iter().collect()).collect();
        assert_eq!(lines, ["ab cd", "abcdefghij", "abcdefghij", "k"]);
        // a word that doesn't fit goes to the next line, the space stays behind
        let text = t("aaaa bbbb cccc");
        let lines: Vec<String> = wrap(&f, &text, f.width(&t("aaaa bbbb"))).into_iter().map(|r| text[r].iter().collect()).collect();
        assert_eq!(lines, ["aaaa bbbb ", "cccc"]);
    }

    #[test]
    fn caret_moves_and_selects() {
        let Some(f) = face() else { return };
        let mut d = Details::new("one two\nthree", f);
        let keys = |k: KeyCode| move |q: KeyCode| (q == k) as usize;
        d.keys(keys(KeyCode::End), false, true, 0.0);
        assert_eq!(d.selection(), 0..7);
        d.keys(keys(KeyCode::ArrowDown), false, false, 0.0);
        assert_eq!(d.line_of(d.caret), 1);
        d.keys(keys(KeyCode::ArrowLeft), true, true, 0.0);
        assert_eq!(d.caret, 8);
        d.keys(keys(KeyCode::KeyA), true, false, 0.0);
        assert_eq!(d.selection(), 0..13);
        assert_eq!(d.word_at(5), 4..7);
    }
}
