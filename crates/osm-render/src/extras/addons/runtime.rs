//! The Lua side of add-ons: one sandboxed Lua 5.4 state per enabled add-on, the `osmium` API table, and the game's hooks into them.
use super::*;
use crate::draw::{Canvas, Cmd};
use mlua::{
    Function, HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, UserData, UserDataMethods,
    Value, VmState,
};
use osm_assets::Image;
use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};

/// Memory one add-on's Lua state may use.
const MEMORY: usize = 64 << 20;
/// Time one call into an add-on may take (a frame, a hook) before it is stopped with an error; loading gets `LOAD_LIMIT`.
const CALL_LIMIT: Duration = Duration::from_millis(250);
const LOAD_LIMIT: Duration = Duration::from_secs(3);
/// Errors after which an add-on is switched off for the session.
const MAX_ERRORS: u32 = 10;
/// The `assets/` files that may replace built-in entries.
const ASSET_EXTS: [&str; 10] = [
    "png", "jpg", "jpeg", "wav", "ogg", "mp3", "ttf", "otf", "glsl", "osu",
];

pub fn supported() -> bool {
    crate::extras::enabled()
}

/// An add-on built into the game: replaced assets only, no script; on until the player switches it off.
struct Builtin {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    assets: &'static [(&'static str, &'static [u8])],
}

const BUILTINS: [Builtin; 1] = [Builtin {
    id: "osmium-logo",
    name: "osmium! branding",
    description: "The osmium! experience. Disable this for the vanilla look and feel.",
    assets: &[
        (
            "menu-osu",
            include_bytes!("../../../assets/osmium-logo/menu-osu.png"),
        ),
        (
            "menu-osu@2x",
            include_bytes!("../../../assets/osmium-logo/menu-osu@2x.png"),
        ),
        (
            "menu-copyright",
            include_bytes!("../../../assets/osmium-logo/menu-copyright.png"),
        ),
        (
            "menu-copyright@2x",
            include_bytes!("../../../assets/osmium-logo/menu-copyright@2x.png"),
        ),
        (
            "menu-copyright-hover",
            include_bytes!("../../../assets/osmium-logo/menu-copyright-hover.png"),
        ),
        (
            "menu-copyright-hover@2x",
            include_bytes!("../../../assets/osmium-logo/menu-copyright-hover@2x.png"),
        ),
        // the Triangles intro's logo drawing itself
        (
            "triangles-logo-highlight",
            include_bytes!("../../../assets/osmium-logo/triangles-logo-highlight.png"),
        ),
        (
            "triangles-logo-background",
            include_bytes!("../../../assets/osmium-logo/triangles-logo-background.png"),
        ),
        // the beat's shockwave in the logo's shape (its own name: the cursor's click ripple stays round)
        (
            "menu-osmium-shockwave",
            include_bytes!("../../../assets/osmium-logo/menu-osmium-shockwave.png"),
        ),
        (
            "menu-osmium-shockwave@2x",
            include_bytes!("../../../assets/osmium-logo/menu-osmium-shockwave@2x.png"),
        ),
    ],
}];

/// The logo's built-in animation (the "Animated cookie" option), run as the first add-on without being listed as one; its id can't be
/// a folder's.
const LOGO_ID: &str = "osmium:logo";
const LOGO_SCRIPT: &str = "local facets, triangles = osmium.logo.facets(), osmium.logo.triangles()
osmium.logo.animate(function(logo) return (logo.osmium and facets or triangles)(logo) end)";
static LOGO_ANIMATION: AtomicBool = AtomicBool::new(true);

/// The "Animated cookie" option (cfg LogoAnimation, on by default). An add-on's own logo animation runs either way.
pub fn set_logo_animation(on: bool) {
    LOGO_ANIMATION.store(on, Relaxed)
}

/// Whether the add-on `id` may run: its `Addon.<id>` flag is "1"; a built-in one runs while it has no flag yet too.
fn flag_on(id: &str, cfg: &dyn Fn(&str) -> Option<String>) -> bool {
    match cfg(&format!("Addon.{id}")) {
        Some(v) => v == "1",
        None => BUILTINS.iter().any(|b| b.id == id),
    }
}

struct Addon {
    id: String,
    name: String,
    lua: Lua,
    errors: u32,
    dead: bool,
}

struct Host {
    root: PathBuf,
    addons: Vec<Addon>,
    listing: Vec<Listing>,
    /// the `Addon.<id>` flags the add-ons were loaded with
    flags: Vec<(String, bool)>,
    out: Vec<Out>,
    screen: &'static str,
    /// (add-on index, ruleset table) of the running ruleset
    ruleset: Option<(usize, Table)>,
}

static HOST: Mutex<Option<Host>> = Mutex::new(None);
/// The play was changed by an add-on (its mods, a changed beatmap, a forced fail, anything it showed or played during it): it isn't
/// submitted or saved.
static ALTERED: AtomicBool = AtomicBool::new(false);
/// An add-on asked the running play to fail.
static FAIL: AtomicBool = AtomicBool::new(false);
static PLAY: RwLock<Option<PlayInfo>> = RwLock::new(None);
/// The game's current string table (for `osmium.strings.get`).
static STRINGS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);
/// Strings the add-ons set: (language or "" for all, key, text)
static STRING_SETS: RwLock<Vec<(String, String, String)>> = RwLock::new(Vec::new());

/// Per-state data the API functions work on.
struct St {
    id: String,
    name: String,
    dir: PathBuf,
    data: PathBuf,
    handlers: HashMap<String, Vec<Function>>,
    out: Vec<Out>,
    /// draw commands; Some only while drawing is allowed (a frame / ruleset draw)
    draw: Option<Vec<Cmd>>,
    size: (f32, f32),
    /// this add-on's settings (short key -> value)
    cfg: HashMap<String, String>,
    options: Vec<OptionDecl>,
    buttons: Vec<Function>,
    /// (with the settings a replay records for it: None = all of the add-on's options)
    mods: Vec<(ModDecl, Table, Option<Vec<String>>)>,
    rulesets: Vec<(String, String, Table)>,
    /// `osmium.logo.animate`'s function
    logo: Option<Function>,
    input: InputSnap,
    samples: HashMap<String, Arc<osm_audio::Sample>>,
    loading: bool,
}

#[derive(Clone, Default)]
struct InputSnap {
    mouse: (f32, f32),
    buttons: i32,
    clicked: i32,
    wheel: f32,
    down: Vec<&'static str>,
    pressed: Vec<&'static str>,
    typed: String,
}

struct Deadline(Cell<Option<Instant>>);

#[derive(Clone)]
struct Img(Arc<Image>);
impl UserData for Img {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("width", |_, i, ()| Ok(i.0.w));
        m.add_method("height", |_, i, ()| Ok(i.0.h));
        m.add_method("size", |_, i, ()| Ok((i.0.w, i.0.h)));
    }
}

fn err(msg: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(msg.into())
}

fn st(lua: &Lua) -> mlua::AppDataRefMut<'_, St> {
    lua.app_data_mut::<St>().expect("add-on state")
}

/// `[r, g, b]` 0..255 from `{r, g, b}`, `{r=, g=, b=}` or "#rrggbb"; white for nil.
fn colour(v: &Value) -> mlua::Result<[f32; 3]> {
    match v {
        Value::Nil => Ok([255.0; 3]),
        Value::String(s) => {
            let s = s.to_str()?;
            let h = s.trim_start_matches('#');
            let n = u32::from_str_radix(h, 16)
                .ok()
                .filter(|_| h.len() == 6)
                .ok_or_else(|| err(format!("bad colour '{s}'")))?;
            Ok([(n >> 16) as f32, (n >> 8 & 255) as f32, (n & 255) as f32])
        }
        Value::Table(t) => {
            let c = |i: i64, k: &str| -> mlua::Result<f32> {
                Ok(match t.get::<Option<f32>>(i)? {
                    Some(v) => v,
                    None => t.get::<Option<f32>>(k)?.unwrap_or(255.0),
                }
                .clamp(0.0, 255.0))
            };
            Ok([c(1, "r")?, c(2, "g")?, c(3, "b")?])
        }
        _ => Err(err("a colour is {r, g, b} or \"#rrggbb\"")),
    }
}

/// The built-in Aller font (an add-on may have replaced it).
fn font() -> Option<&'static fontdue::Font> {
    static F: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        osm_assets::builtin()
            .iter()
            .find_map(|r| r.bytes("Aller").map(<[u8]>::to_vec))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
    })
    .as_ref()
}

/// White text at `px` (cached; the cache empties when it grows past 512 entries).
fn text_image(s: &str, px: f32, wrap: Option<f32>) -> Option<Arc<Image>> {
    static CACHE: Mutex<Option<HashMap<(String, u32, u32), Arc<Image>>>> = Mutex::new(None);
    let key = (s.to_string(), px.to_bits(), wrap.unwrap_or(0.0).to_bits());
    let mut c = CACHE.lock().unwrap();
    let c = c.get_or_insert_default();
    if let Some(i) = c.get(&key) {
        return Some(i.clone());
    }
    let img = Arc::new(crate::select::wrapped_text(font()?, s, px, wrap)?);
    if c.len() > 512 {
        c.clear()
    }
    c.insert(key, img.clone());
    Some(img)
}

/// An add-on drew, showed or played something: during a play that makes it unranked (it could be a hint the game doesn't give).
fn output() {
    if PLAY.read().unwrap().is_some() && !IN_LOGO.load(Relaxed) {
        ALTERED.store(true, Relaxed)
    }
}
/// The logo's animation is running (add-ons run one at a time): what moves in the logo is no hint for a play, drawing it leaves the play as it is.
static IN_LOGO: AtomicBool = AtomicBool::new(false);

fn push_draw(lua: &Lua, cmd: Cmd) -> mlua::Result<()> {
    match st(lua).draw.as_mut() {
        Some(d) => {
            d.push(cmd);
            output();
            Ok(())
        }
        None => Err(err(
            "drawing only works inside a \"frame\" handler or a ruleset's draw",
        )),
    }
}

