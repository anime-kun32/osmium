//! The video export's intro card (osmium's own): while a replay's beatmap sits in a long skippable intro, the HUD steps aside and the
//! title screen's osu! cookie shows in the middle, animated as the title screen animates it to the map's music (`Menu::draw_logo`),
//! "rendered with osmium!" above it and osmium's address below it. 1.5 s in, the replay's player's card (avatar, name, rank, the users
//! panel's info lines, level bar; all centred) pops in on the right while the cookie and its texts move left and shrink.
use crate::draw::{Canvas, Cmd};
use crate::menu::{Audio, Menu, MenuSprites, Track};
use crate::skinned::{ease_out, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

pub struct IntroCard {
    menu: Menu,
    track: Track,
    above: Option<Arc<Image>>,
    below: Option<Arc<Image>>,
    logo_h: f32,
    /// when it was made (its entrance)
    start: f64,
    user: Option<UserCard>,
    /// when the player card comes in (card clock ms after `start`): `USER_AT`, earlier for short intros
    user_at: f64,
}

/// The replay's player as the card shows them: the avatar and statistics when the bancho server had them.
pub struct Player {
    pub name: String,
    pub avatar: Option<Arc<Image>>,
    pub stats: Option<crate::bancho::Stats>,
}

/// The player's card, rendered: avatar, name (Aller Bold), rank (Aller Light, the rank's colour), info lines (Aller, centred), and the
/// level bar (`levelbar-bg` + `levelbar` cut to the level's fraction).
struct UserCard {
    avatar: Option<Arc<Image>>,
    name: Option<Arc<Image>>,
    rank: Option<(Arc<Image>, [f32; 3])>,
    info: Option<Arc<Image>>,
    bar: Option<(Sp, Sp, f32)>,
}

/// The player's card: comes in at `USER_AT` ms (earlier in short intros, `user_at`); the cookie group moves to `COOKIE_X` of the width and shrinks to `COOKIE_K` over
/// `MOVE_MS` (OutCubic), the card is centred at `CARD_X`. As the cookie is nearly there (`POP_AT`) the avatar pops in, `AVATAR_BIG` units at the frame's
/// middle, like osu!direct's beatmap thumbnail (fade to 1 over 400 ms, ×0.7 → ×1.2 over 600 ms elastic: here to its full size); `SETTLE`
/// later it shrinks to `AVATAR` and moves up to its place over `SETTLE_MS` while the lines under it all fade in, sliding down `DROP` units
/// into place (OutCubic).
const USER_AT: f64 = 1250.0;
const MOVE_MS: f64 = 700.0;
/// when the avatar pops in, after the cookie starts moving (as it's nearly there)
const POP_AT: f64 = 100.0;
const COOKIE_X: f32 = 0.32;
const COOKIE_K: f32 = 0.8;
const CARD_X: f32 = 0.72;
const AVATAR_BIG: f32 = 220.0;
const AVATAR: f32 = 150.0;
const SETTLE: f64 = 300.0;
const SETTLE_MS: f64 = 400.0;
const DROP: f32 = 24.0;
/// the level bar's width (units); it fades in with the lines, its fill already at the level's fraction
const BAR_W: f32 = 160.0;

/// The entrance: the cookie rolls in from 320 units left over 1000 ms, the texts slide 40 units in over 700 ms from 300 ms on, all fading
/// in as they move (OutCubic)
const ROLL: (f64, f64, f32) = (0.0, 1000.0, 320.0);
const SLIDE: (f64, f64, f32) = (300.0, 700.0, 40.0);
/// how long the finished card stays before it fades out (`fade_at`; the export fades it over 500 ms, or sooner at the skip point)
const HOLD_MS: f64 = 2000.0;

impl IntroCard {
    /// `track`: the map's music (its beat, levels and spectrum drive the cookie); the texts `above` (Aller Bold, a 44 pt stable text's size)
    /// and `below` (Aller, 32 pt) the cookie, rendered for a `h` px tall frame with their shadows. None: the title screen's sprites aren't
    /// there. `player`: the replay's player for the card that comes in 1.5 s later (None: no card), earlier when the card has to start
    /// fading out `fade_by` ms after `now` (a short intro), so it's in place `HOLD_MS` before that when it can be.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        skin: &SkinLookup,
        res: &[&Resources],
        track: Track,
        above: &str,
        below: &str,
        player: Option<Player>,
        fade_by: f64,
        h: usize,
        now: f64,
    ) -> Option<Self> {
        let sprites = MenuSprites::load(skin, res, 4)?;
        let logo_h = skin
            .find_in("menu-osu", osm_assets::Source::Builtin)
            .map_or(0.0, |f| f.img.h as f32 / f.scale as f32 * 0.625 * 1.05);
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let text = |face: &str, s: &str, pt: f32| {
            font(face)
                .and_then(|f| {
                    crate::select::gdi_text(&f, s, pt * h as f32 / 768.0 * 4.0 / 3.0, true)
                })
                .map(Arc::new)
        };
        let user = player.map(|p| {
            let get = |n: &str| {
                skin.find_flags(n, 1).map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                })
            };
            let rank = p.stats.as_ref().filter(|s| s.rank > 0).and_then(|s| {
                let c = crate::bancho::rank_colour(s.rank)
                    .0
                    .map(|v| v as f32 / 255.0);
                text(
                    "Aller_Lt",
                    &format!("#{}", crate::bancho::grouped(s.rank as i64)),
                    36.0,
                )
                .map(|i| (i, c))
            });
            let info = p
                .stats
                .as_ref()
                .map(|s| crate::chat::info_ext(s, "Never played"));
            let info = info
                .and_then(|t| {
                    font("Aller").and_then(|f| {
                        crate::select::gdi_text_aligned(
                            &f,
                            &t,
                            20.0 * h as f32 / 768.0 * 4.0 / 3.0,
                            true,
                            true,
                        )
                    })
                })
                .map(Arc::new);
            let bar = p.stats.as_ref().and_then(|s| {
                Some((
                    get("levelbar-bg")?,
                    get("levelbar")?,
                    crate::bancho::level(s.total_score).fract(),
                ))
            });
            UserCard {
                avatar: p.avatar,
                name: text("Aller_Bd", &p.name, 32.0),
                rank,
                info,
                bar,
            }
        });
        Some(Self {
            menu: Menu::new(sprites, now),
            track,
            above: text("Aller_Bd", above, 44.0),
            below: text("Aller", below, 32.0),
            logo_h,
            start: now,
            user,
            user_at: (fade_by - (POP_AT + SETTLE + SETTLE_MS) - HOLD_MS).clamp(0.0, USER_AT),
        })
    }

    /// When the card starts fading out (the card's clock): `HOLD_MS` after its last animation ends (the player card settled, or without
    /// one the entrance).
    pub fn fade_at(&self) -> f64 {
        self.start
            + HOLD_MS
            + if self.user.is_some() {
                self.user_at + POP_AT + SETTLE + SETTLE_MS
            } else {
                ROLL.1.max(SLIDE.0 + SLIDE.1)
            }
    }

    /// One step of the title screen's logo at `now` (ms, the card's clock) with the music at `song_ms`.
    pub fn update(&mut self, now: f64, song_ms: f64, size: (usize, usize)) {
        // no mouse (no hover, no parallax: the card's logo stays centred). Before the music (a render's pre-roll) there's no beat or
        // level to follow: the title screen's idle heartbeat, as with no music playing
        let audio = Audio {
            track: Some(&self.track),
            song_ms,
            playing: song_ms >= 0.0,
            level: 1.0,
        };
        self.menu
            .update(now, (f32::NAN, f32::NAN), 0, &[], size, &audio, true);
    }

    /// The cookie (the title screen's, centred, rolling in from the left) and the texts (each centred in the space between the cookie and
    /// the frame's edge, sliding in from that edge), all at `alpha` times their entrance fades.
    pub fn draw(&self, cv: &mut Canvas, now: f64, alpha: f32, sprites: &crate::skinned::Sprites) {
        if alpha <= 0.0 {
            return;
        }
        let r = cv.h as f32 / 480.0;
        let (cx, cy) = (cv.w as f32 / 2.0, cv.h as f32 / 2.0);
        let ease = |(from, ms, _): (f64, f64, f32)| {
            let x = ((now - self.start - from) / ms).clamp(0.0, 1.0) as f32;
            1.0 - (1.0 - x).powi(3)
        };
        // rolling: moved dx, turned dx / radius (clockwise going right), the spectrum bars and shockwaves with it
        let (k, radius) = (ease(ROLL), (self.logo_h / 2.0).max(1.0));
        let dx = -ROLL.2 * (1.0 - k);
        let mut logo = self.menu.draw_logo(now, (cv.w, cv.h), sprites);
        roll(&mut logo.cmds, (cx, cy), dx / radius, dx * r);
        crate::draw::fade_from(&mut logo, 0, k);
        let (k, edge) = (ease(SLIDE), self.logo_h / 2.0 * r);
        for (t, above) in [(&self.above, true), (&self.below, false)] {
            let Some(t) = t else { continue };
            let (w, h) = (t.w as f32, t.h as f32);
            // the middle of the gap between the frame's edge and the cookie, started further out
            let y = if above {
                (cy - edge) / 2.0 - SLIDE.2 * r * (1.0 - k)
            } else {
                (cy + edge + cv.h as f32) / 2.0 + SLIDE.2 * r * (1.0 - k)
            };
            logo.cmds.push(Cmd::Sprite {
                img: t.clone(),
                cx: cx.round(),
                cy: (y - h / 2.0).round() + h / 2.0,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: k,
                additive: false,
            });
        }
        // the player's card coming in: the cookie group moves left and shrinks
        // (the short version, the player card brought forward: the cookie group is on the left from the start, rolling in there)
        let t = now - self.start - self.user_at;
        if let Some(u) = &self.user {
            let m = if self.user_at < USER_AT {
                1.0
            } else {
                ease((self.user_at, MOVE_MS, 0.0))
            };
            let to = logo.cmds.len();
            crate::draw::zoom_shift(
                &mut logo,
                ..to,
                1.0 + (COOKIE_K - 1.0) * m,
                (cx, cy),
                ((COOKIE_X - 0.5) * cv.w as f32 * m, 0.0),
            );
            let at = cv.cmds.len();
            u.draw(cv, t - POP_AT, CARD_X * cv.w as f32);
            crate::draw::fade_from(cv, at, alpha);
        }
        crate::draw::fade_from(&mut logo, 0, alpha);
        cv.cmds.extend(logo.cmds);
    }
}

