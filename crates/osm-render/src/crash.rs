//! stable's crash window ("oh no!"): a 364x561 fixed dialog with "osmium! crashed" over the game's crash picture, which reveals the error
//! text when clicked (a borderless read-only multi-line edit control in its place, hidden again once the pointer leaves the window; a
//! click on it selects all of it unless something is selected), and "restart osmium!" / "report an issue..." on a dark panel below.
//! Closing it ends the game. Sizes are WinForms client px (the form doesn't scale with DPI); font sizes in points are × 96/72.
//! Text is drawn like GDI's ClearType (see `Face`) on the known background colour.
use crate::draw::{Canvas, Cmd};
use crate::window::{KeyCode, MouseButton, Window};
use osm_assets::{Image, Resources};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering::Relaxed},
    Arc,
};

/// How the window was left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Restart,
    Close,
}

static CRASHED: AtomicBool = AtomicBool::new(false);
/// The game crashed: its window stops at its next update (stable shows the crash window on the game's own thread) and everything it
/// was playing goes quiet.
pub fn mark_crashed() {
    CRASHED.store(true, Relaxed);
    osm_audio::silence_all();
    crate::extras::brightness::restore()
}
pub(crate) fn crashed() -> bool {
    CRASHED.load(Relaxed)
}

/// The browser and the Wii U have no second window or process for the crash window: the game's own thread shows it on the page, from the panic hook
/// when that thread crashed, else from its next window update. `set_screen` keeps what shows it (it does not return).
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
static SCREEN: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>> = std::sync::Mutex::new(None);
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
pub fn set_screen(f: Box<dyn FnOnce() + Send>) {
    *SCREEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(f)
}
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
pub fn run_screen() {
    let f = SCREEN.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(f) = f {
        f()
    }
}

/// osmium's download window: another WinForms window, drawn with this one's text and shapes.
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
#[path = "extras/updater.rs"]
pub mod updater;

const SIZE: (usize, usize) = (364, 561);
/// x, y, w, h. The picture box (the picture drawn at its top-left, unscaled), the text box over it, the title label docked at the top,
/// the panel docked at the bottom and its buttons.
const PICTURE: [i32; 4] = [-7, 87, 375, 374];
const DETAILS: [i32; 4] = [0, 87, 364, 374];
const LABEL: [i32; 4] = [0, 0, 364, 88];
const PANEL: [i32; 4] = [0, 461, 364, 100];
const BUTTONS: [[i32; 4]; 2] = [[7, 475, 350, 35], [7, 518, 350, 35]];
const BUTTON_TEXT: [&str; 2] = ["restart osmium!", "report an issue..."];
/// A button's text; stable says "restart osu!".
fn button_text(b: usize) -> &'static str {
    if b == 0 && !crate::extras::enabled() {
        "restart osu!"
    } else {
        BUTTON_TEXT[b]
    }
}
/// Flat buttons on the (85,85,85) panel: idle, hovered, pressed. "restart osmium!" sets its hover and press colours; "report an issue..."
/// gets WinForms' own for that back colour (hover: each channel × 1.2, pressed: the 3D highlight (170) × 0.9).
const BUTTON_RGB: [[[u8; 3]; 3]; 2] = [
    [[85; 3], [50, 127, 161], [61, 172, 220]],
    [[85; 3], [102; 3], [153; 3]],
];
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

fn inside(r: [i32; 4], p: (f32, f32)) -> bool {
    p.0 >= r[0] as f32
        && p.0 < (r[0] + r[2]) as f32
        && p.1 >= r[1] as f32
        && p.1 < (r[1] + r[3]) as f32
}

/// A font file from the Windows font folder: the system's, else the one of the Wine prefix osu! is installed in.
fn windows_font(file: &str) -> Option<Vec<u8>> {
    let system = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts"));
    let wine = osm_assets::local::find_install().ok().and_then(|i| {
        i.ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "drive_c"))
            .map(|d| d.join("windows/Fonts"))
    });
    [system, wine].into_iter().flatten().find_map(|dir| {
        let entries = std::fs::read_dir(&dir).ok()?;
        entries
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(file))
            .and_then(|e| std::fs::read(e.path()).ok())
    })
}

