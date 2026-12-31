//! Team VS's results (stable's `RankingTeamVs`), on top of the versus results: the board's rows are gone (the play hid them), the
//! own score's panel, grade and counts aren't shown. Instead, virtual units (640 × 480, W = the widescreen width):
//! - "Blue team failed!" / "Red team failed!" (that team has nobody passing), else "Blue team wins!" / "Red team wins!" (the team in
//!   front at the end): 20 pt bold, blue / red, centred at (W/2, 85).
//! - Per team a tab strip (`pTabCollection`, BlueViolet, three wide, rows 13 up, every other row 40 right) at (56, 113) and
//!   (W − 224, 113): "Total", then a tab per player of the team in slot order (red takes everyone not blue).
//! - `ranking-panel` at (1, 107) and (W − 279, 107) (97 for old skins) scaled (0.715, 0.77).
//! - Each side's count sprites, `ranking-maxcombo`, `ranking-accuracy` and `ranking-graph` (1.22) as the solo screen has them, but every
//!   one scaled 0.66 about (40, 160) and moved 18 down (`x = 40 + (x − 40) · 0.66`, `y = 160 + (y − 160) · 0.66 + 18`), the red side
//!   W − 279 right: fading in 400 ms apart from 1000 ms on.
//! - The selected tab's counts, max combo ("xxxx" for the total), accuracy and score the same way, fading in 400 ms apart from 1300 ms
//!   (20 ms apart from at once after a click); its HP graph (150 × 68, drawn over 2 s, 4 s after a click) at the graph's unscaled
//!   place. A click's graph is drawn over the old ones (stable never removes them).
//! - The total: the team's scores, counts and max combos summed (players without a frame left out); team VS's HP graph averages the
//!   players' samples by index, tag team VS's merges them by time.
use super::{ease_in, graph_lines, graph_segments, prog, seg_len, Ranking, Score};
use crate::draw::Cmd;
use crate::skinned::{ease_out, Sp};
use osm_assets::{Image, SkinLookup};
use std::{collections::HashMap, sync::Arc};

const BLUE_VIOLET: [f32; 3] = [138.0, 43.0, 226.0];
const SCALE: f32 = 0.66;

/// A sprite of one side: virtual place before the side's offset, origin, scale (from → to over 400 ms ease in, from its start), the
/// fade's start (None: always shown), tint, rotation, depth.
struct Static {
    sp: Option<Sp>,
    pos: (f32, f32),
    origin: (f32, f32),
    scale: (f32, f32),
    at: Option<f64>,
    tint: [f32; 3],
    rot: f32,
    depth: f32,
}

/// A score-font text of one side: text, place, origin, scale, overlap, fade start and length.
struct Text {
    s: String,
    pos: (f32, f32),
    origin: (f32, f32),
    mult: f32,
    spacing: f32,
    at: f64,
    ms: f64,
}

struct Tab {
    slot: Option<u8>,
    hov: (bool, f64),
    sel: (bool, f64),
    img: [Option<Arc<Image>>; 2],
}

struct Side {
    tabs: Vec<Tab>,
    texts: Vec<Text>,
    graphs: Vec<(f64, f64, Vec<((f32, f32), (f32, f32), bool)>)>,
    total: (Score, i32),
}

pub(super) struct TeamView {
    heading: Option<(Arc<Image>, [f32; 3])>,
    sides: [Side; 2],
    statics: [Vec<Static>; 2],
    panel: Option<Sp>,
    tab: Option<Sp>,
    new_style: bool,
    catch: bool,
    /// every player's score (and its total) by slot
    players: HashMap<u8, (Score, i32)>,
}

fn remap((x, y): (f32, f32)) -> (f32, f32) {
    (
        40.0 + (x - 40.0) * SCALE,
        160.0 + (y - 160.0) * SCALE + 18.0,
    )
}

/// A tab's place in its strip (`pTabCollection.Resort`).
fn tab_pos(side: usize, i: usize, vw: f32) -> (f32, f32) {
    let x0 = if side == 0 {
        56.0
    } else {
        crate::width_scaled(vw) - 224.0
    };
    (
        x0 + (i % 3) as f32 * 74.0 + ((i / 3) % 2) as f32 * 40.0,
        113.0 + 6.0 - 14.0 - 13.0 * (i / 3) as f32,
    )
}

