//! stable's crash window ("oh no!"): a 364x561 fixed dialog with "osu! crashed" over the game's crash picture, which reveals the error
//! text when clicked (a borderless read-only text box in its place, hidden again once the pointer leaves the window; a click on it
//! selects all of it), and "restart osu!" / "report an issue..." on a dark panel below. Closing it ends the game.
//! Sizes are WinForms client px (the form doesn't scale with DPI); fonts in points are × 96/72.
use crate::draw::{Canvas, Cmd};
use crate::select::{gdi_text, system_font, width};
use crate::window::{KeyCode, MouseButton, Window};
use osm_assets::{Image, Resources};
use std::sync::Arc;

/// How the window was left.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice { Restart, Close }

const SIZE: (usize, usize) = (364, 561);
/// The picture box (the picture drawn at its top-left, unscaled) and the text box over it: x, y, w, h.
const PICTURE: [f32; 4] = [-7.0, 87.0, 375.0, 374.0];
const DETAILS: [f32; 4] = [0.0, 87.0, 364.0, 374.0];
/// the title label, docked at the top
const LABEL: [f32; 4] = [0.0, 0.0, 364.0, 88.0];
const PANEL: [f32; 4] = [0.0, 461.0, 364.0, 100.0];
const RESTART: [f32; 4] = [7.0, 475.0, 350.0, 35.0];
const REPORT: [f32; 4] = [7.0, 518.0, 350.0, 35.0];
/// Flat buttons on the (85,85,85) panel: idle, hovered, pressed. "restart osu!" sets its hover and press colours; "report an issue..."
/// gets WinForms' own for that back colour (hover: each channel × 1.2, pressed: the 3D highlight (170) × 0.9).
const RESTART_COLOURS: [[f32; 3]; 3] = [[85.0; 3], [50.0, 127.0, 161.0], [61.0, 172.0, 220.0]];
const REPORT_COLOURS: [[f32; 3]; 3] = [[85.0; 3], [102.0; 3], [153.0; 3]];
const TITLE_RGB: [f32; 3] = [40.0, 106.0, 151.0];
/// the text box's grey text, and the selection (Windows' highlight colours)
const DETAILS_RGB: [f32; 3] = [128.0; 3];
const SELECTION_RGB: [f32; 3] = [0.0, 120.0, 215.0];
/// px: the title (Segoe UI Semilight 26.25 pt), the buttons (Segoe UI 11.25 pt), the text box (the form's message box font, Segoe UI 9 pt)
const TITLE_PX: f32 = 35.0;
const BUTTON_PX: f32 = 15.0;
const DETAILS_PX: f32 = 12.0;
/// the edit control's left / right margins
/// shortcut: a fixed 1 px; Windows derives them from the font, measure on Windows if the text sits off by a pixel
const MARGIN: f32 = 1.0;
/// lines per wheel notch (Windows' default)
const WHEEL_LINES: f32 = 3.0;

fn inside(r: [f32; 4], p: (f32, f32)) -> bool { p.0 >= r[0] && p.0 < r[0] + r[2] && p.1 >= r[1] && p.1 < r[1] + r[3] }

/// A Windows font from the system's font folder, else fontconfig's pick for `pattern`, else the game's `fallback` face.
fn font(file: &str, pattern: &str, fallback: &str, res: &[&Resources]) -> Option<&'static fontdue::Font> {
    let leak = |b: Vec<u8>| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok().map(|f| &*Box::leak(Box::new(f)));
    let windows = std::env::var_os("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts").join(file));
    windows.and_then(|p| std::fs::read(p).ok()).and_then(leak)
        .or_else(|| (!cfg!(windows)).then(|| system_font(pattern, 'o')).flatten())
        .or_else(|| res.iter().find_map(|r| r.bytes(fallback)).map(<[u8]>::to_vec).and_then(leak))
}

