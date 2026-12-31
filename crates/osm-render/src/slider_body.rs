//! Slider body colouring, ported from stable's slider mesh renderer (base, gradient).
//! Stable draws each path segment as a depth-tested "cone" (centre line raised, edges at 0) so every pixel ends up with the
//! texture coordinate u = 1 - d/radius of its *nearest* path point (round caps/joins included). That equals a distance
//! field lookup, which is what `body_pixel` does on the CPU. The 128x1 gradient texture is built exactly like stable's.
//! shortcut: bilinear sampling of the 128-texel strip is emulated with a manual lerp; the line-strip rasterisation of the
//! texture is approximated by evaluating the piecewise-linear colour curve at texel centres.

pub type Rgba = [f32; 4]; // straight (non-premultiplied) 0..255

pub const TEX_W: usize = 128;

fn lighten(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| (v as f32 * 1.125 + 63.75).min(255.0))
}
fn darken(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| (v as f32 / 1.1).min(255.0))
}

/// `track` = combo colour (or SliderTrackOverride), `border` = skin SliderBorder, `radius_px` = circle radius * ratio.
pub fn gradient(track: [u8; 3], border: [u8; 3], radius_px: f32) -> [Rgba; TEX_W] {
    #[allow(clippy::manual_clamp)]
    // `max`/`min` turn a NaN into the lower bound, `clamp` would keep it
    let w = (0.5 / radius_px).max(3.0 / 256.0).min(0.0625);
    let (outer, inner) = (lighten(track), darken(track));
    let a = |c: [f32; 3], al: f32| [c[0], c[1], c[2], al];
    let b = border.map(f32::from);
    // (x, colour) vertices of the LineStrip, ortho 0..1 over 128 texels; alpha of the track colour is 180
    let stops: [(f32, Rgba); 8] = [
        (-0.5, [0.0; 4]),
        (0.0, [0.0; 4]),
        (5.0 / 64.0 - w, [0.0, 0.0, 0.0, 64.0]),
        (5.0 / 64.0 + w, a(b, 255.0)),
        (0.1875 - w, a(b, 255.0)),
        (0.1875 + w, a(inner, 180.0)),
        (1.0, a(outer, 180.0)),
        (1.5, a(outer, 180.0)),
    ];
    let mut tex = [[0.0; 4]; TEX_W];
    for (i, t) in tex.iter_mut().enumerate() {
        let x = (i as f32 + 0.5) / TEX_W as f32;
        let k = stops.windows(2).position(|p| x <= p[1].0).unwrap_or(6);
        let (x0, c0) = stops[k];
        let (x1, c1) = stops[k + 1];
        let f = ((x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        for j in 0..4 {
            t[j] = c0[j] + (c1[j] - c0[j]) * f;
        }
    }
    tex
}

fn sample(tex: &[Rgba; TEX_W], u: f32) -> Rgba {
    let p = (u * TEX_W as f32 - 0.5).clamp(0.0, (TEX_W - 1) as f32);
    let (i, f) = (p.floor() as usize, p.fract());
    let j = (i + 1).min(TEX_W - 1);
    let mut o = [0.0; 4];
    for k in 0..4 {
        o[k] = tex[i][k] + (tex[j][k] - tex[i][k]) * f;
    }
    o
}

fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let l2 = vx * vx + vy * vy;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / l2).clamp(0.0, 1.0)
    };
    ((p.0 - a.0 - t * vx).powi(2) + (p.1 - a.1 - t * vy).powi(2)).sqrt()
}

/// Colour of the body at pixel `p` (same units as `path`/`radius`), or None outside the mesh.
pub fn body_pixel(
    tex: &[Rgba; TEX_W],
    path: &[(f32, f32)],
    radius: f32,
    p: (f32, f32),
) -> Option<Rgba> {
    let d = match path {
        [] => return None,
        [a] => ((p.0 - a.0).powi(2) + (p.1 - a.1).powi(2)).sqrt(),
        _ => path
            .windows(2)
            .map(|s| dist_to_segment(p, s[0], s[1]))
            .fold(f32::MAX, f32::min),
    };
    (d <= radius).then(|| sample(tex, 1.0 - d / radius))
}

/// Snaking in: the path cut `len` along its length, the last segment shortened to end exactly there.
pub fn snake(path: &[(f32, f32)], len: f32) -> Vec<(f32, f32)> {
    let mut out = vec![path[0]];
    let mut left = len;
    for w in path.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        if d >= left {
            let k = if d > 0.0 { left / d } else { 0.0 };
            out.push((
                w[0].0 + (w[1].0 - w[0].0) * k,
                w[0].1 + (w[1].1 - w[0].1) * k,
            ));
            return out;
        }
        out.push(w[1]);
        left -= d;
    }
    out
}

/// Snaking out: the path from `from` along its length to `to`.
pub fn sub_path(path: &[(f32, f32)], from: f32, to: f32) -> Vec<(f32, f32)> {
    let mut rev = snake(path, to);
    rev.reverse();
    let len: f32 = rev
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum();
    let mut out = snake(&rev, (len - from).max(0.0));
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_path_cuts_both_ends() {
        let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        assert_eq!(
            sub_path(&p, 5.0, 15.0),
            vec![(5.0, 0.0), (10.0, 0.0), (10.0, 5.0)]
        );
        assert_eq!(sub_path(&p, 20.0, 20.0), vec![(10.0, 10.0), (10.0, 10.0)]);
    }

    #[test]
    fn snake_cuts_at_length() {
        let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        assert_eq!(snake(&p, 15.0), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 5.0)]);
        assert_eq!(snake(&p, 50.0), p.to_vec());
        assert_eq!(snake(&p, 0.0), vec![(0.0, 0.0), (0.0, 0.0)]);
    }

    #[test]
    fn profile() {
        let tex = gradient([18, 124, 255], [255, 255, 255], 123.0);
        let path = [(0.0, 0.0), (300.0, 0.0)];
        let at = |d: f32| body_pixel(&tex, &path, 123.0, (150.0, d)).unwrap();
        let centre = at(0.0);
        assert!(centre[3] > 179.0 && centre[3] <= 180.0 && centre[2] > 250.0); // lightened track colour, alpha 180
        let border = at(123.0 * 0.87); // u = 0.13: white border, opaque (screenshot: border spans d/r 0.81..0.92)
        assert!(border[0] > 250.0 && border[3] > 250.0);
        assert!(at(123.0 * 0.5)[0] < centre[0]); // darker toward the edge than the centre
        assert!(body_pixel(&tex, &path, 123.0, (150.0, 124.0)).is_none());
        assert!(body_pixel(&tex, &path, 123.0, (-100.0, 0.0)).is_some()); // round cap
        assert!(body_pixel(&tex, &path, 123.0, (-124.0, 0.0)).is_none());
    }
}