fn side_offset(side: usize, vw: f32) -> f32 {
    if side == 0 {
        0.0
    } else {
        crate::width_scaled(vw) - 279.0
    }
}

/// The team's total (`getTeamScore`).
fn team_total(members: &[(Score, i32)], tag: bool) -> (Score, i32) {
    let mut t = Score::default();
    if let Some((s, _)) = members.first() {
        (t.taiko, t.catch, t.mania, t.v2) = (s.taiko, s.catch, s.mania, s.v2)
    }
    let mut total = 0;
    let mut merged: Vec<(f32, f32)> = vec![];
    for (n, (s, score)) in members.iter().enumerate() {
        total += score;
        t.max_combo += s.max_combo;
        (t.n300, t.geki, t.n100, t.katu, t.n50, t.miss) = (
            t.n300 + s.n300,
            t.geki + s.geki,
            t.n100 + s.n100,
            t.katu + s.katu,
            t.n50 + s.n50,
            t.miss + s.miss,
        );
        if tag {
            for p in &s.hp {
                if !merged.iter().any(|m| m.0 == p.0) {
                    merged.push(*p)
                }
            }
        } else if n == 0 {
            t.hp = s.hp.clone();
        } else {
            for i in (0..t.hp.len().min(s.hp.len())).rev() {
                t.hp[i].1 = (t.hp[i].1 * n as f32 + s.hp[i].1) / (n + 1) as f32
            }
        }
    }
    if tag {
        merged.sort_by(|a, b| a.0.total_cmp(&b.0));
        t.hp = merged
    }
    (t, total)
}

