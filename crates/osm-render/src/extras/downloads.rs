//! osmium's own in the downloads panel (a child module of `downloads.rs`): long names scrolling instead of running off the edge.
use super::*;

/// A scrolling name: speed (units / s), the gap before its next copy, the width of the transparent gradient at each edge (units).
pub(super) const MARQUEE_SPEED: f64 = 30.0;
pub(super) const MARQUEE_GAP: f32 = 24.0;
pub(super) const MARQUEE_EDGE: f32 = 8.0;

/// How far left (virtual units) a scrolling name of `period` (its width + the gap) has moved `t` ms after it appeared: on and on, a
/// copy following a period behind.
pub(super) fn marquee_offset(period: f32, t: f64) -> f32 {
    ((t.max(0.0) * MARQUEE_SPEED / 1000.0) % period as f64) as f32
}

/// `img` (a line of text wider than `w` virtual units) at virtual (x, y) as a scrolling name: see `Panel::marquee`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn marquee_image(
    cv: &mut Canvas,
    img: Arc<Image>,
    (x, y): (f32, f32),
    w: f32,
    rgb: [u8; 3],
    alpha: f32,
    (now, t0): (f64, f64),
    clip: Option<[f32; 4]>,
) {
    let r = cv.h as f32 / 480.0;
    let (iw, ih) = (img.w as f32, img.h as f32);
    let period = iw / r + MARQUEE_GAP;
    let off = marquee_offset(period, now - t0);
    // the view in screen px (within the clip in force), its fading edges
    let (mut l, mut rr) = (x * r, (x + w) * r);
    if let Some(c) = clip {
        (l, rr) = (l.max(c[0]), rr.min(c[2]))
    }
    if l >= rr {
        return;
    }
    let edge = (MARQUEE_EDGE * r).min((rr - l) / 2.0);
    let (cy, tint) = ((y * r).round() + ih / 2.0, rgb.map(|v| v as f32 / 255.0));
    let slice = |cv: &mut Canvas, p: f32, s0: f32, s1: f32, a: f32| {
        if s1 > s0 && a > 0.0 {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (s0 + s1) / 2.0,
                cy,
                w: s1 - s0,
                h: ih,
                ang: 0.0,
                uv: [(s0 - p) / iw, 0.0, (s1 - p) / iw, 1.0],
                tint,
                alpha: alpha * a,
                additive: false,
            });
        }
    };
    for p in [(x - off) * r, (x - off + period) * r] {
        let (a, b) = (p.max(l), (p + iw).min(rr));
        if a >= b {
            continue;
        }
        // the fading edges in 1 px slices, the middle as one
        let mut cur = a;
        while cur < b.min(l + edge) {
            let n = (cur + 1.0).min(b).min(l + edge);
            slice(cv, p, cur, n, edge_alpha((cur + n) / 2.0, l, rr, edge));
            cur = n
        }
        let mid_end = b.min(rr - edge);
        if cur < mid_end {
            slice(cv, p, cur, mid_end, 1.0);
            cur = mid_end
        }
        while cur < b {
            let n = (cur + 1.0).min(b);
            slice(cv, p, cur, n, edge_alpha((cur + n) / 2.0, l, rr, edge));
            cur = n
        }
    }
}

impl Panel {
    /// osmium's own (stable lets a long name run off the screen edge): text wider than `w` (virtual) moves left without stopping, like a
    /// news ticker (`MARQUEE_SPEED`, from `t0`), its next copy coming in from the right `MARQUEE_GAP` behind it, seen through a `w`-wide view (cut also to the clip in force, `clip`,
    /// screen px) whose edges fade to transparent over `MARQUEE_EDGE`; shorter text is drawn as it is.
    /// (The renderer has no alpha masks: the text is drawn in vertical slices, 1 px wide in the fading edges.)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn marquee(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        bold: bool,
        (x, y): (f32, f32),
        w: f32,
        rgb: [u8; 3],
        alpha: f32,
        (now, t0): (f64, f64),
        clip: Option<[f32; 4]>,
    ) {
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        let Some(img) = self.text_img(s, size, bold as u8, h) else {
            return;
        };
        if img.w as f32 / r <= w || alpha <= 0.0 || !crate::extras::enabled() {
            return self.text(cv, s, size, bold, (x, y), rgb, alpha);
        }
        marquee_image(cv, img, (x, y), w, rgb, alpha, (now, t0), clip)
    }
}
