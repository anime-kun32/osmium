//! stable's updater window (the one its installer shows), for osmium's download of the game files: a 380x350 fixed dialog with a
//! 340x5 progress bar, the percentage under it in large text and a status line at the bottom. Sizes are WinForms client px, font sizes
//! in points × 96/72.
// shortcut: stable's grid background and logo pictures are in the game files, which aren't there yet; plain back colour, no "help?" link
use super::{font, rect, text, Face};
use crate::{draw::Canvas, window::Window};
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Arc, Mutex,
};

/// What the download reports: bytes arrived, bytes in all (0 until known) and the status line.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub status: Mutex<String>,
}

const SIZE: (usize, usize) = (380, 350);
const BACK_RGB: [u8; 3] = [241, 239, 241];
/// x, y, w, h: the bar, the percentage label (middle centre), the status label (top centre)
const BAR: [i32; 4] = [20, 220, 340, 5];
const PERCENT: [i32; 4] = [117, 260, 146, 35];
const STATUS: [i32; 4] = [0, 295, 380, 55];
const GREY: [u8; 3] = [85; 3];
const BAR_RGB: [u8; 3] = [255, 102, 170];
/// px: the percentage (Segoe UI 20.25 pt), the status line (Segoe UI 9 pt)
const PERCENT_PX: f32 = 27.0;
const STATUS_PX: f32 = 12.0;
/// the bar's timer
const TICK_MS: f64 = 16.0;

/// The bar's fill (0..1) and its pulse phase, stepped once per timer tick towards `percent` (0..1): with nothing to show yet the full
/// bar pulses, then the fill starts from whichever end the pulse was nearer and eases a tenth of the way per tick.
fn tick((current, cycle): (f32, f32), percent: f32) -> (f32, f32) {
    if percent <= 0.0 {
        return (1.0, cycle + 0.05);
    }
    if (current - percent).abs() <= 0.005 {
        return (current, cycle);
    }
    if cycle != 0.0 {
        (if cycle.sin().max(0.0) > 0.5 { 1.0 } else { 0.0 }, 0.0)
    } else {
        (current * 0.9 + percent * 0.1, 0.0)
    }
}

/// Shows the window until `finished()` (true) or the user closes it (false). Err: no window could be opened.
pub fn show(progress: &Progress, finished: impl Fn() -> bool) -> Result<bool, String> {
    let mut win = Window::dialog(
        if crate::extras::enabled() {
            "osmium! updater"
        } else {
            "osu! updater"
        },
        SIZE.0,
        SIZE.1,
        &[],
    )?;
    let ui = font("segoeui.ttf", "Segoe UI", "Aller", &[]);
    let face = |px| ui.and_then(|f| Face::new(f, px)).ok_or("no usable font");
    let faces = |k: f32| Ok::<_, String>((face(PERCENT_PX * k)?, face(STATUS_PX * k)?));
    let mut size = win.window_size();
    // Android: the window is the whole screen, with the dialog's contents enlarged in its middle
    let place = |(w, h): (usize, usize)| {
        if !cfg!(target_os = "android") {
            return (1.0, 0, 0);
        }
        let k = (w as f32 / SIZE.0 as f32).min(h as f32 / SIZE.1 as f32);
        let mid = |all: usize, part: usize| ((all as f32 - part as f32 * k) / 2.0) as i32;
        (k, mid(w, SIZE.0), mid(h, SIZE.1))
    };
    let (mut big, mut small) = faces(place(size).0)?;
    // each label's text and its picture, drawn again only when the text changes
    let mut labels: [(String, Option<Arc<osm_assets::Image>>); 2] = Default::default();
    let (mut bar, mut ticks, t0) = ((0.0, 0.0), 0u64, std::time::Instant::now());
    loop {
        win.update();
        if !win.is_open() {
            return Ok(false);
        }
        if finished() {
            return Ok(true);
        }
        if cfg!(target_os = "android") && win.window_size() != size {
            size = win.window_size();
            (big, small) = faces(place(size).0)?;
            labels = Default::default();
        }
        let (k, left, top) = place(size);
        let at = |r: [i32; 4]| {
            let r = r.map(|v| (v as f32 * k) as i32);
            [r[0] + left, r[1] + top, r[2], r[3]]
        };
        let (cw, ch) = if cfg!(target_os = "android") {
            size
        } else {
            SIZE
        };
        let total = progress.total.load(Relaxed);
        // whole percent, as the bar's integer value
        let value = if total == 0 {
            0
        } else {
            (progress.done.load(Relaxed) * 100 / total).min(100)
        };
        let due = (t0.elapsed().as_secs_f64() * 1000.0 / TICK_MS) as u64;
        while ticks < due {
            bar = tick(bar, value as f32 / 100.0);
            ticks += 1
        }

        let mut cv = Canvas::new(
            cw,
            ch,
            u32::from_be_bytes([0, BACK_RGB[0], BACK_RGB[1], BACK_RGB[2]]),
        );
        let b = at(BAR);
        rect(&mut cv, b, GREY);
        let fill = (1.0 + b[2] as f32 * bar.0).min(b[2] as f32);
        let alpha = if value == 0 {
            bar.1.sin().max(0.0)
        } else {
            1.0
        };
        cv.rect(
            b[0] as f32,
            b[1] as f32,
            b[0] as f32 + fill,
            (b[1] + b[3]) as f32,
            BAR_RGB.map(f32::from),
            alpha,
            false,
        );
        let texts = [
            if value == 0 {
                "Hi!".to_string()
            } else {
                format!("{value}%")
            },
            progress
                .status
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        ];
        for (i, (s, (face, r))) in texts
            .into_iter()
            .zip([(&big, at(PERCENT)), (&small, at(STATUS))])
            .enumerate()
        {
            let chars: Vec<char> = s.chars().collect();
            if labels[i].0 != s || labels[i].1.is_none() {
                labels[i] = (s, Some(Arc::new(face.render(&chars, |_| (GREY, BACK_RGB)))))
            }
            let y = if i == 0 {
                r[1] + (r[3] - face.height) / 2
            } else {
                r[1]
            };
            if let Some(img) = &labels[i].1 {
                text(&mut cv, img, r[0] + (r[2] - face.width(&chars)) / 2, y)
            }
        }
        win.present(cv);
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bar_pulses_then_eases_to_the_value() {
        // nothing yet: full width, the phase advancing
        let mut b = (0.0, 0.0);
        for _ in 0..40 {
            b = super::tick(b, 0.0)
        }
        assert_eq!(b.0, 1.0);
        assert!((b.1 - 2.0).abs() < 1e-4);
        // the first value: the fill jumps to the end the pulse was nearer (sin 2 > 0.5: full), the pulse ends
        b = super::tick(b, 0.5);
        assert_eq!(b, (1.0, 0.0));
        b = super::tick(b, 0.5);
        assert!((b.0 - 0.95).abs() < 1e-6);
        for _ in 0..200 {
            b = super::tick(b, 0.5)
        }
        assert!((b.0 - 0.5).abs() <= 0.005);
    }
}
