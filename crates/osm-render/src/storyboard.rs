//! Storyboard / video drawing. Sprite managers: background (the video, then the Background layer),
//! foreground (Fail / Pass / Foreground, sorted by depth = file order, then the `masking-border` pillarbox for 4:3 storyboards) and
//! overlay (above the hit objects). Sprites are "field 3": storyboard (x, y) -> screen (x·r + (W − 640r)/2, y·r), r = H/480, texture
//! pixels at r each (case 3); quads use |scale| around the origin and flips only mirror the texture.
//! 4:3 storyboards are scissored to the 640x480 area.
//! Colour = colour·(1 − dim) (the storyboard dim, unlike the background's eased darkness); layer alpha eases 0 -> 1 by 0.07 per 60 Hz frame
//! once loaded. Fail sprites only show while failing, Pass sprites while passing.
use crate::draw::Cmd;
use crate::video::Video;
use osm_assets::{Found, Image, Resources, SkinLookup};
use osm_beatmap::storyboard::{HitSound, Layer, Storyboard, TriggerKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `rel` under `dir`, each component matched case-insensitively (maps are made on Windows).
pub fn find_ci(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty() && *s != ".") {
        p = if part == ".." {
            p.join(part)
        } else {
            osm_assets::find_ci_name(&p, part)?
        };
    }
    Some(p)
}

fn load_image(path: &Path) -> Option<Image> {
    let b = std::fs::read(path).ok()?;
    // cut to GL_MAX_TEXTURE_SIZE like stable's textures
    osm_assets::decode_any(&b)
}

/// What `UseSkinSprites` adds to the beatmap folder: the user skin (None for Default), the built-in skin (a name with a folder
/// in it is a file under the game's own folder instead), and whether the beatmap skin is off (the beatmap folder then goes last).
pub struct SkinSprites {
    pub skin_dir: Option<PathBuf>,
    pub builtin: &'static [&'static Resources],
    pub game_dir: PathBuf,
    pub beatmap_skin_off: bool,
}

/// A loaded texture: image, its scale (2 = `@2x`, drawn at half size), source flag (4 beatmap, 2 skin, 1 built-in).
type Tex = (Arc<Image>, f32, u8);

/// Stable's texture lookup for storyboard names, over the sources in `mask`: beatmap folder, then skin folder (`@2x` first), then
/// built-in. A name without an extension tries .png then .jpg.
fn lookup(dir: &Path, skin: Option<&SkinSprites>, name: &str, mask: u8) -> Option<Tex> {
    let names: Vec<String> = if name.contains('.') {
        vec![name.to_string()]
    } else {
        [".png", ".jpg"]
            .iter()
            .map(|e| format!("{name}{e}"))
            .collect()
    };
    let file = |root: &Path, f: &str| find_ci(root, f).and_then(|p| load_image(&p)).map(Arc::new);
    if mask & 4 != 0 {
        if let Some(i) = names.iter().find_map(|f| file(dir, f)) {
            return Some((i, 1.0, 4));
        }
    }
    let skin = skin?;
    if let Some(sd) = skin.skin_dir.as_deref().filter(|_| mask & 2 != 0) {
        for f in &names {
            let hi = f.rfind('.').map(|i| format!("{}@2x{}", &f[..i], &f[i..]));
            if let Some(i) = hi.and_then(|h| file(sd, &h)) {
                return Some((i, 2.0, 2));
            }
            if let Some(i) = file(sd, f) {
                return Some((i, 1.0, 2));
            }
        }
    }
    if mask & 1 == 0 {
        return None;
    }
    if name.trim_start_matches('/').contains('/') {
        return file(&skin.game_dir, name).map(|i| (i, 1.0, 1));
    }
    let stem = name.rfind('.').map_or(name, |i| &name[..i]);
    SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: skin.builtin,
        hires: true,
    }
    .find(stem)
    .map(|f| (Arc::new(f.img), f.scale as f32, 1))
}