impl TeamView {
    /// `rows`: (slot, team, name, total score) of every row; `scores`: the players' scores from their last frames.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        rows: &[(u8, u8, String, i32)],
        scores: &HashMap<u8, (Score, bool)>,
        failed: [bool; 2],
        winner: u8,
        tag: bool,
        skin: &SkinLookup,
        bold: Option<&fontdue::Font>,
        now: f64,
        h: f32,
    ) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let first = |n: &str| {
            get(n).or_else(|| {
                skin.frames(n, true).into_iter().next().map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                })
            })
        };
        let new_style = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref()).new_style();
        let catch = scores.values().next().is_some_and(|s| s.0.catch);
        let px = |pt: f32| pt * h / 768.0 * 4.0 / 3.0;
        let (text, rgb) = if failed[0] {
            ("Blue team failed!", [0.0, 0.0, 255.0])
        } else if failed[1] {
            ("Red team failed!", [255.0, 0.0, 0.0])
        } else if winner == 1 {
            ("Blue team wins!", [0.0, 0.0, 255.0])
        } else {
            ("Red team wins!", [255.0, 0.0, 0.0])
        };
        let heading = bold
            .and_then(|f| crate::select::text_image(f, text, px(20.0)))
            .map(|i| (Arc::new(i), rgb));
        let mut rows = rows.to_vec();
        rows.sort_by_key(|r| r.0);
        let players: HashMap<u8, (Score, i32)> = rows
            .iter()
            .filter_map(|r| scores.get(&r.0).map(|s| (r.0, (s.0.clone(), r.3))))
            .collect();
        let tab_img = |name: &str| -> [Option<Arc<Image>>; 2] {
            let img = bold.and_then(|f| crate::select::text_image(f, name, px(12.0)));
            [
                img.as_ref()
                    .map(|i| Arc::new(crate::dialog::shadowed(i, px(12.0) * 0.75))),
                img.map(Arc::new),
            ]
        };
        let tab = |name: &str, slot: Option<u8>, sel: bool| {
            // (names are cut to 13 characters + "..")
            let name = if name.chars().count() > 13 {
                format!("{}..", name.chars().take(13).collect::<String>())
            } else {
                name.to_string()
            };
            Tab {
                img: tab_img(&name),
                slot,
                hov: (false, f64::MIN),
                sel: (sel, f64::MIN),
            }
        };
        let sides = [1u8, 2].map(|team| {
            let members: Vec<&(u8, u8, String, i32)> =
                rows.iter().filter(|r| (r.1 == 1) == (team == 1)).collect();
            let tabs = std::iter::once(tab("Total", None, true))
                .chain(members.iter().map(|r| tab(&r.2, Some(r.0), false)))
                .collect();
            let scored: Vec<(Score, i32)> = members
                .iter()
                .filter_map(|r| players.get(&r.0).cloned())
                .collect();
            Side {
                tabs,
                texts: vec![],
                graphs: vec![],
                total: team_total(&scored, tag),
            }
        });
        let mut v = Self {
            heading,
            sides,
            statics: [vec![], vec![]],
            panel: get("ranking-panel"),
            tab: skin.find("selection-tab").map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            }),
            new_style,
            catch,
            players,
        };
        let one = v.statics_for(now, &first);
        v.statics = [one, v.statics_for(now, &first)];
        for side in 0..2 {
            v.load(side, None, true, now)
        }
        v
    }

    /// One side's static sprites (`initializeStatics`), before the side's offset.
    fn statics_for(&self, now: f64, get: &dyn Fn(&str) -> Option<Sp>) -> Vec<Static> {
        let k = 0.65;
        let mut out = vec![];
        let mut t = now + 1000.0;
        let white = [255.0; 3];
        // (sprite, place, scale from → to, tint, rotation, depth, the next one waits)
        let hits: Vec<(&str, (f32, f32), (f32, f32), [f32; 3], f32, f32, bool)> = if self.catch {
            vec![
                (
                    "fruit-orange",
                    (40.0, 160.0),
                    (1.2, 0.65),
                    [255.0, 165.0, 0.0],
                    0.0,
                    0.9,
                    false,
                ),
                (
                    "fruit-orange-overlay",
                    (40.0, 160.0),
                    (1.2, 0.65),
                    white,
                    0.0,
                    0.91,
                    true,
                ),
                (
                    "fruit-drop",
                    (40.0, 220.0),
                    (1.2, 0.77),
                    [154.0, 205.0, 50.0],
                    0.0,
                    0.9,
                    true,
                ),
                (
                    "fruit-drop",
                    (40.0, 280.0),
                    (1.15, 0.57),
                    [173.0, 216.0, 230.0],
                    4.0,
                    0.9,
                    true,
                ),
                (
                    "fruit-orange",
                    (240.0, 160.0),
                    (1.15, 0.57),
                    [211.0, 211.0, 211.0],
                    0.8,
                    0.9,
                    false,
                ),
                (
                    "fruit-orange-overlay",
                    (240.0, 160.0),
                    (1.15, 0.57),
                    white,
                    0.8,
                    0.91,
                    false,
                ),
                ("hit0", (220.0, 140.0), (0.9, 0.35), white, 0.0, 0.9, true),
            ]
        } else {
            [
                ("hit300", (40.0, 160.0)),
                ("hit100", (40.0, 220.0)),
                ("hit50", (40.0, 280.0)),
                ("hit300g", (240.0, 160.0)),
                ("hit100k", (240.0, 220.0)),
                ("hit0", (240.0, 280.0)),
            ]
            .into_iter()
            .map(|(n, p)| (n, p, (1.0, 0.5), white, 0.0, 0.9, true))
            .collect()
        };
        for (n, pos, (from, to), tint, rot, depth, next) in hits {
            out.push(Static {
                sp: get(n),
                pos: remap(pos),
                origin: (0.5, 0.5),
                scale: (from * k, to * k),
                at: Some(t),
                tint,
                rot,
                depth,
            });
            if next {
                t += 400.0
            }
        }
        let y = 320.0 - if self.new_style { 20.0 } else { 8.0 };
        for (n, x) in [("ranking-maxcombo", 5.0), ("ranking-accuracy", 182.0)] {
            out.push(Static {
                sp: get(n),
                pos: remap((x, y)),
                origin: (0.0, 0.0),
                scale: (SCALE, SCALE),
                at: Some(t),
                tint: white,
                rot: 0.0,
                depth: 0.81,
            });
            t += 400.0;
        }
        out.push(Static {
            sp: get("ranking-graph"),
            pos: remap((56.0, if self.new_style { 415.0 } else { 375.0 })),
            origin: (0.0, 0.0),
            scale: (1.22 * SCALE, 1.22 * SCALE),
            at: None,
            tint: white,
            rot: 0.0,
            depth: 0.8,
        });
        out
    }

    /// `loadScores`: the side's texts and HP graph for the total (`slot` None) or a player. A player without a score selects the total
    /// again (and loads it, quickly).
    fn load(&mut self, side: usize, slot: Option<u8>, slow: bool, now: f64) {
        let (score, total) = match slot {
            None => self.sides[side].total.clone(),
            Some(s) => match self.players.get(&s) {
                Some(p) => p.clone(),
                None => return self.select(side, 0, now),
            },
        };
        let n = if self.new_style { -16.0 } else { -25.0 };
        let (mut t, step) = if slow { (1300.0, 400.0) } else { (0.0, 20.0) };
        let mut texts = vec![];
        let mut add = |s: String, pos: (f32, f32)| {
            texts.push(Text {
                s,
                pos: remap(pos),
                origin: (0.0, 0.0),
                mult: 1.12 * 0.625 * SCALE,
                spacing: 2.0,
                at: now + t,
                ms: step,
            });
            t += step;
        };
        add(format!("{}x", score.n300), (80.0, 160.0 + n));
        add(format!("{}x", score.n100), (80.0, 220.0 + n));
        add(format!("{}x", score.n50), (80.0, 280.0 + n));
        if !self.catch {
            add(format!("{}x", score.geki), (280.0, 160.0 + n));
            add(format!("{}x", score.katu), (280.0, 220.0 + n));
        }
        add(
            format!("{}x", score.miss),
            (280.0, if self.catch { 160.0 } else { 280.0 } + n),
        );
        add(
            if slot.is_none() {
                "xxxx".into()
            } else {
                format!("{}x", score.max_combo)
            },
            (15.0, 330.0),
        );
        add(format!("{:.2}%", score.accuracy() * 100.0), (194.0, 330.0));
        texts.push(Text {
            s: format!("{total:08}"),
            pos: remap((180.0, 94.0)),
            origin: (0.5, 0.5),
            mult: if self.new_style { 1.3 } else { 1.2 } * 0.625 * SCALE,
            spacing: if self.new_style { -2.0 } else { 2.0 },
            at: now + t,
            ms: step * 2.0,
        });
        let (x, y) = (
            56.0 + if self.new_style { 0.0 } else { 5.0 },
            if self.new_style {
                415.0 - 65.0
            } else {
                375.0 - 44.0
            },
        );
        let s = &mut self.sides[side];
        s.texts = texts;
        s.graphs.push((
            now,
            if slow { 2000.0 } else { 4000.0 },
            graph_segments(&score.hp, (x, y, 150.0, 68.0)),
        ));
    }

    /// `SetSelected` + `OnTabChanged`: the tab turns white (100 ms), its text black, the last one back to BlueViolet (20 ms).
    fn select(&mut self, side: usize, i: usize, now: f64) {
        let s = &mut self.sides[side];
        if s.tabs[i].sel.0 {
            return;
        }
        for (j, t) in s.tabs.iter_mut().enumerate() {
            if j == i {
                t.sel = (true, now)
            } else if t.sel.0 {
                t.sel = (false, now)
            }
        }
        let slot = s.tabs[i].slot;
        self.load(side, slot, false, now);
    }

    /// The tabs' hover (`click-short`) and clicks (`click-short-confirm`). True: a tab took the press.
    pub(super) fn update(
        &mut self,
        m: (f32, f32),
        press: bool,
        free: bool,
        vw: f32,
        now: f64,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let mut took = false;
        for side in 0..2 {
            // (later tabs lie under earlier ones, the selected one on top)
            let order: Vec<usize> = {
                let tabs = &self.sides[side].tabs;
                let mut o: Vec<usize> = (0..tabs.len()).collect();
                o.sort_by_key(|&i| !tabs[i].sel.0);
                o
            };
            let hit = order.into_iter().find(|&i| {
                let (x, y) = tab_pos(side, i, vw);
                free && m.0 >= x - 43.75 && m.0 < x + 45.6 && m.1 >= y - 7.5 && m.1 < y + 7.5
            });
            for (i, t) in self.sides[side].tabs.iter_mut().enumerate() {
                let on = hit == Some(i);
                if on != t.hov.0 {
                    t.hov = (on, now);
                    if on {
                        sounds.push("click-short")
                    }
                }
            }
            if let (true, Some(i)) = (press, hit) {
                took = true;
                sounds.push("click-short-confirm");
                self.select(side, i, now);
            }
        }
        took
    }
}

