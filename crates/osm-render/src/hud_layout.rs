//! osu!(lazer)'s skin layouts (an osmium extra, off with `LEGACY=1`): a skin's `MainHUDComponents.json`, written by lazer's skin
//! editor, places the HUD items. The stable items lazer has a "legacy" counterpart of (score, accuracy, combo, health bar, song progress
//! pie, key overlay, hit error meters) are drawn the stable way and moved to where the layout puts them; `SkinnableSprite`s draw the skin
//! image they name. Lazer-only components (Argon / Triangles pieces, pp counter, leaderboard, avatars, texts…) are not drawn.
//!
//! Coordinates are lazer's: the HUD fills the window at a 1024x768 draw size kept by the smaller axis (`min(w / 1024, h / 768)`
//! px per unit), each item at `anchor point + position`, rotated and scaled about its origin point on its box (content plus margin).
use crate::account::Json;
use crate::draw::{Canvas, Cmd};

/// A HUD item lazer can place that osmium draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Score, Accuracy, Combo, Health, Progress, Keys, ErrorBar, ErrorColour, Sprite }

impl Kind {
    /// The kind of a serialised type name ("osu.Game.Skinning.LegacyScoreCounter, osu.Game, …"), with lazer's renames.
    fn of(ty: &str) -> Option<Kind> {
        let name = ty.split(',').next()?.trim().rsplit('.').next()?;
        Some(match name {
            "LegacyScoreCounter" => Kind::Score,
            "LegacyAccuracyCounter" => Kind::Accuracy,
            "LegacyDefaultComboCounter" | "LegacyComboCounter" => Kind::Combo,
            "LegacyHealthDisplay" => Kind::Health,
            "LegacySongProgress" => Kind::Progress,
            "LegacyKeyCounterDisplay" => Kind::Keys,
            "BarHitErrorMeter" => Kind::ErrorBar,
            "ColourHitErrorMeter" => Kind::ErrorColour,
            "SkinnableSprite" => Kind::Sprite,
            _ => return None,
        })
    }

    /// Lazer's HUD has one container for every ruleset and one per ruleset; combo counters default to the ruleset's.
    fn ruleset_section(self) -> bool { self == Kind::Combo }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    /// lazer's `Anchor` flags: y0 1, y1 2, y2 4 (top / centre / bottom), x0 8, x1 16, x2 32 (left / centre / right)
    pub anchor: u32, pub origin: u32,
    pub pos: (f32, f32), /// degrees, clockwise
    pub rot: f32, pub scale: (f32, f32),
    /// `SkinnableSprite`'s texture name
    pub sprite: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// the every-ruleset section; None: not in the file (stable's own placement)
    global: Option<Vec<Item>>,
    /// per ruleset ("osu", "taiko", "fruits", "mania")
    rulesets: Vec<(String, Vec<Item>)>,
}

/// Where one copy of an item goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place<'a> { Native, At(&'a Item) }

/// How the item was drawn: local point (0, 0) (content top-left, inside the margin) at `at` screen px, `k` px per local unit,
/// local axes turned `rot` rad clockwise.
#[derive(Clone, Copy, Debug)]
pub struct Native { pub at: (f32, f32), pub k: f32, pub rot: f32 }

/// The item's content size in local units and its margin (left, top, right, bottom).
#[derive(Clone, Copy, Debug)]
pub struct Bounds { pub w: f32, pub h: f32, pub margin: [f32; 4] }

impl Bounds { pub fn new(w: f32, h: f32) -> Self { Self { w, h, margin: [0.0; 4] } } }

impl Layout {
    /// `MainHUDComponents.json` in the skin folder (None without one, or when osmium's extras are off).
    pub fn load(skin_dir: Option<&std::path::Path>) -> Option<Layout> {
        if !crate::extras::enabled() { return None }
        let bytes = osm_assets::read_ci(&skin_dir?.join("MainHUDComponents.json"))?;
        Self::parse(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}'))
    }