impl UserCard {
    /// The card centred at `x` px and the frame's middle, `t` ms after it came in (nothing before).
    fn draw(&self, cv: &mut Canvas, t: f64, x: f32) {
        if t < 0.0 {
            return;
        }
        let r = cv.h as f32 / 480.0;
        let p = |from: f64, ms: f64| ((t - from) / ms).clamp(0.0, 1.0) as f32;
        // the avatar fit to AVATAR units, then each line's height (units) and the level bar's
        let av = self.avatar.as_ref().map(|a| {
            let k = AVATAR / a.w.max(a.h).max(1) as f32;
            (a, a.w as f32 * k, a.h as f32 * k)
        });
        let bar = self.bar.as_ref().map(|(bg, fill, f)| {
            let k = BAR_W / (bg.img.w as f32 / bg.scale as f32);
            (bg, fill, *f, bg.img.h as f32 / bg.scale as f32 * k)
        });
        let texts: Vec<(&Arc<Image>, [f32; 3])> = [
            self.name.as_ref().map(|i| (i, [1.0; 3])),
            self.rank.as_ref().map(|(i, c)| (i, *c)),
            self.info.as_ref().map(|i| (i, [1.0; 3])),
        ]
        .into_iter()
        .flatten()
        .collect();
        let total = av.map_or(0.0, |a| a.2 + 10.0)
            + texts.iter().map(|(i, _)| i.h as f32 / r).sum::<f32>()
            + bar.map_or(0.0, |b| b.3 + 8.0);
        let mut y = 240.0 - total / 2.0;
        // settling: the avatar from big at the middle to its place, the lines sliding down into theirs; both fade in with it
        let k = 1.0 - (1.0 - p(SETTLE, SETTLE_MS)).powi(3);
        // (drawn last: the lines slide out from behind it)
        let mut avatar = None;
        if let Some((img, w, h)) = av {
            // osu!direct's thumbnail pop: fade in over 400 ms, ×0.7 → ×1.2 over 600 ms elastic (to the full size here)
            let s = (0.7 / 1.2 + (1.0 - 0.7 / 1.2) * crate::back::out_elastic(p(0.0, 600.0)))
                * (AVATAR_BIG + (AVATAR - AVATAR_BIG) * k)
                / AVATAR;
            let cy = 240.0 + (y + h / 2.0 - 240.0) * k;
            avatar = Some(Cmd::Sprite {
                img: img.clone(),
                cx: x,
                cy: cy * r,
                w: w * s * r,
                h: h * s * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: ease_out(p(0.0, 400.0)),
                additive: false,
            });
            y += h + 10.0;
        }
        // (no avatar: the lines come in at once)
        let k = if av.is_some() {
            k
        } else {
            1.0 - (1.0 - p(0.0, SETTLE_MS)).powi(3)
        };
        y -= DROP * (1.0 - k);
        for (img, tint) in texts {
            let (w, h) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (x - w / 2.0).round() + w / 2.0,
                cy: (y * r).round() + h / 2.0,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint,
                alpha: k,
                additive: false,
            });
            y += h / r;
        }
        if let Some((bg, fill, f, bh)) = bar {
            let (x0, y0) = (x - BAR_W / 2.0 * r, (y + 8.0) * r);
            // as the users panel: the background at 0.4, the fill (252, 184, 6) at 0.7 additive, cut to the level's fraction
            for (sp, cut, tint, a, add) in [
                (bg, 1.0, [1.0; 3], 0.4, false),
                (
                    fill,
                    f,
                    [252.0 / 255.0, 184.0 / 255.0, 6.0 / 255.0],
                    0.7,
                    true,
                ),
            ] {
                if cut <= 0.0 {
                    continue;
                }
                let w = BAR_W * r * sp.img.w as f32 / bg.img.w as f32 * bg.scale as f32
                    / sp.scale as f32
                    * cut;
                cv.cmds.push(Cmd::Sprite {
                    img: sp.img.clone(),
                    cx: x0 + w / 2.0,
                    cy: y0 + bh * r / 2.0,
                    w,
                    h: bh * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, cut, 1.0],
                    tint,
                    alpha: a * k,
                    additive: add,
                });
            }
        }
        cv.cmds.extend(avatar);
    }
}

