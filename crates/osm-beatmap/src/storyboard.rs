//! Storyboards: the `[Events]` parser (stable's, run over the .osu then the .osb) and the per-sprite transform
//! evaluation of stable's pSprite, kept stateful like stable (loop iterations shift
//! forward in place, flip / additive state persists between frames). Drawing lives in `osm_render::storyboard`.

/// `StoryLayer`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Background,
    Fail,
    Pass,
    Foreground,
    Overlay,
}

/// stable's `Origins` enum order (numeric values in files index this).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    TopLeft,
    Centre,
    CentreLeft,
    TopRight,
    BottomCentre,
    TopCentre,
    Custom,
    CentreRight,
    BottomLeft,
    BottomRight,
}

impl Origin {
    /// Origin point as a fraction of the texture; Custom stays at (0, 0).
    pub fn frac(self) -> (f32, f32) {
        match self {
            Origin::TopLeft | Origin::Custom => (0.0, 0.0),
            Origin::Centre => (0.5, 0.5),
            Origin::CentreLeft => (0.0, 0.5),
            Origin::TopRight => (1.0, 0.0),
            Origin::BottomCentre => (0.5, 1.0),
            Origin::TopCentre => (0.5, 0.0),
            Origin::CentreRight => (1.0, 0.5),
            Origin::BottomLeft => (0.0, 1.0),
            Origin::BottomRight => (1.0, 1.0),
        }
    }
}

/// Transform types, values of stable's flags enum (the sort key after start and end).
pub const MOVE: u16 = 1;
pub const FADE: u16 = 2;
pub const SCALE: u16 = 4;
pub const ROTATE: u16 = 8;
pub const COLOUR: u16 = 0x10;
pub const FLIP_H: u16 = 0x20;
pub const FLIP_V: u16 = 0x40;
pub const MOVE_X: u16 = 0x80;
pub const MOVE_Y: u16 = 0x100;
pub const VSCALE: u16 = 0x200;
pub const ADDITIVE: u16 = 0x400;

/// One transform. Values: floats in `a[0]`/`b[0]`, vectors in `[0..2]`, colours as 0..255 in `[0..3]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cmd {
    pub kind: u16,
    pub easing: i32,
    pub start: i32,
    pub end: i32,
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// unrolled from a loop of `count` > 1 iterations: gap after each pass (loop length − own length), iterations done so far
    pub count: i32,
    pub delay: i32,
    pub iter: i32,
}

impl Cmd {
    fn looping(&self) -> bool {
        self.count > 1
    }
    fn dur(&self) -> i32 {
        self.end - self.start
    }
    fn key(&self) -> (i32, i32, u16) {
        (self.start, self.end, self.kind)
    }
}

/// Inserts `c` into the (start, end, type)-sorted `list` where stable's binary-search insert puts it (an equal element's
/// index, else the insertion point), so commands with equal keys end up in stable's order. Returns the index.
fn add_in_place(list: &mut Vec<Cmd>, c: Cmd) -> usize {
    let (mut lo, mut hi) = (0isize, list.len() as isize - 1);
    let mut at = None;
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        match list[mid as usize].key().cmp(&c.key()) {
            std::cmp::Ordering::Equal => {
                at = Some(mid as usize);
                break;
            }
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid - 1,
        }
    }
    let i = at.unwrap_or(lo as usize);
    list.insert(i, c);
    i
}

#[derive(Debug, Clone, PartialEq)]
pub enum TriggerKind {
    /// `HitSound[Set][AdditionSet][Addition][CustomIndex]`: sets -1 = All, additions 0 = any, custom None = any
    HitSound {
        set: i32,
        add: i32,
        additions: i32,
        custom: Option<i32>,
    },
    Passing,
    Failing,
    HitObjectHit,
}

/// `T,name,start,end[,group]`: commands (relative times) applied from the moment it fires inside [start, end] (end 0: always).
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub kind: TriggerKind,
    pub start: i32,
    pub end: i32,
    pub group: i32,
    pub cmds: Vec<Cmd>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Anim {
    pub frames: i32,
    pub delay: f64,
    pub once: bool,
}

/// A Sprite / Animation event plus its evaluation state.
#[derive(Debug, Clone)]
pub struct Sprite {
    pub layer: Layer,
    pub origin: Origin,
    pub path: String,
    pub anim: Option<Anim>,
    /// stable's depth (0.5 + layer·0.1 + 0.0001 per sprite in file order); drawn in ascending order within a layer group
    pub depth: f32,
    /// sorted (start, end, type), loops unrolled
    pub cmds: Vec<Cmd>,
    pub triggers: Vec<Trigger>,
    /// per trigger: the commands its last firing added (removed when it fires again)
    fired: Vec<Vec<Cmd>>,
    /// always drawn (set by triggers)
    always: bool,
    pub st: State,
    /// animation anchor (first transform start at the first drawn frame), `None` until then
    anim_t0: Option<f64>,
}

/// Evaluated sprite values (stable pSprite fields).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    pub pos: (f32, f32),
    pub alpha: f32,
    pub scale: f32,
    pub vscale: (f32, f32),
    pub rot: f32,
    pub colour: [u8; 3],
    pub additive: bool,
}

