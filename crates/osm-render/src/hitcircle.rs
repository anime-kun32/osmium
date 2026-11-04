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
    if t <= t0 { a } else if t >= t1 || t1 == t0 { b } else { a + (b - a) * (t - t0) as f32 / (t1 - t0) as f32 }
}

/// Easing is the default (0 = linear) for every transform here.
pub fn circle_frame(start: i32, preempt: i32, hidden: bool, t: i32) -> CircleFrame {
    let t0 = start - preempt;
    // Hidden: fade in over [t0, start-0.6*preempt], then fade out 1->0 over [start-0.6*preempt, start-0.3*preempt]
    let body_alpha = if hidden {
        let (a, b) = (start - (preempt as f64 * 0.6) as i32, start - (preempt as f64 * 0.3) as i32);
        lerp(0.0, 1.0, t0, a, t) * lerp(1.0, 0.0, a, b, t)
    } else { lerp(0.0, 1.0, t0, t0 + FADE_IN, t) };
    CircleFrame {
        body_alpha,
        approach_alpha: lerp(0.0, 0.9, t0, start.min(t0 + FADE_IN * 2), t),
        approach_scale: lerp(4.0, 1.0, t0, start, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline() {
        let f = circle_frame(1000, 600, false, 400); // spawn
        assert_eq!((f.body_alpha, f.approach_alpha, f.approach_scale), (0.0, 0.0, 4.0));
        let f = circle_frame(1000, 600, false, 600); // 200 ms in: body half faded; approach runs over min(start, spawn+800)=600 ms: alpha 0.9/3, scale 4-3/3
        assert!((f.body_alpha - 0.5).abs() < 1e-6 && (f.approach_alpha - 0.3).abs() < 1e-6 && (f.approach_scale - 3.0).abs() < 1e-6);
        let f = circle_frame(1000, 600, false, 1000); // on time
        assert_eq!((f.body_alpha, f.approach_alpha, f.approach_scale), (1.0, 0.9, 1.0));
        assert_eq!(circle_frame(1000, 600, true, 640).body_alpha, 1.0); // hidden: fully in at start - 0.6*preempt = 640
        assert_eq!(circle_frame(1000, 600, true, 820).body_alpha, 0.0); // ...and gone at start - 0.3*preempt = 820
    }
}
