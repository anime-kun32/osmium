//! Standard hit circle sprite timeline, ported from the std HitCircle class.
//! `preempt` comes from the difficulty; the fade-in constant is 400 ms.
//! The post-hit/miss fade-out and judgement sprites live in the renderer (`skinned.rs`).

const FADE_IN: i32 = 400;

pub struct CircleFrame {
    /// Alpha of `hitcircle`, `hitcircleoverlay` and the number (all share the same fade).
    pub body_alpha: f32,
    /// `approachcircle` alpha / scale (colour = combo colour). Not drawn under Hidden once any object precedes it.
    pub approach_alpha: f32,
    pub approach_scale: f32,
}

fn lerp(a: f32, b: f32, t0: i32, t1: i32, t: i32) -> f32 {
    if t <= t0 {
        a
    } else if t >= t1 || t1 == t0 {
        b
    } else {
        a + (b - a) * (t - t0) as f32 / (t1 - t0) as f32
    }
}

/// Easing is the default (0 = linear) for every transform here.
pub fn circle_frame(start: i32, preempt: i32, hidden: bool, t: i32) -> CircleFrame {
    let t0 = start - preempt;
    // Hidden: fade in over [t0, start-0.6*preempt], then fade out 1->0 over [start-0.6*preempt, start-0.3*preempt]
    let body_alpha = if hidden {
        let (a, b) = (
            start - (preempt as f64 * 0.6) as i32,
            start - (preempt as f64 * 0.3) as i32,
        );
        lerp(0.0, 1.0, t0, a, t) * lerp(1.0, 0.0, a, b, t)
    } else {
        lerp(0.0, 1.0, t0, t0 + FADE_IN, t)
    };
    CircleFrame {
        body_alpha,
        approach_alpha: lerp(0.0, 0.9, t0, start.min(t0 + FADE_IN * 2), t),
        approach_scale: lerp(4.0, 1.0, t0, start, t),
    }
}

/// Alpha of a circle sprite at `t` once it was judged at `e`: stable adds a fade `from` -> 0 over `len` ms from `e`, but the first
/// active fade of a sprite wins, so the fade-in (`fade_in`, its value at `t`) keeps running until `fade_in_end` (inclusive).
pub fn armed_alpha(fade_in_end: i32, fade_in: f32, e: i32, from: f32, len: i32, t: i32) -> f32 {
    if t <= fade_in_end {
        fade_in
    } else {
        from * (1.0 - ((t - e) as f32 / len as f32).clamp(0.0, 1.0))
    }
}

/// Target Practice's circle at `t`: (alpha, scale), None once it's gone. It fades in like a hit circle while growing 0.5 → 1 until its
/// time. Unjudged it fades over the 100 → 50 windows (`windows`); a hit leaves it as it is until its time (no hit animation), a miss fades
/// it out over 60 ms. Hidden: in by start − 0.6·preempt, out by start − 0.3·preempt, and a hit takes that fade-out away.
pub fn target_frame(
    start: i32,
    preempt: i32,
    hidden: bool,
    windows: (i32, i32),
    result: Option<(i32, bool)>,
    t: i32,
) -> Option<(f32, f32)> {
    let t0 = start - preempt;
    if t < t0 {
        return None;
    }
    let scale = lerp(0.5, 1.0, t0, start, t);
    let fade_end = if hidden {
        start - (preempt as f64 * 0.6) as i32
    } else {
        t0 + FADE_IN
    };
    let fade_in = lerp(0.0, 1.0, t0, fade_end, t);
    let unhit = |x: i32| {
        circle_frame(start, preempt, hidden, x).body_alpha
            * if hidden {
                1.0
            } else {
                lerp(1.0, 0.0, start + windows.0, start + windows.1, x)
            }
    };
    match result {
        Some((_, true)) => (t <= start).then_some((fade_in, scale)),
        Some((e, false)) => (t <= start.max(e + 60)).then(|| {
            (
                armed_alpha(
                    fade_end,
                    fade_in,
                    e,
                    if hidden { 0.0 } else { unhit(e) },
                    60,
                    t,
                ),
                scale,
            )
        }),
        None => (t <= if hidden { start } else { start + windows.1 }).then(|| (unhit(t), scale)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_circle() {
        // half grown and fully faded in halfway, gone at its time after an early hit, fading over the 100 → 50 windows unhit
        assert_eq!(
            target_frame(2000, 1500, false, (100, 150), None, 1250),
            Some((1.0, 0.75))
        );
        assert_eq!(
            target_frame(2000, 1500, false, (100, 150), Some((1950, true)), 2000),
            Some((1.0, 1.0))
        );
        assert_eq!(
            target_frame(2000, 1500, false, (100, 150), Some((1950, true)), 2001),
            None
        );
        assert_eq!(
            target_frame(2000, 1500, false, (100, 150), None, 2125),
            Some((0.5, 1.0))
        );
        assert_eq!(
            target_frame(2000, 1500, false, (100, 150), None, 2151),
            None
        );
        // Hidden: a hit while fading out brings it back
        assert_eq!(
            target_frame(2000, 1500, true, (100, 150), Some((1400, true)), 1500).map(|f| f.0),
            Some(1.0)
        );
    }

    #[test]
    fn judged_fade_waits_for_the_fade_in() {
        // judged at 900 while fading in until 950: still the fade-in's value, then the 60 ms fade already 51 ms in
        assert_eq!(armed_alpha(950, 0.8, 900, 1.0, 60, 940), 0.8);
        assert!((armed_alpha(950, 1.0, 900, 1.0, 60, 951) - 0.15).abs() < 1e-6);
        // a late hit restarts from `from`, whatever the unhit fade had reached
        assert_eq!(armed_alpha(600, 1.0, 1100, 1.0, 240, 1100), 1.0);
        assert_eq!(armed_alpha(600, 1.0, 1100, 0.5, 240, 1220), 0.25);
    }

    #[test]
    fn timeline() {
        let f = circle_frame(1000, 600, false, 400); // spawn
        assert_eq!(
            (f.body_alpha, f.approach_alpha, f.approach_scale),
            (0.0, 0.0, 4.0)
        );
        let f = circle_frame(1000, 600, false, 600); // 200 ms in: body half faded; approach runs over min(start, spawn+800)=600 ms: alpha 0.9/3, scale 4-3/3
        assert!(
            (f.body_alpha - 0.5).abs() < 1e-6
                && (f.approach_alpha - 0.3).abs() < 1e-6
                && (f.approach_scale - 3.0).abs() < 1e-6
        );
        let f = circle_frame(1000, 600, false, 1000); // on time
        assert_eq!(
            (f.body_alpha, f.approach_alpha, f.approach_scale),
            (1.0, 0.9, 1.0)
        );
        assert_eq!(circle_frame(1000, 600, true, 640).body_alpha, 1.0); // hidden: fully in at start - 0.6*preempt = 640
        assert_eq!(circle_frame(1000, 600, true, 820).body_alpha, 0.0); // ...and gone at start - 0.3*preempt = 820
    }
}