impl State {
    pub fn flip_h(&self) -> bool {
        self.vscale.0 < 0.0
    }
    pub fn flip_v(&self) -> bool {
        self.vscale.1 < 0.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub time: i32,
    pub layer: Layer,
    pub path: String,
    pub volume: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub path: String,
    pub start: i32,
    pub offset: (f32, f32),
}

#[derive(Debug, Clone, Default)]
pub struct Storyboard {
    pub sprites: Vec<Sprite>,
    pub samples: Vec<Sample>,
    pub videos: Vec<Video>,
    /// the background event's file
    pub background: Option<String>,
    /// `WidescreenStoryboard`, `UseSkinSprites`, `StoryFireInFront` (default on) from `[General]`
    pub widescreen: bool,
    pub skin_sprites: bool,
    pub fire_in_front: bool,
    /// latest / earliest top-level command time (loop and trigger commands count with their relative times)
    pub end: i32,
    pub earliest: i32,
    /// a sprite uses the background image: the background is not drawn
    pub replaces_bg: bool,
    /// any Fail / Pass layer event
    pub pass_fail: bool,
}

impl Storyboard {
    /// Any visible storyboard sprite.
    pub fn has_sprites(&self) -> bool {
        !self.sprites.is_empty()
    }
}

fn layer(s: &str) -> Option<Layer> {
    Some(match s.trim() {
        "Background" | "0" => Layer::Background,
        "Fail" | "1" => Layer::Fail,
        "Pass" | "2" => Layer::Pass,
        "Foreground" | "3" => Layer::Foreground,
        "Overlay" | "4" => Layer::Overlay,
        _ => return None,
    })
}

fn origin(s: &str) -> Option<Origin> {
    const N: [&str; 10] = [
        "TopLeft",
        "Centre",
        "CentreLeft",
        "TopRight",
        "BottomCentre",
        "TopCentre",
        "Custom",
        "CentreRight",
        "BottomLeft",
        "BottomRight",
    ];
    const O: [Origin; 10] = [
        Origin::TopLeft,
        Origin::Centre,
        Origin::CentreLeft,
        Origin::TopRight,
        Origin::BottomCentre,
        Origin::TopCentre,
        Origin::Custom,
        Origin::CentreRight,
        Origin::BottomLeft,
        Origin::BottomRight,
    ];
    let s = s.trim();
    N.iter()
        .position(|n| *n == s)
        .or_else(|| s.parse::<usize>().ok().filter(|&i| i < 10))
        .map(|i| O[i])
}

/// Quotes trimmed, '\' -> '/', trailing separators dropped.
pub fn clean_path(s: &str) -> String {
    s.trim()
        .trim_matches('"')
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

/// Enum prefix parse: the enum name `s` starts with (longest match).
fn prefix<'a>(s: &'a str, names: &[(&str, i32)]) -> Option<(i32, &'a str)> {
    names
        .iter()
        .filter(|(n, _)| s.starts_with(n))
        .max_by_key(|(n, _)| n.len())
        .map(|(n, v)| (*v, &s[n.len()..]))
}

fn trigger_kind(s: &str) -> Option<TriggerKind> {
    let (k, rest) = prefix(
        s,
        &[
            ("HitSound", 1),
            ("Passing", 2),
            ("Failing", 3),
            ("HitObjectHit", 4),
        ],
    )?;
    match k {
        2..=4 => rest.is_empty().then_some(match k {
            2 => TriggerKind::Passing,
            3 => TriggerKind::Failing,
            _ => TriggerKind::HitObjectHit,
        }),
        _ => {
            const SETS: [(&str, i32); 5] = [
                ("All", -1),
                ("None", 0),
                ("Normal", 1),
                ("Soft", 2),
                ("Drum", 3),
            ];
            let (mut set, mut add, mut text, mut has_set, mut has_add) =
                (-1, -1, rest, false, false);
            if let Some((v, r)) = prefix(text, &SETS).filter(|p| p.0 != 0) {
                (set, text, has_set) = (v, r, true);
                if let Some((v, r)) = prefix(text, &SETS).filter(|p| p.0 != 0) {
                    (add, text, has_add) = (v, r, true)
                }
            }
            let mut additions = 0;
            if let Some((v, r)) = prefix(text, &[("Whistle", 2), ("Finish", 4), ("Clap", 8)]) {
                (additions, text) = (v, r)
            }
            // the description must read back exactly ("+1" or " 1" don't)
            let custom = text.parse::<i32>().ok().filter(|c| c.to_string() == text);
            // "HitSoundDrumWhistle": a lone set before an addition is the addition set
            if additions != 0 && has_set && !has_add {
                (add, set) = (set, -1)
            }
            // the description must round-trip (stable throws otherwise)
            (custom.is_some() || text.is_empty()).then_some(TriggerKind::HitSound {
                set,
                add,
                additions,
                custom,
            })
        }
    }
}

/// Where the parsed commands of the current event go.
enum Ctx {
    Sprite,
    Loop(i32, i32, Vec<Cmd>),
    Trigger(Trigger),
}

/// Parses the `[Events]` (and `[Variables]`) of the .osu then the .osb, as stable's loader does.
pub fn parse(osu: &str, osb: Option<&str>) -> Storyboard {
    let mut sb = Storyboard {
        fire_in_front: true,
        ..Default::default()
    };
    let mut version = 14;
    let mut vars: Vec<(String, String)> = vec![];
    let mut depth_n = 0f32;
    for (j, text) in std::iter::once(osu).chain(osb).enumerate() {
        let mut section = String::new();
        let mut lines = text
            .lines()
            .map(|l| l.trim_start_matches('\u{feff}').to_string())
            .peekable();
        while let Some(mut line) = lines.next() {
            if j == 0 && line.starts_with("osu file format v") {
                version = line[17..].trim().parse().unwrap_or(14);
                continue;
            }
            if line.is_empty() || line.starts_with([' ', '_']) || line.starts_with("//") {
                continue;
            }
            if section == "Events" {
                subst(&mut line, &vars)
            }
            // an unknown section name leaves the current section in place (stable's failed enum parse)
            if line.starts_with('[') {
                let name = line.trim_matches(['[', ']']).trim();
                if [
                    "General",
                    "Colours",
                    "Editor",
                    "Metadata",
                    "TimingPoints",
                    "Events",
                    "HitObjects",
                    "Difficulty",
                    "Variables",
                ]
                .contains(&name)
                {
                    section = name.to_string()
                }
                continue;
            }
            match section.as_str() {
                "General" if j == 0 => {
                    if let Some((k, v)) = line.split_once(':') {
                        let on = v.trim().starts_with('1');
                        match k.trim() {
                            "WidescreenStoryboard" => sb.widescreen = on,
                            "UseSkinSprites" => sb.skin_sprites = on,
                            "StoryFireInFront" => sb.fire_in_front = on,
                            _ => {}
                        }
                    }
                }
                "Variables" => {
                    if let [k, v] = line.split('=').collect::<Vec<_>>()[..] {
                        if !vars.iter().any(|p| p.0 == k) {
                            vars.push((k.into(), v.into()))
                        }
                    }
                }
                "Events" => {
                    let f: Vec<&str> = line.trim().split(',').collect();
                    let Some(mut sprite) = event(&mut sb, &f, version, &mut depth_n) else {
                        continue;
                    };
                    // the command lines that follow (indented by ' ' or '_'); commands under events without a sprite still count
                    // for the storyboard's start / end
                    let (mut ctx, mut loops) = (Ctx::Sprite, vec![]);
                    while lines
                        .peek()
                        .is_some_and(|l| !l.trim().is_empty() && l.starts_with([' ', '_']))
                    {
                        let mut l = lines.next().unwrap();
                        subst(&mut l, &vars);
                        command(&mut sb, sprite.as_mut(), &mut ctx, &mut loops, &l);
                    }
                    close(sprite.as_mut(), &mut ctx, &mut loops);
                    if let Some(mut sp) = sprite {
                        // the loops are unrolled once the event's commands are read, in their order
                        for l in loops {
                            for c in l {
                                add_in_place(&mut sp.cmds, c);
                            }
                        }
                        sp.fired = vec![vec![]; sp.triggers.len()];
                        sb.sprites.push(sp);
                    }
                }
                _ => {}
            }
        }
    }
    sb.pass_fail |= sb
        .sprites
        .iter()
        .any(|s| matches!(s.layer, Layer::Fail | Layer::Pass));
    sb
}

fn subst(line: &mut String, vars: &[(String, String)]) {
    if !line.contains('$') {
        return;
    }
    for (k, v) in vars {
        *line = line.replace(k.as_str(), v)
    }
}

/// One event line: `None` when stable skips its commands (unknown type, bad sprite / animation line), else the sprite they attach to.
fn event(
    sb: &mut Storyboard,
    f: &[&str],
    version: i32,
    depth_n: &mut f32,
) -> Option<Option<Sprite>> {
    let kind = match f[0].trim() {
        "Background" | "0" => 0,
        "Video" | "1" => 1,
        "Break" | "2" => 2,
        "Colour" | "3" => 3,
        "Sprite" | "4" => 4,
        "Sample" | "5" => 5,
        "Animation" | "6" => 6,
        _ => return None,
    };
    let sprite = event_sprite(sb, kind, f, version, depth_n);
    if sprite.is_none() && (kind == 4 || kind == 6) {
        return None;
    }
    Some(sprite)
}

fn event_sprite(
    sb: &mut Storyboard,
    kind: i32,
    f: &[&str],
    version: i32,
    depth_n: &mut f32,
) -> Option<Sprite> {
    let int = |i: usize| f.get(i).and_then(|s| s.trim().parse::<i32>().ok());
    let flt = |i: usize| f.get(i).and_then(|s| s.trim().parse::<f32>().ok());
    match kind {
        0 | 1 => {
            let path = clean_path(f.get(2)?);
            let ext = path
                .rsplit_once('.')
                .map(|e| e.1.to_ascii_lowercase())
                .unwrap_or_default();
            if ["png", "jpg", "jpeg"].contains(&ext.as_str()) {
                sb.background = Some(path)
            } else if ["avi", "wmv", "mp4", "flv", "mpg", "m4v"].contains(&ext.as_str()) {
                let off = match (int(3), int(4)) {
                    (Some(x), Some(y)) if (x, y) != (1, 1) => (x as f32, y as f32),
                    _ => (0.0, 0.0),
                };
                sb.videos.push(Video {
                    path,
                    start: int(1)?,
                    offset: off,
                });
            }
            None
        }
        2 | 3 => None,
        5 => {
            let s = Sample {
                time: int(1)?,
                layer: layer(f.get(2)?)?,
                path: clean_path(f.get(3)?),
                volume: if f.len() > 4 {
                    int(4)?.clamp(0, 100)
                } else {
                    100
                },
            };
            if matches!(s.layer, Layer::Fail | Layer::Pass) {
                sb.pass_fail = true
            }
            sb.earliest = sb.earliest.min(s.time);
            sb.samples.push(s);
            None
        }
        _ => {
            let (ly, org, path, x, y) = (
                layer(f.get(1)?)?,
                origin(f.get(2)?)?,
                clean_path(f.get(3)?),
                flt(4)?,
                flt(5)?,
            );
            let anim = if kind == 6 {
                let delay = f.get(7)?.trim().parse::<f64>().ok()?;
                let once = match f.get(8).map(|s| s.trim()) {
                    None => false,
                    Some("LoopOnce" | "1") => true,
                    Some("LoopForever" | "0") => false,
                    _ => return None,
                };
                // pre-v6 maps: delays were frame counts at stable's old 60 Hz timing
                let delay = if version < 6 {
                    (0.015 * delay).round() * 1.186 * (1000.0 / 60.0)
                } else {
                    delay
                };
                Some(Anim {
                    frames: int(6)?,
                    delay,
                    once,
                })
            } else {
                None
            };
            // only a Background-layer sprite takes the background's place
            if ly == Layer::Background && sb.background.as_deref() == Some(path.as_str()) {
                sb.replaces_bg = true
            }
            // One global counter in f32
            *depth_n += 0.0001;
            Some(Sprite {
                layer: ly,
                origin: org,
                path,
                anim,
                depth: 0.5 + ly as i32 as f32 * 0.1 + *depth_n,
                cmds: vec![],
                triggers: vec![],
                fired: vec![],
                always: false,
                st: State {
                    pos: (x, y),
                    alpha: 1.0,
                    scale: 1.0,
                    vscale: (1.0, 1.0),
                    rot: 0.0,
                    colour: [255; 3],
                    additive: false,
                },
                anim_t0: None,
            })
        }
    }
}

/// Ends a loop / trigger context: loops are unrolled into `loops` (added to the sprite after the event), triggers kept.
fn close(sp: Option<&mut Sprite>, ctx: &mut Ctx, loops: &mut Vec<Vec<Cmd>>) {
    match std::mem::replace(ctx, Ctx::Sprite) {
        Ctx::Loop(start, count, cmds) => {
            if sp.is_some() {
                if cmds.is_empty() {
                    return;
                }
                let lo = cmds.iter().map(|c| c.start).min().unwrap();
                let hi = cmds.iter().map(|c| c.end).max().unwrap();
                loops.push(
                    cmds.into_iter()
                        .map(|mut c| {
                            if count > 1 {
                                c.delay = (hi - lo) - c.dur();
                                c.count = count
                            }
                            c.start += start;
                            c.end += start;
                            c
                        })
                        .collect(),
                );
            }
        }
        Ctx::Trigger(t) => {
            if let Some(sp) = sp {
                // A sprite with triggers is always drawn and starts transparent
                sp.always = true;
                sp.st.alpha = 0.0;
                sp.triggers.push(t);
            }
        }
        Ctx::Sprite => {}
    }
}

/// One command line (stable's inner loop). Malformed lines are skipped, like stable's per-line catch.
fn command(
    sb: &mut Storyboard,
    mut sp: Option<&mut Sprite>,
    ctx: &mut Ctx,
    loops: &mut Vec<Vec<Cmd>>,
    line: &str,
) {
    let nested = line[1..].starts_with([' ', '_']);
    if !nested {
        close(sp.as_deref_mut(), ctx, loops)
    }
    let f: Vec<&str> = line.trim_matches([' ', '_']).split(',').collect();
    let _ = (|| -> Option<()> {
        let num = |i: usize| f.get(i).and_then(|s| s.trim().parse::<f32>().ok());
        let int = |i: usize| f.get(i).and_then(|s| s.trim().parse::<i32>().ok());
        match f[0] {
            // a nested L / T replaces the open one, which stays on the sprite
            "L" => {
                let l = Ctx::Loop(int(1)?, int(2)?, vec![]);
                close(sp.as_deref_mut(), ctx, loops);
                *ctx = l;
                return Some(());
            }
            "T" => {
                let kind = trigger_kind(f.get(1)?.trim())?;
                let (start, end) = if f.len() > 2 {
                    (int(2)?, int(3)?)
                } else {
                    (0, 0)
                };
                let group = if f.len() > 4 { -int(4)? } else { 0 };
                if group > 0 {
                    return None;
                }
                close(sp.as_deref_mut(), ctx, loops);
                *ctx = Ctx::Trigger(Trigger {
                    kind,
                    start,
                    end,
                    group,
                    cmds: vec![],
                });
                return Some(());
            }
            _ => {}
        }
        let (n, size) = match f[0] {
            "F" | "S" | "R" | "MX" | "MY" => (1, 1),
            "M" | "V" => (2, 2),
            "C" => (3, 3),
            "P" => (1, 0),
            _ => return None,
        };
        let easing = int(1)?;
        let mut start = int(2)?;
        let mut end = if f.get(3)?.is_empty() { start } else { int(3)? };
        let dur = end - start;
        if end > sb.end {
            sb.end = end
        }
        if start < sb.earliest {
            sb.earliest = start
        }
        let mut i = 4;
        let mut first = true;
        let mut last_i = usize::MAX;
        while i < f.len() && last_i != i {
            last_i = i;
            let mut c = Cmd {
                kind: 0,
                easing,
                start,
                end,
                a: [0.0; 3],
                b: [0.0; 3],
                count: 0,
                delay: 0,
                iter: 0,
            };
            if size == 0 {
                // P: one parameter (H / V / A); the step back of 3 on later segments is stable's
                if !first {
                    i = i.saturating_sub(3)
                }
                let p = f.get(i)?.trim();
                i += 1;
                // an unknown parameter still adds a command (type 0: no effect, but it keeps the sprite alive over its span)
                c.kind = match p {
                    "H" => FLIP_H,
                    "V" => FLIP_V,
                    "A" => ADDITIVE,
                    _ => 0,
                };
                // a zero-length P applies from the load on
                if let Some(sp) = sp.as_deref_mut().filter(|_| c.dur() == 0) {
                    match c.kind {
                        FLIP_H => sp.st.vscale.0 = -sp.st.vscale.0.abs(),
                        FLIP_V => sp.st.vscale.1 = -sp.st.vscale.1.abs(),
                        ADDITIVE => sp.st.additive = true,
                        _ => {}
                    }
                }
            } else {
                if !first {
                    i -= n
                }
                let only = i == f.len() - n;
                let col = |k: usize| {
                    f.get(k)
                        .and_then(|s| s.trim().parse::<u8>().ok())
                        .map(f32::from)
                };
                for k in 0..n {
                    c.a[k] = if size == 3 { col(i + k)? } else { num(i + k)? }
                }
                i += n;
                if only {
                    c.b = c.a
                } else {
                    for k in 0..n {
                        c.b[k] = if size == 3 { col(i + k)? } else { num(i + k)? }
                    }
                    i += n
                }
                c.kind = match f[0] {
                    "F" => FADE,
                    "S" => SCALE,
                    "R" => ROTATE,
                    "MX" => MOVE_X,
                    "MY" => MOVE_Y,
                    "M" => MOVE,
                    "V" => VSCALE,
                    _ => COLOUR,
                };
            }
            match ctx {
                Ctx::Sprite => {
                    if let Some(sp) = sp.as_deref_mut() {
                        add_in_place(&mut sp.cmds, c);
                    }
                }
                Ctx::Loop(_, _, v) => {
                    add_in_place(v, c);
                }
                Ctx::Trigger(t) => {
                    add_in_place(&mut t.cmds, c);
                }
            }
            start += dur;
            end += dur;
            first = false;
        }
        Some(())
    })();
}

/// stable's easing: `t` ms into a transform of `d` ms from `b` by `c`.
pub fn ease(e: i32, t: f64, b: f64, c: f64, d: f64) -> f64 {
    if c == 0.0 || t == 0.0 || d == 0.0 {
        return b;
    }
    if t == d {
        return b + c;
    }
    match e {
        2 | 3 => {
            let t = t / d;
            c * t * t + b
        }
        1 | 4 => {
            let t = t / d;
            -c * t * (t - 2.0) + b
        }
        5 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * t * t + b
            } else {
                let t = t - 1.0;
                -c / 2.0 * (t * (t - 2.0) - 1.0) + b
            }
        }
        6 => {
            let t = t / d;
            c * t * t * t + b
        }
        7 => {
            let t = t / d - 1.0;
            c * (t * t * t + 1.0) + b
        }
        8 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * t * t * t + b
            } else {
                let t = t - 2.0;
                c / 2.0 * (t * t * t + 2.0) + b
            }
        }
        9 => {
            let t = t / d;
            c * t * t * t * t + b
        }
        10 => {
            let t = t / d - 1.0;
            -c * (t * t * t * t - 1.0) + b
        }
        11 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * t * t * t * t + b
            } else {
                let t = t - 2.0;
                -c / 2.0 * (t * t * t * t - 2.0) + b
            }
        }
        12 => {
            let t = t / d;
            c * t * t * t * t * t + b
        }
        13 => {
            let t = t / d - 1.0;
            c * (t * t * t * t * t + 1.0) + b
        }
        14 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * t * t * t * t * t + b
            } else {
                let t = t - 2.0;
                c / 2.0 * (t * t * t * t * t + 2.0) + b
            }
        }
        15 => -c * (t / d * 1.5707963705062866).cos() + c + b,
        16 => c * (t / d * 1.5707963705062866).sin() + b,
        17 => -c / 2.0 * ((3.1415927410125732 * t / d).cos() - 1.0) + b,
        18 => c * 2f64.powf(10.0 * (t / d - 1.0)) + b,
        19 => c * (-(2f64.powf(-10.0 * t / d)) + 1.0) + b,
        20 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * 2f64.powf(10.0 * (t - 1.0)) + b
            } else {
                c / 2.0 * (-(2f64.powf(-10.0 * (t - 1.0))) + 2.0) + b
            }
        }
        21 => {
            let t = t / d;
            -c * ((1.0 - t * t).sqrt() - 1.0) + b
        }
        22 => {
            let t = t / d - 1.0;
            c * (1.0 - t * t).sqrt() + b
        }
        23 => {
            let t = t / (d / 2.0);
            if t < 1.0 {
                -c / 2.0 * ((1.0 - t * t).sqrt() - 1.0) + b
            } else {
                let t = t - 2.0;
                c / 2.0 * ((1.0 - t * t).sqrt() + 1.0) + b
            }
        }
        24..=27 => {
            let t = t / d;
            if t == 1.0 {
                return b + c;
            }
            // amplitude = c; s = p / 4 for a negative change, else p / 2π · asin(1) (2π in single precision, so not quite p / 4)
            let p = d * 0.3;
            const TAU: f64 = 6.2831854820251465;
            let s = if c < 0.0 {
                p / 4.0
            } else {
                p / TAU * 1f64.asin()
            };
            match e {
                24 => {
                    let t = t - 1.0;
                    -(c * 2f64.powf(10.0 * t) * ((t * d - s) * TAU / p).sin()) + b
                }
                25 => c * 2f64.powf(-10.0 * t) * ((t * d - s) * TAU / p).sin() + c + b,
                26 => c * 2f64.powf(-10.0 * t) * ((0.5 * t * d - s) * TAU / p).sin() + c + b,
                _ => c * 2f64.powf(-10.0 * t) * ((0.25 * t * d - s) * TAU / p).sin() + c + b,
            }
        }
        28 => {
            let t = t / (d / 2.0);
            if t == 2.0 {
                return b + c;
            }
            let p = d * 0.44999999999999996;
            const TAU: f64 = 6.2831854820251465;
            let s = if c < 0.0 {
                p / 4.0
            } else {
                p / TAU * 1f64.asin()
            };
            let t = t - 1.0;
            if t < 0.0 {
                -0.5 * (c * 2f64.powf(10.0 * t) * ((t * d - s) * TAU / p).sin()) + b
            } else {
                c * 2f64.powf(-10.0 * t) * ((t * d - s) * TAU / p).sin() * 0.5 + c + b
            }
        }
        29 => {
            let s = 1.70158;
            let t = t / d;
            c * t * t * ((s + 1.0) * t - s) + b
        }
        30 => {
            let s = 1.70158;
            let t = t / d - 1.0;
            c * (t * t * ((s + 1.0) * t + s) + 1.0) + b
        }
        31 => {
            let s = 1.70158 * 1.525;
            let t = t / (d / 2.0);
            if t < 1.0 {
                c / 2.0 * (t * t * ((s + 1.0) * t - s)) + b
            } else {
                let t = t - 2.0;
                c / 2.0 * (t * t * ((s + 1.0) * t + s) + 2.0) + b
            }
        }
        32 => c - ease(33, d - t, 0.0, c, d) + b,
        33 => {
            let t = t / d;
            if t < 372.0 / 1023.0 {
                c * (7.5625 * t * t) + b
            } else if t < 744.0 / 1023.0 {
                let t = t - 558.0 / 1023.0;
                c * (7.5625 * t * t + 0.75) + b
            } else if t < 930.0 / 1023.0 {
                let t = t - 837.0 / 1023.0;
                c * (7.5625 * t * t + 0.9375) + b
            } else {
                let t = t - 21.0 / 22.0;
                c * (7.5625 * t * t + 63.0 / 64.0) + b
            }
        }
        34 => {
            if t < d / 2.0 {
                ease(32, t * 2.0, 0.0, c, d) * 0.5 + b
            } else {
                ease(33, t * 2.0 - d, 0.0, c, d) * 0.5 + c * 0.5 + b
            }
        }
        _ => c * (t / d) + b,
    }
}