/// The Windows font `file`, else fontconfig's pick for `pattern` (the closest installed font that skrifa can read), else the game's
/// `fallback` face: the file's bytes and its index in a collection.
fn font(
    file: &str,
    pattern: &str,
    fallback: &str,
    res: &[&Resources],
) -> Option<(&'static [u8], u32)> {
    let leak = |b: Vec<u8>| &*Box::leak(b.into_boxed_slice());
    let ok =
        |(b, i): (&'static [u8], u32)| skrifa::FontRef::from_index(b, i).is_ok().then_some((b, i));
    #[cfg(target_os = "android")]
    if let Ok(b) = std::fs::read("/system/fonts/Roboto-Regular.ttf") {
        return ok((leak(b), 0));
    }
    windows_font(file)
        .map(|b| (leak(b), 0))
        .and_then(ok)
        .or_else(|| {
            if cfg!(windows) {
                return None;
            }
            let out = std::process::Command::new("fc-match")
                .args(["-s", "-f", "%{file}|%{index}\n", pattern])
                .output()
                .ok()?;
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .take(10)
                .find_map(|l| {
                    let (path, i) = l.split_once('|')?;
                    // fontconfig puts a variable font's named instance in the high 16 bits
                    ok((
                        leak(std::fs::read(path).ok()?),
                        i.parse::<u32>().ok()? & 0xffff,
                    ))
                })
        })
        .or_else(|| {
            res.iter()
                .find_map(|r| r.bytes(fallback))
                .map(|b| (leak(b.to_vec()), 0))
                .and_then(ok)
        })
}

/// FontSmoothingGamma's default (1400): ClearType blends in a space where a value v is (v / 255)^1.4.
const CLEARTYPE_GAMMA: f64 = 1.4;
/// ClearType's horizontal oversampling: 6 samples per pixel, one per pixel vertically (at the row's centre)
const OVERSAMPLE: i32 = 6;

/// A glyph: its hinted outline as line segments in px (y down from the baseline, x from the pen) and its GDI advance.
struct Glyph {
    edges: Vec<[f32; 4]>,
    advance: i32,
}

/// Flattens a hinted outline into line segments.
#[derive(Default)]
struct Flatten {
    edges: Vec<[f32; 4]>,
    at: (f32, f32),
    start: (f32, f32),
}

impl Flatten {
    fn to(&mut self, x: f32, y: f32) {
        let y = -y;
        self.edges.push([self.at.0, self.at.1, x, y]);
        self.at = (x, y)
    }
}

impl skrifa::outline::OutlinePen for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = (x, -y);
        self.start = self.at
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to(x, y)
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (x0, y0, cy, ey) = (self.at.0, -self.at.1, cy, y);
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            self.to(
                u * u * x0 + 2.0 * u * t * cx + t * t * x,
                u * u * y0 + 2.0 * u * t * cy + t * t * ey,
            );
        }
    }
    fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
        let (x0, y0) = (self.at.0, -self.at.1);
        for i in 1..=24 {
            let t = i as f32 / 24.0;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to(
                a * x0 + b * c0x + c * c1x + d * x,
                a * y0 + b * c0y + c * c1y + d * y,
            );
        }
    }
    fn close(&mut self) {
        if self.at != self.start {
            let (x, y) = self.start;
            self.to(x, -y)
        }
    }
}

/// A GDI font at a pixel size, drawn the way GDI draws ClearType text: the TrueType instructions run for ClearType (the closest open
/// equivalent: FreeType's LCD hinting), glyphs placed on whole pixels at their black-and-white hinted advances ("compatible widths"),
/// the outline sampled 6 times per pixel across and once down, each colour channel the share of the 6 samples one pixel wide centred on
/// its stripe, then blended with FontSmoothingGamma's tables. Ascent and height are GDI's tmAscent / tmHeight (the OS/2 Windows metrics).
struct Face {
    font: skrifa::FontRef<'static>,
    px: f32,
    ascent: i32,
    height: i32,
    cleartype: skrifa::outline::HintingInstance,
    mono: skrifa::outline::HintingInstance,
    glyphs: std::cell::RefCell<HashMap<char, Arc<Glyph>>>,
}