/// `text` as the edit control lays it out in `room` px: its lines, each wrapped at spaces, and a word wider than a line broken where it fills it.
fn wrap(font: &fontdue::Font, text: &str, px: f32, room: f32) -> Vec<String> {
    let mut out = vec![];
    for para in text.lines() {
        let mut cur = String::new();
        for word in para.split_inclusive(' ') {
            if !cur.is_empty() && width(font, &format!("{cur}{}", word.trim_end()), px) > room { out.push(std::mem::take(&mut cur)) }
            for c in word.chars() {
                if !cur.is_empty() && c != ' ' && width(font, &format!("{cur}{c}"), px) > room { out.push(std::mem::take(&mut cur)) }
                cur.push(c);
            }
        }
        out.push(cur);
    }
    out
}

/// A line of text, drawn at its left edge `x` and top `y` (the bitmap's GDI+ padding taken off).
fn text(cv: &mut Canvas, img: &Arc<Image>, px: f32, x: f32, y: f32, rgb: [f32; 3]) {
    let (w, h) = (img.w as f32, img.h as f32);
    let x = (x - px / 6.0).round();
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: x + w / 2.0, cy: y.round() + h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha: 1.0, additive: false });
}

/// `text` centred in `r`.
fn centred(cv: &mut Canvas, img: &Arc<Image>, font: &fontdue::Font, s: &str, px: f32, r: [f32; 4], rgb: [f32; 3]) {
    let lh = font.horizontal_line_metrics(px).map_or(px, |m| m.new_line_size.round());
    text(cv, img, px, r[0] + (r[2] - width(font, s, px)) / 2.0, r[1] + (r[3] - lh) / 2.0, rgb)
}

