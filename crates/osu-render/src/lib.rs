//! Software playfield renderer: beatmap + song time -> 0x00RRGGBB pixel buffer. No GPU/window dependency, so it is testable headless.
//! Visual rules (approach circle 4x -> 1x over preempt, fade in over fade_in) follow stable's behaviour only loosely: this is a skeleton, not a port.
pub mod hitcircle;
pub mod skinned;
pub mod slider_body;
use osu_beatmap::{difficulty, slider::SliderInfo, stacking, Beatmap, Kind};

const BG: u32 = 0x00_10_10_18;
// shortcut: stable's default combo colours not extracted; these are placeholders until read from the skin defaults.
const DEFAULT_COLOURS: [(u8, u8, u8); 4] = [(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)];

struct Obj { x: f32, y: f32, start: i32, end: i32, colour: (u8, u8, u8), combo_no: i32, slider: Option<SliderInfo> }

pub struct Scene { objs: Vec<Obj>, /// (time, score after, combo after) under perfect play
    timeline: Vec<(i32, i32, i32)>, mods: i32, span: (i32, i32), preempt: i32, fade_in: i32, radius: f32, stack_offset: f32 }

/// Score/combo checkpoints if every object is hit perfectly (no replay yet).
/// shortcut: slider pieces (head/tick/repeat/end) are flat 30/10/30/30 and the 300 final uses the combo bonus — my reading of stable, unverified; spinners score 0.
fn perfect_timeline(bm: &Beatmap, objs: &[Obj], hp: f32, od: f32, cs: f32, mods: i32) -> Vec<(i32, i32, i32)> {
    use osu_beatmap::score;
    let dm = score::difficulty_multiplier(hp, od, cs, bm.hit_objects.len() as i32, score::drain_seconds(bm));
    let mm = score::mod_multiplier(mods, false);
    let (mut sc, mut combo) = (0, 0);
    let mut ev: Vec<(i32, i32, i32)> = Vec::new(); // (time, flat points, combo+1 count)
    for o in objs {
        match &o.slider {
            Some(sl) => {
                ev.push((o.start, 30, 1));
                let span = (sl.end_time - sl.start) as f32 / sl.slides as f32;
                let pass_of = |p: i32| (((p - sl.start) as f32 / span) as i32).min(sl.slides - 1);
                for (i, &p) in sl.score_points.iter().enumerate() {
                    // the last point of each pass is the repeat / end (30), the others are ticks (10)
                    let last = sl.score_points.get(i + 1).map_or(true, |&q| pass_of(q) != pass_of(p));
                    ev.push((p, if last { 30 } else { 10 }, 1));
                }
                ev.push((o.end, -300, 1)); // marker: final 300 with combo bonus, resolved below
            }
            None if o.end == o.start => ev.push((o.start, -300, 1)),
            None => {}
        }
    }
    ev.sort_by_key(|e| e.0);
    ev.into_iter().map(|(t, pts, _)| {
        let add = if pts == -300 { score::hit_score(300, combo, dm, mm) } else { pts };
        sc += add; combo += 1;
        (t, sc, combo)
    }).collect()
}