/// Float value: from at the start, to for a zero-length transform.
fn lerp_f(c: &Cmd, t: i32) -> f32 {
    let (a, b) = (c.a[0], c.b[0]);
    if a == b {
        return a;
    }
    let (n, d) = (t - c.start, c.end - c.start);
    if n == 0 {
        return a;
    }
    if d == 0 {
        return b;
    }
    ease(c.easing, n as f64, a as f64, (b - a) as f64, d as f64) as f32
}

/// Vector version: from at the start AND for a zero-length transform.
fn lerp_v(c: &Cmd, t: i32) -> (f32, f32) {
    let (n, d) = ((t - c.start) as f32, (c.end - c.start) as f32);
    if n == 0.0 || d == 0.0 {
        return (c.a[0], c.a[1]);
    }
    let e = |k: usize| {
        ease(
            c.easing,
            n as f64,
            c.a[k] as f64,
            (c.b[k] - c.a[k]) as f64,
            d as f64,
        ) as f32
    };
    (e(0), e(1))
}

/// Colour version: bytes, truncated.
fn lerp_c(c: &Cmd, t: i32) -> [u8; 3] {
    let a = [c.a[0] as u8, c.a[1] as u8, c.a[2] as u8];
    if c.a == c.b {
        return a;
    }
    let (n, d) = (t - c.start, c.end - c.start);
    if d == 0 || n == 0 {
        return a;
    }
    std::array::from_fn(|k| {
        ease(
            c.easing,
            n as f64,
            c.a[k] as f64,
            (c.b[k] - c.a[k]) as f64,
            d as f64,
        )
        .clamp(0.0, 255.0) as u8
    })
}