/// Shows the window until it is closed or "restart osu!" is clicked; "report an issue..." calls `report`. `error`: the text behind the
/// picture; `picture`: the game's crash picture.
pub fn show(error: &str, picture: Option<Image>, res: &[&Resources], mut report: impl FnMut()) -> Result<Choice, String> {
    let mut win = Window::dialog("oh no!", SIZE.0, SIZE.1, res)?;
    let title_font = font("segoeuisl.ttf", "Segoe UI:semilight", "Aller_Lt", res).ok_or("no font")?;
    let ui_font = font("segoeui.ttf", "Segoe UI", "Aller", res).ok_or("no font")?;
    let img = |f: &fontdue::Font, s: &str, px: f32| gdi_text(f, s, px, false).map(Arc::new);
    let (title, restart, report_label) = (img(title_font, "osu! crashed", TITLE_PX), img(ui_font, "restart osu!", BUTTON_PX), img(ui_font, "report an issue...", BUTTON_PX));
    let picture = picture.map(Arc::new);
    let lines = wrap(ui_font, error, DETAILS_PX, DETAILS[2] - 2.0 * MARGIN);
    let mut line_imgs: Vec<Option<Arc<Image>>> = vec![None; lines.len()];
    let pitch = ui_font.horizontal_line_metrics(DETAILS_PX).map_or(DETAILS_PX, |m| m.new_line_size.round());
    let visible_lines = (DETAILS[3] / pitch).floor() as usize;
    let (mut details, mut selected, mut details_focused, mut top) = (false, false, false, 0usize);
    // the control the left button went down on (WinForms clicks need the press and the release on the same control)
    let mut pressed_on: Option<u8> = None;
    let mut was_down = false;
    loop {
        win.update();
        if !win.is_open() { return Ok(Choice::Close) }
        let mouse = win.get_mouse_pos();
        let down = win.get_mouse_down(MouseButton::Left);
        // the control under the pointer: 0 the text box, 1 the picture, 2 restart, 3 report
        let over = if !win.mouse_inside() { None } else if details && inside(DETAILS, mouse) { Some(0) } else if inside(RESTART, mouse) { Some(2) }
            else if inside(REPORT, mouse) { Some(3) } else if inside(PICTURE, mouse) && mouse.1 >= LABEL[3] { Some(1) } else { None };
        // the text box hides once the pointer is outside the window
        if details && !win.mouse_inside() { details = false; details_focused = false }
        if win.is_mouse_pressed(MouseButton::Left) {
            pressed_on = over;
            details_focused = over == Some(0);
            // a click into the text box selects everything unless something is selected
            if over == Some(0) && !selected { selected = true }
        }
        if was_down && !down {
            match pressed_on.filter(|&c| Some(c) == over) {
                Some(1) => details = !details,
                Some(2) => return Ok(Choice::Restart),
                Some(3) => report(),
                _ => {}
            }
            pressed_on = None;
        }
        was_down = down;
        if details_focused {
            let ctrl = win.is_key_down(KeyCode::ControlLeft) || win.is_key_down(KeyCode::ControlRight);
            if ctrl && win.is_key_pressed(KeyCode::KeyA) { selected = true }
            if ctrl && (win.is_key_pressed(KeyCode::KeyC) || win.is_key_pressed(KeyCode::Insert)) && selected { crate::text_edit::copy_text(error.to_string()) }
        }
        if details && over == Some(0) {
            let notches = win.wheel();
            let max = lines.len().saturating_sub(visible_lines) as f32;
            top = (top as f32 - notches * WHEEL_LINES).clamp(0.0, max) as usize;
        }

        let mut cv = Canvas::new(SIZE.0, SIZE.1, 0xffffff);
        if let Some(p) = &picture {
            // under the title label, which paints the form's white over its first row
            cv.cmds.push(Cmd::Clip(Some([0.0, LABEL[3], SIZE.0 as f32, PANEL[1]])));
            cv.cmds.push(Cmd::Sprite { img: p.clone(), cx: PICTURE[0] + p.w as f32 / 2.0, cy: PICTURE[1] + p.h as f32 / 2.0, w: p.w as f32, h: p.h as f32, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
            cv.cmds.push(Cmd::Clip(None));
        }
        if let Some(t) = &title { centred(&mut cv, t, title_font, "osu! crashed", TITLE_PX, LABEL, TITLE_RGB) }
        cv.rect(PANEL[0], PANEL[1], PANEL[0] + PANEL[2], PANEL[1] + PANEL[3], [85.0; 3], 1.0, false);
        for (r, colours, label, s, id) in [(RESTART, RESTART_COLOURS, &restart, "restart osu!", 2), (REPORT, REPORT_COLOURS, &report_label, "report an issue...", 3)] {
            let state = if over != Some(id) { 0 } else if down && pressed_on == Some(id) { 2 } else if pressed_on.is_none() || pressed_on == Some(id) { 1 } else { 0 };
            cv.rect(r[0], r[1], r[0] + r[2], r[1] + r[3], colours[state], 1.0, false);
            if let Some(l) = label { centred(&mut cv, l, ui_font, s, BUTTON_PX, r, [255.0; 3]) }
        }
        if details {
            let [x, y, w, h] = DETAILS;
            cv.rect(x, y, x + w, y + h, [255.0; 3], 1.0, false);
            cv.cmds.push(Cmd::Clip(Some([x, y, x + w, y + h])));
            // the selection shows only while the box has focus
            let highlight = selected && details_focused;
            for (n, i) in (top..lines.len()).take(visible_lines + 1).enumerate() {
                let ly = y + n as f32 * pitch;
                if highlight { cv.rect(x + MARGIN, ly, x + MARGIN + width(ui_font, &lines[i], DETAILS_PX), ly + pitch, SELECTION_RGB, 1.0, false) }
                if line_imgs[i].is_none() { line_imgs[i] = img(ui_font, &lines[i], DETAILS_PX) }
                if let Some(l) = &line_imgs[i] { text(&mut cv, l, DETAILS_PX, x + MARGIN, ly, if highlight { [255.0; 3] } else { DETAILS_RGB }) }
            }
            cv.cmds.push(Cmd::Clip(None));
        }
        win.present(&cv);
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_words_break_where_the_line_is_full() {
        let res = osm_assets::builtin();
        let Some(f) = res.iter().find_map(|r| r.bytes("Aller")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()) else { return };
        let room = width(&f, "abcdefghij", 12.0);
        let l = wrap(&f, "ab cd\nabcdefghijabcdefghijk", 12.0, room);
        assert_eq!(l, ["ab cd", "abcdefghij", "abcdefghij", "k"]);
        assert!(wrap(&f, "aaaa bbbb cccc", 12.0, width(&f, "aaaa bbbb", 12.0)).iter().all(|l| width(&f, l.trim_end(), 12.0) <= width(&f, "aaaa bbbb", 12.0)));
    }
}