impl Face {
    fn new((data, index): (&'static [u8], u32), px: f32) -> Option<Self> {
        use skrifa::{
            instance::{LocationRef, Size},
            outline::{Engine, HintingInstance, HintingOptions, SmoothMode, Target},
            raw::TableProvider,
            MetadataProvider,
        };
        let font = skrifa::FontRef::from_index(data, index).ok()?;
        let outlines = font.outline_glyphs();
        let hint = |target| {
            HintingInstance::new(
                &outlines,
                Size::new(px),
                LocationRef::default(),
                HintingOptions {
                    engine: Engine::Interpreter,
                    target,
                },
            )
            .ok()
        };
        // standard (not symmetric) ClearType: no vertical smoothing
        let cleartype = hint(Target::Smooth {
            mode: SmoothMode::Lcd,
            symmetric_rendering: false,
            preserve_linear_metrics: false,
        })?;
        let mono = hint(Target::Mono)?;
        let upem = font.head().ok()?.units_per_em() as f32;
        let (asc, desc) = font
            .os2()
            .ok()
            .map(|o| (o.us_win_ascent() as f32, o.us_win_descent() as f32))
            .or_else(|| {
                font.hhea()
                    .ok()
                    .map(|h| (h.ascender().to_i16() as f32, -h.descender().to_i16() as f32))
            })?;
        let (ascent, descent) = (
            (asc * px / upem).round() as i32,
            (desc * px / upem).round() as i32,
        );
        Some(Self {
            font,
            px,
            ascent,
            height: ascent + descent,
            cleartype,
            mono,
            glyphs: Default::default(),
        })
    }

    fn glyph(&self, c: char) -> Arc<Glyph> {
        if let Some(g) = self.glyphs.borrow().get(&c) {
            return g.clone();
        }
        use skrifa::{
            instance::{LocationRef, Size},
            outline::DrawSettings,
            MetadataProvider,
        };
        let gid = self.font.charmap().map(c).unwrap_or_default();
        let outlines = self.font.outline_glyphs();
        let mut pen = Flatten::default();
        let mut advance = None;
        if let Some(o) = outlines.get(gid) {
            let _ = o.draw(DrawSettings::hinted(&self.cleartype, false), &mut pen);
            advance = o
                .draw(
                    DrawSettings::hinted(&self.mono, false),
                    &mut Flatten::default(),
                )
                .ok()
                .and_then(|m| m.advance_width);
        }
        let advance = advance
            .unwrap_or_else(|| {
                self.font
                    .glyph_metrics(Size::new(self.px), LocationRef::default())
                    .advance_width(gid)
                    .unwrap_or(0.0)
            })
            .round() as i32;
        let g = Arc::new(Glyph {
            edges: pen.edges,
            advance,
        });
        self.glyphs.borrow_mut().insert(c, g.clone());
        g
    }
    fn advance(&self, c: char) -> i32 {
        self.glyph(c).advance
    }
    fn width(&self, s: &[char]) -> i32 {
        s.iter().map(|&c| self.advance(c)).sum()
    }
    /// GdiGetCharDimensions: the average width of the 52 letters.
    fn average_width(&self) -> i32 {
        let letters: Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        (self.width(&letters) / 26 + 1) / 2
    }

    /// `s` as GDI draws it with ClearType: opaque, `height` tall, each pixel's colours `fg_bg(x)` (text, background) for its column.
    fn render(&self, s: &[char], fg_bg: impl Fn(i32) -> ([u8; 3], [u8; 3])) -> Image {
        // a pixel of room each side for glyphs overhanging their cells
        let w = (self.width(s) + 2).max(1) as usize;
        let h = self.height.max(1) as usize;
        let n = w * OVERSAMPLE as usize;
        let mut on = vec![false; n * h];
        let mut pen = 1;
        for &c in s {
            let g = self.glyph(c);
            for y in 0..h {
                // nonzero winding along the row's centre line, sampled at each sixth of a pixel's centre
                let sy = y as f32 + 0.5 - self.ascent as f32;
                let mut crossings: Vec<(f32, i32)> = g
                    .edges
                    .iter()
                    .filter_map(|&[x0, y0, x1, y1]| {
                        if (y0 <= sy) == (y1 <= sy) {
                            return None;
                        }
                        Some((
                            x0 + (sy - y0) / (y1 - y0) * (x1 - x0),
                            if y1 > y0 { 1 } else { -1 },
                        ))
                    })
                    .collect();
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut winding = 0;
                for pair in crossings.windows(2) {
                    winding += pair[0].1;
                    if winding == 0 {
                        continue;
                    }
                    let to_sample =
                        |x: f32| ((x + pen as f32) * OVERSAMPLE as f32 - 0.5).ceil() as i64;
                    for k in to_sample(pair[0].0).max(0)..to_sample(pair[1].0).min(n as i64) {
                        on[y * n + k as usize] = true
                    }
                }
            }
            pen += g.advance;
        }
        let table = |e: f64| -> [u8; 256] {
            std::array::from_fn(|v| ((v as f64 / 255.0).powf(e) * 255.0).round() as u8)
        };
        let (gamma, inverse) = (table(CLEARTYPE_GAMMA), table(1.0 / CLEARTYPE_GAMMA));
        let mut rgba = vec![255u8; w * h * 4];
        for y in 0..h {
            let row = &on[y * n..][..n];
            for px in 0..w {
                let (fg, bg) = fg_bg(px as i32 - 1);
                for k in 0..3 {
                    // the stripe's centre is 1 + 2k samples into the pixel; its box spans 3 samples either side
                    let centre = px as i64 * OVERSAMPLE as i64 + 1 + 2 * k as i64;
                    let count = (centre - 3..centre + 3)
                        .filter(|&i| i >= 0 && (i as usize) < n && row[i as usize])
                        .count();
                    let a = (count as f64 * 255.0 / OVERSAMPLE as f64).round() as i32;
                    let (d, t) = (bg[k], fg[k]);
                    rgba[(y * w + px) * 4 + k] = match a {
                        0 => d,
                        255 => t,
                        _ => {
                            let tmp = gamma[d as usize] as f64;
                            inverse[(tmp + (gamma[t as usize] as f64 - tmp) * a as f64 / 255.0)
                                .round() as usize]
                        }
                    };
                }
            }
        }
        Image {
            w: w as u32,
            h: h as u32,
            rgba,
        }
    }
}

/// A line of text from `Face::render` with its pen starting at `x` (the image has a pixel of room on the left).
fn text(cv: &mut Canvas, img: &Arc<Image>, x: i32, y: i32) {
    sprite(cv, img, x - 1, y)
}

fn sprite(cv: &mut Canvas, img: &Arc<Image>, x: i32, y: i32) {
    let (w, h) = (img.w as f32, img.h as f32);
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx: x as f32 + w / 2.0,
        cy: y as f32 + h / 2.0,
        w,
        h,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha: 1.0,
        additive: false,
    });
}