impl Ranking {
    /// The team results' sprites, into the scrolling manager's list.
    pub(super) fn draw_team(
        &self,
        t: &TeamView,
        out: &mut Vec<(f32, Cmd)>,
        now: f64,
        vw: f32,
        r: f32,
    ) {
        let put = |out: &mut Vec<(f32, Cmd)>,
                   depth: f32,
                   sp: &Sp,
                   (x, y): (f32, f32),
                   (ax, ay): (f32, f32),
                   (sx, sy): (f32, f32),
                   rot: f32,
                   rgb: [f32; 3],
                   alpha: f32| {
            let k = 0.625 / sp.scale as f32 * r;
            let (sw, sh) = (sp.img.w as f32 * k * sx, sp.img.h as f32 * k * sy);
            out.push((
                depth,
                Cmd::Sprite {
                    img: sp.img.clone(),
                    cx: x * r - sw * ax + sw / 2.0,
                    cy: y * r - sh * ay + sh / 2.0,
                    w: sw,
                    h: sh,
                    ang: rot,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: rgb.map(|v| v / 255.0),
                    alpha,
                    additive: false,
                },
            ));
        };
        if let Some((img, rgb)) = &t.heading {
            let (iw, ih) = (img.w as f32, img.h as f32);
            out.push((
                1.0,
                Cmd::Sprite {
                    img: img.clone(),
                    cx: (crate::width_scaled(vw) / 2.0 * r - iw / 2.0).round() + iw / 2.0,
                    cy: (85.0 * r - ih / 2.0).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: rgb.map(|v| v / 255.0),
                    alpha: 1.0,
                    additive: false,
                },
            ));
        }
        let panel_y = if t.new_style { 107.0 } else { 97.0 };
        for side in 0..2 {
            let off = side_offset(side, vw);
            if let Some(p) = &t.panel {
                put(
                    out,
                    0.79,
                    p,
                    (if side == 0 { 1.0 } else { off }, panel_y),
                    (0.0, 0.0),
                    (0.715, 0.77),
                    0.0,
                    [255.0; 3],
                    1.0,
                )
            }
            for s in &t.statics[side] {
                let Some(sp) = &s.sp else { continue };
                let (alpha, scale) = match s.at {
                    None => (1.0, s.scale.0),
                    Some(at) if now < at => continue,
                    Some(at) => {
                        let p = ease_in(prog(now, at, 400.0));
                        (p, s.scale.0 + (s.scale.1 - s.scale.0) * p)
                    }
                };
                put(
                    out,
                    s.depth,
                    sp,
                    (s.pos.0 + off, s.pos.1),
                    s.origin,
                    (scale, scale),
                    s.rot,
                    s.tint,
                    alpha,
                );
            }
            for tx in &t.sides[side].texts {
                let a = ease_out(prog(now, tx.at, tx.ms));
                self.score_text(
                    out,
                    0.8,
                    &tx.s,
                    (tx.pos.0 + off, tx.pos.1),
                    tx.origin,
                    tx.mult,
                    tx.spacing,
                    false,
                    a,
                    r,
                );
            }
            // HP graphs (depth 0.85), each drawn along its length over its time
            for (t0, ms, segs) in &t.sides[side].graphs {
                let mut left = segs.iter().map(|s| seg_len(s.0, s.1)).sum::<f32>()
                    * ((now - t0) / ms).min(1.0) as f32;
                let mut drawn = vec![];
                for &(a, b, green) in segs {
                    let l = seg_len(a, b);
                    let end = if l < left {
                        b
                    } else {
                        let k = left / l.max(1e-6);
                        (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
                    };
                    drawn.push((
                        (a.0 + off, a.1),
                        (end.0 + off, end.1),
                        if green { super::GREEN } else { super::RED },
                    ));
                    if l >= left {
                        break;
                    }
                    left -= l;
                }
                out.extend(graph_lines(&drawn, r).into_iter().map(|c| (0.85, c)));
            }
            // tabs: `selection-tab` (origin (70, 12)) BlueViolet, hovered +20 / +50 / +50 over 80 ms; the selected one white (100 ms)
            // with black text (20 ms), on top; 12 pt bold text, shadowed unless selected
            let Some(tab) = &t.tab else { continue };
            let hover: [f32; 3] =
                std::array::from_fn(|j| (BLUE_VIOLET[j] + [20.0, 50.0, 50.0][j]).min(255.0));
            for (i, tb) in t.sides[side].tabs.iter().enumerate().rev() {
                let (x, y) = tab_pos(side, i, vw);
                let depth = 0.8 - i as f32 * 0.0002 + if tb.sel.0 { 0.001 } else { 0.0 };
                let hp = prog(now, tb.hov.1, 80.0);
                let base: [f32; 3] = std::array::from_fn(|j| {
                    BLUE_VIOLET[j]
                        + (hover[j] - BLUE_VIOLET[j]) * if tb.hov.0 { hp } else { 1.0 - hp }
                });
                let (bg, fg) = if tb.sel.0 {
                    let p = prog(now, tb.sel.1, 100.0);
                    (
                        std::array::from_fn(|j| base[j] + (255.0 - base[j]) * p),
                        [255.0 * (1.0 - prog(now, tb.sel.1, 20.0)); 3],
                    )
                } else {
                    let p = prog(now, tb.sel.1, 20.0);
                    (
                        std::array::from_fn(|j| 255.0 + (base[j] - 255.0) * p),
                        [255.0 * p; 3],
                    )
                };
                put(
                    out,
                    depth,
                    tab,
                    (x - 70.0 * 0.625, y - 12.0 * 0.625),
                    (0.0, 0.0),
                    (1.0, 1.0),
                    0.0,
                    bg,
                    1.0,
                );
                if let Some(img) = &tb.img[tb.sel.0 as usize] {
                    let (iw, ih) = (img.w as f32, img.h as f32);
                    out.push((
                        depth + 0.0001,
                        Cmd::Sprite {
                            img: img.clone(),
                            cx: (x * r - iw / 2.0).round() + iw / 2.0,
                            cy: (y * r - ih / 2.0).round() + ih / 2.0,
                            w: iw,
                            h: ih,
                            ang: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: fg.map(|v| v / 255.0),
                            alpha: 1.0,
                            additive: false,
                        },
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_totals_add_up_and_average_the_hp_by_index() {
        let s = |n300, hp: Vec<(f32, f32)>| {
            (
                Score {
                    n300,
                    max_combo: 10,
                    hp,
                    ..Default::default()
                },
                1000,
            )
        };
        let (t, total) = team_total(
            &[
                s(5, vec![(0.0, 1.0), (10.0, 0.5)]),
                s(3, vec![(0.0, 0.5), (10.0, 0.0), (20.0, 1.0)]),
            ],
            false,
        );
        assert_eq!((t.n300, t.max_combo, total), (8, 20, 2000));
        assert_eq!(t.hp, vec![(0.0, 0.75), (10.0, 0.25)]);
        // tag team VS: merged by time, the first sample at a time kept
        let (t, _) = team_total(
            &[
                s(1, vec![(0.0, 1.0), (10.0, 0.5)]),
                s(1, vec![(5.0, 0.2), (10.0, 0.0)]),
            ],
            true,
        );
        assert_eq!(t.hp, vec![(0.0, 1.0), (5.0, 0.2), (10.0, 0.5)]);
        assert_eq!(
            (tab_pos(0, 4, 640.0)),
            (56.0 + 74.0 + 40.0, 113.0 + 6.0 - 14.0 - 13.0)
        );
    }
}
