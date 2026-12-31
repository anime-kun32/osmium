//! osmium's own on the title screen (a child module of `menu.rs`): a replaced logo's edge, for the visualiser's bars to start from.
use super::*;

/// Directions `logo_outline` samples, evenly around the logo from +x, clockwise on screen.
pub(super) const OUTLINE_DIRS: usize = 720;
/// A logo's edge in each of `OUTLINE_DIRS` directions from its centre: the farthest pixel of alpha >= 128, as a share of its width.
pub(super) fn logo_outline(img: &Image) -> Vec<f32> {
    let (w, h) = (img.w as f32, img.h as f32);
    let alpha = |x: f32, y: f32| {
        let (x, y) = (x as i64, y as i64);
        x >= 0
            && y >= 0
            && x < img.w as i64
            && y < img.h as i64
            && img.rgba[(y as usize * img.w as usize + x as usize) * 4 + 3] >= 128
    };
    let steps = (w.max(h) * 2.0) as usize;
    (0..OUTLINE_DIRS)
        .map(|i| {
            let (s, c) = (std::f32::consts::TAU * i as f32 / OUTLINE_DIRS as f32).sin_cos();
            let r = (0..=steps)
                .rev()
                .map(|k| k as f32 / 4.0)
                .find(|r| alpha(w / 2.0 + c * r, h / 2.0 + s * r))
                .unwrap_or(0.0);
            r / w
        })
        .collect()
}

/// The edge of `logo_outline` in direction `ang` (rad, clockwise on screen), linearly between its samples.
pub(super) fn outline_at(o: &[f32], ang: f32) -> f32 {
    let f = ang.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * o.len() as f32;
    let (i, k) = (f as usize % o.len(), f.fract());
    o[i] + (o[(i + 1) % o.len()] - o[i]) * k
}