fn set_flip(v: &mut f32, on: bool) {
    if (*v < 0.0) != on {
        *v = -*v
    }
}

impl Sprite {
    /// Steps the sprite to song time `t`; true when it is drawn this frame (stable's code 0) and its alpha is visible (> 0.001).
    pub fn update(&mut self, t: i32) -> bool {
        if self.cmds.is_empty() {
            return self.always && self.st.alpha > 0.001;
        }
        self.eval(t, true) && self.st.alpha > 0.001
    }

    fn eval(&mut self, t: i32, shift: bool) -> bool {
        let st = &mut self.st;
        let mut drawn = self.always;
        let (mut future, mut ended, mut loops) = (false, false, false);
        let (mut fh, mut fv, mut fa): (Option<bool>, Option<bool>, Option<bool>) =
            (None, None, None);
        // per type: fade, move, move x, move y, scale (shared by V), rotation, colour
        let (mut f_fade, mut f_move, mut f_mx, mut f_my, mut f_scale, mut f_rot, mut f_col) =
            (false, false, false, false, false, false, false);
        for c in &self.cmds {
            if c.start >= t || c.end > t {
                future = true;
                if c.start > t {
                    continue;
                }
            }
            if c.end <= t {
                ended = true;
                if c.looping() && c.iter < c.count - 1 {
                    loops = true
                }
                if c.end < t {
                    continue;
                }
            }
            drawn = true;
            match c.kind {
                FADE if !f_fade => {
                    st.alpha = lerp_f(c, t);
                    f_fade = true
                }
                MOVE if !f_move => {
                    st.pos = lerp_v(c, t);
                    f_move = true
                }
                MOVE_X if !f_mx => {
                    st.pos.0 = lerp_f(c, t);
                    f_mx = true
                }
                MOVE_Y if !f_my => {
                    st.pos.1 = lerp_f(c, t);
                    f_my = true
                }
                SCALE if !f_scale => {
                    st.scale = lerp_f(c, t);
                    f_scale = true
                }
                VSCALE if !f_scale => {
                    st.vscale = lerp_v(c, t);
                    if fh == Some(true) {
                        st.vscale.0 = -st.vscale.0
                    }
                    if fv == Some(true) {
                        st.vscale.1 = -st.vscale.1
                    }
                    f_scale = true;
                }
                ROTATE if !f_rot => {
                    st.rot = lerp_f(c, t);
                    f_rot = true
                }
                COLOUR if !f_col => {
                    st.colour = lerp_c(c, t);
                    f_col = true
                }
                FLIP_H => {
                    set_flip(&mut st.vscale.0, true);
                    fh = Some(true)
                }
                FLIP_V => {
                    set_flip(&mut st.vscale.1, true);
                    fv = Some(true)
                }
                ADDITIVE => {
                    st.additive = true;
                    fa = Some(true)
                }
                _ => {}
            }
        }
        // loop iterations that ended move on (play mode only shifts forward), then everything is evaluated again
        if loops && shift {
            // walked from the end; a moved command is taken out and re-inserted in order
            let mut moved = false;
            let mut i = self.cmds.len() as isize - 1;
            while i >= 0 {
                let c = &self.cmds[i as usize];
                let left = c.count - c.iter - 1;
                let period = c.dur() + c.delay;
                let n = if c.looping() && c.end <= t && left >= 1 && period != 0 {
                    ((t - c.start) / period).min(left)
                } else {
                    0
                };
                if n != 0 {
                    let mut c = self.cmds.remove(i as usize);
                    let d = c.dur();
                    c.start += period * n;
                    c.end = c.start + d;
                    c.iter += n;
                    // inserted before: the command now at `i` (the one before it) is looked at next
                    if (add_in_place(&mut self.cmds, c) as isize) < i {
                        i += 1
                    }
                    moved = true;
                }
                i -= 1;
            }
            if moved {
                return self.eval(t, false);
            }
        }
        if !(future && ended) && !drawn {
            return false;
        }
        for c in self.cmds.iter().rev().filter(|c| c.end < t) {
            drawn = true;
            match c.kind {
                FADE if !f_fade => {
                    st.alpha = c.b[0];
                    f_fade = true
                }
                MOVE if !(f_move || f_mx || f_my) => {
                    st.pos = (c.b[0], c.b[1]);
                    f_move = true
                }
                MOVE_X if !f_mx => {
                    st.pos.0 = c.b[0];
                    f_mx = true
                }
                MOVE_Y if !f_my => {
                    st.pos.1 = c.b[0];
                    f_my = true
                }
                SCALE if !f_scale => {
                    st.scale = c.b[0];
                    f_scale = true
                }
                VSCALE if !f_scale => {
                    st.vscale = (c.b[0], c.b[1]);
                    if fh == Some(true) {
                        st.vscale.0 = -st.vscale.0
                    }
                    if fv == Some(true) {
                        st.vscale.1 = -st.vscale.1
                    }
                    f_scale = true;
                }
                ROTATE if !f_rot => {
                    st.rot = c.b[0];
                    f_rot = true
                }
                COLOUR if !f_col => {
                    st.colour = [c.b[0] as u8, c.b[1] as u8, c.b[2] as u8];
                    f_col = true
                }
                // an ended parameter stays only if it had no length
                ADDITIVE if fa.is_none() => {
                    st.additive = c.dur() == 0;
                    fa = Some(st.additive)
                }
                FLIP_H if fh.is_none() => {
                    set_flip(&mut st.vscale.0, c.dur() == 0);
                    fh = Some(c.dur() == 0)
                }
                FLIP_V if fv.is_none() => {
                    set_flip(&mut st.vscale.1, c.dur() == 0);
                    fv = Some(c.dur() == 0)
                }
                _ => {}
            }
        }
        if future {
            for c in self.cmds.iter().filter(|c| c.start >= t) {
                match c.kind {
                    FADE if !f_fade => {
                        st.alpha = c.a[0];
                        f_fade = true
                    }
                    MOVE if !(f_move || f_mx || f_my) => {
                        st.pos = (c.a[0], c.a[1]);
                        f_move = true
                    }
                    MOVE_X if !f_mx => {
                        st.pos.0 = c.a[0];
                        f_mx = true
                    }
                    MOVE_Y if !f_my => {
                        st.pos.1 = c.a[0];
                        f_my = true
                    }
                    SCALE if !f_scale => {
                        st.scale = c.a[0];
                        f_scale = true
                    }
                    VSCALE if !f_scale => {
                        st.vscale = (c.a[0], c.a[1]);
                        if fh == Some(true) {
                            st.vscale.0 = -st.vscale.0
                        }
                        if fv == Some(true) {
                            st.vscale.1 = -st.vscale.1
                        }
                        f_scale = true;
                    }
                    ROTATE if !f_rot => {
                        st.rot = c.a[0];
                        f_rot = true
                    }
                    COLOUR if !f_col => {
                        st.colour = [c.a[0] as u8, c.a[1] as u8, c.a[2] as u8];
                        f_col = true
                    }
                    _ => {}
                }
            }
        }
        drawn
    }