/// A storyboard sprite's textures (one per animation frame): with `UseSkinSprites` the skin's are tried too, an animation taking
/// `name0.ext`, `name1.ext`, ... from the source frame 0 came from (or the plain name alone when it comes from a more specific
/// source); otherwise, or when nothing was found that way, the beatmap folder's `Replace(".", i + ".")` frame names.
fn sprite_textures(
    dir: &Path,
    skin: Option<&SkinSprites>,
    s: &osm_beatmap::storyboard::Sprite,
) -> Vec<Option<Tex>> {
    // the beatmap skin off drops the beatmap folder from the all-sources lookup
    let all = if skin.is_some_and(|k| k.beatmap_skin_off) {
        3
    } else {
        7
    };
    let beatmap = |n: &str| lookup(dir, skin, n, 4);
    let Some(a) = &s.anim else {
        return vec![skin
            .and_then(|_| lookup(dir, skin, &s.path, all))
            .or_else(|| beatmap(&s.path))];
    };
    if skin.is_some() {
        let frame = |i: usize| match s.path.rfind('.') {
            Some(d) => format!("{}{i}{}", &s.path[..d], &s.path[d..]),
            None => format!("{}{i}", s.path),
        };
        let rank = |src: u8| match src {
            4 => 3,
            2 => 2,
            _ => 1,
        };
        let (first, plain) = (
            lookup(dir, skin, &frame(0), all),
            lookup(dir, skin, &s.path, all),
        );
        match (first, plain) {
            (Some(f), p) if p.as_ref().is_none_or(|p| rank(f.2) >= rank(p.2)) => {
                let src = f.2;
                let mut out = vec![Some(f)];
                while let Some(n) = lookup(dir, skin, &frame(out.len()), src) {
                    out.push(Some(n))
                }
                return out;
            }
            (_, Some(p)) => return vec![Some(p)],
            _ => {}
        }
    }
    (0..a.frames.max(0))
        .map(|i| beatmap(&s.path.replace('.', &format!("{i}."))))
        .collect()
}

/// Stable's scale-to-screen for a `iw`×`ih` background-layer sprite in virtual units (480 high, `vw` wide): wider than 4:3 covers the
/// screen; a 4:3 one fits the height with ScaleMode Letterbox (0), or WidescreenConservative (1) when `fit_43` (a 4:3 storyboard
/// shows), else covers.
pub fn screen_scale(iw: f32, ih: f32, vw: f32, scale_mode: u8, fit_43: bool) -> f32 {
    let (fit, cover) = (480.0 / ih, (480.0 / ih).max(vw / iw));
    if iw / ih > 1.34 {
        cover
    } else {
        match scale_mode {
            0 => fit,
            1 if fit_43 => fit,
            _ => cover,
        }
    }
}

/// The beatmap's video sprite: field 4, Centre, scale 640 / width, fades in over the first second
/// from its start and out over its last.
pub struct VideoSprite {
    pub video: Video,
    pub start: i32,
    pub offset: (f32, f32),
}

impl VideoSprite {
    fn end(&self) -> i32 {
        self.start + self.video.duration as i32
    }
    /// The video's alpha at `t` (its two Fade transforms; hidden outside [start, end]).
    pub fn alpha(&self, t: i32) -> f32 {
        if t < self.start || t > self.end() {
            return 0.0;
        }
        ((t - self.start) as f32 / 1000.0)
            .min(1.0)
            .min((self.end() - t) as f32 / 1000.0)
    }
}

pub struct Board {
    pub sb: Storyboard,
    /// per sprite, per animation frame
    tex: Vec<Vec<Option<Tex>>>,
    /// sprite indices of the three managers, by depth
    groups: [Vec<usize>; 3],
    pub video: Option<VideoSprite>,
    border: Option<(Arc<Image>, f32)>,
    /// layer alpha, last wall ms
    alpha: f32,
    last: Option<f64>,
    /// Visual Settings' Storyboard toggle (live), Video toggle
    pub enabled: bool,
    pub video_on: bool,
    /// Player's pass state (true at the start); `pass_seen`: the first state was handed over
    pub passing: bool,
    pass_seen: bool,
    /// judge events / hit sounds handled for the triggers
    seen: usize,
    sched: osm_audio::Scheduler,
    nobank: osm_audio::Bank<'static>,
}

