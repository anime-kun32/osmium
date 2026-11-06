//! Storyboard / video drawing. Sprite managers: background (the video, then the Background layer),
//! foreground (Fail / Pass / Foreground, sorted by depth = file order, then the `masking-border` pillarbox for 4:3 storyboards) and
//! overlay (above the hit objects). Sprites are "field 3": storyboard (x, y) -> screen (x·r + (W − 640r)/2, y·r), r = H/480, texture
//! pixels at r each (case 3); quads use |scale| around the origin and flips only mirror the texture.
//! 4:3 storyboards are scissored to the 640x480 area.
//! Colour = colour·(1 − dim) (the storyboard dim, unlike the background's eased darkness); layer alpha eases 0 -> 1 by 0.07 per 60 Hz frame
//! once loaded. Fail sprites only show while failing, Pass sprites while passing.
use crate::draw::Cmd;
use crate::video::Video;
use osm_assets::{Found, Image, SkinLookup};
use osm_beatmap::storyboard::{HitSound, Layer, Storyboard, TriggerKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `rel` under `dir`, each component matched case-insensitively (maps are made on Windows).
pub fn find_ci(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty() && *s != ".") {
        let exact = p.join(part);
        p = if exact.exists() { exact } else {
            std::fs::read_dir(&p).ok()?.flatten().find(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(part)))?.path()
        };
    }
    Some(p)
}

fn load_image(path: &Path) -> Option<Image> {
    let b = std::fs::read(path).ok()?;
    osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))
}

/// The beatmap's video sprite: field 4, Centre, scale 640 / width, fades in over the first second
/// from its start and out over its last.
pub struct VideoSprite { pub video: Video, pub start: i32, pub offset: (f32, f32) }

impl VideoSprite {
    fn end(&self) -> i32 { self.start + self.video.duration as i32 }
    /// The video's alpha at `t` (its two Fade transforms; hidden outside [start, end]).
    pub fn alpha(&self, t: i32) -> f32 {
        if t < self.start || t > self.end() { return 0.0 }
        ((t - self.start) as f32 / 1000.0).min(1.0).min((self.end() - t) as f32 / 1000.0)
    }
}

pub struct Board {
    pub sb: Storyboard,
    /// per sprite, per animation frame
    tex: Vec<Vec<Option<Arc<Image>>>>,
    /// sprite indices of the three managers, by depth
    groups: [Vec<usize>; 3],
    pub video: Option<VideoSprite>,
    border: Option<(Arc<Image>, f32)>,
    /// layer alpha, last wall ms
    alpha: f32, last: Option<f64>,
    /// Visual Settings' Storyboard toggle (live), Video toggle
    pub enabled: bool, pub video_on: bool,
    /// Player's pass state (true at the start); `pass_seen`: the first state was handed over
    pub passing: bool, pass_seen: bool,
    /// judge events / hit sounds handled for the triggers
    seen: usize, sched: osm_audio::Scheduler, nobank: osm_audio::Bank<'static>,
}