    pub fn parse(s: &str) -> Option<Layout> {
        let num = |v: Option<&Json>| match v { Some(Json::Num(n)) => Some(*n as f32), _ => None };
        let get = |o: &[(String, Json)], k: &str| o.iter().find(|e| e.0 == k).map(|e| e.1.clone());
        let vec2 = |v: Option<Json>, d: f32| match v { Some(Json::Obj(o)) => (num(get(&o, "x").as_ref()).unwrap_or(d), num(get(&o, "y").as_ref()).unwrap_or(d)), _ => (d, d) };
        let items = |v: &Json| -> Vec<Item> {
            let Json::Arr(a) = v else { return vec![] };
            a.iter().filter_map(|d| {
                let Json::Obj(o) = d else { return None };
                let Some(Json::Str(ty)) = get(o, "Type") else { return None };
                let sprite = match get(o, "Settings") { Some(Json::Obj(s)) => match get(&s, "sprite_name") { Some(Json::Str(n)) => Some(n), _ => None }, _ => None };
                Some(Item { kind: Kind::of(&ty)?, anchor: num(get(o, "Anchor").as_ref()).unwrap_or(9.0) as u32, origin: num(get(o, "Origin").as_ref()).unwrap_or(9.0) as u32,
                    pos: vec2(get(o, "Position"), 0.0), rot: num(get(o, "Rotation").as_ref()).unwrap_or(0.0), scale: vec2(get(o, "Scale"), 1.0), sprite })
            }).collect()
        };
        let mut l = Layout::default();
        let version = match Json::parse(s)? {
            // the old format: a bare list, all in the every-ruleset section
            a @ Json::Arr(_) => { l.global = Some(items(&a)); 0 }
            Json::Obj(o) => {
                let Some(Json::Obj(d)) = get(&o, "DrawableInfo") else { return None };
                for (k, v) in &d { if k == "global" { l.global = Some(items(v)) } else { l.rulesets.push((k.clone(), items(v))) } }
                num(get(&o, "Version").as_ref()).unwrap_or(0.0) as i32
            }
            _ => return None,
        };
        // version 1 moved the combo counters out of the every-ruleset section into each ruleset's
        if version < 1 {
            if let Some(g) = &mut l.global {
                let combos: Vec<Item> = g.iter().filter(|i| i.kind == Kind::Combo).cloned().collect();
                g.retain(|i| i.kind != Kind::Combo);
                for rs in ["osu", "taiko", "fruits", "mania"] {
                    match l.rulesets.iter_mut().find(|r| r.0 == rs) { Some(r) => r.1.extend(combos.iter().cloned()), None => l.rulesets.push((rs.into(), combos.clone())) }
                }
            }
        }
        Some(l)
    }

    /// The textures the `SkinnableSprite`s name.
    pub fn sprite_names(&self) -> impl Iterator<Item = &str> {
        self.global.iter().flatten().chain(self.rulesets.iter().flat_map(|r| &r.1)).filter_map(|i| i.sprite.as_deref())
    }

    /// Every copy of `kind` to draw in ruleset `rs`: stable's own one while its section isn't in the layout, plus every item placing it.
    pub fn places(&self, rs: &str, kind: Kind) -> Vec<Place<'_>> {
        let ruleset = self.rulesets.iter().find(|r| r.0 == rs).map(|r| &r.1);
        let own = if kind.ruleset_section() { ruleset } else { self.global.as_ref() };
        let native = own.is_none().then_some(Place::Native);
        native.into_iter().chain(self.global.iter().chain(ruleset).flatten().filter(|i| i.kind == kind).map(Place::At)).collect()
    }
}

/// `places` without a layout: stable's own placement.
pub fn places<'a>(l: Option<&'a Layout>, rs: &str, kind: Kind) -> Vec<Place<'a>> { l.map_or(vec![Place::Native], |l| l.places(rs, kind)) }

/// Replaces the commands from `from` (one item drawn the stable way, as `native` says) with a copy per place.
pub fn place(cv: &mut Canvas, from: usize, places: &[Place], native: Native, b: Bounds) {
    if places == [Place::Native] { return }
    let drawn: Vec<Cmd> = cv.cmds.drain(from..).collect();
    let s = (cv.w as f32 / 1024.0).min(cv.h as f32 / 768.0);
    let parent = (cv.w as f32 / s, cv.h as f32 / s);
    for p in places {
        let Place::At(item) = p else { cv.cmds.extend(drawn.iter().cloned()); continue };
        let m = transform(item, native, b, s, parent);
        cv.cmds.extend(drawn.iter().cloned().map(|c| apply(&m, c)));
    }
}