fn rect(cv: &mut Canvas, r: [i32; 4], rgb: [u8; 3]) {
    cv.rect(
        r[0] as f32,
        r[1] as f32,
        (r[0] + r[2]) as f32,
        (r[1] + r[3]) as f32,
        rgb.map(f32::from),
        1.0,
        false,
    )
}

/// A 1 px outline inside `r` (GDI's Rectangle with no fill).
fn outline(cv: &mut Canvas, r: [i32; 4], rgb: [u8; 3]) {
    let [x, y, w, h] = r;
    for e in [
        [x, y, w, 1],
        [x, y + h - 1, w, 1],
        [x, y, 1, h],
        [x + w - 1, y, 1, h],
    ] {
        rect(cv, e, rgb)
    }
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
        let para_end = if end > start && text[end - 1] == '\r' {
            end - 1
        } else {
            end
        };
        let mut line = start;
        let mut k = start;
        while k < para_end {
            let word_end = (k..para_end).find(|&j| text[j] == ' ').unwrap_or(para_end);
            let spaces_end = (word_end..para_end)
                .find(|&j| text[j] != ' ')
                .unwrap_or(para_end);
            if k > line && face.width(&text[line..word_end]) > room {
                lines.push(line..k);
                line = k
            }
            // a word wider than the line on its own
            while face.width(&text[line..word_end]) > room {
                let mut cut = line + 1;
                while cut < word_end && face.width(&text[line..cut + 1]) <= room {
                    cut += 1
                }
                lines.push(line..cut);
                line = cut;
            }
            k = spaces_end;
        }
        lines.push(line..para_end);
        if end >= n {
            break;
        }
        i = end + 1;
        start = i;
    }
    lines
}

/// Where the keyboard is: a button, or the text box.
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Button(usize),
    Details,
}

/// The read-only multi-line edit control: lines, scroll, caret and selection (char indices into the text).
struct Details {
    text: Vec<char>,
    lines: Vec<std::ops::Range<usize>>,
    face: Face,
    margin: i32,
    visible_lines: usize,
    top: usize,
    caret: usize,
    anchor: usize,
    goal_x: Option<i32>,
    blink_from: f64,
    images: HashMap<(usize, usize, usize), Arc<Image>>,
}