/// Turn the commands `ang` rad (clockwise on screen) about `centre`, then move them `dx` px across.
fn roll(cmds: &mut [Cmd], (cx, cy): (f32, f32), ang: f32, dx: f32) {
    let (sn, cs) = ang.sin_cos();
    let p = |x: &mut f32, y: &mut f32| {
        let (rx, ry) = (*x - cx, *y - cy);
        (*x, *y) = (cx + rx * cs - ry * sn + dx, cy + rx * sn + ry * cs)
    };
    for c in cmds {
        match c {
            Cmd::Sprite {
                cx: x,
                cy: y,
                ang: a,
                ..
            } => {
                p(x, y);
                *a += ang
            }
            Cmd::Tris { pts, .. } => {
                for q in pts {
                    p(&mut q.0, &mut q.1)
                }
            }
            _ => {}
        }
    }
}

#[test]
fn rolling_turns_about_the_centre_and_moves() {
    let img = Arc::new(Image {
        w: 1,
        h: 1,
        rgba: vec![0; 4],
    });
    let mut c = [Cmd::Sprite {
        img,
        cx: 110.0,
        cy: 100.0,
        w: 1.0,
        h: 1.0,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha: 1.0,
        additive: false,
    }];
    roll(&mut c, (100.0, 100.0), std::f32::consts::FRAC_PI_2, -5.0);
    let Cmd::Sprite { cx, cy, ang, .. } = &c[0] else {
        panic!()
    };
    // a quarter turn clockwise (screen y down): right of the centre goes below it
    assert!(
        (cx - 95.0).abs() < 1e-4
            && (cy - 110.0).abs() < 1e-4
            && (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-6
    );
}