impl Board {
    /// Loads every texture up front. `video`: the Video option and Visual Settings allow it. `skin`: the other texture sources, used
    /// when the storyboard sets `UseSkinSprites`; `border`: the skin's `masking-border`.
    pub fn new(
        sb: Storyboard,
        bm: &osm_beatmap::Beatmap,
        dir: &Path,
        skin: Option<SkinSprites>,
        border: Option<Found>,
        video: bool,
    ) -> Self {
        let skin = skin.filter(|_| sb.skin_sprites);
        // sprites sharing a file share its textures
        let mut cache: std::collections::HashMap<(String, Option<(i32, bool)>), Vec<Option<Tex>>> =
            Default::default();
        let tex = sb
            .sprites
            .iter()
            .map(|s| {
                cache
                    .entry((s.path.clone(), s.anim.as_ref().map(|a| (a.frames, a.once))))
                    .or_insert_with(|| sprite_textures(dir, skin.as_ref(), s))
                    .clone()
            })
            .collect();
        let mut groups: [Vec<usize>; 3] = Default::default();
        for (i, s) in sb.sprites.iter().enumerate() {
            groups[match s.layer {
                Layer::Background => 0,
                Layer::Overlay => 2,
                _ => 1,
            }]
            .push(i)
        }
        for g in &mut groups {
            g.sort_by(|&a, &b| sb.sprites[a].depth.total_cmp(&sb.sprites[b].depth))
        }
        let mut video = sb.videos.first().filter(|_| video).and_then(|v| {
            Some(VideoSprite {
                video: Video::open(&find_ci(dir, &v.path)?)?,
                start: v.start,
                offset: v.offset,
            })
        });
        // the first frame now (on the loading thread), so a skip into the video shows it while the decoder seeks
        if let Some(v) = video.as_mut() {
            v.video.prime(2000)
        }
        let border = border.map(|f| {
            let s = f.scale as f32;
            (Arc::new(f.img), s)
        });
        Self {
            sb,
            tex,
            groups,
            video,
            border,
            alpha: 0.0,
            last: None,
            enabled: true,
            video_on: true,
            passing: true,
            pass_seen: false,
            seen: 0,
            sched: osm_audio::Scheduler::new(bm),
            nobank: osm_audio::Bank::new(None, None, &[]),
        }
    }