impl Details {
    fn new(text: &str, face: Face) -> Self {
        let text: Vec<char> = text.chars().collect();
        // EC_USEFONTINFO margins for a TrueType font: half the average character width on each side
        let margin = face.average_width() / 2;
        let lines = wrap(&face, &text, DETAILS[2] - 2 * margin);
        let visible_lines = (DETAILS[3] / face.height).max(1) as usize;
        Self {
            text,
            lines,
            face,
            margin,
            visible_lines,
            top: 0,
            caret: 0,
            anchor: 0,
            goal_x: None,
            blink_from: 0.0,
            images: HashMap::new(),
        }
    }
    fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    fn line_of(&self, at: usize) -> usize {
        self.lines.iter().rposition(|l| l.start <= at).unwrap_or(0)
    }
    fn x_of(&self, at: usize) -> i32 {
        let l = &self.lines[self.line_of(at)];
        self.face.width(&self.text[l.start..at.min(l.end)])
    }
    /// The char boundary nearest to `x` on line `line`.
    fn at_x(&self, line: usize, x: i32) -> usize {
        let l = self.lines[line].clone();
        let mut acc = 0;
        for i in l.clone() {
            let a = self.face.advance(self.text[i]);
            if x < acc + a / 2 {
                return i;
            }
            acc += a;
        }
        l.end
    }
    /// The char under window point `p`.
    fn hit(&self, p: (f32, f32)) -> usize {
        let row = ((p.1 - DETAILS[1] as f32) / self.face.height as f32).floor() as isize;
        let line = (self.top as isize + row).clamp(0, self.lines.len() as isize - 1) as usize;
        self.at_x(
            line,
            (p.0 - (DETAILS[0] + self.margin) as f32).round() as i32,
        )
    }
    fn max_top(&self) -> usize {
        self.lines.len().saturating_sub(self.visible_lines)
    }
    fn scroll_to_caret(&mut self) {
        let l = self.line_of(self.caret);
        if l < self.top {
            self.top = l
        } else if l >= self.top + self.visible_lines {
            self.top = l + 1 - self.visible_lines
        }
    }
    fn move_to(&mut self, at: usize, extend: bool, now: f64) {
        self.caret = at.min(self.text.len());
        if !extend {
            self.anchor = self.caret
        }
        self.blink_from = now;
        self.scroll_to_caret();
    }
    fn word_at(&self, at: usize) -> std::ops::Range<usize> {
        let space = |i: usize| self.text[i].is_whitespace();
        if at >= self.text.len() || space(at) {
            return at..at;
        }
        let mut a = at;
        while a > 0 && !space(a - 1) {
            a -= 1
        }
        let mut b = at;
        while b < self.text.len() && !space(b) {
            b += 1
        }
        a..b
    }
    fn word_left(&self, mut at: usize) -> usize {
        while at > 0 && self.text[at - 1].is_whitespace() {
            at -= 1
        }
        while at > 0 && !self.text[at - 1].is_whitespace() {
            at -= 1
        }
        at
    }
    fn word_right(&self, mut at: usize) -> usize {
        let n = self.text.len();
        while at < n && !self.text[at].is_whitespace() {
            at += 1
        }
        while at < n && self.text[at].is_whitespace() {
            at += 1
        }
        at
    }

    /// The keys a focused edit control takes (`count`: presses and repeats of a key this update).
    fn keys(&mut self, count: impl Fn(KeyCode) -> usize, ctrl: bool, shift: bool, now: f64) {
        use KeyCode::*;
        let n = self.text.len();
        for _ in 0..count(ArrowLeft) {
            let to = if ctrl {
                self.word_left(self.caret)
            } else if !shift && self.caret != self.anchor {
                self.selection().start
            } else {
                self.caret.saturating_sub(1)
            };
            self.goal_x = None;
            self.move_to(to, shift, now)
        }
        for _ in 0..count(ArrowRight) {
            let to = if ctrl {
                self.word_right(self.caret)
            } else if !shift && self.caret != self.anchor {
                self.selection().end
            } else {
                (self.caret + 1).min(n)
            };
            self.goal_x = None;
            self.move_to(to, shift, now)
        }
        for (key, step) in [
            (ArrowUp, -1isize),
            (ArrowDown, 1),
            (PageUp, -(self.visible_lines as isize)),
            (PageDown, self.visible_lines as isize),
        ] {
            for _ in 0..count(key) {
                let x = *self.goal_x.get_or_insert(self.x_of(self.caret));
                let line = (self.line_of(self.caret) as isize + step)
                    .clamp(0, self.lines.len() as isize - 1) as usize;
                if matches!(key, PageUp | PageDown) {
                    self.top = (self.top as isize + step).clamp(0, self.max_top() as isize) as usize
                }
                let to = self.at_x(line, x);
                self.move_to(to, shift, now);
            }
        }
        for _ in 0..count(Home) {
            let to = if ctrl {
                0
            } else {
                self.lines[self.line_of(self.caret)].start
            };
            self.goal_x = None;
            self.move_to(to, shift, now)
        }
        for _ in 0..count(End) {
            let to = if ctrl {
                n
            } else {
                self.lines[self.line_of(self.caret)].end
            };
            self.goal_x = None;
            self.move_to(to, shift, now)
        }
        if ctrl && count(KeyA) > 0 {
            (self.anchor, self.caret) = (0, n)
        }
        if ctrl && (count(KeyC) > 0 || count(Insert) > 0) && self.caret != self.anchor {
            crate::text_edit::copy_text(self.text[self.selection()].iter().collect());
        }
    }