impl Board {
    /// Loads every texture up front. `video`: the Video option and Visual Settings allow it. `skin_dir`: the user skin for `UseSkinSprites`
    /// (shortcut: without the built-in skin behind it); `border`: the skin's `masking-border`.
    pub fn new(sb: Storyboard, bm: &osm_beatmap::Beatmap, dir: &Path, skin_dir: Option<PathBuf>, border: Option<Found>, video: bool) -> Self {
        let skin = SkinLookup { beatmap_dir: None, skin_dir, builtin: &[], hires: true };
        let mut cache: std::collections::HashMap<String, Option<Arc<Image>>> = Default::default();
        let mut get = |rel: String| cache.entry(rel.clone()).or_insert_with(|| {
            find_ci(dir, &rel).and_then(|p| load_image(&p)).or_else(|| sb.skin_sprites.then(|| skin.find(rel.rsplit_once('.').map_or(&rel, |r| r.0)).map(|f| f.img)).flatten()).map(Arc::new)
        }).clone();
        let tex = sb.sprites.iter().map(|s| match &s.anim {
            // frame i: every '.' of the path gets the index in front (ctor: Replace(".", i + "."))
            Some(a) => (0..a.frames.max(0)).map(|i| get(s.path.replace('.', &format!("{i}.")))).collect(),
            None => vec![get(s.path.clone())],
        }).collect();
        let mut groups: [Vec<usize>; 3] = Default::default();
        for (i, s) in sb.sprites.iter().enumerate() { groups[match s.layer { Layer::Background => 0, Layer::Overlay => 2, _ => 1 }].push(i) }
        for g in &mut groups { g.sort_by(|&a, &b| sb.sprites[a].depth.total_cmp(&sb.sprites[b].depth)) }
        let video = sb.videos.first().filter(|_| video).and_then(|v| Some(VideoSprite { video: Video::open(&find_ci(dir, &v.path)?)?, start: v.start, offset: v.offset }));
        let border = border.map(|f| { let s = f.scale as f32; (Arc::new(f.img), s) });
        Self { sb, tex, groups, video, border, alpha: 0.0, last: None, enabled: true, video_on: true, passing: true, pass_seen: false, seen: 0, sched: osm_audio::Scheduler::new(bm), nobank: osm_audio::Bank::new(None, None, &[]) }
    }