    /// Per-frame: the layer alpha (0.07 per 60 Hz frame toward 1 while enabled) and the triggers fired by new judge events
    /// (HitObjectHit on results with score, HitSound on every played hit sound).
    pub fn step(
        &mut self,
        now: f64,
        bm: &osm_beatmap::Beatmap,
        events: &[osm_beatmap::judge::Event],
    ) {
        let k = self
            .last
            .map_or(1.0, |l| ((now - l) / (1000.0 / 60.0)).clamp(0.0, 10.0)) as f32;
        self.last = Some(now);
        let want = if self.enabled { 1.0 } else { 0.0 };
        if self.alpha != want {
            self.alpha =
                (self.alpha + if want < self.alpha { -0.07 } else { 0.07 } * k).clamp(0.0, 1.0)
        }
        if !self.sb.sprites.iter().any(|s| !s.triggers.is_empty()) {
            return;
        }
        use osm_beatmap::judge::Part;
        let new = &events[self.seen.min(events.len())..];
        self.seen = events.len();
        // results with a judgement (the hit handler)
        let hits: Vec<i32> = new
            .iter()
            .filter(|e| {
                (256..=1028).contains(&e.code)
                    && matches!(e.part, Part::Circle | Part::Final | Part::Spin)
            })
            .map(|e| e.t)
            .collect();
        let sounds: Vec<(i32, HitSound)> = self
            .sched
            .poll_mix(bm, &self.nobank, events)
            .sounds
            .into_iter()
            .map(|(t, sound, set, add, custom)| {
                (
                    t as i32,
                    HitSound {
                        sound,
                        set,
                        add,
                        custom,
                    },
                )
            })
            .collect();
        for s in &mut self.sb.sprites {
            for i in 0..s.triggers.len() {
                match &s.triggers[i].kind {
                    TriggerKind::HitObjectHit => {
                        for &t in &hits {
                            s.fire(i, t, false)
                        }
                    }
                    k @ TriggerKind::HitSound { .. } => {
                        let fire: Vec<i32> = sounds
                            .iter()
                            .filter(|(_, h)| k.matches(h))
                            .map(|x| x.0)
                            .collect();
                        for t in fire {
                            s.fire(i, t, false)
                        }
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
        if passing == self.passing && !(first && passing) {
            return;
        }
        self.passing = passing;
        for s in &mut self.sb.sprites {
            for i in 0..s.triggers.len() {
                if s.triggers[i].kind
                    == if passing {
                        TriggerKind::Passing
                    } else {
                        TriggerKind::Failing
                    }
                {
                    s.fire(i, t, true)
                }
            }
        }
    }

    /// Every texture the board can draw (sprites, animation frames, the masking border).
    pub fn images(&self) -> impl Iterator<Item = &Arc<Image>> {
        self.tex
            .iter()
            .flatten()
            .flatten()
            .map(|t| &t.0)
            .chain(self.border.as_ref().map(|b| &b.0))
    }

    /// Any sprite to draw, with the storyboard on.
    pub fn shown(&self) -> bool {
        self.enabled && self.sb.has_sprites()
    }

    /// The 4:3 area in screen px.
    fn area(w: f32, h: f32) -> [f32; 4] {
        let r = h / 480.0;
        let x = ((w - 640.0 * r) / 2.0).floor();
        [x, 0.0, x + (640.0 * r).ceil(), (480.0 * r).ceil()]
    }

    /// Draw list of manager `g` (0 background, 1 foreground, 2 overlay) at song time `t`, `dark` = storyboard dim / 100.
    pub fn layer(&mut self, g: usize, t: i32, w: f32, h: f32, dark: f32) -> Vec<Cmd> {
        let mut out = vec![];
        // a sprite manager below 0.01 alpha draws nothing
        if self.alpha < 0.01 {
            return out;
        }
        let r = h / 480.0;
        let ox = (w - 640.0 * r) / 2.0;
        for &i in &self.groups[g] {
            let s = &mut self.sb.sprites[i];
            if s.layer == Layer::Fail && self.passing || s.layer == Layer::Pass && !self.passing {
                continue;
            }
            if !s.update(t) {
                continue;
            }
            let f = s.frame(t, self.tex[i].len());
            let Some(Some((img, ts, _))) = self.tex[i].get(f) else {
                continue;
            };
            let st = s.st;
            let (sx, sy) = (
                st.scale.max(0.0) * st.vscale.0.abs() * r / ts,
                st.scale.max(0.0) * st.vscale.1.abs() * r / ts,
            );
            let (qw, qh) = (img.w as f32 * sx, img.h as f32 * sy);
            if qw == 0.0 || qh == 0.0 {
                continue;
            }
            let (fx, fy) = s.origin.frac();
            // quad centre relative to the origin point, rotated with it
            let (dx, dy) = ((0.5 - fx) * qw, (0.5 - fy) * qh);
            let (sn, cs) = st.rot.sin_cos();
            let (px, py) = (st.pos.0 * r + ox, st.pos.1 * r);
            let mut uv = [0.0, 0.0, 1.0, 1.0];
            if st.flip_h() {
                uv.swap(0, 2)
            }
            if st.flip_v() {
                uv.swap(1, 3)
            }
            // alpha byte: stable's unclamped `(byte)(alpha · layer alpha · 255)` keeps the low 8 bits, so a fade above 1 wraps
            // (1.5 → 382 → 126); colour darkened toward black by the dim
            let a = (st.alpha * self.alpha * 255.0) as i32 as u8 as f32 / 255.0;
            out.push(Cmd::Sprite {
                img: img.clone(),
                cx: px + dx * cs - dy * sn,
                cy: py + dx * sn + dy * cs,
                w: qw,
                h: qh,
                ang: st.rot,
                uv,
                tint: st
                    .colour
                    .map(|c| (c as f32 * (1.0 - dark)).clamp(0.0, 255.0).floor() / 255.0),
                alpha: a,
                additive: st.additive,
            });
        }
        // the managers with masking are scissored; the border's manager isn't (it lies outside the 4:3 area)
        if !self.sb.widescreen && !out.is_empty() {
            out.insert(0, Cmd::Clip(Some(Self::area(w, h))));
            out.push(Cmd::Clip(None));
        }
        if g == 1 && !self.sb.widescreen && self.shown() {
            // `masking-border` (field 7, x from the centre): TopRight at −319.5 and a mirrored TopLeft copy at +319.5, scale
            // (k, 768 / height) in 1.6-per-pixel units, k widening it for screens over ~16:9
            if let Some((img, sc)) = &self.border {
                let vw = w / r;
                let k =
                    1.0 + (crate::width_scaled(vw) * 1.6 / 2.0 - 172.0 - 512.0).max(0.0) / 170.0;
                let (bw, bh) = (img.w as f32 / sc * k * r / 1.6, h);
                let tint = [1.0 - dark; 3];
                for (x0, uv) in [
                    (w / 2.0 - 319.5 * r - bw, [0.0, 0.0, 1.0, 1.0]),
                    (w / 2.0 + 319.5 * r, [1.0, 0.0, 0.0, 1.0]),
                ] {
                    out.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: x0 + bw / 2.0,
                        cy: bh / 2.0,
                        w: bw,
                        h: bh,
                        ang: 0.0,
                        uv,
                        tint,
                        alpha: self.alpha,
                        additive: false,
                    });
                }
            }
        }
        out
    }

    /// The video's draw command at `t` (darkened by `dark`), and its alpha (which takes brightness off the background image).
    /// Sized like the background (stable scales every background-layer sprite to the screen once loaded): wider than 4:3 covers the
    /// screen; a 4:3 one fits the height with ScaleMode Letterbox (0), or with WidescreenConservative (1) while a 4:3 storyboard shows,
    /// else covers.
    pub fn video(
        &mut self,
        t: i32,
        w: f32,
        h: f32,
        dark: f32,
        scale_mode: u8,
    ) -> (Option<Cmd>, f32) {
        let fit_43 = self.shown() && !self.sb.widescreen;
        let Some(v) = self.video.as_mut().filter(|_| self.video_on) else {
            return (None, 0.0);
        };
        let a = v.alpha(t);
        if a <= 0.0 {
            return (None, 0.0);
        }
        let Some(frame) = v.video.frame((t - v.start) as f64) else {
            return (None, a);
        };
        let r = h / 480.0;
        let s = r * screen_scale(
            v.video.w as f32,
            v.video.h as f32,
            w / r,
            scale_mode,
            fit_43,
        );
        (
            Some(Cmd::Video {
                cx: w / 2.0 + v.offset.0 * r,
                cy: h / 2.0 + v.offset.1 * r,
                w: frame.w as f32 * s,
                h: frame.h as f32 * s,
                frame,
                tint: [1.0 - dark; 3],
                alpha: a,
            }),
            a,
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn field3_mapping_clip_and_layers() {
        let sb = osm_beatmap::storyboard::parse("[Events]\nSprite,Foreground,TopLeft,\"a.png\",320,240\n F,0,0,1000,1,1\n S,0,0,1000,2,2\nSprite,Fail,Centre,\"a.png\",0,0\n F,0,0,1000,1,1\n", None);
        let mut b = Board::new(
            sb,
            &osm_beatmap::Beatmap::default(),
            Path::new("/nonexistent"),
            None,
            None,
            false,
        );
        b.tex = vec![
            vec![Some((
                Arc::new(Image {
                    w: 10,
                    h: 20,
                    rgba: vec![255; 800]
                }),
                1.0,
                4
            ))];
            2
        ];
        b.alpha = 1.0;
        assert_eq!(
            b.images().count(),
            2,
            "every sprite's texture is uploaded at load"
        );
        let cmds = b.layer(1, 500, 1280.0, 720.0, 0.5);
        // 4:3 storyboard: scissored to the centre 960x720; the Fail sprite is hidden while passing
        assert!(
            matches!(
                cmds.first(),
                Some(Cmd::Clip(Some([160.0, 0.0, 1120.0, 720.0])))
            ) && matches!(cmds.last(), Some(Cmd::Clip(None)))
        );
        assert_eq!(cmds.len(), 3);
        let Cmd::Sprite {
            cx, cy, w, h, tint, ..
        } = &cmds[1]
        else {
            panic!()
        };
        // (320, 240) -> (640, 360) on a 1280x720 screen, TopLeft origin, scale 2 at 1.5 px per unit
        assert_eq!((*cx, *cy, *w, *h), (640.0 + 15.0, 360.0 + 30.0, 30.0, 60.0));
        assert!(
            (tint[0] - 127.0 / 255.0).abs() < 1e-6,
            "colour × (1 − dim), truncated"
        );
        b.passing = false;
        assert_eq!(
            b.layer(1, 500, 1280.0, 720.0, 0.0).len(),
            4,
            "failing: the Fail sprite shows"
        );
        // the masking border is drawn outside the 4:3 scissor (its manager has no masking)
        b.border = Some((
            Arc::new(Image {
                w: 2,
                h: 2,
                rgba: vec![255; 16],
            }),
            1.0,
        ));
        let cmds = b.layer(1, 500, 1280.0, 720.0, 0.0);
        let end = cmds
            .iter()
            .position(|c| matches!(c, Cmd::Clip(None)))
            .unwrap();
        assert_eq!((end, cmds.len()), (3, 6));
        assert!(cmds[4..].iter().all(|c| matches!(c, Cmd::Sprite { .. })));
    }

    /// A temp folder with 1x1 PNGs at the given relative paths.
    pub(crate) fn png_dir(tag: &str, files: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("osm-sb-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in files {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(
                p,
                crate::screenshot::encode(&[255, 0, 0], 1, 1, false).unwrap(),
            )
            .unwrap();
        }
        d
    }

    #[test]
    fn use_skin_sprites_lookup() {
        let map = png_dir("map", &["sb/a.png", "anim.png"]);
        let skin = png_dir("skin", &["sb/a@2x.png", "b0.png", "b1.png", "anim0.png"]);
        let sb = osm_beatmap::storyboard::parse("[General]\nUseSkinSprites: 1\n[Events]\nSprite,Foreground,TopLeft,\"sb/a.png\",0,0\nAnimation,Foreground,TopLeft,\"b.png\",0,0,5,100\nAnimation,Foreground,TopLeft,\"anim.png\",0,0,5,100\n", None);
        let sources = |off| SkinSprites {
            skin_dir: Some(skin.clone()),
            builtin: &[],
            game_dir: map.clone(),
            beatmap_skin_off: off,
        };
        let srcs = |b: &Board| {
            b.tex
                .iter()
                .map(|t| {
                    t.iter()
                        .map(|x| x.as_ref().map(|x| (x.1, x.2)))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let b = Board::new(
            sb.clone(),
            &osm_beatmap::Beatmap::default(),
            &map,
            Some(sources(false)),
            None,
            false,
        );
        // the beatmap's file first; the skin's two frames; the beatmap's plain anim.png outranks the skin's frame 0
        assert_eq!(
            srcs(&b),
            vec![
                vec![Some((1.0, 4))],
                vec![Some((1.0, 2)); 2],
                vec![Some((1.0, 4))]
            ]
        );
        // beatmap skin off: the beatmap folder goes last, so the skin's @2x file wins
        let b = Board::new(
            sb.clone(),
            &osm_beatmap::Beatmap::default(),
            &map,
            Some(sources(true)),
            None,
            false,
        );
        assert_eq!(srcs(&b)[0], vec![Some((2.0, 2))]);
        // without UseSkinSprites: beatmap folder only, every '.' of the name gets the frame index
        let plain = osm_beatmap::storyboard::parse(
            "[Events]\nAnimation,Foreground,TopLeft,\"b.png\",0,0,2,100\n",
            None,
        );
        assert_eq!(
            srcs(&Board::new(
                plain,
                &osm_beatmap::Beatmap::default(),
                &map,
                Some(sources(false)),
                None,
                false
            )),
            vec![vec![None, None]]
        );
    }

    #[test]
    fn video_scales_to_the_screen() {
        // 1280x720 video on a 16:9 screen (853.3 virtual wide): fills it, not 640 units wide
        assert!((screen_scale(1280.0, 720.0, 853.33, 1, false) * 1280.0 - 853.33).abs() < 0.1);
        // 16:10 video on 16:9: covers (the width decides, the top and bottom are cut)
        assert!((screen_scale(1280.0, 800.0, 853.33, 1, false) - 853.33 / 1280.0).abs() < 1e-4);
        // 4:3 video: Letterbox / with a 4:3 storyboard fits the height, else covers the width
        assert_eq!(screen_scale(640.0, 480.0, 853.33, 0, false), 1.0);
        assert_eq!(screen_scale(640.0, 480.0, 853.33, 1, true), 1.0);
        assert!((screen_scale(640.0, 480.0, 853.33, 1, false) - 853.33 / 640.0).abs() < 1e-4);
    }

    #[test]
    fn passing_fires_at_the_start_and_fades_above_one_wrap() {
        let sb = osm_beatmap::storyboard::parse("[Events]\nSprite,Foreground,TopLeft,\"a.png\",0,0\n F,0,0,1000,1.5\n T,Passing\n  S,0,0,100,2\n", None);
        let mut b = Board::new(
            sb,
            &osm_beatmap::Beatmap::default(),
            Path::new("/nonexistent"),
            None,
            None,
            false,
        );
        b.tex = vec![vec![Some((
            Arc::new(Image {
                w: 10,
                h: 10,
                rgba: vec![255; 400],
            }),
            1.0,
            4,
        ))]];
        b.alpha = 1.0;
        b.set_passing(true, 0);
        assert!(
            b.sb.sprites[0]
                .cmds
                .iter()
                .any(|c| c.kind == osm_beatmap::storyboard::SCALE),
            "the first (passing) state fires Passing"
        );
        let cmds = b.layer(1, 500, 640.0, 480.0, 0.0);
        let Some(Cmd::Sprite { alpha, .. }) = cmds.get(1) else {
            panic!()
        };
        assert_eq!(*alpha, 126.0 / 255.0, "alpha 1.5 → byte 382 & 255");
    }
}