/// The `osmium` table and the sandbox's globals.
fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    // the sandbox: no binary chunks, no files through the base library, os down to its clock
    lua.load(r#"
        local _load, _gc = load, collectgarbage
        load = function(chunk, name, _, env) return _load(chunk, name, "t", env) end
        dofile, loadfile = nil, nil
        string.dump = nil
        collectgarbage = function(opt, ...)
            if opt == nil or opt == "collect" or opt == "count" or opt == "step" or opt == "isrunning" then return _gc(opt, ...) end
            error("collectgarbage('" .. tostring(opt) .. "') is not available to add-ons", 2)
        end
        local o = os
        os = { time = o.time, clock = o.clock, date = o.date, difftime = o.difftime }
    "#).set_name("=sandbox").exec()?;
    let o = lua.create_table()?;

    // logging and messages
    let log = lua.create_function(|lua, args: MultiValue| {
        let s = args
            .iter()
            .map(|v| v.to_string().unwrap_or_else(|_| format!("{v:?}")))
            .collect::<Vec<_>>()
            .join("\t");
        eprintln!("[add-on {}] {s}", st(lua).id);
        Ok(())
    })?;
    g.set("print", log.clone())?;
    o.set("log", log)?;
    o.set(
        "notify",
        lua.create_function(|lua, (text, c): (String, Value)| {
            let c = colour(&c)?;
            st(lua).out.push(Out::Notify(text, c.map(|v| v as u8)));
            output();
            Ok(())
        })?,
    )?;
    o.set(
        "notice",
        lua.create_function(|lua, text: String| {
            st(lua).out.push(Out::Notice(text));
            output();
            Ok(())
        })?,
    )?;
    o.set(
        "time",
        lua.create_function(|_, ()| {
            static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            Ok(T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0)
        })?,
    )?;
    o.set("legacy", false)?;

    // events
    o.set(
        "on",
        lua.create_function(|lua, (ev, f): (String, Function)| {
            st(lua).handlers.entry(ev).or_default().push(f);
            Ok(())
        })?,
    )?;

    // drawing
    let d = lua.create_table()?;
    d.set(
        "size",
        lua.create_function(|lua, ()| {
            let s = st(lua).size;
            Ok((s.0, s.1))
        })?,
    )?;
    // the osu! playfield (512 × 384 osu! pixels) on screen: its top-left and the px per osu! pixel
    d.set(
        "playfield",
        lua.create_function(|lua, ()| {
            let (w, h) = st(lua).size;
            let k = h / 480.0;
            Ok((
                (w - 512.0 * k) / 2.0,
                (h - 384.0 * k) / 4.0 * 3.0 - 16.0 * k,
                k,
            ))
        })?,
    )?;
    d.set(
        "rect",
        lua.create_function(
            |lua, (x, y, w, h, c, a): (f32, f32, f32, f32, Value, Option<f32>)| {
                let rgb = colour(&c)?;
                push_draw(
                    lua,
                    Cmd::Tris {
                        pts: vec![
                            (x, y),
                            (x + w, y),
                            (x + w, y + h),
                            (x, y),
                            (x + w, y + h),
                            (x, y + h),
                        ],
                        rgb,
                        alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
                        additive: false,
                    },
                )
            },
        )?,
    )?;
    d.set(
        "line",
        lua.create_function(
            |lua,
             (x0, y0, x1, y1, width, c, a): (
                f32,
                f32,
                f32,
                f32,
                Option<f32>,
                Value,
                Option<f32>,
            )| {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let l = dx.hypot(dy).max(1e-6);
                let k = width.unwrap_or(1.0) / 2.0;
                let (nx, ny) = (-dy / l * k, dx / l * k);
                let p = [
                    (x0 + nx, y0 + ny),
                    (x1 + nx, y1 + ny),
                    (x1 - nx, y1 - ny),
                    (x0 - nx, y0 - ny),
                ];
                push_draw(
                    lua,
                    Cmd::Tris {
                        pts: vec![p[0], p[1], p[2], p[0], p[2], p[3]],
                        rgb: colour(&c)?,
                        alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
                        additive: false,
                    },
                )
            },
        )?,
    )?;
    d.set(
        "circle",
        lua.create_function(
            |lua, (x, y, r, c, a): (f32, f32, f32, Value, Option<f32>)| {
                let n = ((r * 0.5) as usize).clamp(12, 96);
                let at = |i: usize| {
                    let t = i as f32 / n as f32 * std::f32::consts::TAU;
                    (x + r * t.cos(), y + r * t.sin())
                };
                let pts = (0..n).flat_map(|i| [(x, y), at(i), at(i + 1)]).collect();
                push_draw(
                    lua,
                    Cmd::Tris {
                        pts,
                        rgb: colour(&c)?,
                        alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
                        additive: false,
                    },
                )
            },
        )?,
    )?;
    d.set(
        "polygon",
        lua.create_function(|lua, (pts, c, a): (Vec<f32>, Value, Option<f32>)| {
            if pts.len() < 6 || pts.len() % 2 != 0 || pts.len() > 20000 {
                return Err(err(
                    "polygon takes x1, y1, x2, y2, x3, y3, ... (3 to 10000 points)",
                ));
            }
            let p: Vec<(f32, f32)> = pts.chunks(2).map(|c| (c[0], c[1])).collect();
            // a fan from the first point (convex polygons)
            let tris = (1..p.len() - 1)
                .flat_map(|i| [p[0], p[i], p[i + 1]])
                .collect();
            push_draw(
                lua,
                Cmd::Tris {
                    pts: tris,
                    rgb: colour(&c)?,
                    alpha: a.unwrap_or(1.0).clamp(0.0, 1.0),
                    additive: false,
                },
            )
        })?,
    )?;
    d.set("triangle", lua.create_function(|lua, (x0, y0, x1, y1, x2, y2, c, a): (f32, f32, f32, f32, f32, f32, Value, Option<f32>)| {
        let (t, rgb, alpha) = ([(x0, y0), (x1, y1), (x2, y2)], colour(&c)?, a.unwrap_or(1.0).clamp(0.0, 1.0));
        // in a row of the same colour: one draw
        if let Some(Cmd::Tris { pts, rgb: r, alpha: a, additive: false }) = st(lua).draw.as_mut().and_then(|d| d.last_mut()) {
            if (*r, *a) == (rgb, alpha) { pts.extend(t); return Ok(()) }
        }
        push_draw(lua, Cmd::Tris { pts: t.into(), rgb, alpha, additive: false })
    })?)?;
    d.set(
        "text",
        lua.create_function(|lua, (s, x, y, opt): (String, f32, f32, Option<Table>)| {
            let get = |k: &str| -> mlua::Result<Value> {
                opt.as_ref().map_or(Ok(Value::Nil), |t| t.get(k))
            };
            let size = get("size")?.as_f32().unwrap_or(16.0).clamp(4.0, 200.0);
            let wrap = get("wrap")?.as_f32().filter(|w| *w > 0.0);
            let Some(img) = text_image(&s, size, wrap) else {
                return Ok((0.0, 0.0));
            };
            let (w, h) = (img.w as f32, img.h as f32);
            let ax = match get("align")?
                .as_string()
                .and_then(|s| s.to_str().ok().map(|s| s.to_string()))
                .as_deref()
            {
                Some("center" | "centre") => 0.5,
                Some("right") => 1.0,
                _ => 0.0,
            };
            let ay = match get("valign")?
                .as_string()
                .and_then(|s| s.to_str().ok().map(|s| s.to_string()))
                .as_deref()
            {
                Some("center" | "centre" | "middle") => 0.5,
                Some("bottom") => 1.0,
                _ => 0.0,
            };
            let tint = {
                let c = get("color")?;
                let c = if c.is_nil() { get("colour")? } else { c };
                colour(&c)?
            }
            .map(|v| v / 255.0);
            let alpha = get("alpha")?.as_f32().unwrap_or(1.0).clamp(0.0, 1.0);
            let (cx, cy) = (x - ax * w + w / 2.0, y - ay * h + h / 2.0);
            push_draw(
                lua,
                Cmd::Sprite {
                    img,
                    cx: cx.round(),
                    cy: cy.round(),
                    w,
                    h,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint,
                    alpha,
                    additive: false,
                },
            )?;
            Ok((w, h))
        })?,
    )?;
    d.set(
        "measure",
        lua.create_function(|_, (s, size, wrap): (String, Option<f32>, Option<f32>)| {
            Ok(text_image(
                &s,
                size.unwrap_or(16.0).clamp(4.0, 200.0),
                wrap.filter(|w| *w > 0.0),
            )
            .map_or((0.0, 0.0), |i| (i.w as f32, i.h as f32)))
        })?,
    )?;
    d.set(
        "image",
        lua.create_function(
            |lua, (img, x, y, opt): (mlua::UserDataRef<Img>, f32, f32, Option<Table>)| {
                let get = |k: &str| -> mlua::Result<Value> {
                    opt.as_ref().map_or(Ok(Value::Nil), |t| t.get(k))
                };
                let i = img.0.clone();
                let w = get("w")?
                    .as_f32()
                    .or(get("width")?.as_f32())
                    .unwrap_or(i.w as f32);
                let h = get("h")?
                    .as_f32()
                    .or(get("height")?.as_f32())
                    .unwrap_or(i.h as f32);
                let ang = get("rotation")?.as_f32().unwrap_or(0.0);
                let (ox, oy) = (
                    get("origin_x")?.as_f32().unwrap_or(0.0),
                    get("origin_y")?.as_f32().unwrap_or(0.0),
                );
                let tint = {
                    let c = get("color")?;
                    let c = if c.is_nil() { get("colour")? } else { c };
                    colour(&c)?
                }
                .map(|v| v / 255.0);
                let alpha = get("alpha")?.as_f32().unwrap_or(1.0).clamp(0.0, 1.0);
                let additive = get("additive")?.as_boolean().unwrap_or(false);
                // (x, y) is where the origin (0..1 of the size, top-left by default) goes; rotation turns about it
                let (dx, dy) = ((0.5 - ox) * w, (0.5 - oy) * h);
                let (s, c) = ang.sin_cos();
                push_draw(
                    lua,
                    Cmd::Sprite {
                        img: i,
                        cx: x + dx * c - dy * s,
                        cy: y + dx * s + dy * c,
                        w,
                        h,
                        ang,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint,
                        alpha,
                        additive,
                    },
                )
            },
        )?,
    )?;
    d.set(
        "clip",
        lua.create_function(
            |lua, (x0, y0, x1, y1): (Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
                push_draw(
                    lua,
                    Cmd::Clip(match (x0, y0, x1, y1) {
                        (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, a + c, b + d]),
                        _ => None,
                    }),
                )
            },
        )?,
    )?;
    o.set("draw", d)?;

    // what moves inside the logo
    let l = lua.create_table()?;
    l.set(
        "animate",
        lua.create_function(|lua, f: Option<Function>| {
            st(lua).logo = f;
            Ok(())
        })?,
    )?;
    o.set("logo", l)?;

    // images
    o.set(
        "image",
        lua.create_function(|lua, path: String| {
            let dir = st(lua).dir.clone();
            let b = sandbox::read(&dir, &path).map_err(err)?;
            osm_assets::decode_any(&b)
                .map(|i| Img(Arc::new(i)))
                .ok_or_else(|| err(format!("{path}: not a PNG or JPEG image")))
        })?,
    )?;
    o.set(
        "builtin_image",
        lua.create_function(|_, name: String| {
            Ok(osm_assets::builtin()
                .iter()
                .find_map(|r| r.image_any(&name))
                .map(|i| Img(Arc::new(i))))
        })?,
    )?;

    // input
    let i = lua.create_table()?;
    i.set(
        "mouse",
        lua.create_function(|lua, ()| {
            let m = st(lua).input.mouse;
            Ok((m.0, m.1))
        })?,
    )?;
    let button = |n: &str| match n {
        "MouseLeft" | "mouse1" => Some(1),
        "MouseRight" | "mouse2" => Some(2),
        _ => None,
    };
    i.set(
        "down",
        lua.create_function(move |lua, k: String| {
            let s = st(lua);
            Ok(match button(&k) {
                Some(b) => s.input.buttons & b != 0,
                None => s.input.down.contains(&k.as_str()),
            })
        })?,
    )?;
    i.set(
        "pressed",
        lua.create_function(move |lua, k: String| {
            let s = st(lua);
            Ok(match button(&k) {
                Some(b) => s.input.clicked & b != 0,
                None => s.input.pressed.contains(&k.as_str()),
            })
        })?,
    )?;
    i.set(
        "wheel",
        lua.create_function(|lua, ()| Ok(st(lua).input.wheel))?,
    )?;
    i.set(
        "typed",
        lua.create_function(|lua, ()| Ok(st(lua).input.typed.clone()))?,
    )?;
    o.set("input", i)?;

    // sounds
    let s = lua.create_table()?;
    s.set(
        "play",
        lua.create_function(|lua, (name, vol): (String, Option<f32>)| {
            let vol = vol.unwrap_or(1.0).clamp(0.0, 1.0);
            let mut st = st(lua);
            if name.contains('.') {
                let sample = match st.samples.get(&name) {
                    Some(s) => s.clone(),
                    None => {
                        let b = sandbox::read(&st.dir, &name).map_err(err)?;
                        let s =
                            Arc::new(osm_audio::decode(&b).ok_or_else(|| {
                                err(format!("{name}: not a WAV / OGG / MP3 file"))
                            })?);
                        st.samples.insert(name.clone(), s.clone());
                        s
                    }
                };
                st.out.push(Out::Sample(sample, vol));
            } else {
                st.out.push(Out::Sound(name, vol))
            }
            output();
            Ok(())
        })?,
    )?;
    o.set("sound", s)?;

    // files: read from the add-on's folder, read / write its data folder
    let f = lua.create_table()?;
    f.set(
        "read",
        lua.create_function(|lua, path: String| {
            let d = st(lua).dir.clone();
            sandbox::read(&d, &path)
                .map(|b| lua.create_string(b))
                .map_err(err)?
        })?,
    )?;
    f.set(
        "read_data",
        lua.create_function(|lua, path: String| {
            let d = st(lua).data.clone();
            if !d.join(&path).exists() {
                return Ok(None);
            }
            Ok(Some(
                lua.create_string(sandbox::read(&d, &path).map_err(err)?)?,
            ))
        })?,
    )?;
    f.set(
        "write_data",
        lua.create_function(|lua, (path, data): (String, mlua::LuaString)| {
            let d = st(lua).data.clone();
            sandbox::write(&d, &path, &data.as_bytes(), false).map_err(err)
        })?,
    )?;
    f.set(
        "append_data",
        lua.create_function(|lua, (path, data): (String, mlua::LuaString)| {
            let d = st(lua).data.clone();
            sandbox::write(&d, &path, &data.as_bytes(), true).map_err(err)
        })?,
    )?;
    o.set("fs", f)?;

    // settings
    let c = lua.create_table()?;
    c.set(
        "get",
        lua.create_function(|lua, k: String| {
            let s = st(lua);
            let full = format!("Addon.{}.{k}", s.id);
            // a watched replay's recorded settings win
            let v = replay_setting(&s.id, &k).or_else(|| s.cfg.get(&k).cloned());
            let kind = s
                .options
                .iter()
                .find(|o| o.key == full)
                .map(|o| o.kind.clone());
            Ok(match (kind, v) {
                (Some(OptKind::Check { def }), v) => Value::Boolean(v.map_or(def, |v| v == "1")),
                (Some(OptKind::Slider { def, .. }), v) => {
                    Value::Number(v.and_then(|v| v.parse().ok()).unwrap_or(def))
                }
                (Some(OptKind::Drop { def, .. }), v) => {
                    Value::String(lua.create_string(v.unwrap_or(def))?)
                }
                (_, Some(v)) => Value::String(lua.create_string(v)?),
                _ => Value::Nil,
            })
        })?,
    )?;
    c.set(
        "set",
        lua.create_function(|lua, (k, v): (String, Value)| {
            let v = match v {
                Value::Boolean(b) => if b { "1" } else { "0" }.to_string(),
                Value::Nil => String::new(),
                v => v.to_string()?,
            };
            if k.is_empty()
                || k.len() > 64
                || !k
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
            {
                return Err(err(format!("bad setting name '{k}'")));
            }
            if v.len() > 4096 || v.contains(['\n', '\r']) {
                return Err(err("a setting is one line of at most 4096 bytes"));
            }
            let mut s = st(lua);
            let full = format!("Addon.{}.{k}", s.id);
            s.cfg.insert(k, v.clone());
            s.out.push(Out::Config(full, v));
            Ok(())
        })?,
    )?;
    o.set("config", c)?;

    // options panel controls (while loading)
    let p = lua.create_table()?;
    fn decl(lua: &Lua, t: &Table, kind: OptKind) -> mlua::Result<()> {
        let mut s = st(lua);
        if !s.loading {
            return Err(err("options can only be added while the add-on loads"));
        }
        let label: String = t.get::<Option<String>>("label")?.unwrap_or_default();
        let key = match kind {
            OptKind::Button => {
                let f: Function = t.get("on_click")?;
                s.buttons.push(f);
                format!("addon:{}:{}", s.id, s.buttons.len() - 1)
            }
            OptKind::Label => format!("Addon.{}.label{}", s.id, s.options.len()),
            _ => {
                let k: String = t.get("key")?;
                if k.is_empty()
                    || k.len() > 64
                    || !k
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
                {
                    return Err(err(format!("bad option key '{k}'")));
                }
                format!("Addon.{}.{k}", s.id)
            }
        };
        let tip = t
            .get::<Option<String>>("tooltip")?
            .or(t.get::<Option<String>>("suffix")?)
            .unwrap_or_default();
        let addon = s.name.clone();
        s.options.push(OptionDecl {
            addon,
            key,
            label,
            tip,
            kind,
        });
        Ok(())
    }
    p.set(
        "checkbox",
        lua.create_function(|lua, t: Table| {
            decl(
                lua,
                &t,
                OptKind::Check {
                    def: t.get::<Option<bool>>("default")?.unwrap_or(false),
                },
            )
        })?,
    )?;
    p.set(
        "slider",
        lua.create_function(|lua, t: Table| {
            let (min, max): (f64, f64) = (
                t.get::<Option<f64>>("min")?.unwrap_or(0.0),
                t.get::<Option<f64>>("max")?.unwrap_or(100.0),
            );
            if min.partial_cmp(&max) != Some(std::cmp::Ordering::Less) {
                return Err(err("a slider needs min < max"));
            }
            decl(
                lua,
                &t,
                OptKind::Slider {
                    def: t
                        .get::<Option<f64>>("default")?
                        .unwrap_or(min)
                        .clamp(min, max),
                    min,
                    max,
                    int: t.get::<Option<bool>>("integer")?.unwrap_or(false),
                },
            )
        })?,
    )?;
    p.set(
        "dropdown",
        lua.create_function(|lua, t: Table| {
            let mut opts = vec![];
            for v in t.get::<Table>("options")?.sequence_values::<Value>() {
                opts.push(match v? {
                    Value::Table(o) => {
                        let l: String = o.get(1)?;
                        let v: Option<String> = o.get(2)?;
                        (l.clone(), v.unwrap_or(l))
                    }
                    v => {
                        let s = v.to_string()?;
                        (s.clone(), s)
                    }
                });
            }
            if opts.is_empty() {
                return Err(err("a dropdown needs options"));
            }
            let def = t
                .get::<Option<String>>("default")?
                .unwrap_or_else(|| opts[0].1.clone());
            decl(lua, &t, OptKind::Drop { def, opts })
        })?,
    )?;
    p.set(
        "button",
        lua.create_function(|lua, t: Table| decl(lua, &t, OptKind::Button))?,
    )?;
    p.set(
        "label",
        lua.create_function(|lua, t: Value| {
            let t = match t {
                Value::Table(t) => t,
                v => {
                    let t = lua.create_table()?;
                    t.set("label", v.to_string()?)?;
                    t
                }
            };
            decl(lua, &t, OptKind::Label)
        })?,
    )?;
    o.set("options", p)?;

    // strings
    let s = lua.create_table()?;
    s.set(
        "get",
        lua.create_function(|_, k: String| {
            Ok(STRINGS
                .read()
                .unwrap()
                .as_ref()
                .and_then(|m| m.get(&k).cloned()))
        })?,
    )?;
    s.set(
        "set",
        lua.create_function(|_, (k, v, lang): (String, String, Option<String>)| {
            STRING_SETS
                .write()
                .unwrap()
                .push((lang.unwrap_or_default(), k, v));
            Ok(())
        })?,
    )?;
    o.set("strings", s)?;

    // asset replacements
    let a = lua.create_table()?;
    a.set(
        "replace",
        lua.create_function(|lua, (name, path): (String, String)| {
            let dir = st(lua).dir.clone();
            let b = sandbox::read(&dir, &path).map_err(err)?;
            osm_assets::set_override(&name, Some(b));
            Ok(())
        })?,
    )?;
    o.set("assets", a)?;

    // mods and rulesets
    let m = lua.create_table()?;
    m.set(
        "register",
        lua.create_function(|lua, t: Table| {
            let id: String = t.get("id")?;
            if id.is_empty()
                || id.len() > 32
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
            {
                return Err(err(format!("bad mod id '{id}'")));
            }
            let mut s = st(lua);
            if !s.loading {
                return Err(err("mods can only be registered while the add-on loads"));
            }
            let icon = match t.get::<Option<String>>("icon")? {
                Some(p) => Some(Arc::new(
                    osm_assets::decode_any(&sandbox::read(&s.dir, &p).map_err(err)?)
                        .ok_or_else(|| err(format!("{p}: not a PNG or JPEG image")))?,
                )),
                None => None,
            };
            let acronym: String = t
                .get::<Option<String>>("acronym")?
                .unwrap_or_else(|| id.to_uppercase())
                .chars()
                .take(4)
                .collect();
            let d = ModDecl {
                addon: s.name.clone(),
                key: format!("Addon.{}.mod.{id}", s.id),
                acronym,
                name: t
                    .get::<Option<String>>("name")?
                    .unwrap_or_else(|| id.clone()),
                description: t.get::<Option<String>>("description")?.unwrap_or_default(),
                icon,
                on: false,
            };
            let settings = t.get::<Option<Vec<String>>>("settings")?;
            s.mods.push((d, t, settings));
            Ok(())
        })?,
    )?;
    m.set(
        "active",
        lua.create_function(|lua, id: String| {
            let s = st(lua);
            Ok(s.mods
                .iter()
                .any(|m| m.0.key.ends_with(&format!(".mod.{id}")) && mod_on(&s, &m.0)))
        })?,
    )?;
    o.set("mods", m)?;
    let r = lua.create_table()?;
    r.set(
        "register",
        lua.create_function(|lua, t: Table| {
            let id: String = t.get("id")?;
            if id.is_empty()
                || id.len() > 32
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
            {
                return Err(err(format!("bad ruleset id '{id}'")));
            }
            let _: Function = t.get("update")?;
            let mut s = st(lua);
            if !s.loading {
                return Err(err(
                    "rulesets can only be registered while the add-on loads",
                ));
            }
            let name = t
                .get::<Option<String>>("name")?
                .unwrap_or_else(|| id.clone());
            s.rulesets.push((id, name, t));
            Ok(())
        })?,
    )?;
    o.set("rulesets", r)?;

    // the running play
    let pl = lua.create_table()?;
    pl.set(
        "info",
        lua.create_function(|lua, ()| {
            PLAY.read()
                .unwrap()
                .as_ref()
                .map(|p| play_table(lua, p))
                .transpose()
        })?,
    )?;
    pl.set(
        "fail",
        lua.create_function(|_, ()| {
            if PLAY.read().unwrap().is_some() {
                FAIL.store(true, Relaxed);
                ALTERED.store(true, Relaxed)
            }
            Ok(())
        })?,
    )?;
    o.set("play", pl)?;

    o.set(
        "screen",
        lua.create_function(|_, ()| Ok(*CURRENT_SCREEN.read().unwrap()))?,
    )?;

    // require: Lua files from the add-on's own folder only
    let loaded = lua.create_table()?;
    g.set(
        "require",
        lua.create_function(move |lua, name: String| {
            if let Some(v) = loaded.get::<Option<Value>>(name.as_str())? {
                return Ok(v);
            }
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
            {
                return Err(err(format!("bad module name '{name}'")));
            }
            let path = format!("{}.lua", name.replace('.', "/"));
            let dir = st(lua).dir.clone();
            let src = sandbox::read(&dir, &path).map_err(err)?;
            let v: Value = lua
                .load(src)
                .set_name(format!("@{path}"))
                .set_mode(mlua::chunk::ChunkMode::Text)
                .call(())?;
            let v = if v.is_nil() { Value::Boolean(true) } else { v };
            loaded.set(name.as_str(), v.clone())?;
            Ok(v)
        })?,
    )?;
    g.set("osmium", o)?;
    lua.load(include_str!("logo_triangles.lua"))
        .set_name("=logo_triangles")
        .exec()?;
    lua.load(include_str!("logo_facets.lua"))
        .set_name("=logo_facets")
        .exec()
}