    /// Per-frame: the layer alpha (0.07 per 60 Hz frame toward 1 while enabled) and the triggers fired by new judge events
    /// (HitObjectHit on results with score, HitSound on every played hit sound).
    pub fn step(&mut self, now: f64, bm: &osm_beatmap::Beatmap, events: &[osm_beatmap::judge::Event]) {
        let k = self.last.map_or(1.0, |l| ((now - l) / (1000.0 / 60.0)).clamp(0.0, 10.0)) as f32;
        self.last = Some(now);
        let want = if self.enabled { 1.0 } else { 0.0 };
        if self.alpha != want { self.alpha = (self.alpha + if want < self.alpha { -0.07 } else { 0.07 } * k).clamp(0.0, 1.0) }
        if !self.sb.sprites.iter().any(|s| !s.triggers.is_empty()) { return }
        use osm_beatmap::judge::Part;
        let new = &events[self.seen.min(events.len())..];
        self.seen = events.len();
        // results with a judgement (the hit handler)
        let hits: Vec<i32> = new.iter().filter(|e| (256..=1028).contains(&e.code) && matches!(e.part, Part::Circle | Part::Final | Part::Spin)).map(|e| e.t).collect();
        let sounds: Vec<(i32, HitSound)> = self.sched.poll_mix(bm, &self.nobank, events).sounds.into_iter()
            .map(|(t, sound, set, add, custom)| (t as i32, HitSound { sound, set, add, custom })).collect();
        for s in &mut self.sb.sprites {
            for i in 0..s.triggers.len() {
                match &s.triggers[i].kind {
                    TriggerKind::HitObjectHit => for &t in &hits { s.fire(i, t, false) },
                    k @ TriggerKind::HitSound { .. } => {
                        let fire: Vec<i32> = sounds.iter().filter(|(_, h)| k.matches(h)).map(|x| x.0).collect();
                        for t in fire { s.fire(i, t, false) }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Pass state change: Passing / Failing triggers fire. Stable's storyboard starts out "not passing", so the first state, passing,
    /// already counts as a change and fires the Passing triggers.
    pub fn set_passing(&mut self, passing: bool, t: i32) {
        let first = !std::mem::replace(&mut self.pass_seen, true);
        if passing == self.passing && !(first && passing) { return }
        self.passing = passing;
        for s in &mut self.sb.sprites {
            for i in 0..s.triggers.len() {
                if s.triggers[i].kind == if passing { TriggerKind::Passing } else { TriggerKind::Failing } { s.fire(i, t, true) }
            }
        }
    }

    /// Every texture the board can draw (sprites, animation frames, the masking border).
    pub fn images(&self) -> impl Iterator<Item = &Arc<Image>> { self.tex.iter().flatten().flatten().chain(self.border.as_ref().map(|b| &b.0)) }

    /// Any sprite to draw, with the storyboard on.
    pub fn shown(&self) -> bool { self.enabled && self.sb.has_sprites() }

    /// The 4:3 area in screen px.
    fn area(w: f32, h: f32) -> [f32; 4] { let r = h / 480.0; let x = ((w - 640.0 * r) / 2.0).floor(); [x, 0.0, x + (640.0 * r).ceil(), (480.0 * r).ceil()] }

    /// Draw list of manager `g` (0 background, 1 foreground, 2 overlay) at song time `t`, `dark` = storyboard dim / 100.
    pub fn layer(&mut self, g: usize, t: i32, w: f32, h: f32, dark: f32) -> Vec<Cmd> {
        let mut out = vec![];
        if self.alpha <= 0.0 { return out }
        let r = h / 480.0;
        let ox = (w - 640.0 * r) / 2.0;
        for &i in &self.groups[g] {
            let s = &mut self.sb.sprites[i];
            if s.layer == Layer::Fail && self.passing || s.layer == Layer::Pass && !self.passing { continue }
            if !s.update(t) { continue }
            let f = s.frame(t);
            let Some(Some(img)) = self.tex[i].get(f) else { continue };
            let st = s.st;
            let (sx, sy) = (st.scale.max(0.0) * st.vscale.0.abs() * r, st.scale.max(0.0) * st.vscale.1.abs() * r);
            let (qw, qh) = (img.w as f32 * sx, img.h as f32 * sy);
            if qw == 0.0 || qh == 0.0 { continue }
            let (fx, fy) = s.origin.frac();
            // quad centre relative to the origin point, rotated with it
            let (dx, dy) = ((0.5 - fx) * qw, (0.5 - fy) * qh);
            let (sn, cs) = st.rot.sin_cos();
            let (px, py) = (st.pos.0 * r + ox, st.pos.1 * r);
            let mut uv = [0.0, 0.0, 1.0, 1.0];
            if st.flip_h() { uv.swap(0, 2) }
            if st.flip_v() { uv.swap(1, 3) }
            // alpha byte: stable's unclamped `(byte)(alpha · layer alpha · 255)` keeps the low 8 bits, so a fade above 1 wraps
            // (1.5 → 382 → 126); colour darkened toward black by the dim
            let a = (st.alpha * self.alpha * 255.0) as i32 as u8 as f32 / 255.0;
            out.push(Cmd::Sprite { img: img.clone(), cx: px + dx * cs - dy * sn, cy: py + dx * sn + dy * cs, w: qw, h: qh, ang: st.rot, uv,
                tint: st.colour.map(|c| (c as f32 * (1.0 - dark)).clamp(0.0, 255.0).floor() / 255.0), alpha: a, additive: st.additive });
        }
        if g == 1 && !self.sb.widescreen && self.shown() {
            // `masking-border` (field 7, x from the centre): TopRight at −319.5 and a mirrored TopLeft copy at +319.5, scale
            // (k, 768 / height) in 1.6-per-pixel units, k widening it for screens over ~16:9
            if let Some((img, sc)) = &self.border {
                let vw = w / r;
                let k = 1.0 + (vw * 1.6 / 2.0 - 172.0 - 512.0).max(0.0) / 170.0;
                let (bw, bh) = (img.w as f32 / sc * k * r / 1.6, h);
                let tint = [1.0 - dark; 3];
                for (x0, uv) in [(w / 2.0 - 319.5 * r - bw, [0.0, 0.0, 1.0, 1.0]), (w / 2.0 + 319.5 * r, [1.0, 0.0, 0.0, 1.0])] {
                    out.push(Cmd::Sprite { img: img.clone(), cx: x0 + bw / 2.0, cy: bh / 2.0, w: bw, h: bh, ang: 0.0, uv, tint, alpha: self.alpha, additive: false });
                }
            }
        }
        if !self.sb.widescreen && !out.is_empty() {
            out.insert(0, Cmd::Clip(Some(Self::area(w, h))));
            out.push(Cmd::Clip(None));
        }
        out
    }

    /// The video's draw command at `t` (darkened by `dark`), and its alpha (which takes brightness off the background image).
    pub fn video(&mut self, t: i32, w: f32, h: f32, dark: f32) -> (Option<Cmd>, f32) {
        let Some(v) = self.video.as_mut().filter(|_| self.video_on) else { return (None, 0.0) };
        let a = v.alpha(t);
        if a <= 0.0 { return (None, 0.0) }
        let Some(img) = v.video.frame((t - v.start) as f64) else { return (None, a) };
        let r = h / 480.0;
        let s = 640.0 / v.video.w as f32 * r;
        (Some(Cmd::Sprite { cx: w / 2.0 + v.offset.0 * r, cy: h / 2.0 + v.offset.1 * r, w: img.w as f32 * s, h: img.h as f32 * s, img, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0 - dark; 3], alpha: a, additive: false }), a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field3_mapping_clip_and_layers() {
        let sb = osm_beatmap::storyboard::parse("[Events]\nSprite,Foreground,TopLeft,\"a.png\",320,240\n F,0,0,1000,1,1\n S,0,0,1000,2,2\nSprite,Fail,Centre,\"a.png\",0,0\n F,0,0,1000,1,1\n", None);
        let mut b = Board::new(sb, &osm_beatmap::Beatmap::default(), Path::new("/nonexistent"), None, None, false);
        b.tex = vec![vec![Some(Arc::new(Image { w: 10, h: 20, rgba: vec![255; 800] }))]; 2];
        b.alpha = 1.0;
        assert_eq!(b.images().count(), 2, "every sprite's texture is uploaded at load");
        let cmds = b.layer(1, 500, 1280.0, 720.0, 0.5);
        // 4:3 storyboard: scissored to the centre 960x720; the Fail sprite is hidden while passing
        assert!(matches!(cmds.first(), Some(Cmd::Clip(Some([160.0, 0.0, 1120.0, 720.0])))) && matches!(cmds.last(), Some(Cmd::Clip(None))));
        assert_eq!(cmds.len(), 3);
        let Cmd::Sprite { cx, cy, w, h, tint, .. } = &cmds[1] else { panic!() };
        // (320, 240) -> (640, 360) on a 1280x720 screen, TopLeft origin, scale 2 at 1.5 px per unit
        assert_eq!((*cx, *cy, *w, *h), (640.0 + 15.0, 360.0 + 30.0, 30.0, 60.0));
        assert!((tint[0] - 127.0 / 255.0).abs() < 1e-6, "colour × (1 − dim), truncated");
        b.passing = false;
        assert_eq!(b.layer(1, 500, 1280.0, 720.0, 0.0).len(), 4, "failing: the Fail sprite shows");
    }

    #[test]
    fn passing_fires_at_the_start_and_fades_above_one_wrap() {
        let sb = osm_beatmap::storyboard::parse("[Events]\nSprite,Foreground,TopLeft,\"a.png\",0,0\n F,0,0,1000,1.5\n T,Passing\n  S,0,0,100,2\n", None);
        let mut b = Board::new(sb, &osm_beatmap::Beatmap::default(), Path::new("/nonexistent"), None, None, false);
        b.tex = vec![vec![Some(Arc::new(Image { w: 10, h: 10, rgba: vec![255; 400] }))]];
        b.alpha = 1.0;
        b.set_passing(true, 0);
        assert!(b.sb.sprites[0].cmds.iter().any(|c| c.kind == osm_beatmap::storyboard::SCALE), "the first (passing) state fires Passing");
        let cmds = b.layer(1, 500, 640.0, 480.0, 0.0);
        let Some(Cmd::Sprite { alpha, .. }) = cmds.get(1) else { panic!() };
        assert_eq!(*alpha, 126.0 / 255.0, "alpha 1.5 → byte 382 & 255");
    }
}