/// A 2x3 affine map: (x, y) -> (a x + b y + c, d x + e y + f).
type Affine = [f32; 6];

/// Native screen px -> the item's px: local u = Rn⁻¹ (P − at) / k, then s · (anchor + position + R S (u − origin)).
fn transform(item: &Item, n: Native, b: Bounds, s: f32, parent: (f32, f32)) -> Affine {
    let frac = |a: u32, lo: u32| if a & (lo << 2) != 0 { 1.0 } else if a & (lo << 1) != 0 { 0.5 } else { 0.0 };
    let [ml, mt, mr, mb] = b.margin;
    let size = (b.w + ml + mr, b.h + mt + mb);
    let origin = (frac(item.origin, 8) * size.0 - ml, frac(item.origin, 1) * size.1 - mt);
    let anchor = (frac(item.anchor, 8) * parent.0, frac(item.anchor, 1) * parent.1);
    let (sr, cr) = item.rot.to_radians().sin_cos();
    let (sn, cn) = (-n.rot).sin_cos();
    // R S Rn⁻¹ · s / k
    let rs = [cr * item.scale.0, -sr * item.scale.1, sr * item.scale.0, cr * item.scale.1];
    let ninv = [cn, -sn, sn, cn];
    let k = s / n.k;
    let l = [(rs[0] * ninv[0] + rs[1] * ninv[2]) * k, (rs[0] * ninv[1] + rs[1] * ninv[3]) * k, (rs[2] * ninv[0] + rs[3] * ninv[2]) * k, (rs[2] * ninv[1] + rs[3] * ninv[3]) * k];
    let base = (s * (anchor.0 + item.pos.0 - (rs[0] * origin.0 + rs[1] * origin.1)), s * (anchor.1 + item.pos.1 - (rs[2] * origin.0 + rs[3] * origin.1)));
    [l[0], l[1], base.0 - (l[0] * n.at.0 + l[1] * n.at.1), l[2], l[3], base.1 - (l[2] * n.at.0 + l[3] * n.at.1)]
}