    /// Animation frame at `t` of `count` loaded frames: counted from the first transform's start when first drawn; LoopOnce holds the last frame.
    pub fn frame(&mut self, t: i32, count: usize) -> usize {
        let Some(a) = &self.anim else { return 0 };
        if count < 2 || a.delay <= 0.0 {
            return 0;
        }
        // re-anchored when the time goes back before the anchor
        if self.anim_t0.is_some_and(|t0| (t as f64) < t0) {
            self.anim_t0 = None
        }
        let t0 = *self
            .anim_t0
            .get_or_insert(self.cmds.first().map_or(t as f64, |c| c.start as f64));
        let n = ((t as f64 - t0) / a.delay).floor().max(0.0) as i64;
        let last = count as i64 - 1;
        (if a.once { n.min(last) } else { n % (last + 1) }) as usize
    }

    /// Fires trigger `i` at song time `now`. Passing / Failing (`clear_first`) first drop what every trigger of their group
    /// added; outside the trigger's [start, end] window (end 0: none) nothing else happens. Otherwise the previous commands of its explicit
    /// group (else its own) are dropped and its commands start at `now`. Groups key on the explicit group, else on the trigger kind.
    pub fn fire(&mut self, i: usize, now: i32, clear_first: bool) {
        if clear_first {
            self.clear(i, true)
        }
        let tr = &self.triggers[i];
        if tr.end != 0 && (now < tr.start || now > tr.end) {
            return;
        }
        if !clear_first {
            self.clear(i, tr.group != 0)
        }
        let cmds: Vec<Cmd> = self.triggers[i]
            .cmds
            .iter()
            .map(|c| Cmd {
                start: c.start + now,
                end: c.end + now,
                ..c.clone()
            })
            .collect();
        for c in &cmds {
            add_in_place(&mut self.cmds, c.clone());
        }
        self.fired[i] = cmds;
    }