static CURRENT_SCREEN: RwLock<&'static str> = RwLock::new("menu");

fn play_table(lua: &Lua, p: &PlayInfo) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("time", p.time)?;
    t.set("score", p.score)?;
    t.set("combo", p.combo)?;
    t.set("max_combo", p.max_combo)?;
    t.set("accuracy", p.accuracy)?;
    t.set("hp", p.hp)?;
    t.set("n300", p.n300)?;
    t.set("n100", p.n100)?;
    t.set("n50", p.n50)?;
    t.set("miss", p.miss)?;
    t.set("geki", p.geki)?;
    t.set("katu", p.katu)?;
    t.set("mods", p.mods)?;
    t.set("mode", p.mode)?;
    t.set("paused", p.paused)?;
    t.set("failed", p.failed)?;
    t.set("replay", p.replay)?;
    t.set("artist", p.artist.as_str())?;
    t.set("title", p.title.as_str())?;
    t.set("version", p.version.as_str())?;
    t.set("creator", p.creator.as_str())?;
    Ok(t)
}

/// A beatmap as the Lua table `beatmap` hooks and rulesets get.
fn map_table(
    lua: &Lua,
    bm: &osm_beatmap::Beatmap,
    mode: i32,
    mods: i32,
    seed: i32,
) -> mlua::Result<Table> {
    use osm_beatmap::Kind;
    let t = lua.create_table()?;
    t.set("mode", mode)?;
    t.set("seed", seed)?;
    t.set("mods", mods)?;
    let d = lua.create_table()?;
    for (k, v) in &bm.difficulty {
        d.set(k.as_str(), *v)?
    }
    t.set("difficulty", d)?;
    let m = lua.create_table()?;
    for (k, v) in &bm.metadata {
        m.set(k.as_str(), v.as_str())?
    }
    t.set("metadata", m)?;
    let g = lua.create_table()?;
    for (k, v) in &bm.general {
        g.set(k.as_str(), v.as_str())?
    }
    t.set("general", g)?;
    let tp = lua.create_table()?;
    for p in &bm.timing_points {
        let e = lua.create_table()?;
        e.set("time", p.time)?;
        e.set("beat_length", p.beat_length)?;
        e.set("meter", p.meter)?;
        e.set("uninherited", p.uninherited)?;
        e.set("kiai", p.effects & 1 != 0)?;
        tp.push(e)?;
    }
    t.set("timing_points", tp)?;
    let objs = lua.create_table_with_capacity(bm.hit_objects.len(), 0)?;
    for o in &bm.hit_objects {
        let e = lua.create_table()?;
        e.set("x", o.x)?;
        e.set("y", o.y)?;
        e.set("time", o.time)?;
        e.set("new_combo", o.new_combo)?;
        e.set("hitsound", o.hitsound)?;
        match &o.kind {
            Kind::Circle => e.set("kind", "circle")?,
            Kind::Slider {
                curve_type,
                points,
                slides,
                length,
                ..
            } => {
                e.set("kind", "slider")?;
                e.set("curve", curve_type.to_string())?;
                e.set("slides", *slides)?;
                e.set("length", *length)?;
                let p = lua.create_table()?;
                for &(x, y) in points {
                    p.push(lua.create_sequence_from([x, y])?)?
                }
                e.set("points", p)?;
            }
            Kind::Spinner { end_time } => {
                e.set("kind", "spinner")?;
                e.set("end_time", *end_time)?
            }
            Kind::Hold { end_time } => {
                e.set("kind", "hold")?;
                e.set("end_time", *end_time)?
            }
        }
        objs.push(e)?;
    }
    t.set("objects", objs)?;
    Ok(t)
}