    fn draw(&mut self, cv: &mut Canvas, focused: bool, now: f64) {
        let [x, y, w, h] = DETAILS;
        rect(cv, DETAILS, WHITE);
        // whole lines only (the format rect is a whole number of lines tall)
        cv.cmds.push(Cmd::Clip(Some([
            x as f32,
            y as f32,
            (x + w) as f32,
            (y + h.min(self.visible_lines as i32 * self.face.height)) as f32,
        ])));
        // the selection shows only while the box has focus
        let sel = if focused { self.selection() } else { 0..0 };
        for (row, li) in (self.top..self.lines.len())
            .take(self.visible_lines)
            .enumerate()
        {
            let l = self.lines[li].clone();
            let (s0, s1) = (
                sel.start.clamp(l.start, l.end) - l.start,
                sel.end.clamp(l.start, l.end) - l.start,
            );
            let face = &self.face;
            let chars = &self.text[l.clone()];
            let img = self
                .images
                .entry((li, s0, s1))
                .or_insert_with(|| {
                    let (x0, x1) = (face.width(&chars[..s0]), face.width(&chars[..s1]));
                    Arc::new(face.render(chars, |px| {
                        if px >= x0 && px < x1 {
                            (WHITE, SELECTION_RGB)
                        } else {
                            (DETAILS_RGB, WHITE)
                        }
                    }))
                })
                .clone();
            text(cv, &img, x + self.margin, y + row as i32 * self.face.height);
        }
        // the caret: 1 px, inverting (black on the white box), blinking
        let cl = self.line_of(self.caret);
        if focused
            && ((now - self.blink_from) / BLINK_MS) as i64 % 2 == 0
            && cl >= self.top
            && cl < self.top + self.visible_lines
        {
            let cx = x + self.margin + self.x_of(self.caret);
            // over the selection's first character (the caret at its start) it inverts the highlight
            let in_sel = self.caret == self.selection().start && self.caret < self.selection().end;
            rect(
                cv,
                [
                    cx,
                    y + (cl - self.top) as i32 * self.face.height,
                    1,
                    self.face.height,
                ],
                if in_sel {
                    [
                        255 - SELECTION_RGB[0],
                        255 - SELECTION_RGB[1],
                        255 - SELECTION_RGB[2],
                    ]
                } else {
                    [0; 3]
                },
            );
        }
        cv.cmds.push(Cmd::Clip(None));
    }
}