    fn clear(&mut self, i: usize, group: bool) {
        let key = |t: &Trigger| {
            if t.group != 0 {
                t.group
            } else {
                match t.kind {
                    TriggerKind::HitSound { .. } => 1,
                    TriggerKind::Passing => 2,
                    TriggerKind::Failing => 3,
                    TriggerKind::HitObjectHit => 4,
                }
            }
        };
        let me = key(&self.triggers[i]);
        for k in 0..self.triggers.len() {
            if !(k == i || group && key(&self.triggers[k]) == me) {
                continue;
            }
            for c in std::mem::take(&mut self.fired[k]) {
                if let Some(p) = self.cmds.iter().position(|x| *x == c) {
                    self.cmds.remove(p);
                }
            }
        }
    }
}

/// A played hit sound, as stable's trigger check sees it: sound flags (Normal forced on), sets, custom index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitSound {
    pub sound: i32,
    pub set: i32,
    pub add: i32,
    pub custom: i32,
}

impl TriggerKind {
    pub fn matches(&self, h: &HitSound) -> bool {
        let TriggerKind::HitSound {
            set,
            add,
            additions,
            custom,
        } = *self
        else {
            return false;
        };
        (set == -1 || h.set == set)
            && (add == -1 || h.add == add || h.add == 0 && h.set == add)
            && (additions == 0 || h.sound & additions == additions)
            && custom.is_none_or(|c| h.custom == c)
    }
}