fn apply(m: &Affine, c: Cmd) -> Cmd {
    let pt = |(x, y): (f32, f32)| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
    let lin = |(x, y): (f32, f32)| (m[0] * x + m[1] * y, m[3] * x + m[4] * y);
    match c {
        Cmd::Sprite { img, cx, cy, w, h, ang, uv, tint, alpha, additive } => {
            let (cx, cy) = pt((cx, cy));
            // the quad's edge vectors through the map (exact for whole quarter turns of the sprite itself)
            let (sa, ca) = ang.sin_cos();
            let (wv, hv) = (lin((ca * w, sa * w)), lin((-sa * h, ca * h)));
            let mirrored = wv.0 * hv.1 - wv.1 * hv.0 < 0.0;
            let uv = if mirrored { [uv[0], uv[3], uv[2], uv[1]] } else { uv };
            Cmd::Sprite { img, cx, cy, w: wv.0.hypot(wv.1), h: hv.0.hypot(hv.1), ang: wv.1.atan2(wv.0), uv, tint, alpha, additive }
        }
        Cmd::Tris { pts, rgb, alpha, additive } => Cmd::Tris { pts: pts.into_iter().map(pt).collect(), rgb, alpha, additive },
        // (the HUD draws only sprites and flat triangles)
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{ "Version": 1, "DrawableInfo": {
        "global": [
          { "Type": "osu.Game.Skinning.LegacyScoreCounter, osu.Game, Version=2026.804.2.0", "Position": { "x": -2.0, "y": 19.0 }, "Rotation": 0.0,
            "Scale": { "x": 1.0, "y": 1.0 }, "Anchor": 33, "Origin": 33, "Settings": {}, "Children": [] },
          { "Type": "osu.Game.Screens.Play.HUD.ArgonWedgePiece, osu.Game", "Position": { "x": 0, "y": 0 }, "Anchor": 9, "Origin": 9 },
          { "Type": "osu.Game.Skinning.SkinnableSprite, osu.Game", "Position": { "x": 0, "y": 0 }, "Anchor": 36, "Origin": 36, "Settings": { "sprite_name": "cat.png" } }
        ],
        "osu": [ { "Type": "osu.Game.Skinning.LegacyDefaultComboCounter, osu.Game", "Position": { "x": 0, "y": 0 }, "Rotation": 90.0, "Anchor": 12, "Origin": 12 } ],
        "mania": []
    } }"#;

    #[test]
    fn parses_sections_and_falls_back_per_section() {
        let l = Layout::parse(FILE).unwrap();
        let score = l.places("osu", Kind::Score);
        assert!(matches!(score[..], [Place::At(i)] if i.pos == (-2.0, 19.0) && i.anchor == 33));
        // listed nowhere but its section exists: hidden
        assert!(l.places("osu", Kind::Health).is_empty());
        // combo: the ruleset section; taiko has none, so stable's own
        assert_eq!(l.places("taiko", Kind::Combo), vec![Place::Native]);
        assert!(l.places("mania", Kind::Combo).is_empty());
        assert_eq!(l.places("osu", Kind::Sprite).len(), 1);
        assert!(matches!(l.places("osu", Kind::Sprite)[0], Place::At(i) if i.sprite.as_deref() == Some("cat.png")));
        // the old bare-list format: everything global, combos moved into each ruleset
        let old = Layout::parse(r#"[ { "Type": "osu.Game.Skinning.LegacyComboCounter, osu.Game", "Anchor": 12, "Origin": 12 } ]"#).unwrap();
        assert!(old.places("osu", Kind::Score).is_empty());
        assert_eq!(old.places("fruits", Kind::Combo).len(), 1);
    }

    #[test]
    fn places_by_anchor_origin_margin_scale_and_rotation() {
        // 1024x768: one px per unit. A 100x20 box with margin 10 drawn natively at (0, 0), 1 px per unit
        let mut cv = Canvas::new(1024, 768, 0);
        let draw = |cv: &mut Canvas| cv.rect(0.0, 0.0, 100.0, 20.0, [255.0; 3], 1.0, false);
        let b = Bounds { w: 100.0, h: 20.0, margin: [10.0; 4] };
        let n = Native { at: (0.0, 0.0), k: 1.0, rot: 0.0 };
        let item = Item { kind: Kind::Score, anchor: 33, origin: 33, pos: (-5.0, 0.0), rot: 0.0, scale: (2.0, 2.0), sprite: None };
        draw(&mut cv);
        place(&mut cv, 0, &[Place::At(&item)], n, b);
        // top right: the box (120 x 40 units) ends 5 left of the edge at scale 2: content right edge = 1024 − 5 − 2·10
        let Cmd::Tris { pts, .. } = &cv.cmds[0] else { panic!() };
        assert_eq!((pts[1], pts[2]), ((999.0, 20.0), (999.0, 60.0)));
        assert_eq!(pts[0], (799.0, 20.0));
        // turned 90° clockwise about a centre origin at the screen's centre
        let item = Item { anchor: 18, origin: 18, pos: (0.0, 0.0), rot: 90.0, scale: (1.0, 1.0), ..item };
        cv.cmds.clear();
        draw(&mut cv);
        place(&mut cv, 0, &[Place::At(&item)], n, b);
        let Cmd::Tris { pts, .. } = &cv.cmds[0] else { panic!() };
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(pts[0], (512.0 + 10.0, 384.0 - 50.0)), "{:?}", pts[0]);
        // a sprite keeps its size and turns with the item; mirrored scale flips its texture
        let s = Cmd::Sprite { img: std::sync::Arc::new(osm_assets::Image { w: 1, h: 1, rgba: vec![0; 4] }), cx: 50.0, cy: 10.0, w: 100.0, h: 20.0, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false };
        let Cmd::Sprite { cx, cy, w, h, ang, .. } = apply(&transform(&item, n, b, 1.0, (1024.0, 768.0)), s.clone()) else { panic!() };
        assert!(near((cx, cy), (512.0, 384.0)) && near((w, h), (100.0, 20.0)) && (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let flip = Item { rot: 0.0, scale: (1.0, -1.0), ..item };
        let Cmd::Sprite { uv, .. } = apply(&transform(&flip, n, b, 1.0, (1024.0, 768.0)), s) else { panic!() };
        assert_eq!(uv, [0.0, 1.0, 1.0, 0.0]);
    }
}