/// Write a `map_table` back (difficulty values; each object's position, time, new combo, end time, slider points and length; objects
/// can't be added or removed). True when anything changed.
fn map_back(t: &Table, bm: &mut osm_beatmap::Beatmap) -> mlua::Result<bool> {
    use osm_beatmap::Kind;
    let mut changed = false;
    for kv in t.get::<Table>("difficulty")?.pairs::<String, f64>() {
        let (k, v) = kv?;
        if !v.is_finite() {
            return Err(err(format!("difficulty {k} is not a number")));
        }
        if bm.difficulty.get(&k) != Some(&v) {
            bm.difficulty.insert(k, v);
            changed = true
        }
    }
    let objs: Table = t.get("objects")?;
    if objs.raw_len() != bm.hit_objects.len() {
        return Err(err("objects can't be added or removed"));
    }
    let mut retimed = false;
    for (i, o) in bm.hit_objects.iter_mut().enumerate() {
        let e: Table = objs.get(i + 1)?;
        let int = |k: &str, cur: i32| -> mlua::Result<i32> {
            Ok(e.get::<Option<f64>>(k)?
                .map_or(cur, |v| v.round().clamp(-1e7, 1e7) as i32))
        };
        let (x, y, time) = (int("x", o.x)?, int("y", o.y)?, int("time", o.time)?);
        let nc = e.get::<Option<bool>>("new_combo")?.unwrap_or(o.new_combo);
        if (x, y, time, nc) != (o.x, o.y, o.time, o.new_combo) {
            changed = true
        }
        retimed |= time != o.time;
        (o.x, o.y, o.time, o.new_combo) = (x, y, time, nc);
        match &mut o.kind {
            Kind::Slider { points, length, .. } => {
                if let Some(p) = e.get::<Option<Table>>("points")? {
                    let new: Vec<(i32, i32)> = p
                        .sequence_values::<Table>()
                        .map(|q| {
                            let q = q?;
                            Ok((
                                q.get::<f64>(1)?.round() as i32,
                                q.get::<f64>(2)?.round() as i32,
                            ))
                        })
                        .collect::<mlua::Result<_>>()?;
                    if new.is_empty() {
                        return Err(err("a slider needs its points"));
                    }
                    if *points != new {
                        *points = new;
                        changed = true
                    }
                }
                let l = e.get::<Option<f64>>("length")?.unwrap_or(*length);
                if l != *length && l.is_finite() && l > 0.0 {
                    *length = l;
                    changed = true
                }
            }
            Kind::Spinner { end_time } | Kind::Hold { end_time } => {
                let v = int("end_time", *end_time)?;
                if v != *end_time {
                    *end_time = v;
                    changed = true
                }
            }
            Kind::Circle => {}
        }
    }
    if retimed {
        // objects keep time order: sort them, and the file order follows them
        let mut order: Vec<usize> = (0..bm.hit_objects.len()).collect();
        order.sort_by_key(|&i| bm.hit_objects[i].time);
        let mut inv = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            inv[old] = new
        }
        let objs = std::mem::take(&mut bm.hit_objects);
        let mut slots: Vec<Option<osm_beatmap::HitObject>> = objs.into_iter().map(Some).collect();
        bm.hit_objects = order.iter().map(|&i| slots[i].take().unwrap()).collect();
        for f in &mut bm.file_order {
            *f = inv[*f]
        }
    }
    Ok(changed)
}

impl Host {
    /// Run `f` in add-on `i` with the call time limit; errors are reported and counted.
    fn run<R>(
        &mut self,
        i: usize,
        limit: Duration,
        f: impl FnOnce(&Lua) -> mlua::Result<R>,
    ) -> Option<R> {
        let a = &mut self.addons[i];
        if a.dead {
            return None;
        }
        if let Some(d) = a.lua.app_data_ref::<Deadline>() {
            d.0.set(Some(Instant::now() + limit))
        }
        let r = f(&a.lua);
        if let Some(d) = a.lua.app_data_ref::<Deadline>() {
            d.0.set(None)
        }
        if let Some(mut s) = a.lua.app_data_mut::<St>() {
            self.out.append(&mut s.out)
        }
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                a.errors += 1;
                let msg = e.to_string();
                eprintln!("[add-on {}] error: {msg}", a.id);
                let short: String = msg.lines().next().unwrap_or("").chars().take(160).collect();
                if a.errors <= 3 {
                    self.out.push(Out::Notify(
                        format!("Add-on \"{}\" error: {short}", a.name),
                        [255, 80, 80],
                    ))
                }
                if a.errors >= MAX_ERRORS {
                    a.dead = true;
                    self.out.push(Out::Notify(format!("Add-on \"{}\" kept failing and has been disabled until the next start.", a.name), [255, 80, 80]));
                    if let Some(l) = self.listing.iter_mut().find(|l| l.id == a.id) {
                        l.error = Some(format!("disabled after errors: {short}"))
                    }
                }
                None
            }
        }
    }

    /// The handlers of `ev` in add-on `i`: its `osmium.on` ones, then the field `ev` of each of its active mods.
    fn handlers(&self, i: usize, ev: &str) -> Vec<Function> {
        let Some(s) = self.addons[i].lua.app_data_ref::<St>() else {
            return vec![];
        };
        let mut v = s.handlers.get(ev).cloned().unwrap_or_default();
        for (_, t, _) in s.mods.iter().filter(|m| mod_on(&s, &m.0)) {
            if let Ok(Some(f)) = t.get::<Option<Function>>(ev) {
                v.push(f)
            }
        }
        v
    }

    /// Call `ev`'s handlers in every add-on with the arguments `args` makes in its state.
    fn emit(&mut self, ev: &str, args: &dyn Fn(&Lua) -> mlua::Result<MultiValue>) {
        for i in 0..self.addons.len() {
            let hs = self.handlers(i, ev);
            if hs.is_empty() {
                continue;
            }
            self.run(i, CALL_LIMIT, |lua| {
                let a = args(lua)?;
                for h in hs {
                    h.call::<()>(a.clone())?
                }
                Ok(())
            });
        }
    }

    fn any_active_mod(&self) -> bool {
        self.addons.iter().filter(|a| !a.dead).any(|a| {
            a.lua
                .app_data_ref::<St>()
                .is_some_and(|s| s.mods.iter().any(|m| mod_on(&s, &m.0)))
        })
    }
}

/// The mod is switched on (its cfg key, cached in the add-on's settings); while a replay with add-on mods is watched, the replay's
/// mods are the ones on.
fn mod_on(s: &St, d: &ModDecl) -> bool {
    if let Some(r) = REPLAY.read().unwrap().as_ref() {
        return r.iter().any(|m| m.key() == d.key);
    }
    s.cfg
        .get(&d.key[format!("Addon.{}.", s.id).len()..])
        .is_some_and(|v| v == "1")
}

/// The watched replay's add-on mods (`set_replay_mods`).
static REPLAY: RwLock<Option<Vec<RecordedMod>>> = RwLock::new(None);

/// A setting of add-on `id` as the watched replay recorded it.
fn replay_setting(id: &str, k: &str) -> Option<String> {
    REPLAY
        .read()
        .unwrap()
        .as_ref()?
        .iter()
        .filter(|m| m.addon == id)
        .find_map(|m| m.settings.iter().find(|s| s.0 == k).map(|s| s.1.clone()))
}