impl Scene {
    pub fn new(bm: &Beatmap, mods: i32) -> Self {
        let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
        let df = difficulty::compute(d("CircleSize", 5.0), d("OverallDifficulty", 5.0), bm.difficulty.get("ApproachRate").copied().unwrap_or(d("OverallDifficulty", 5.0)), d("SliderMultiplier", 1.4), d("SliderTickRate", 1.0), mods);
        let stacks = stacking::stack_heights(bm, mods);
        let colours: Vec<(u8, u8, u8)> = (1..=8).filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied()).collect();
        let colours = if colours.is_empty() { DEFAULT_COLOURS.to_vec() } else { colours };
        let (mut ci, mut n) = (0usize, 0);
        let objs: Vec<Obj> = bm.hit_objects.iter().enumerate().map(|(i, h)| {
            if h.new_combo || i == 0 { ci = (ci + 1 + h.combo_skip as usize) % colours.len(); n = 1 } else { n += 1 }
            let off = stacks[i] as f32 * (df.circle_radius as f32 / 10.0);
            let slider = SliderInfo::new(bm, i);
            let end = match &h.kind { Kind::Slider { .. } => slider.as_ref().map_or(h.time, |s| s.end_time), Kind::Spinner { end_time } | Kind::Hold { end_time } => *end_time, Kind::Circle => h.time };
            Obj { x: h.x as f32 - off, y: h.y as f32 - off, start: h.time, end, colour: colours[(ci + colours.len() - 1) % colours.len()], combo_no: n, slider }
        }).collect();
        let timeline = perfect_timeline(bm, &objs, d("HPDrainRate", 5.0) as f32, d("OverallDifficulty", 5.0) as f32, d("CircleSize", 5.0) as f32, mods);
        let span = (objs.first().map_or(0, |o| o.start), objs.iter().map(|o| o.end).max().unwrap_or(0));
        Self { objs, timeline, mods, span, preempt: df.preempt, fade_in: df.fade_in, radius: df.circle_radius as f32, stack_offset: 0.0 }
    }

    /// (score, combo) under perfect play at song time `t`.
    pub fn score_at(&self, t: i32) -> i32 { self.timeline.iter().take_while(|e| e.0 <= t).last().map_or(0, |e| e.1) }

    /// (combo, time of the last increment) under perfect play.
    pub fn combo_at(&self, t: i32) -> (i32, i32) { self.timeline.iter().take_while(|e| e.0 <= t).last().map_or((0, i32::MIN), |e| (e.2, e.0)) }

    /// Render the playfield at song time `t` (ms) into a `w*h` buffer.
    pub fn render(&self, t: i32, w: usize, h: usize) -> Vec<u32> {
        let mut buf = vec![BG; w * h];
        let s = (w as f32 / 640.0).min(h as f32 / 480.0);
        let (ox, oy) = ((w as f32 - 512.0 * s) / 2.0, (h as f32 - 384.0 * s) / 2.0);
        let r = self.radius * s;
        let _ = self.stack_offset;
        for o in self.objs.iter().rev() {
            let fade_out = if o.slider.is_some() || o.end > o.start { 200 } else { 150 };
            if t < o.start - self.preempt || t > o.end + fade_out { continue; }
            let a_in = ((t - (o.start - self.preempt)) as f32 / self.fade_in.max(1) as f32).clamp(0.0, 1.0);
            let a_out = if t > o.end { 1.0 - (t - o.end) as f32 / fade_out as f32 } else { 1.0 };
            let alpha = a_in * a_out;
            let c = rgb(o.colour);
            if let Some(sl) = &o.slider {
                // body: stamp discs along the polyline
                for seg in sl.path.windows(2) {
                    let (a, b) = (seg[0], seg[1]);
                    let n = (((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt() * s).ceil().max(1.0) as i32;
                    for i in 0..=n {
                        let f = i as f32 / n as f32;
                        disc(&mut buf, w, h, ox + (a.0 + (b.0 - a.0) * f) * s, oy + (a.1 + (b.1 - a.1) * f) * s, r * 0.9, 0x00_30_30_40, alpha * 0.8);
                    }
                }
                if t >= o.start && t <= o.end {
                    let p = sl.position_at(t);
                    disc(&mut buf, w, h, ox + p.0 * s, oy + p.1 * s, r, 0x00_ff_ff_ff, 0.5);
                }
            }
            let (cx, cy) = (ox + o.x * s, oy + o.y * s);
            if o.end == o.start || o.slider.is_some() {
                disc(&mut buf, w, h, cx, cy, r, c, alpha);
                ring(&mut buf, w, h, cx, cy, r, (r * 0.08).max(1.0), 0x00_ff_ff_ff, alpha);
            }
            if t < o.start {
                let k = 1.0 + 3.0 * (o.start - t) as f32 / self.preempt as f32;
                ring(&mut buf, w, h, cx, cy, r * k, (r * 0.06).max(1.0), c, alpha);
            }
            let _ = o.combo_no; // shortcut: combo numbers need a font; not drawn yet
        }
        buf
    }
}

fn rgb(c: (u8, u8, u8)) -> u32 { (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32 }

fn blend(dst: u32, src: u32, a: f32) -> u32 {
    let m = |sh: u32| { let d = ((dst >> sh) & 255) as f32; let s = ((src >> sh) & 255) as f32; (d + (s - d) * a) as u32 & 255 };
    m(16) << 16 | m(8) << 8 | m(0)
}

fn disc(buf: &mut [u32], w: usize, h: usize, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
    for y in ((cy - r).floor().max(0.0) as usize)..=((cy + r).ceil().min(h as f32 - 1.0) as usize) {
        for x in ((cx - r).floor().max(0.0) as usize)..=((cx + r).ceil().min(w as f32 - 1.0) as usize) {
            if (x as f32 - cx).powi(2) + (y as f32 - cy).powi(2) <= r * r { buf[y * w + x] = blend(buf[y * w + x], c, a) }
        }
    }
}

fn ring(buf: &mut [u32], w: usize, h: usize, cx: f32, cy: f32, r: f32, th: f32, c: u32, a: f32) {
    let ro = r + th / 2.0;
    for y in ((cy - ro).floor().max(0.0) as usize)..=((cy + ro).ceil().min(h as f32 - 1.0) as usize) {
        for x in ((cx - ro).floor().max(0.0) as usize)..=((cx + ro).ceil().min(w as f32 - 1.0) as usize) {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            if (d - r).abs() <= th / 2.0 { buf[y * w + x] = blend(buf[y * w + x], c, a) }
        }
    }
}

/// Binary PPM (P6) bytes, for viewing/diffing frames without a window.
pub fn to_ppm(buf: &[u32], w: usize, h: usize) -> Vec<u8> {
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    for p in buf { out.extend([(p >> 16) as u8, (p >> 8) as u8, *p as u8]) }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bm() -> Beatmap {
        osu_beatmap::parse("osu file format v14\n[General]\nStackLeniency: 0.7\n[Difficulty]\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\nSliderMultiplier:1\nSliderTickRate:1\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n256,192,2000,1,0,0:0:0:0:\n100,100,3000,2,0,L|200:100,1,100\n")
    }

    #[test]
    fn circle_visible_only_in_window() {
        let s = Scene::new(&bm(), 0);
        let (w, h) = (640, 480);
        let centre = 240 * w + 320; // playfield centre = (256,192) at scale 1
        assert_eq!(s.render(0, w, h)[centre], BG, "before preempt");
        assert_ne!(s.render(1800, w, h)[centre], BG, "visible");
        assert_eq!(s.render(2500, w, h)[centre], BG, "after fade out");
    }

    #[test]
    fn slider_body_and_ball_drawn() {
        let s = Scene::new(&bm(), 0);
        let (w, h) = (640, 480);
        let f = s.render(3500, w, h); // mid-slide: path (100,100)->(200,100); playfield offset (64,48)
        assert_ne!(f[(48 + 100) * w + 64 + 150], BG);
        assert!(s.render(500, w, h).iter().all(|&p| p == BG), "nothing before the first preempt");
    }

    #[test]
    fn ppm_header() {
        assert!(to_ppm(&[0; 6], 3, 2).starts_with(b"P6\n3 2\n255\n"));
    }
}