/// Shows the window until it is closed or "restart osmium!" is clicked; "report an issue..." calls `report`. `error`: the text behind the
/// picture; `picture`: the game's crash picture.
pub fn show(
    error: &str,
    picture: Option<Image>,
    res: &[&Resources],
    mut report: impl FnMut(),
) -> Result<Choice, String> {
    let mut win = Window::dialog("oh no!", SIZE.0, SIZE.1, res)?;
    let face = |f: Option<(&'static [u8], u32)>, px| {
        f.and_then(|f| Face::new(f, px)).ok_or("no usable font")
    };
    let title = face(
        font("segoeuisl.ttf", "Segoe UI:semilight", "Aller_Lt", res),
        TITLE_PX,
    )?;
    let ui = font("segoeui.ttf", "Segoe UI", "Aller", res);
    let button_face = face(ui, BUTTON_PX)?;
    let mut details = Details::new(error, face(ui, DETAILS_PX)?);
    let title_chars: Vec<char> = if crate::extras::enabled() {
        "osmium! crashed"
    } else {
        "osu! crashed"
    }
    .chars()
    .collect();
    let title_img = Arc::new(title.render(&title_chars, |_| (TITLE_RGB, WHITE)));
    let button_imgs: Vec<Vec<Arc<Image>>> = (0..2)
        .map(|b| {
            let chars: Vec<char> = button_text(b).chars().collect();
            BUTTON_RGB[b]
                .iter()
                .map(|&bg| Arc::new(button_face.render(&chars, |_| (WHITE, bg))))
                .collect()
        })
        .collect();
    let picture = picture.map(Arc::new);
    let t0 = std::time::Instant::now();
    let (mut shown, mut focus, mut cues) = (false, Focus::Button(0), false);
    // the control the left button went down on (0 text box, 1 picture, 2.. buttons), the last click (time, place), a double click
    // in progress, Space held on a button
    let (mut pressed_on, mut last_click, mut double, mut space_on): (
        Option<usize>,
        (f64, (f32, f32)),
        bool,
        Option<usize>,
    ) = (None, (f64::MIN, (0.0, 0.0)), false, None);
    let mut was_down = false;
    loop {
        win.update();
        if !win.is_open() {
            return Ok(Choice::Close);
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let mouse = win.get_mouse_pos();
        let down = win.get_mouse_down(MouseButton::Left);
        let over = if !win.mouse_inside() {
            None
        } else if shown && inside(DETAILS, mouse) {
            Some(0)
        } else if let Some(b) = BUTTONS.iter().position(|&r| inside(r, mouse)) {
            Some(2 + b)
        } else if inside(PICTURE, mouse) && mouse.1 >= LABEL[3] as f32 {
            Some(1)
        } else {
            None
        };
        // the text box hides once the pointer is outside the window; a hidden control's focus moves on to the next one
        if shown && !win.mouse_inside() && !down {
            shown = false;
            if focus == Focus::Details {
                focus = Focus::Button(0)
            }
        }
        let (ctrl, shift) = (
            win.is_key_down(KeyCode::ControlLeft) || win.is_key_down(KeyCode::ControlRight),
            win.is_key_down(KeyCode::ShiftLeft) || win.is_key_down(KeyCode::ShiftRight),
        );
        if win.is_mouse_pressed(MouseButton::Left) {
            pressed_on = over;
            match over {
                Some(0) => {
                    focus = Focus::Details;
                    let at = details.hit(mouse);
                    double = now - last_click.0 < DOUBLE_CLICK_MS
                        && (mouse.0 - last_click.1 .0).abs() <= DOUBLE_CLICK_PX
                        && (mouse.1 - last_click.1 .1).abs() <= DOUBLE_CLICK_PX;
                    if double {
                        let w = details.word_at(at);
                        (details.anchor, details.caret) = (w.start, w.end);
                        details.blink_from = now
                    } else {
                        details.goal_x = None;
                        details.move_to(at, shift, now)
                    }
                    last_click = if double {
                        (f64::MIN, mouse)
                    } else {
                        (now, mouse)
                    };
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
                Some(0) if !double && details.caret == details.anchor => {
                    (details.anchor, details.caret) = (0, details.text.len())
                }
                Some(1) => {
                    shown = !shown;
                    if !shown && focus == Focus::Details {
                        focus = Focus::Button(0)
                    }
                }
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
        let order: Vec<Focus> = [Focus::Button(0), Focus::Button(1)]
            .into_iter()
            .chain(shown.then_some(Focus::Details))
            .collect();
        for _ in 0..count(KeyCode::Tab) {
            let i = order.iter().position(|&f| f == focus).unwrap_or(0);
            focus = order[if shift {
                (i + order.len() - 1) % order.len()
            } else {
                (i + 1) % order.len()
            }];
            cues = true;
        }
        match focus {
            Focus::Details => details.keys(count, ctrl, shift, now),
            Focus::Button(b) => {
                let arrows = [
                    KeyCode::ArrowUp,
                    KeyCode::ArrowDown,
                    KeyCode::ArrowLeft,
                    KeyCode::ArrowRight,
                ]
                .iter()
                .map(|&k| count(k))
                .sum::<usize>();
                if arrows > 0 {
                    focus = Focus::Button((b + arrows) % 2);
                    cues = true
                }
                if win.is_key_pressed(KeyCode::Enter) || win.is_key_pressed(KeyCode::NumpadEnter) {
                    if b == 0 {
                        return Ok(Choice::Restart);
                    } else {
                        report()
                    }
                }
                if win.is_key_pressed(KeyCode::Space) {
                    space_on = Some(b)
                }
            }
        }
        if let Some(b) = space_on.filter(|_| !win.is_key_down(KeyCode::Space)) {
            space_on = None;
            if focus == Focus::Button(b) {
                if b == 0 {
                    return Ok(Choice::Restart);
                } else {
                    report()
                }
            }
        }
        if shown && over == Some(0) {
            let notches = win.wheel_notches();
            details.top = (details.top as f32 - notches * WHEEL_LINES)
                .clamp(0.0, details.max_top() as f32) as usize;
        }

        let mut cv = Canvas::new(SIZE.0, SIZE.1, 0xffffff);
        if let Some(p) = &picture {
            // under the title label, which paints the form's white over its first row
            cv.cmds.push(Cmd::Clip(Some([
                0.0,
                LABEL[3] as f32,
                SIZE.0 as f32,
                PANEL[1] as f32,
            ])));
            sprite(&mut cv, p, PICTURE[0], PICTURE[1]);
            cv.cmds.push(Cmd::Clip(None));
        }
        // TextRenderer, centred both ways in the label
        text(
            &mut cv,
            &title_img,
            LABEL[0] + (LABEL[2] - title.width(&title_chars)) / 2,
            LABEL[1] + (LABEL[3] - title.height) / 2,
        );
        rect(&mut cv, PANEL, PANEL_RGB);
        for (b, r) in BUTTONS.into_iter().enumerate() {
            let id = 2 + b;
            let pressed =
                (down && pressed_on == Some(id) && over == Some(id)) || space_on == Some(b);
            let state = if pressed {
                2
            } else if over == Some(id) && (pressed_on.is_none() || pressed_on == Some(id)) {
                1
            } else {
                0
            };
            rect(&mut cv, r, BUTTON_RGB[b][state]);
            // the flat button's text box: 2 px border and padding, 2 px more inset, the measured text (GDI's em/6 padding each side)
            // centred in it, a pressed button's 1 px down and right
            let chars: Vec<char> = button_text(b).chars().collect();
            let pad = (button_face.height as f32 / 6.0).ceil() as i32;
            let (tw, th) = (button_face.width(&chars) + 2 * pad, button_face.height);
            let (bx, by, bw, bh) = (r[0] + 4, r[1] + 4, r[2] - 8, r[3] - 8);
            let off = pressed as i32;
            text(
                &mut cv,
                &button_imgs[b][state],
                bx + (bw - tw) / 2 + pad + off,
                by + (bh - th) / 2 + off,
            );
            if cues && focus == Focus::Button(b) {
                outline(&mut cv, [r[0] + 3, r[1] + 3, r[2] - 6, r[3] - 6], FOCUS_RGB)
            }
        }
        if shown {
            details.draw(&mut cv, focus == Focus::Details, now)
        }
        win.present(cv);
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face() -> Option<Face> {
        let res = osm_assets::builtin();
        let b: &'static [u8] = Box::leak(
            res.iter()
                .find_map(|r| r.bytes("Aller"))?
                .to_vec()
                .into_boxed_slice(),
        );
        Face::new((b, 0), 12.0)
    }

    #[test]
    fn lines_wrap_like_the_edit_control() {
        let Some(f) = face() else { return };
        let t = |s: &str| s.chars().collect::<Vec<char>>();
        let room = f.width(&t("abcdefghij"));
        let text = t("ab cd\r\nabcdefghijabcdefghijk");
        let lines: Vec<String> = wrap(&f, &text, room)
            .into_iter()
            .map(|r| text[r].iter().collect())
            .collect();
        assert_eq!(lines, ["ab cd", "abcdefghij", "abcdefghij", "k"]);
        // a word that doesn't fit goes to the next line, the space stays behind
        let text = t("aaaa bbbb cccc");
        let lines: Vec<String> = wrap(&f, &text, f.width(&t("aaaa bbbb")))
            .into_iter()
            .map(|r| text[r].iter().collect())
            .collect();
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

    #[test]
    fn cleartype_has_seven_levels_per_channel() {
        let Some(f) = face() else { return };
        let img = f.render(&['I', 'l', 'm', 'o'], |_| ([0; 3], [255; 3]));
        let mut levels: Vec<u8> = img
            .rgba
            .chunks(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        levels.sort();
        levels.dedup();
        // a sixth of a pixel's samples at a time, through the gamma tables: 0 and 255 and at most 5 shades between
        assert!(
            levels.len() <= 7 && levels[0] == 0 && *levels.last().unwrap() == 255,
            "{levels:?}"
        );
    }
}