/// While a replay is watched: the add-on mods it recorded (with their settings) are the ones on, instead of the player's; None after.
pub fn set_replay_mods(m: Option<Vec<RecordedMod>>) {
    *REPLAY.write().unwrap() = m
}

/// The recorded add-on mods that aren't loaded now ("acronym (add-on id)").
pub fn missing_mods(rec: &[RecordedMod]) -> Vec<String> {
    let have = mods();
    rec.iter()
        .filter(|r| !have.iter().any(|m| m.key == r.key()))
        .map(|r| format!("{} (add-on {})", r.acronym, r.addon))
        .collect()
}

/// The mods that are on, as a replay records them: each with its settings (those it names, else every option of its add-on).
fn recorded_now() -> Vec<RecordedMod> {
    let g = HOST.lock().unwrap();
    let Some(h) = g.as_ref() else { return vec![] };
    let mut out = vec![];
    for a in h.addons.iter().filter(|a| !a.dead) {
        let Some(s) = a.lua.app_data_ref::<St>() else {
            continue;
        };
        let prefix = format!("Addon.{}.", s.id);
        let options: Vec<String> = s
            .options
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    OptKind::Check { .. } | OptKind::Slider { .. } | OptKind::Drop { .. }
                )
            })
            .map(|o| o.key[prefix.len()..].to_string())
            .collect();
        for (d, _, names) in s.mods.iter().filter(|m| mod_on(&s, &m.0)) {
            let value = |k: &str| {
                replay_setting(&s.id, k)
                    .or_else(|| s.cfg.get(k).cloned())
                    .or_else(|| {
                        s.options
                            .iter()
                            .find(|o| o.key[prefix.len()..] == *k)
                            .map(|o| match &o.kind {
                                OptKind::Check { def } => if *def { "1" } else { "0" }.to_string(),
                                OptKind::Slider { def, .. } => def.to_string(),
                                OptKind::Drop { def, .. } => def.clone(),
                                _ => String::new(),
                            })
                    })
            };
            let settings = names
                .as_ref()
                .unwrap_or(&options)
                .iter()
                .filter_map(|k| value(k).map(|v| (k.clone(), v)))
                .collect();
            out.push(RecordedMod {
                addon: s.id.clone(),
                id: d.key[prefix.len() + 4..].to_string(),
                acronym: d.acronym.clone(),
                settings,
            });
        }
    }
    out
}

/// The add-on's id from its folder name (letters, digits, `-`, `_`; others dropped).
fn id_of(folder: &str) -> String {
    folder
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
        .take(48)
        .collect()
}

