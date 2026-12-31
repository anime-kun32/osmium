//! osmium's beatmap source (game binary, `beatmap_source`): song select's panel thumbnails (`Data/bt/<set>l.jpg`, 160 × 120) taken from
//! the source game instead of downloaded: osu!(stable)'s own `Data/bt` cache (read, copied), or for osu!(lazer), which keeps none, made
//! from the map's own background (the website's thumbnail is that background, scaled to cover 160 × 120 and centred). A thumbnail the
//! source can't give is downloaded as before.
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub enum Source {
    Stable(PathBuf),
    Lazer,
}

static SOURCE: OnceLock<Source> = OnceLock::new();

/// The source for this run (set once at start-up): stable's `Data/bt` folder, or lazer.
pub fn set(s: Source) {
    let _ = SOURCE.set(s);
}

/// Writes set `set`'s thumbnail to `to` from the source (`bg`: the map's background); false when it has none (download it then).
pub fn fill(set: i32, to: &Path, bg: Option<&Path>) -> bool {
    if !crate::extras::enabled() {
        return false;
    }
    let bytes = match SOURCE.get() {
        Some(Source::Stable(bt)) => std::fs::read(bt.join(format!("{set}l.jpg")))
            .ok()
            .filter(|b| osm_assets::decode_jpeg(b).is_some()),
        Some(Source::Lazer) => bg
            .and_then(|p| crate::select::load_background(p.parent(), p))
            .and_then(|img| thumbnail(&img)),
        None => None,
    };
    let Some(b) = bytes else { return false };
    let tmp = to.with_extension("part");
    to.parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        && std::fs::write(&tmp, b)
            .and_then(|_| std::fs::rename(&tmp, to))
            .is_ok()
}

const W: usize = 160;
const H: usize = 120;

/// `img` scaled to cover 160 × 120 (aspect kept), centred and cropped, each pixel the average of the source pixels under it; a JPEG.
fn thumbnail(img: &osm_assets::Image) -> Option<Vec<u8>> {
    let (iw, ih) = (img.w as usize, img.h as usize);
    if iw == 0 || ih == 0 {
        return None;
    }
    // source pixels per thumbnail pixel, and the centred crop's corner
    let k = (iw as f64 / W as f64).min(ih as f64 / H as f64);
    let (x0, y0) = (
        (iw as f64 - W as f64 * k) / 2.0,
        (ih as f64 - H as f64 * k) / 2.0,
    );
    let mut rgb = Vec::with_capacity(W * H * 3);
    for ty in 0..H {
        let (ya, yb) = span(y0 + ty as f64 * k, k, ih);
        for tx in 0..W {
            let (xa, xb) = span(x0 + tx as f64 * k, k, iw);
            let mut sum = [0u64; 3];
            for y in ya..yb {
                for x in xa..xb {
                    let p = (y * iw + x) * 4;
                    for c in 0..3 {
                        sum[c] += img.rgba[p + c] as u64
                    }
                }
            }
            let n = ((yb - ya) * (xb - xa)).max(1) as u64;
            rgb.extend(sum.map(|s| (s / n) as u8));
        }
    }
    crate::screenshot::encode(&rgb, W, H, true)
}

/// The source pixels a thumbnail pixel starting at `from`, `k` wide, covers: at least one, inside `0..len`.
fn span(from: f64, k: f64, len: usize) -> (usize, usize) {
    let a = (from.floor() as usize).min(len - 1);
    (a, ((from + k).ceil() as usize).clamp(a + 1, len))
}

#[cfg(test)]
mod tests {
    #[test]
    fn thumbnail_covers_and_centres() {
        // 400 × 100: scaled by height (100 / 120), so the middle 192 × 100 columns are kept; red on the outer columns, green in the middle
        let (w, h) = (400usize, 100usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let p = (y * w + x) * 4;
                rgba[p..p + 4].copy_from_slice(if (104..296).contains(&x) {
                    &[0, 255, 0, 255]
                } else {
                    &[255, 0, 0, 255]
                })
            }
        }
        let jpg = super::thumbnail(&osm_assets::Image {
            w: w as u32,
            h: h as u32,
            rgba,
        })
        .unwrap();
        let t = osm_assets::decode_jpeg(&jpg).unwrap();
        assert_eq!((t.w, t.h), (160, 120));
        // every edge of the thumbnail is green (no red from the cut-off sides)
        for (x, y) in [(2, 60), (157, 60), (80, 2), (80, 117)] {
            let p = (y * 160 + x) * 4;
            assert!(t.rgba[p + 1] > 200 && t.rgba[p] < 60, "{x},{y}")
        }
    }
}