/// The `.osb` name stable looks for: "Artist - Title (Creator).osb" (the audio file's stem instead of "Artist - Title" when Artist is
/// empty), invalid file name characters removed.
pub fn osb_name(artist: &str, title: &str, creator: &str, audio_stem: &str) -> String {
    let base = if !artist.is_empty() {
        format!("{artist} - {title}")
    } else {
        audio_stem.to_string()
    };
    let name = if creator.is_empty() {
        format!("{base}.osb")
    } else {
        format!("{base} ({creator}).osb")
    };
    name.chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(src: &str) -> Sprite {
        parse(&format!("[Events]\n{src}"), None).sprites.remove(0)
    }

    #[test]
    fn segments_variables_and_defaults() {
        let sb = parse("[Variables]\n$c=255,0,0\n[Events]\nSprite,Foreground,Centre,\"sb\\a.png\",320,240\n F,0,1000,2000,0,1,0.5\n C,0,1000,,$c\n", None);
        let s = &sb.sprites[0];
        assert_eq!(
            (s.path.as_str(), s.layer, s.origin),
            ("sb/a.png", Layer::Foreground, Origin::Centre)
        );
        let fades: Vec<_> = s
            .cmds
            .iter()
            .filter(|c| c.kind == FADE)
            .map(|c| (c.start, c.end, c.a[0], c.b[0]))
            .collect();
        assert_eq!(fades, vec![(1000, 2000, 0.0, 1.0), (2000, 3000, 1.0, 0.5)]);
        assert!(s
            .cmds
            .iter()
            .any(|c| c.kind == COLOUR && c.a == [255.0, 0.0, 0.0] && c.b == c.a));
        // stable counts only the first segment's end
        assert_eq!((sb.end, sb.earliest), (2000, 0));
    }

    #[test]
    fn evaluation_before_during_after() {
        let mut s = one("Sprite,Background,TopLeft,\"a.png\",0,0\n F,0,1000,2000,0,1\n M,0,1500,2500,0,0,100,50\n");
        assert!(!s.update(500), "hidden before the first command");
        assert!(!s.update(1000), "alpha 0 at the fade's start");
        assert!(s.update(1500) && (s.st.alpha - 0.5).abs() < 1e-6 && s.st.pos == (0.0, 0.0));
        assert!(s.update(2000) && s.st.alpha == 1.0 && s.st.pos == (50.0, 25.0));
        assert!(s.update(2500) && s.st.pos == (100.0, 50.0));
        assert!(!s.update(2501), "gone once every command ended");
    }

    #[test]
    fn loops_repeat_count_times() {
        // 3 iterations of a 0 -> 1 fade over 100 ms with a 100 ms gap (loop length 200 from the second command)
        let mut s = one("Sprite,Background,TopLeft,\"a.png\",0,0\n L,1000,3\n  F,0,0,100,0,1\n  S,0,0,200,1,1\n");
        s.update(1000);
        s.update(1050);
        assert!((s.st.alpha - 0.5).abs() < 1e-6);
        s.update(1150);
        assert_eq!(s.st.alpha, 1.0, "in the gap: the ended pass's end value");
        s.update(1250);
        assert!((s.st.alpha - 0.5).abs() < 1e-6, "second pass");
        s.update(1450);
        assert!((s.st.alpha - 0.5).abs() < 1e-6, "third pass");
        s.update(1550);
        assert_eq!(s.st.alpha, 1.0);
        assert!(!s.update(1650), "no fourth pass");
    }

    #[test]
    fn parameters_and_flips() {
        let mut s = one("Sprite,Background,TopLeft,\"a.png\",0,0\n F,0,0,5000,1,1\n P,0,1000,2000,H\n P,0,3000,,A\n");
        assert!(s.st.additive, "a zero-length P applies from the load");
        s.update(500);
        assert!(!s.st.flip_h());
        s.update(1500);
        assert!(s.st.flip_h());
        s.update(2500);
        assert!(!s.st.flip_h(), "a P with a length ends");
        s.update(4000);
        assert!(s.st.additive);
    }

    #[test]
    fn triggers_fire_relative_and_replace() {
        let mut s = one(
            "Sprite,Foreground,Centre,\"a.png\",0,0\n T,HitSoundClap,1000,5000\n  F,0,0,100,1,0\n",
        );
        assert_eq!(s.st.alpha, 0.0);
        assert!(!s.update(500));
        s.fire(0, 500, false);
        assert!(!s.update(550), "outside the trigger's window");
        s.fire(0, 2000, false);
        assert!(s.update(2050) && (s.st.alpha - 0.5).abs() < 1e-6);
        s.fire(0, 2060, false);
        assert_eq!(s.cmds.len(), 1, "the previous firing's commands go");
        let k = &s.triggers[0].kind;
        assert!(
            k.matches(&HitSound {
                sound: 9,
                set: 1,
                add: 1,
                custom: 0
            }) && !k.matches(&HitSound {
                sound: 3,
                set: 1,
                add: 1,
                custom: 0
            })
        );
        assert_eq!(
            trigger_kind("HitSoundDrumWhistle"),
            Some(TriggerKind::HitSound {
                set: -1,
                add: 3,
                additions: 2,
                custom: None
            })
        );
        assert_eq!(
            trigger_kind("HitSoundSoftNormal2"),
            Some(TriggerKind::HitSound {
                set: 2,
                add: 1,
                additions: 0,
                custom: Some(2)
            })
        );
    }

    #[test]
    fn stable_parse_quirks() {
        // equal (start, end, type): the binary-search insert puts the later line first, so it wins
        let mut s =
            one("Sprite,Background,TopLeft,\"a.png\",0,0\n F,0,1000,2000,0.5\n F,0,1000,2000,1\n");
        assert!(s.update(1500) && s.st.alpha == 1.0);
        // a nested L keeps the open loop's commands; a P with an unknown parameter still spans its time
        let s = one("Sprite,Background,TopLeft,\"a.png\",0,0\n L,0,1\n  F,0,0,100,1\n  L,500,1\n  S,0,0,100,1\n P,0,0,3000,X\n");
        assert_eq!(
            s.cmds.iter().map(|c| (c.kind, c.start)).collect::<Vec<_>>(),
            vec![(FADE, 0), (0, 0), (SCALE, 500)]
        );
        // samples count for the earliest time, and so do commands under an event without a sprite
        let sb = parse(
            "[Events]\nSample,-300,0,\"a.wav\"\nBackground,0,\"bg.jpg\"\n F,0,-700,5000,1\n",
            None,
        );
        assert_eq!((sb.earliest, sb.end), (-700, 5000));
        assert_eq!(
            parse("[Events]\nSample,-300,0,\"a.wav\"\n", None).earliest,
            -300
        );
        // only a Background-layer sprite with the background's file replaces it
        assert!(
            !parse(
                "[Events]\n0,0,\"bg.jpg\"\nSprite,Foreground,Centre,\"bg.jpg\",0,0\n F,0,0,1,1\n",
                None
            )
            .replaces_bg
        );
        assert!(
            parse(
                "[Events]\n0,0,\"bg.jpg\"\nSprite,Background,Centre,\"bg.jpg\",0,0\n F,0,0,1,1\n",
                None
            )
            .replaces_bg
        );
        // an unknown section header leaves the current one open
        assert_eq!(parse("[Events]\n[Storyboard Layer 0]\nSprite,Background,TopLeft,\"a.png\",0,0\n F,0,0,1,1\n", None).sprites.len(), 1);
        assert_eq!(trigger_kind("HitSound+1"), None);
    }

    #[test]
    fn easing_ends() {
        for e in 0..=34 {
            assert!(
                (ease(e, 100.0, 1.0, 2.0, 100.0) - 3.0).abs() < 1e-9,
                "easing {e}"
            )
        }
        assert!((ease(2, 50.0, 0.0, 1.0, 100.0) - 0.25).abs() < 1e-9);
    }
}