/// `addon.ini` (`key = value` lines; `#` / `;` comments).
fn manifest(dir: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(dir.join("addon.ini"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with(['#', ';']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect()
}

/// A new Lua state for the add-on in `dir`, with its script `src` (the file `main`) run.
fn start(
    id: &str,
    name: &str,
    dir: &Path,
    main: &str,
    src: &[u8],
    cfg: &dyn Fn(&str) -> Option<String>,
) -> Result<Lua, String> {
    let lua = Lua::new_with(
        StdLib::COROUTINE
            | StdLib::TABLE
            | StdLib::STRING
            | StdLib::UTF8
            | StdLib::MATH
            | StdLib::OS,
        LuaOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    lua.set_memory_limit(MEMORY).map_err(|e| e.to_string())?;
    lua.set_app_data(Deadline(Cell::new(Some(Instant::now() + LOAD_LIMIT))));
    // every 10000 instructions (in every coroutine too): past the call's deadline the add-on stops with an error
    lua.set_global_hook(
        HookTriggers::new().every_nth_instruction(10_000),
        |lua, _| match lua.app_data_ref::<Deadline>().and_then(|d| d.0.get()) {
            Some(t) if Instant::now() > t => Err(err("the add-on took too long (time limit)")),
            _ => Ok(VmState::Continue),
        },
    )
    .map_err(|e| e.to_string())?;
    let data = dir.join("data");
    lua.set_app_data(St {
        id: id.into(),
        name: name.into(),
        dir: dir.into(),
        data,
        handlers: HashMap::new(),
        out: vec![],
        draw: None,
        size: (0.0, 0.0),
        cfg: HashMap::new(),
        options: vec![],
        buttons: vec![],
        mods: vec![],
        rulesets: vec![],
        logo: None,
        input: InputSnap::default(),
        samples: HashMap::new(),
        loading: true,
    });
    install(&lua).map_err(|e| e.to_string())?;
    load_cfg(&lua, cfg);
    lua.load(src)
        .set_name(format!("@{main}"))
        .set_mode(mlua::chunk::ChunkMode::Text)
        .exec()
        .map_err(|e| e.to_string())?;
    // the settings its options declared, now that they exist
    load_cfg(&lua, cfg);
    Ok(lua)
}

/// Refresh an add-on's settings cache from the cfg (its declared options and mods, plus what it set itself).
fn load_cfg(lua: &Lua, cfg: &dyn Fn(&str) -> Option<String>) {
    let Some(mut s) = lua.app_data_mut::<St>() else {
        return;
    };
    let prefix = format!("Addon.{}.", s.id);
    let keys: Vec<String> = s
        .options
        .iter()
        .map(|o| o.key.clone())
        .chain(s.mods.iter().map(|m| m.0.key.clone()))
        .chain(s.cfg.keys().map(|k| format!("{prefix}{k}")))
        .collect();
    for k in keys {
        if let (Some(short), Some(v)) = (k.strip_prefix(&prefix), cfg(&k)) {
            s.cfg.insert(short.to_string(), v);
        }
    }
}

/// `strings/*.txt` (`Key=Value` lines; `all.txt` for every language, else `<lang>.txt`).
fn load_strings(dir: &Path) {
    for e in std::fs::read_dir(dir.join("strings"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Some(name) = e
            .file_name()
            .to_str()
            .and_then(|n| n.strip_suffix(".txt"))
            .map(str::to_string)
        else {
            continue;
        };
        let Ok(text) = sandbox::read(&dir.join("strings"), &format!("{name}.txt")) else {
            continue;
        };
        let lang = if name == "all" { String::new() } else { name };
        let mut sets = STRING_SETS.write().unwrap();
        for (k, v) in String::from_utf8_lossy(&text)
            .trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|l| l.split_once('='))
        {
            sets.push((
                lang.clone(),
                k.trim().to_string(),
                v.trim_end_matches('\r').replace("\\n", "\n"),
            ));
        }
    }
}

/// `assets/*`: each file replaces the built-in entry named like it without its extension (`hitcircle@2x.png` → `hitcircle@2x`).
fn load_assets(dir: &Path) -> Vec<String> {
    let mut msgs = vec![];
    let adir = dir.join("assets");
    for e in std::fs::read_dir(&adir).into_iter().flatten().flatten() {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        if !ASSET_EXTS.contains(&ext.to_lowercase().as_str()) {
            continue;
        }
        match sandbox::read(&adir, &name) {
            Ok(b) => osm_assets::set_override(stem, Some(b)),
            Err(e) => msgs.push(e),
        }
    }
    msgs
}

/// (Re)load the add-ons in `root` (the data folder's `Add-ons`): each folder with a `main.lua` (or the `main` its `addon.ini` names).
/// Only those whose cfg flag `Addon.<id>` is "1" run; a folder seen for the first time gets the flag "0" and a notification.
/// Returns nothing to do with LEGACY=1. The game carries out the returned requests (`Out`).
pub fn load(root: &Path, cfg: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    if !supported() {
        return vec![];
    }
    let mut g = HOST.lock().unwrap();
    // the old add-ons go first: their unload handlers, replaced assets and strings
    if let Some(h) = g.as_mut() {
        h.emit("unload", &|_| Ok(MultiValue::new()))
    }
    let mut out = g.take().map(|h| h.out).unwrap_or_default();
    osm_assets::clear_overrides();
    STRING_SETS.write().unwrap().clear();
    let _ = std::fs::create_dir_all(root);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(osm_assets::entry_is_dir)
        .map(|e| e.path())
        .collect();
    dirs.sort();
    let mut h = Host {
        root: root.into(),
        addons: vec![],
        listing: vec![],
        flags: vec![],
        out: vec![],
        screen: "menu",
        ruleset: None,
    };
    set_branding(false);
    for b in &BUILTINS {
        let enabled = flag_on(b.id, cfg);
        if b.id == "osmium-logo" {
            set_branding(enabled)
        }
        if enabled {
            for (name, bytes) in b.assets {
                osm_assets::set_override(name, Some(bytes.to_vec()))
            }
        }
        h.flags.push((b.id.into(), enabled));
        h.listing.push(Listing {
            id: b.id.into(),
            name: b.name.into(),
            description: b.description.into(),
            enabled,
            builtin: true,
            ..Default::default()
        });
    }
    match start(
        LOGO_ID,
        "Animated cookie",
        root,
        "main.lua",
        LOGO_SCRIPT.as_bytes(),
        cfg,
    ) {
        Ok(lua) => h.addons.push(Addon {
            id: LOGO_ID.into(),
            name: "Animated cookie".into(),
            lua,
            errors: 0,
            dead: false,
        }),
        Err(e) => eprintln!("the logo animation failed to load: {e}"),
    }
    for dir in dirs {
        let folder = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let id = id_of(&folder);
        if id.is_empty() || h.listing.iter().any(|l| l.id == id) {
            continue;
        }
        let m = manifest(&dir);
        let main = m.get("main").cloned().unwrap_or_else(|| "main.lua".into());
        if !dir.join(&main).is_file() {
            continue;
        }
        let name = m.get("name").cloned().unwrap_or_else(|| folder.clone());
        let flag = cfg(&format!("Addon.{id}"));
        if flag.is_none() {
            out.push(Out::Config(format!("Addon.{id}"), "0".into()));
            out.push(Out::Notify(
                format!(
                    "New add-on found: \"{name}\". Enable it in Options > Add-ons if you trust it."
                ),
                [255, 200, 0],
            ));
        }
        let enabled = flag_on(&id, cfg);
        h.flags.push((id.clone(), enabled));
        let mut l = Listing {
            id: id.clone(),
            name: name.clone(),
            version: m.get("version").cloned().unwrap_or_default(),
            author: m.get("author").cloned().unwrap_or_default(),
            description: m.get("description").cloned().unwrap_or_default(),
            enabled,
            builtin: false,
            error: None,
        };
        if enabled {
            let errs = load_assets(&dir);
            load_strings(&dir);
            match sandbox::read(&dir, &main)
                .and_then(|src| start(&id, &name, &dir, &main, &src, cfg))
            {
                Ok(lua) => {
                    h.addons.push(Addon {
                        id: id.clone(),
                        name: name.clone(),
                        lua,
                        errors: 0,
                        dead: false,
                    });
                    if let Some(e) = errs.first() {
                        out.push(Out::Notify(
                            format!("Add-on \"{name}\": {e}"),
                            [255, 80, 80],
                        ))
                    }
                    eprintln!("osmium: add-on \"{name}\" loaded");
                }
                Err(e) => {
                    eprintln!("[add-on {id}] failed to load: {e}");
                    out.push(Out::Notify(
                        format!(
                            "Add-on \"{name}\" failed to load: {}",
                            e.lines().next().unwrap_or("")
                        ),
                        [255, 80, 80],
                    ));
                    l.error = Some(e);
                }
            }
        }
        h.listing.push(l);
    }
    // loading is over: no more options / mods / rulesets
    for a in &h.addons {
        if let Some(mut s) = a.lua.app_data_mut::<St>() {
            s.loading = false
        }
    }
    h.emit("load", &|_| Ok(MultiValue::new()));
    out.append(&mut h.out);
    out.push(Out::Reloaded);
    *g = Some(h);
    out
}

/// Reload when an add-on was switched on or off in the options (the `Addon.<id>` flags differ from those loaded).
pub fn sync(cfg: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    let root = {
        let g = HOST.lock().unwrap();
        let Some(h) = g.as_ref() else { return vec![] };
        if h.flags.iter().all(|(id, on)| flag_on(id, cfg) == *on) {
            return vec![];
        }
        h.root.clone()
    };
    load(&root, cfg)
}

/// The installed add-ons.
pub fn listing() -> Vec<Listing> {
    HOST.lock()
        .unwrap()
        .as_ref()
        .map_or_else(Vec::new, |h| h.listing.clone())
}

/// The options the running add-ons declared.
pub fn options() -> Vec<OptionDecl> {
    HOST.lock().unwrap().as_ref().map_or_else(Vec::new, |h| {
        h.addons
            .iter()
            .filter(|a| !a.dead)
            .flat_map(|a| {
                a.lua
                    .app_data_ref::<St>()
                    .map(|s| s.options.clone())
                    .unwrap_or_default()
            })
            .collect()
    })
}

/// The mods the running add-ons registered, with whether each is on.
pub fn mods() -> Vec<ModDecl> {
    HOST.lock().unwrap().as_ref().map_or_else(Vec::new, |h| {
        h.addons
            .iter()
            .filter(|a| !a.dead)
            .flat_map(|a| {
                a.lua
                    .app_data_ref::<St>()
                    .map(|s| {
                        s.mods
                            .iter()
                            .map(|m| ModDecl {
                                on: mod_on(&s, &m.0),
                                ..m.0.clone()
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .collect()
    })
}

/// Switch an add-on mod (its cfg key) on or off at once (the game writes the cfg itself).
pub fn set_mod_on(key: &str, on: bool) {
    let g = HOST.lock().unwrap();
    let Some(h) = g.as_ref() else { return };
    for a in &h.addons {
        let Some(mut s) = a.lua.app_data_mut::<St>() else {
            continue;
        };
        if let Some(short) = key.strip_prefix(&format!("Addon.{}.", s.id)) {
            s.cfg
                .insert(short.to_string(), if on { "1" } else { "0" }.into());
        }
    }
}

/// The add-on mods the last play ran with, with their settings (none for the editor's test play; a watched replay's own).
pub fn played_mods() -> Vec<RecordedMod> {
    PLAYED.read().unwrap().clone()
}
static PLAYED: RwLock<Vec<RecordedMod>> = RwLock::new(Vec::new());

/// The rulesets: (`<add-on id>/<ruleset id>`, name).
pub fn rulesets() -> Vec<(String, String)> {
    HOST.lock().unwrap().as_ref().map_or_else(Vec::new, |h| {
        h.addons
            .iter()
            .filter(|a| !a.dead)
            .flat_map(|a| {
                a.lua
                    .app_data_ref::<St>()
                    .map(|s| {
                        s.rulesets
                            .iter()
                            .map(|r| (format!("{}/{}", a.id, r.0), r.1.clone()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .collect()
    })
}

/// An add-on's options button was clicked (its id, `addon:<id>:<n>`, lowercased by the panel).
pub fn button(key: &str, cfg: &dyn Fn(&str) -> Option<String>) -> Vec<Out> {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return vec![] };
    match key {
        "addons:reload" => {
            let root = h.root.clone();
            drop(g);
            let mut out = load(&root, cfg);
            out.push(Out::Notice("Add-ons reloaded!".into()));
            return out;
        }
        "addons:open" => return vec![Out::OpenFolder(h.root.clone())],
        _ => {}
    }
    let Some((id, n)) = key.strip_prefix("addon:").and_then(|k| k.rsplit_once(':')) else {
        return vec![];
    };
    let Some(i) = h.addons.iter().position(|a| a.id.to_lowercase() == id) else {
        return vec![];
    };
    let f = h.addons[i]
        .lua
        .app_data_ref::<St>()
        .and_then(|s| s.buttons.get(n.parse::<usize>().ok()?).cloned());
    if let Some(f) = f {
        h.run(i, CALL_LIMIT, |_| f.call::<()>(()));
    }
    std::mem::take(&mut h.out)
}

/// "osmium! branding": the game's text that only fits Windows, and what it says instead on any system.
/// shortcut: the English text (also what a language file without a line falls back to), plus the messenger's name, which translations
/// keep as it is; other translated lines still name Windows, add them here per language when someone asks.
const AGNOSTIC: [(&str, &str); 8] = [
    ("cursor latency in Windows 7+", "cursor latency"),
    ("Windows Live Messenger", "MSN Messenger"),
    ("has been moved to Recycle Bin", "has been moved to the trash"),
    ("in Windows Explorer, or choosing", "in your file manager, or choosing"),
    ("will bypass Windows acceleration", "will bypass your system's mouse acceleration"),
    ("you are running on Windows 8.1+ and trying to use a custom mouse speed. Due to changes in Windows, this requires", "you are trying to use a custom mouse speed. This requires"),
    ("Open .osu in Notepad", "Open .osu in Text Editor"),
    ("Open .osb in Notepad", "Open .osb in Text Editor"),
];

/// The game's string table changed (language switch): kept for `osmium.strings.get`; returns it with the add-ons' strings laid over.
pub fn strings(lang: &str, table: &mut [(String, String)]) {
    // before the add-ons' own strings: what those say is up to them
    if branding() {
        for (_, v) in table.iter_mut() {
            for (from, to) in AGNOSTIC {
                if v.contains(from) {
                    *v = v.replace(from, to)
                }
            }
        }
    }
    let sets = STRING_SETS.read().unwrap();
    if !sets.is_empty() {
        let over: HashMap<&str, &str> = sets
            .iter()
            .filter(|s| s.0.is_empty())
            .chain(sets.iter().filter(|s| s.0 == lang))
            .map(|s| (s.1.as_str(), s.2.as_str()))
            .collect();
        for (k, v) in table.iter_mut() {
            if let Some(o) = over.get(k.as_str()) {
                *v = o.to_string()
            }
        }
    }
    // the built-in "osmium! branding": "osu!" -> "osmium!" (after the add-ons' own strings, so theirs are branded too)
    if branding() {
        for (_, v) in table.iter_mut() {
            *v = rebrand(v)
        }
    }
    *STRINGS.write().unwrap() = Some(table.iter().cloned().collect());
}

/// One frame: input to the add-ons, their "screen" / "key" / "click" events and "frame" handlers (drawing over the screen, under
/// the game's overlays and cursor), and what they asked the game to do.
pub fn frame(cv: &mut Canvas, i: &FrameInput) -> Vec<Out> {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return vec![] };
    *CURRENT_SCREEN.write().unwrap() = i.screen;
    let old = std::mem::replace(&mut h.screen, i.screen);
    let snap = InputSnap {
        mouse: i.mouse,
        buttons: i.buttons,
        clicked: i.clicked,
        wheel: i.wheel,
        down: i.keys_down.clone(),
        pressed: i.keys_pressed.clone(),
        typed: i.typed.to_string(),
    };
    let size = (cv.w as f32, cv.h as f32);
    for a in &h.addons {
        load_cfg(&a.lua, i.cfg);
        if let Some(mut s) = a.lua.app_data_mut::<St>() {
            s.input = snap.clone();
            s.size = size
        }
    }
    if old != i.screen {
        let (n, o) = (i.screen, old);
        h.emit("screen", &|lua| (n, o).into_lua_multi(lua))
    }
    for k in &i.keys_pressed {
        let k = *k;
        h.emit("key", &|lua| k.into_lua_multi(lua))
    }
    for b in [1, 2].into_iter().filter(|b| i.clicked & b != 0) {
        let (x, y) = i.mouse;
        h.emit("click", &|lua| {
            (if b == 1 { "MouseLeft" } else { "MouseRight" }, x, y).into_lua_multi(lua)
        })
    }
    let play = PLAY.read().unwrap().clone();
    let (screen, now) = (i.screen, i.now);
    let info = |lua: &Lua| -> mlua::Result<MultiValue> {
        let t = lua.create_table()?;
        t.set("screen", screen)?;
        t.set("time", now)?;
        t.set("width", size.0)?;
        t.set("height", size.1)?;
        t.set("scale", size.1 / 480.0)?;
        if let Some(p) = &play {
            t.set("play", play_table(lua, p)?)?
        }
        t.into_lua_multi(lua)
    };
    // drawn over the screen, under the cursor
    let cursor = cv.cursor.map(|c| cv.cmds.split_off(c.min(cv.cmds.len())));
    for a in 0..h.addons.len() {
        let hs = h.handlers(a, "frame");
        if hs.is_empty() {
            continue;
        }
        if let Some(mut s) = h.addons[a].lua.app_data_mut::<St>() {
            s.draw = Some(vec![])
        }
        h.run(a, CALL_LIMIT, |lua| {
            let v = info(lua)?;
            for f in hs {
                f.call::<()>(v.clone())?
            }
            Ok(())
        });
        if let Some(d) = h.addons[a]
            .lua
            .app_data_mut::<St>()
            .and_then(|mut s| s.draw.take())
        {
            let clips = d.iter().any(|c| matches!(c, Cmd::Clip(_)));
            cv.cmds.extend(d);
            if clips {
                cv.cmds.push(Cmd::Clip(None))
            }
        }
    }
    if let Some(c) = cursor {
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(c)
    }
    std::mem::take(&mut h.out)
}

use mlua::IntoLuaMulti;

/// The add-on whose logo animation runs: the last one loaded with one (so any add-on's comes before the built-in one).
fn logo_addon(h: &Host) -> Option<(usize, Function)> {
    h.addons
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, a)| !a.dead && (a.id != LOGO_ID || LOGO_ANIMATION.load(Relaxed)))
        .find_map(|(i, a)| Some((i, a.lua.app_data_ref::<St>()?.logo.clone()?)))
}

/// The logo is the built-in add-on's (osmium's), not replaced by another add-on's.
pub fn osmium_logo() -> bool {
    BUILTINS[0]
        .assets
        .iter()
        .filter(|a| a.0.starts_with("menu-osu"))
        .all(|(name, bytes)| osm_assets::override_is(name, bytes))
}

/// The logo is animated.
pub fn logo_animated() -> bool {
    HOST.lock()
        .unwrap()
        .as_ref()
        .is_some_and(|h| logo_addon(h).is_some())
}

/// One frame of the logo's animation: what it drew, in a square `i.size` wide. None: there is none, or it failed.
pub fn logo_frame(i: &LogoFrame) -> Option<LogoDraw> {
    let mut g = HOST.lock().unwrap();
    let h = g.as_mut()?;
    let (a, f) = logo_addon(h)?;
    IN_LOGO.store(true, Relaxed);
    let screen = {
        let mut s = h.addons[a].lua.app_data_mut::<St>()?;
        s.draw = Some(vec![]);
        std::mem::replace(&mut s.size, (i.size, i.size))
    };
    let ok = h.run(a, CALL_LIMIT, |lua| {
        let t = lua.create_table()?;
        t.set("size", i.size)?;
        t.set("dt", i.dt)?;
        t.set("beat", i.beat)?;
        t.set("beat_level", i.beat_level)?;
        t.set("level", i.level)?;
        t.set("kiai", i.kiai)?;
        t.set("playing", i.playing)?;
        t.set("alpha", i.alpha)?;
        t.set("osmium", i.osmium)?;
        if let Some((x, y)) = i.mouse {
            t.set("mouse_x", x)?;
            t.set("mouse_y", y)?
        }
        t.set("mouse_moved", i.mouse_moved)?;
        for (k, c) in ["colour", "light", "dark"].into_iter().zip(i.colours) {
            t.set(k, lua.create_sequence_from(c)?)?
        }
        f.call::<Value>(t)
    });
    IN_LOGO.store(false, Relaxed);
    let mut s = h.addons[a].lua.app_data_mut::<St>()?;
    s.size = screen;
    let cmds = s.draw.take()?;
    Some(if ok?.as_boolean() == Some(false) {
        LogoDraw::Same
    } else {
        LogoDraw::New(cmds)
    })
}

/// Before a play: the add-ons' "beatmap" handlers (and their active mods') may change the map. True when they did (the play is
/// then marked altered).
/// `seed`: the play's random seed (a replay's own), for mods that place things randomly.
pub fn beatmap(bm: &mut osm_beatmap::Beatmap, mode: i32, mods: i32, seed: i32) -> bool {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return false };
    let mut changed = false;
    for i in 0..h.addons.len() {
        let hs = h.handlers(i, "beatmap");
        if hs.is_empty() {
            continue;
        }
        let r = h.run(i, LOAD_LIMIT, |lua| {
            let t = map_table(lua, bm, mode, mods, seed)?;
            for f in hs {
                f.call::<()>(t.clone())?
            }
            Ok(t)
        });
        // a failed handler leaves the map as it was
        if let Some(t) = r {
            match map_back(&t, bm) {
                Ok(c) => changed |= c,
                Err(e) => h.out.push(Out::Notify(
                    format!("Add-on \"{}\" error: {e}", h.addons[i].name),
                    [255, 80, 80],
                )),
            }
        }
    }
    if changed {
        ALTERED.store(true, Relaxed)
    }
    changed
}

/// A play starts (after `beatmap`): "start" handlers; any active add-on mod marks the play altered. `hooks`: the add-ons' mods
/// apply to it (not a watched replay or a test play).
pub fn play_start(p: PlayInfo, hooks: bool) {
    FAIL.store(false, Relaxed);
    *PLAY.write().unwrap() = Some(p.clone());
    *PLAYED.write().unwrap() = if hooks { recorded_now() } else { vec![] };
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return };
    if h.any_active_mod() {
        ALTERED.store(true, Relaxed)
    }
    h.emit("start", &|lua| play_table(lua, &p)?.into_lua_multi(lua));
}

/// The play's state for this frame (song time, score, ...).
pub fn play_update(p: PlayInfo) {
    *PLAY.write().unwrap() = Some(p)
}

/// A judgement of the running play: "judgement" handlers get `{time, result (300 / 100 / 50 / 0, or -1 for a missed tick / end),
/// code, object (1-based), part, x, y, score, combo, hp}`.
pub fn judgement(e: &osm_beatmap::judge::Event) {
    use osm_beatmap::judge::*;
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return };
    let result = if e.code & H300 != 0 {
        300
    } else if e.code & H100 != 0 {
        100
    } else if e.code & H50 != 0 {
        50
    } else if e.code == MISS {
        0
    } else if e.code < 0 {
        -1
    } else {
        1
    };
    let part = format!("{:?}", e.part).to_lowercase();
    let e = *e;
    h.emit("judgement", &|lua| {
        let t = lua.create_table()?;
        t.set("time", e.t)?;
        t.set("result", result)?;
        t.set("code", e.code)?;
        t.set("object", e.obj + 1)?;
        t.set("part", part.as_str())?;
        t.set("x", e.pos.0)?;
        t.set("y", e.pos.1)?;
        t.set("score", e.score)?;
        t.set("combo", e.combo)?;
        t.set("hp", e.hp / 200.0)?;
        t.into_lua_multi(lua)
    });
}

/// The play ended (`passed`: completed without failing).
pub fn play_end(passed: bool) {
    let p = PLAY.write().unwrap().take();
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return };
    if let Some(p) = p {
        h.emit("finish", &|lua| {
            (play_table(lua, &p)?, passed).into_lua_multi(lua)
        })
    }
}

/// An add-on asked the running play to fail (`osmium.play.fail`).
pub fn take_fail() -> bool {
    FAIL.swap(false, Relaxed)
}

/// The last play was changed by an add-on (not submitted, not saved).
pub fn altered() -> bool {
    ALTERED.load(Relaxed)
}
pub fn reset_altered() {
    ALTERED.store(false, Relaxed)
}

/// Start the ruleset `key` (`<add-on>/<ruleset>`) on a map: its `start(map)`. False when it isn't there or failed.
pub fn ruleset_start(key: &str, bm: &osm_beatmap::Beatmap, mode: i32, mods: i32) -> bool {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else { return false };
    let Some((id, rid)) = key.split_once('/') else {
        return false;
    };
    let Some(i) = h.addons.iter().position(|a| a.id == id && !a.dead) else {
        return false;
    };
    let Some(t) = h.addons[i]
        .lua
        .app_data_ref::<St>()
        .and_then(|s| s.rulesets.iter().find(|r| r.0 == rid).map(|r| r.2.clone()))
    else {
        return false;
    };
    let ok = h
        .run(i, LOAD_LIMIT, |lua| {
            if let Some(f) = t.get::<Option<Function>>("start")? {
                f.call::<()>(map_table(lua, bm, mode, mods, 0)?)?
            }
            Ok(())
        })
        .is_some();
    if ok {
        h.ruleset = Some((i, t))
    }
    ok
}

/// One ruleset frame at song time `t`: its `update(time, info)` (true / "done" ends it) then `draw(time, info)` onto `cv`.
pub fn ruleset_frame(cv: &mut Canvas, i: &FrameInput, t: f64) -> RulesetStep {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else {
        return RulesetStep { done: true };
    };
    let Some((a, tab)) = h.ruleset.clone() else {
        return RulesetStep { done: true };
    };
    let size = (cv.w as f32, cv.h as f32);
    if let Some(mut s) = h.addons[a].lua.app_data_mut::<St>() {
        s.input = InputSnap {
            mouse: i.mouse,
            buttons: i.buttons,
            clicked: i.clicked,
            wheel: i.wheel,
            down: i.keys_down.clone(),
            pressed: i.keys_pressed.clone(),
            typed: i.typed.to_string(),
        };
        s.size = size;
        s.draw = Some(vec![]);
    }
    let info = |lua: &Lua| -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("width", size.0)?;
        t.set("height", size.1)?;
        t.set("scale", size.1 / 480.0)?;
        Ok(t)
    };
    let r = h.run(a, CALL_LIMIT, |lua| {
        let inf = info(lua)?;
        let done: Value = tab.get::<Function>("update")?.call((t, inf.clone()))?;
        if let Some(d) = tab.get::<Option<Function>>("draw")? {
            d.call::<()>((t, inf))?
        }
        Ok(done.as_boolean().unwrap_or(false) || done.as_string().is_some_and(|s| s == "done"))
    });
    if let Some(d) = h.addons[a]
        .lua
        .app_data_mut::<St>()
        .and_then(|mut s| s.draw.take())
    {
        cv.cmds.extend(d);
        cv.cmds.push(Cmd::Clip(None))
    }
    RulesetStep {
        done: r.unwrap_or(true) || h.addons[a].dead,
    }
}

/// The ruleset ends (finished or quit): its `finish(quit)`, whose returned text (if any) is shown as the result.
pub fn ruleset_end(quit: bool) -> (Option<String>, Vec<Out>) {
    let mut g = HOST.lock().unwrap();
    let Some(h) = g.as_mut() else {
        return (None, vec![]);
    };
    let Some((a, tab)) = h.ruleset.take() else {
        return (None, vec![]);
    };
    let r = h
        .run(a, CALL_LIMIT, |_| {
            match tab.get::<Option<Function>>("finish")? {
                Some(f) => f.call::<Option<String>>(quit),
                None => Ok(None),
            }
        })
        .flatten();
    (r, std::mem::take(&mut h.out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addon(root: &Path, name: &str, src: &str) {
        let d = root.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("main.lua"), src).unwrap();
        std::fs::write(d.join("addon.ini"), format!("name = {name}\nversion = 1\n")).unwrap();
    }

    fn on(_: &str) -> Option<String> {
        Some("1".into())
    }

    /// An add-on with no mods that only draws keeps plays ranked unless it draws during one.
    #[test]
    fn output_during_play_unranks() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_output");
        let _ = std::fs::remove_dir_all(&root);
        addon(&root, "hud", "osmium.on('frame', function(i) if i.screen == 'play' then osmium.draw.rect(0, 0, 5, 5) end end)");
        load(&root, &on);
        let mut cv = Canvas::new(640, 480, 0);
        let input = |screen| FrameInput {
            screen,
            now: 0.0,
            size: (640, 480),
            mouse: (0.0, 0.0),
            buttons: 0,
            clicked: 0,
            wheel: 0.0,
            keys_down: vec![],
            keys_pressed: vec![],
            typed: "",
            cfg: &on,
        };
        reset_altered();
        play_start(PlayInfo::default(), true);
        frame(&mut cv, &input("pause"));
        assert!(!altered(), "nothing shown");
        frame(&mut cv, &input("play"));
        assert!(altered(), "drawn during the play");
        play_end(true);
        reset_altered();
        frame(&mut cv, &input("play"));
        assert!(!altered(), "no play running");
        std::fs::remove_dir_all(&root).unwrap();
    }

    use super::super::TEST_TURN as TURN;

    /// The built-in logo add-on is on with no flag, listed as built-in, and off with its flag "0".
    #[test]
    fn builtin_logo_on_by_default() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_builtin");
        let _ = std::fs::remove_dir_all(&root);
        let logo = || osm_assets::has_override("menu-osu@2x");
        load(&root, &|_| None);
        assert!(listing()
            .iter()
            .any(|l| l.id == "osmium-logo" && l.enabled && l.builtin));
        assert!(logo());
        assert!(
            sync(&|_| None).is_empty(),
            "no flag yet: no reload every frame"
        );
        let table = || {
            let mut t = vec![("K".to_string(), "Exit osu!? osu!mania".to_string())];
            strings("en", &mut t);
            t[0].1.clone()
        };
        assert_eq!(table(), "Exit osmium!? osu!mania");
        // (the game's own English: each replacement still finds its text, and nothing the game shows names Windows)
        let english = || {
            let mut t = osm_assets::loc::english();
            strings("en", &mut t);
            t
        };
        for (k, v) in english() {
            assert!(
                !["Windows", "Recycle Bin", "Notepad"]
                    .iter()
                    .any(|w| v.contains(w)),
                "{k}={v}"
            )
        }
        for (from, _) in AGNOSTIC {
            assert!(
                osm_assets::loc::english()
                    .iter()
                    .any(|(_, v)| v.contains(from)),
                "{from}"
            )
        }
        assert_eq!(crate::bindings::display("LeftWindows"), "LeftSuper");
        load(&root, &|_| Some("0".into()));
        assert!(!logo());
        assert_eq!(table(), "Exit osu!? osu!mania");
        assert_eq!(english(), osm_assets::loc::english());
        assert_eq!(crate::bindings::display("LeftWindows"), "LeftWindows");
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()))
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    /// The example add-ons shipped in `addons/` load, and their mods, HUDs and ruleset run.
    #[test]
    fn shipped_examples() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_examples");
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons"),
            &root,
        );
        let _ = std::fs::remove_file(root.join("README.md"));
        // everything on: every add-on, every mod; Mirror both ways, Difficulty Adjust's AR at 9.5
        let cfg = |k: &str| {
            Some(
                match k {
                    "Addon.lazer-mods.mirror_axis" => "hv",
                    "Addon.lazer-mods.da_ar" => "9.5",
                    "Addon.lazer-mods.ac_min" => "95",
                    k if k.ends_with("_on")
                        || k.contains(".mod.")
                        || !k.contains('.')
                        || k.matches('.').count() == 1 =>
                    {
                        "1"
                    }
                    _ => return None,
                }
                .to_string(),
            )
        };
        let out = load(&root, &cfg);
        assert!(!out.iter().any(|o| matches!(o, Out::Notify(..))), "{out:?}");
        assert_eq!(listing().len(), 4 + BUILTINS.len());
        assert_eq!(mods().len(), 5);
        assert_eq!(
            rulesets(),
            [("beat-tapper/tapper".to_string(), "Beat Tapper".to_string())]
        );
        assert!(options().len() > 10);
        // the mods change the map (Random moves objects too, so only the difficulty is checked here)
        let src = "osu file format v14\n[Difficulty]\nApproachRate:5\nOverallDifficulty:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,200,1000,1,0,0:0:0:0:\n300,100,1500,2,0,B|350:150,1,100\n256,192,2500,12,0,3000,0:0:0:0:\n";
        let mut bm = osm_beatmap::parse(src);
        assert!(beatmap(&mut bm, 0, 0, 7));
        assert_eq!(bm.difficulty["ApproachRate"], 9.5);
        assert!(bm.hit_objects.windows(2).all(|w| w[0].time <= w[1].time));
        // a play: the HUD draws, a low accuracy fails it (Accuracy Challenge at 95 %)
        reset_altered();
        play_start(PlayInfo::default(), true);
        assert!(altered());
        play_update(PlayInfo {
            n300: 1,
            miss: 1,
            accuracy: 0.5,
            mode: 0,
            ..PlayInfo::default()
        });
        let mut cv = Canvas::new(1280, 720, 0);
        let input = FrameInput {
            screen: "play",
            now: 0.0,
            size: (1280, 720),
            mouse: (0.0, 0.0),
            buttons: 0,
            clicked: 0,
            wheel: 0.0,
            keys_down: vec![],
            keys_pressed: vec![],
            typed: "",
            cfg: &cfg,
        };
        let out = frame(&mut cv, &input);
        assert!(!out.iter().any(|o| matches!(o, Out::Notify(..))), "{out:?}");
        assert!(cv.cmds.len() > 5, "the HUD panel");
        assert!(take_fail());
        play_end(false);
        // the main menu button
        let mut cv = Canvas::new(1280, 720, 0);
        let input = FrameInput {
            screen: "menu",
            mouse: (30.0, 640.0),
            clicked: 1,
            ..input
        };
        let out = frame(&mut cv, &input);
        assert!(
            out.iter()
                .any(|o| matches!(o, Out::Notice(t) if t.contains("Hello"))),
            "{out:?}"
        );
        // the strings file
        let mut table = vec![(
            "Options_HeaderBlurb".to_string(),
            "Change the way osu! behaves".to_string(),
        )];
        strings("de", &mut table);
        assert!(table[0].1.contains("osmium!"));
        // the ruleset: a tap on time scores, the rest are missed, then it's done
        assert!(ruleset_start("beat-tapper/tapper", &bm, 0, 0));
        let mut cv = Canvas::new(1280, 720, 0);
        let tap = FrameInput {
            screen: "ruleset",
            keys_pressed: vec!["Z"],
            clicked: 0,
            ..input
        };
        assert!(!ruleset_frame(&mut cv, &tap, 1010.0).done);
        assert!(cv.cmds.len() > 3);
        let idle = FrameInput {
            keys_pressed: vec![],
            ..tap
        };
        assert!(ruleset_frame(&mut cv, &idle, 5000.0).done);
        let (result, _) = ruleset_end(false);
        assert!(
            result.is_some_and(|r| r.contains("1 great") && r.contains("2 miss")),
            "the result line"
        );
        let _ = load(&root, &|_| Some("0".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A play records its add-on mods with their settings; a replay of it runs those (not the player's current ones), and Random
    /// places the objects the same way again from the same seed.
    #[test]
    fn replays_run_their_recorded_mods() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_replay");
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/lazer-mods"),
            &root.join("lazer-mods"),
        );
        let map = || {
            osm_beatmap::parse("osu file format v14\n[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,200,1000,1,0,0:0:0:0:\n300,100,1500,1,0,0:0:0:0:\n200,300,2000,1,0,0:0:0:0:\n")
        };
        // the player plays with Mirror (horizontal) and Random
        let playing = |k: &str| {
            Some(
                match k {
                    "Addon.lazer-mods"
                    | "Addon.lazer-mods.mod.mirror"
                    | "Addon.lazer-mods.mod.random" => "1",
                    "Addon.lazer-mods.mirror_axis" => "h",
                    _ => return None,
                }
                .to_string(),
            )
        };
        load(&root, &playing);
        let mut played = map();
        assert!(beatmap(&mut played, 0, 0, 1234));
        play_start(PlayInfo::default(), true);
        let rec = played_mods();
        assert_eq!(
            rec.iter()
                .map(|m| (m.acronym.as_str(), m.settings.clone()))
                .collect::<Vec<_>>(),
            [
                ("MR", vec![("mirror_axis".to_string(), "h".to_string())]),
                ("RD", vec![("rd_angle".to_string(), "7".to_string())])
            ]
        );
        play_end(true);
        // the .osr's score info, read back
        let info = format!(
            r#"{{"mods":[{{"acronym":"CL"}},{}]}}"#,
            rec.iter().map(|m| m.json()).collect::<Vec<_>>().join(",")
        );
        let back = RecordedMod::from_lazer_info(Some(&info));
        assert_eq!(back, rec);
        // later the player has Mirror vertical and no Random on: the replay still plays as recorded
        let now = |k: &str| {
            Some(
                match k {
                    "Addon.lazer-mods" | "Addon.lazer-mods.mod.mirror" => "1",
                    "Addon.lazer-mods.mirror_axis" => "v",
                    _ => return None,
                }
                .to_string(),
            )
        };
        load(&root, &now);
        set_replay_mods(Some(back));
        let mut replayed = map();
        assert!(beatmap(&mut replayed, 0, 0, 1234));
        assert_eq!(
            replayed
                .hit_objects
                .iter()
                .map(|o| (o.x, o.y))
                .collect::<Vec<_>>(),
            played
                .hit_objects
                .iter()
                .map(|o| (o.x, o.y))
                .collect::<Vec<_>>()
        );
        // a replay without add-on mods runs none of the player's
        set_replay_mods(Some(vec![]));
        let mut plain = map();
        assert!(!beatmap(&mut plain, 0, 0, 1234));
        set_replay_mods(None);
        let mut own = map();
        assert!(beatmap(&mut own, 0, 0, 1234));
        assert_eq!(
            own.hit_objects[0].y,
            384 - 200,
            "the player's own Mirror (vertical) again"
        );
        let _ = load(&root, &|_| Some("0".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sandbox_and_hooks() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_test");
        let _ = std::fs::remove_dir_all(&root);
        // what the sandbox must refuse
        addon(
            &root,
            "escape",
            r##"
            assert(io == nil and debug == nil and package == nil and dofile == nil and loadfile == nil and string.dump == nil)
            assert(os.execute == nil and os.remove == nil and os.getenv == nil and os.exit == nil and os.time ~= nil)
            assert(load("\27Lua", "x", "b") == nil and load("return 1")() == 1)
            assert(select(2, load("\27LuaT\0")) ~= nil)
            assert(not pcall(osmium.fs.read, "../secret.txt"))
            assert(not pcall(osmium.fs.write_data, "../../x", "y"))
            assert(not pcall(require, "../secret"))
            osmium.fs.write_data("notes/a.txt", "hi")
            assert(osmium.fs.read_data("notes/a.txt") == "hi")
            assert(require("helper").v == 42)
            local ok, e = pcall(function() local t = {} for i = 1, 1e9 do t[i] = string.rep("x", 1000) end end)
            assert(not ok and tostring(e):find("memory"), tostring(e))
            osmium.mods.register { id = "mirror", acronym = "MR", name = "Mirror",
                beatmap = function(map) for _, o in ipairs(map.objects) do o.x = 512 - o.x end map.difficulty.ApproachRate = 10 end }
            osmium.options.checkbox { key = "flag", label = "Flag", default = true }
            osmium.on("frame", function(info) osmium.draw.rect(0, 0, 10, 10, "#ff0000", 0.5) osmium.draw.text("hi", 1, 1) end)
            osmium.on("judgement", function(j) if j.result == 0 then osmium.play.fail() end end)
            osmium.strings.set("General_Cancel", "Nope")
        "##,
        );
        std::fs::write(root.join("escape").join("helper.lua"), "return { v = 42 }").unwrap();
        addon(
            &root,
            "spin",
            "osmium.on('frame', function() while true do end end)",
        );
        addon(&root, "off", "error('must not run')");
        let cfg = |k: &str| {
            if k == "Addon.off" {
                Some("0".into())
            } else if k.starts_with("Addon.escape.mod.") {
                Some("1".into())
            } else {
                on(k)
            }
        };
        let out = load(&root, &cfg);
        assert!(
            !out.iter().any(
                |o| matches!(o, Out::Notify(t, _) if t.contains("error") || t.contains("failed"))
            ),
            "{out:?}"
        );
        assert_eq!(listing().len(), 3 + BUILTINS.len());
        assert!(listing().iter().any(|l| l.id == "off" && !l.enabled));
        assert_eq!(options().len(), 1);
        assert_eq!(mods()[0].acronym, "MR");
        // the beatmap hook
        let mut bm = osm_beatmap::parse("osu file format v14\n[Difficulty]\nApproachRate:5\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,200,1000,1,0,0:0:0:0:\n");
        assert!(beatmap(&mut bm, 0, 0, 0));
        assert_eq!(
            (bm.hit_objects[0].x, bm.difficulty["ApproachRate"]),
            (412, 10.0)
        );
        // a frame: drawing, and the spinning add-on stopped by the time limit
        let mut cv = Canvas::new(640, 480, 0);
        let t0 = Instant::now();
        let input = FrameInput {
            screen: "menu",
            now: 0.0,
            size: (640, 480),
            mouse: (0.0, 0.0),
            buttons: 0,
            clicked: 0,
            wheel: 0.0,
            keys_down: vec![],
            keys_pressed: vec![],
            typed: "",
            cfg: &cfg,
        };
        let out = frame(&mut cv, &input);
        assert!(t0.elapsed() < Duration::from_secs(2));
        assert!(
            out.iter()
                .any(|o| matches!(o, Out::Notify(t, _) if t.contains("time limit"))),
            "{out:?}"
        );
        assert!(cv.cmds.len() >= 2);
        // strings laid over the game's
        let mut table = vec![("General_Cancel".to_string(), "Cancel".to_string())];
        strings("en", &mut table);
        assert_eq!(table[0].1, "Nope");
        // a miss fails the play
        reset_altered();
        play_start(PlayInfo::default(), true);
        assert!(altered(), "an active add-on mod alters the play");
        judgement(&osm_beatmap::judge::Event {
            t: 0,
            obj: 0,
            part: osm_beatmap::judge::Part::Circle,
            code: osm_beatmap::judge::MISS,
            pos: (0.0, 0.0),
            score: 0,
            combo: 0,
            hp: 0.0,
            n300: 0,
            n100: 0,
            n50: 0,
            miss: 1,
            geki: 0,
            katu: 0,
            update: 0,
            aim: None,
        });
        assert!(take_fail());
        play_end(false);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
