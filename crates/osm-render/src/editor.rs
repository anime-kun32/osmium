//! The beatmap editor (stable's Editor with its Compose mode, for osu! maps): the timeline and seek bar, playback at 25-100 %, the
//! toolbox (select / circle / slider / spinner), hit sound and snapping toggles, beat snap divisor, grid, placing / selecting / moving /
//! deleting objects, slider control points, copy / paste, undo / redo, and saving the .osu the way stable writes it.
//! Positions are in stable's virtual 640x480 units (`r` = window px per unit, `vw` = the virtual width); the playfield sits like the
//! Player's but without its 16-unit lift (stable only lifts it outside the editor).
use crate::draw::{Canvas, Cmd};
use crate::skinned::{blit, blit_rot, Sp, Sprites};
use crate::widgets::{put, Dropdown, Texts};
use crate::Scene;
use osm_assets::{Resources, SkinLookup};
use osm_beatmap::{edit, slider::beat_length_at, Beatmap, HitObject, Kind, Sample};
use std::sync::Arc;

mod breaks;
mod forms;
mod menu;
mod song_setup;
mod timing;
mod timing_setup;
use forms::{After, Open};
pub use song_setup::HitPreview;
use timing_setup::Focus;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Circle,
    Slider,
    Spinner,
}

/// The top tabs: Compose, Design, Timing (Song Setup is a dialog).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Compose,
    Design,
    Timing,
}

/// The compose toggles (stable's `SoundAdditions`), in the order of their buttons down the right side.
pub const NEW_COMBO: usize = 0;
pub const WHISTLE: usize = 1;
pub const FINISH: usize = 2;
pub const CLAP: usize = 3;
pub const GRID_SNAP: usize = 4;
pub const DIST_SNAP: usize = 5;
pub const NOTE_LOCK: usize = 6;

/// Grid sizes (stable's `GridSizes`): tiny, small, medium, large.
const GRID: [i32; 4] = [4, 8, 16, 32];

/// One frame's input. Positions in window px; `keys`: (XNA key name, first press) for each press and auto-repeat this frame.
#[derive(Default)]
pub struct In {
    pub mouse: (f32, f32),
    pub left: bool,
    pub left_down: bool,
    pub left_up: bool,
    pub right: bool,
    pub double: bool,
    pub wheel: f32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub keys: Vec<(&'static str, bool)>,
    /// the song time now (the music's clock while playing)
    pub song: Option<f64>,
    /// the editor's key bindings: (binding name, XNA key)
    pub binds: Vec<(&'static str, &'static str)>,
}

/// What a frame asked of the screen.
#[derive(Default)]
pub struct Out {
    /// seek the music to this song time
    pub seek: Option<f64>,
    /// start (true) / pause (false) the music
    pub play: Option<bool>,
    /// new playback rate (percent)
    pub rate: Option<f64>,
    /// the map was saved (Ctrl+S): "Saved Beatmap"; or writing it failed: why
    pub saved: bool,
    pub failed: Option<String>,
    /// the editor is left / the test play starts (everything asked and saved already)
    pub left: bool,
    pub test: bool,
    /// open this file in the editor (true: a new difficulty just made from the map, `Editor::take_over`)
    pub load: Option<(std::path::PathBuf, bool)>,
    /// the Volume window's sliders: music, effects (percent)
    pub volume: Option<(i32, i32)>,
    /// play a hit sound (the sample buttons of the setup windows)
    pub hit: Option<HitPreview>,
    /// text for the clipboard
    pub clip: Option<String>,
    pub notice: Option<String>,
    pub sounds: Vec<&'static str>,
    /// a mode the port doesn't have yet was asked for
    pub not_ported: Option<&'static str>,
    /// open a web page / folder, or (true) a text file in the text editor
    pub open: Option<(String, bool)>,
    /// reload the map from its file (true: its skin too)
    pub revert: Option<bool>,
    /// a big centre message and how long it stays (stable's ShowMessageMassive)
    pub big: Option<(String, f64)>,
    /// metronome ticks: (sample, volume)
    pub ticks: Vec<(&'static str, f32)>,
}

#[derive(Clone)]
struct Obj {
    h: HitObject,
    id: u64,
    sel: bool,
    /// of a selected slider: which of its circles are selected themselves (0 the head, then its ends in time order), and its body alone
    nodes: Vec<usize>,
    body: bool,
    /// a slider's curve type in memory (the file's letter; a save writes the type the curve really is, `h`'s)
    ct: char,
}

impl Obj {
    fn new(h: HitObject, id: u64) -> Self {
        let ct = match &h.kind {
            Kind::Slider { curve_type, .. } => *curve_type,
            _ => 'P',
        };
        Obj {
            h,
            id,
            sel: false,
            nodes: vec![],
            body: false,
            ct,
        }
    }

    fn set_sel(&mut self, v: bool) {
        self.sel = v;
        if !v {
            self.nodes.clear();
            self.body = false
        }
    }

    /// Its selection ring's colour at node `n`: red when that node is selected.
    fn ring(&self, n: usize) -> (u8, u8, u8) {
        if self.nodes.contains(&n) {
            (255, 0, 0)
        } else {
            (255, 255, 255)
        }
    }
}

/// Samples of its own for every node of a slider: the missing ones are the slider's.
fn node_samples(h: &mut HitObject) {
    let own = (h.sample.normal_set, h.sample.addition_set);
    if let Kind::Slider {
        slides,
        edge_hitsounds,
        edge_sets,
        ..
    } = &mut h.kind
    {
        let n = *slides as usize + 1;
        edge_hitsounds.resize(n, h.hitsound);
        edge_sets.resize(n, own);
    }
}

/// Per-node samples follow the slider's node count, and go when every node sounds as the slider does without a set of its own.
/// True: they went.
fn update_node_samples(h: &mut HitObject) -> bool {
    if !matches!(&h.kind, Kind::Slider { edge_hitsounds, .. } if !edge_hitsounds.is_empty()) {
        return false;
    }
    node_samples(h);
    if (h.sample.normal_set, h.sample.addition_set) != (0, 0) {
        return false;
    }
    let Kind::Slider {
        edge_hitsounds,
        edge_sets,
        ..
    } = &mut h.kind
    else {
        return false;
    };
    if edge_hitsounds.iter().any(|&s| s != h.hitsound) || edge_sets.iter().any(|&s| s != (0, 0)) {
        return false;
    }
    edge_hitsounds.clear();
    edge_sets.clear();
    true
}

/// A slider being placed (stable keeps this state on the slider): the point under the mouse not placed yet and whether it lengthens
/// the slider, and the length (in snap steps) at the last placed point.
struct Placing {
    id: u64,
    point: Option<(i32, i32)>,
    valid: bool,
    success: bool,
    success_len: i32,
    allow_new: bool,
}

/// The state an undo step brings back: objects, bookmarks, timing points, slider velocity and tick rate.
#[derive(Clone)]
struct Snapshot {
    objs: Vec<Obj>,
    breaks: Vec<breaks::Break>,
    bookmarks: Vec<i32>,
    tps: Vec<osm_beatmap::TimingPoint>,
    sm: Option<f64>,
    tr: Option<f64>,
    preview: i32,
}

/// What the windows need from the game: the player's name, the installed skins, the skin's combo colours, the volumes (music, effects).
#[derive(Default)]
pub struct Env {
    pub user: String,
    pub skins: Vec<String>,
    pub combo: Vec<(u8, u8, u8)>,
    pub volumes: (i32, i32),
}

/// A left-button drag: in the playfield or on the timeline.
#[derive(Clone, Copy, PartialEq)]
enum DragKind {
    None,
    Timeline,
    Field,
    Seekbar,
    Divisor,
}

/// The UI textures (built-in only, like stable's).
struct Tex {
    menu_top: Option<Sp>,
    menu_bottom: Option<Sp>,
    topmenu: Option<Sp>,
    topmenu_sel: Option<Sp>,
    plus: Option<Sp>,
    minus: Option<Sp>,
    seek_over: Option<Sp>,
    kiai: Option<Sp>,
    rate: [Option<Sp>; 4],
    rate_bg: Option<Sp>,
    rate_arrow: Option<Sp>,
    buttons: [Option<Sp>; 4],
    tools: [Option<Sp>; 4],
    toggles: [Option<Sp>; 7],
    bm_left: Option<Sp>,
    bm_right: Option<Sp>,
    bm_reset: Option<Sp>,
}

pub struct Editor {
    pub bm: Beatmap,
    src: String,
    pub path: std::path::PathBuf,
    pub settings: edit::EditorSettings,
    objs: Vec<Obj>,
    next_id: u64,
    /// the break periods (kept fitted to the objects once loaded); whether the next update moves a too-short one's end first
    breaks: Vec<breaks::Break>,
    breaks_ready: bool,
    break_order: bool,
    scene: Scene,
    pub version: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub dirty: bool,
    pub time: f64,
    pub playing: bool,
    pub rate: f64,
    pub audio_len: f64,
    pub mode: Mode,
    pub tool: Tool,
    pub toggles: [bool; 7],
    pub divisor: i32,
    pub distance_spacing: f64,
    pub grid: i32,
    pub zoom: f32,
    placing: Option<Placing>,
    spinner_placing: Option<u64>,
    preview: Option<(i32, i32)>,
    drag: DragKind,
    drag_from: (f32, f32),
    drag_to: (f32, f32),
    drag_moved: bool,
    drag_offset: (f32, f32),
    drag_time: i32,
    timeline_drag: (i32, i32),
    drag_snapshot: Option<Snapshot>,
    drag_select: bool,
    drag_point: Option<(u64, usize)>,
    resize: Option<u64>,
    hovered: Option<u64>,
    hover_point: Option<usize>,
    ignore_drag: bool,
    /// the break end being dragged on the timeline
    drag_break: Option<breaks::Drag>,
    /// the unrounded spot the mouse snaps to; where the mouse was when a drag snapped onto the object before (it holds within 8 px);
    /// the 45-degree guide line (field px); the distance snap button is red (the snapped spot is outside the field), since (game ms)
    snapped: (f32, f32),
    stack_snap: Option<(f32, f32)>,
    snap_line: Option<((f32, f32), (f32, f32))>,
    dist_red: (bool, f64),
    copied: Vec<Obj>,
    /// effect times (game ms): tool / toggle button fades, rate arrow move, kiai alert, tip text
    /// button fades (from, to, game ms): the four tools and the seven toggles
    tool_fade: [(f32, f32, f64); 4],
    toggle_fade: [(f32, f32, f64); 7],
    /// the bookmark buttons over the seek bar: shown, since (game ms)
    bm_menu: (bool, f64),
    drawn_at: f64,
    rate_from: (f64, f64, f64),
    kiai_on: (bool, f64),
    opened: f64,
    tex: Tex,
    select_sp: Option<Sp>,
    circle_w: f32,
    texts: Texts,
    tip: String,
    coord_text: String,
    coord_tint: [u8; 3],
    /// the display's scale (the tip text's size goes by it, not by the window's height)
    dpi: f32,
    bg: Option<Arc<osm_assets::Image>>,
    pub snaking: bool,
    pub hit_animations: bool,
    pub follow_points: bool,
    /// the game time of the frame being handled (for effects started deep in the handlers)
    clock: f64,
    /// the game's English strings (stable's LocalisationManager)
    pub loc: std::collections::HashMap<String, String>,
    timing: timing::TimingPanel,
    /// the top tab selection's move: from (x), since (game ms)
    mode_changed: f64,
    tab_from: f32,
    /// the left button is held (pending timing changes wait for its release)
    mouse_held: bool,
    /// the "Sampleset" / "Additions" drop-downs (left): what the selection has, and what new objects get
    dd_set: Dropdown,
    dd_add: Dropdown,
    /// the View menu's switches (cfg EditorVideo and EditorDim, which only the test play uses, the sample names (only kept), EditorStacking)
    pub view: ViewOpts,
    /// the open windows (the last one on top), whether they have the keyboard, the mouse button as they last saw it
    forms: Vec<Open>,
    form_focus: bool,
    form_down: bool,
    form_mouse: (f32, f32),
    /// what a question about a save goes on to
    after: Option<After>,
    /// the storyboard file's name when the map was loaded (its name follows the metadata)
    osb: String,
    pub env: Env,
    /// timing points copied in the Timing Setup window (compose pastes them when no object was copied)
    copied_points: Vec<osm_beatmap::TimingPoint>,
}

#[derive(Clone, Copy)]
pub struct ViewOpts {
    pub video: bool,
    pub dim: bool,
    pub sample_names: bool,
    pub stacking: bool,
    /// cfg EditorSnakingSliders, and the game's SnakingSliders (both needed)
    pub snaking: bool,
    snaking_option: bool,
}

/// A round-ended line of one colour (stable's line manager, "Standard"), `radius` px, from `a` to `b` (equal: a dot).
pub(crate) fn round_line(cv: &mut Canvas, a: (f32, f32), b: (f32, f32), radius: f32, c: [u8; 4]) {
    let tex = [[c[0] as f32, c[1] as f32, c[2] as f32, 255.0]; crate::slider_body::TEX_W];
    cv.cmds.push(Cmd::Body {
        path: vec![a, b],
        radius,
        tex: Box::new(tex),
        alpha: c[3] as f32 / 255.0,
        tint: [1.0; 3],
        additive: false,
    });
}

/// "{0:0.###}"
pub(crate) fn fmt_bpm(v: f64) -> String {
    let s = format!("{:.3}", v);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// "{0:#,0}"
pub(crate) fn fmt_thousands(v: i64) -> String {
    let d = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',')
        }
        out.push(c)
    }
    if v < 0 {
        format!("-{out}")
    } else {
        out
    }
}

fn sp(skin: &SkinLookup, name: &str, builtin: bool) -> Option<Sp> {
    let f = if builtin {
        skin.find_in(name, osm_assets::Source::Builtin)
    } else {
        skin.find(name)
    }?;
    Some(Sp {
        img: Arc::new(f.img),
        scale: f.scale,
    })
}

/// A sprite's size in virtual units at scale 1 (1x textures are drawn 0.625 of their size in the 480-high space).
fn size(s: &Sp) -> (f32, f32) {
    (
        s.img.w as f32 / s.scale as f32 * 0.625,
        s.img.h as f32 / s.scale as f32 * 0.625,
    )
}

impl Editor {
    /// `src`: the .osu text; `audio_len`: the track's length (ms); `bg`: the beatmap's background image.
    pub fn new(
        path: std::path::PathBuf,
        src: String,
        audio_len: f64,
        skin: &SkinLookup,
        res: &[&Resources],
        cfg: &crate::options::Cfg,
        bg: Option<Arc<osm_assets::Image>>,
        tip: String,
        now: f64,
        loc: std::collections::HashMap<String, String>,
    ) -> Self {
        let mut bm = osm_beatmap::parse(&src);
        let settings = edit::read_editor_settings(&src);
        let objs: Vec<Obj> = bm
            .hit_objects
            .drain(..)
            .enumerate()
            .map(|(i, h)| Obj::new(h, i as u64))
            .collect();
        let next_id = objs.len() as u64;
        let b = |n: &str| sp(skin, n, true);
        let tex = Tex {
            menu_top: b("editor-menu-bg-top"),
            menu_bottom: b("editor-menu-bg-bottom"),
            topmenu: b("topmenu-bg"),
            topmenu_sel: b("topmenu-selection"),
            plus: b("editor-timeline-plus"),
            minus: b("editor-timeline-minus"),
            seek_over: b("seekbar-over"),
            kiai: b("editor-kiai"),
            rate: [
                b("editor-rate-25"),
                b("editor-rate-50"),
                b("editor-rate-75"),
                b("editor-rate-100"),
            ],
            rate_bg: b("editor-rate-bg"),
            rate_arrow: b("editor-rate-arrow"),
            buttons: [
                b("editor-button-test"),
                b("editor-button-stop"),
                b("editor-button-pause"),
                b("editor-button-play"),
            ],
            tools: [
                b("editor-draw-select"),
                b("editor-draw-normal"),
                b("editor-draw-slider"),
                b("editor-draw-spinner"),
            ],
            toggles: [
                b("editor-draw-newcombo"),
                b("editor-sound-whistle"),
                b("editor-sound-finish"),
                b("editor-sound-clap"),
                b("editor-draw-beatsnap"),
                b("editor-draw-distsnap"),
                b("editor-draw-lock"),
            ],
            bm_left: b("editor-timeline-left"),
            bm_right: b("editor-timeline-right"),
            bm_reset: b("editor-timeline-reset"),
        };
        let dd = |y: f32| {
            let mut d = Dropdown::new((0.0, y), 52.0);
            d.opts = [("Auto", 0), ("Normal", 1), ("Soft", 2), ("Drum", 3)]
                .map(|(n, v)| (n.to_string(), v))
                .into();
            d.select(0);
            d
        };
        let mut ed = Self {
            dd_set: dd(94.0),
            dd_add: dd(119.0),
            scene: Scene::with_inputs(&bm, 0, &[]),
            bm,
            src,
            path,
            objs,
            next_id,
            breaks: vec![],
            breaks_ready: false,
            break_order: true,
            version: 0,
            undo: vec![],
            redo: vec![],
            dirty: false,
            time: 0.0,
            playing: false,
            rate: 100.0,
            audio_len,
            mode: Mode::Compose,
            tool: Tool::Select,
            toggles: [
                false,
                false,
                false,
                false,
                cfg.bool("EditorGrid", false),
                cfg.bool("DistanceSpacingEnabled", true),
                false,
            ],
            divisor: settings
                .beat_divisor
                .unwrap_or(cfg.num("EditorBeatDivisor", 1.0) as i32)
                .clamp(1, 16),
            distance_spacing: settings
                .distance_spacing
                .unwrap_or(cfg.num("DistanceSpacing", 0.8))
                .clamp(0.1, 6.0),
            grid: settings
                .grid_size
                .unwrap_or(cfg.num("EditorGridSize", 32.0) as i32)
                .clamp(4, 32),
            zoom: settings.timeline_zoom.unwrap_or(1.0).clamp(0.1, 8.0),
            placing: None,
            spinner_placing: None,
            preview: None,
            drag: DragKind::None,
            drag_from: (0.0, 0.0),
            drag_to: (0.0, 0.0),
            drag_moved: false,
            drag_offset: (0.0, 0.0),
            drag_time: 0,
            timeline_drag: (0, 0),
            drag_snapshot: None,
            drag_select: false,
            drag_point: None,
            resize: None,
            hovered: None,
            hover_point: None,
            ignore_drag: false,
            copied: vec![],
            drag_break: None,
            snapped: (0.0, 0.0),
            stack_snap: None,
            snap_line: None,
            dist_red: (false, f64::MIN),
            dpi: 1.0,
            coord_tint: [255; 3],
            bm_menu: (false, f64::MIN),
            drawn_at: 0.0,
            tool_fade: [(0.0, 0.4, now); 4],
            toggle_fade: [(0.0, 0.4, now); 7],
            rate_from: (100.0, 100.0, f64::MIN),
            kiai_on: (false, f64::MIN),
            opened: now,
            tex,
            select_sp: sp(skin, "hitcircleselect", false),
            circle_w: sp(skin, "hitcircle", false)
                .map_or(128.0, |s| s.img.w as f32 / s.scale as f32),
            texts: Texts::new(res),
            tip,
            coord_text: String::new(),
            bg,
            snaking: cfg.bool("SnakingSliders", true) && cfg.bool("EditorSnakingSliders", true),
            hit_animations: cfg.bool("EditorHitAnimations", false),
            follow_points: cfg.bool("EditorFollowPoints", true),
            settings,
            clock: now,
            timing: timing::TimingPanel::new(skin, &|k| {
                loc.get(k).cloned().unwrap_or_else(|| k.to_string())
            }),
            loc,
            mode_changed: f64::MIN,
            tab_from: 0.0,
            mouse_held: false,
            view: ViewOpts {
                video: cfg.bool("EditorVideo", true),
                dim: cfg.bool("EditorDim", false),
                sample_names: true,
                stacking: cfg.bool("EditorStacking", true),
                snaking: cfg.bool("EditorSnakingSliders", true),
                snaking_option: cfg.bool("SnakingSliders", true),
            },
            forms: vec![],
            form_focus: false,
            form_down: false,
            form_mouse: (0.0, 0.0),
            after: None,
            osb: String::new(),
            env: Env::default(),
            copied_points: vec![],
        };
        ed.osb = ed.osb_name();
        // stable recomputes every slider on load (its curve type written back as what the curve is) and starts with the select tool,
        // or the circle tool on an empty map
        for i in 0..ed.objs.len() {
            ed.update_slider(i, None)
        }
        if ed.objs.is_empty() {
            ed.tool = Tool::Circle
        }
        ed.fade_tools(now);
        for k in 0..7 {
            ed.fade_toggle(k, now)
        }
        ed.rebuild();
        // the file's breaks: ends that aren't where their gap puts them are custom ones; invalid ones go, long gaps get one
        ed.breaks = ed
            .bm
            .breaks
            .iter()
            .map(|&(start, end)| breaks::Break {
                start,
                end,
                custom_start: false,
                custom_end: false,
            })
            .collect();
        ed.breaks_ready = true;
        ed.update_breaks(true, false, true);
        // an untimed map opens in the timing mode
        if ed.bm.timing_points.is_empty() {
            ed.mode = Mode::Timing;
            ed.enter_timing()
        }
        ed
    }

    /// What the windows need from the game. A map without a creator opens in Song Setup.
    pub fn set_env(&mut self, env: Env) {
        self.env = env;
        if self
            .bm
            .metadata
            .get("Creator")
            .is_none_or(|c| c.trim().is_empty())
        {
            self.open_song_setup(false, false)
        }
    }

    /// The map as it would be saved.
    pub fn save_text(&self) -> String {
        let info = edit::SaveInfo {
            editor: &self.settings,
            distance_spacing: self.distance_spacing,
            beat_divisor: self.divisor,
            grid_size: self.grid,
            timeline_zoom: self.zoom,
            audio_length: Some(self.audio_len as i32),
        };
        edit::write_osu(&self.bm, &self.src, &info)
    }

    /// After a save: the written text is the new reference.
    pub fn saved(&mut self, text: String) {
        self.src = text;
        self.dirty = false
    }

    /// The objects changed: sort them (stable's list sort by start time) and rebuild what is drawn from them.
    fn rebuild(&mut self) {
        self.objs.sort_by_key(|o| o.h.time);
        self.bm.hit_objects = self.objs.iter().map(|o| o.h.clone()).collect();
        self.bm.file_order = (0..self.objs.len()).collect();
        // a slider with no point after its head yet (just placed) has no curve: it shows as its head circle
        let mut shown = self.bm.clone();
        for h in &mut shown.hit_objects {
            if matches!(&h.kind, Kind::Slider { points, .. } if points.iter().all(|&p| p == (h.x, h.y)))
            {
                h.kind = Kind::Circle
            }
        }
        if !self.view.stacking {
            shown.stacking_off = true
        }
        self.scene = Scene::with_inputs(&shown, 0, &[]);
        self.scene.snaking = self.snaking;
        self.version += 1;
        // the breaks follow (leniently while something is being dragged or placed)
        if self.breaks_ready {
            let busy = self.drag != DragKind::None
                || self.placing.is_some()
                || self.spinner_placing.is_some();
            self.update_breaks(false, busy, !busy);
        }
    }

    /// A string of the game's table (the key when missing).
    pub(crate) fn l(&self, k: &str) -> String {
        self.loc
            .get(k)
            .cloned()
            .unwrap_or_else(|| k.to_string())
            .replace("\\n", "\n")
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            objs: self.objs.clone(),
            breaks: self.breaks.clone(),
            bookmarks: self.settings.bookmarks.clone(),
            tps: self.bm.timing_points.clone(),
            sm: self.bm.difficulty.get("SliderMultiplier").copied(),
            tr: self.bm.difficulty.get("SliderTickRate").copied(),
            preview: self.preview_time(),
        }
    }

    /// The audio preview's time (−1: none set).
    fn preview_time(&self) -> i32 {
        self.bm
            .general
            .get("PreviewTime")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(-1)
    }

    fn idx(&self, id: u64) -> Option<usize> {
        self.objs.iter().position(|o| o.id == id)
    }

    /// Remember the state before a change (undo).
    fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    fn restore(&mut self, s: Snapshot) {
        self.objs = s.objs;
        self.breaks = s.breaks;
        self.settings.bookmarks = s.bookmarks;
        self.bm.timing_points = s.tps;
        for (k, v) in [("SliderMultiplier", s.sm), ("SliderTickRate", s.tr)] {
            match v {
                Some(v) => {
                    self.bm.difficulty.insert(k.into(), v);
                }
                None => {
                    self.bm.difficulty.remove(k);
                }
            }
        }
        self.bm
            .general
            .insert("PreviewTime".into(), s.preview.to_string());
        (
            self.placing,
            self.spinner_placing,
            self.hovered,
            self.drag_point,
        ) = (None, None, None, None);
        self.rebuild();
        self.sync_toggles();
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
            self.dirty = true
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
            self.dirty = true
        }
    }

    // ---- timing ----

    fn tps(&self) -> &[osm_beatmap::TimingPoint] {
        &self.bm.timing_points
    }

    /// Stable's active beat length: the last uninherited point before time + 5.
    fn beat_length(&self) -> f64 {
        self.active_point().map_or(0.0, |p| p.beat_length)
    }

    fn active_point(&self) -> Option<&osm_beatmap::TimingPoint> {
        self.active_index().map(|i| &self.tps()[i])
    }

    fn snap(&self, t: f64) -> i32 {
        edit::beat_snap(self.tps(), t, self.divisor, t)
    }
    fn snap_from(&self, t: f64, original: f64) -> i32 {
        edit::beat_snap(self.tps(), t, self.divisor, original)
    }

    /// The current time on the beat grid (raw without timing).
    fn snapped_now(&self) -> i32 {
        if self.tps().is_empty() {
            self.time as i32
        } else {
            self.snap(self.time as i32 as f64)
        }
    }

    /// Slider velocity factor (stable's BpmMultiplierAt: the control point in effect, inherited points' clamped SV).
    fn bpm_multiplier(&self, t: f64) -> f64 {
        let tp = self
            .tps()
            .iter()
            .filter(|p| p.time <= t)
            .last()
            .or(self.tps().first());
        tp.map_or(1.0, |p| {
            if p.beat_length >= 0.0 {
                1.0
            } else {
                (-p.beat_length as f32).clamp(10.0, 1000.0) as f64 / 100.0
            }
        })
    }

    /// Slider velocity in px per ms at `t`.
    fn velocity(&self, t: f64) -> f64 {
        let sm = self
            .bm
            .difficulty
            .get("SliderMultiplier")
            .copied()
            .unwrap_or(1.4);
        let bl = beat_length_at(self.tps(), t, true);
        if bl > 0.0 {
            100.0 * sm / bl
        } else {
            0.0
        }
    }

    // ---- objects ----

    fn end_time(&self, i: usize) -> i32 {
        match &self.objs[i].h.kind {
            Kind::Spinner { end_time } | Kind::Hold { end_time } => *end_time,
            Kind::Slider { .. } => self
                .scene
                .objs
                .get(i)
                .map_or(self.objs[i].h.time, |o| o.end),
            Kind::Circle => self.objs[i].h.time,
        }
    }

    /// Control points of slider `i`, head first (stable's).
    fn control_points(&self, i: usize) -> Vec<(i32, i32)> {
        let h = &self.objs[i].h;
        let Kind::Slider { points, .. } = &h.kind else {
            return vec![];
        };
        let mut cp = vec![(h.x, h.y)];
        cp.extend(if points.first() == Some(&(h.x, h.y)) {
            &points[1..]
        } else {
            &points[..]
        });
        cp
    }

    fn set_control_points(&mut self, i: usize, cp: &[(i32, i32)]) {
        let h = &mut self.objs[i].h;
        (h.x, h.y) = cp[0];
        if let Kind::Slider { points, .. } = &mut h.kind {
            *points = cp[1..].to_vec()
        }
    }

    /// Recompute slider `i` (stable's curve update): its curve type as written, and with no length yet (or while placing a point),
    /// the length snapped to whole beat-snap steps of slider travel. `placing`: the placement state of a slider being placed.
    fn update_slider(&mut self, i: usize, mut placing: Option<&mut Placing>) {
        if !matches!(self.objs[i].h.kind, Kind::Slider { .. }) {
            return;
        }
        // (its ends are new circles then, none of them selected)
        self.objs[i].nodes.retain(|&n| n == 0);
        let mut cp = self.control_points(i);
        let pending = placing
            .as_ref()
            .and_then(|p| p.point)
            .filter(|p| !cp.contains(p));
        if let Some(p) = pending {
            cp.push(p)
        }
        let ct = if placing.is_some() {
            'P'
        } else {
            self.objs[i].ct
        };
        let pts: Vec<(f32, f32)> = cp.iter().map(|p| (p.0 as f32, p.1 as f32)).collect();
        let curve = osm_beatmap::curve::EditorCurve::new(
            ct,
            &pts,
            self.bm.format_version,
            pending.is_some(),
        );
        let start = self.objs[i].h.time as f64;
        let (sm, tr) = (
            self.bm
                .difficulty
                .get("SliderMultiplier")
                .copied()
                .unwrap_or(1.4),
            self.bm
                .difficulty
                .get("SliderTickRate")
                .copied()
                .unwrap_or(1.0),
        );
        let scoring = 100.0 * sm / tr;
        let unit = if self.bm.format_version < 8 {
            scoring
        } else {
            scoring / self.bpm_multiplier(start)
        };
        let Kind::Slider {
            length, curve_type, ..
        } = &mut self.objs[i].h.kind
        else {
            return;
        };
        let mut ticks = 0;
        if curve.total > 0.0 && (pending.is_some() || *length == 0.0) {
            if !self.bm.timing_points.is_empty() {
                let step = unit * tr / self.divisor as f64;
                ticks = ((curve.total + 1.0) / step).max(0.0) as i32;
                *length = ticks as f64 * step;
            } else {
                ticks = (curve.total / unit) as i32;
                *length = curve.total
            }
        }
        *curve_type = curve.savable;
        if let Some(p) = placing.as_deref_mut() {
            if p.success {
                (p.success_len, p.success) = (ticks, false)
            }
            if pending.is_some() {
                if ticks == p.success_len && ticks != 0 {
                    p.valid = false
                } else {
                    p.valid = true;
                    cp.truncate(cp.len());
                    self.set_control_points(i, &cp)
                }
            }
        }
    }

    fn new_obj(&mut self, h: HitObject) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.objs.push(Obj {
            ct: 'P',
            ..Obj::new(h, id)
        });
        id
    }

    /// A new object's sample sets: the drop-downs'.
    fn sample(&self) -> Sample {
        Sample {
            normal_set: self.dd_set.selected.unwrap_or(0),
            addition_set: self.dd_add.selected.unwrap_or(0),
            ..Default::default()
        }
    }

    /// A sample set picked in a drop-down (or by its key): the selection takes it, sliders on every node. A slider selected alone takes
    /// it only on its selected nodes, or (its body selected) only for itself.
    fn set_sample_set(&mut self, v: i32, addition: bool) {
        let sel = self.selected();
        if sel.is_empty() {
            return;
        }
        self.checkpoint();
        for &k in &sel {
            let Obj { h, nodes, body, .. } = &mut self.objs[k];
            let (nodes, body): (&[usize], bool) = if sel.len() == 1 {
                (nodes, *body)
            } else {
                (&[], false)
            };
            node_samples(h);
            if let Kind::Slider { edge_sets, .. } = &mut h.kind {
                for (n, e) in edge_sets.iter_mut().enumerate() {
                    if if nodes.is_empty() {
                        body
                    } else {
                        !nodes.contains(&n)
                    } {
                        continue;
                    }
                    if addition {
                        e.1 = v
                    } else {
                        e.0 = v
                    }
                }
            }
            if !nodes.is_empty() {
                continue;
            }
            if addition {
                h.sample.addition_set = v
            } else {
                h.sample.normal_set = v
            }
        }
        self.rebuild();
    }

    /// A sample set key: the drop-down shows it and the selection takes it.
    fn key_sample_set(&mut self, v: i32, addition: bool) {
        if addition {
            self.dd_add.select(v)
        } else {
            self.dd_set.select(v)
        }
        self.set_sample_set(v, addition);
    }

    fn sound(&self) -> i32 {
        (self.toggles[WHISTLE] as i32) << 1
            | (self.toggles[FINISH] as i32) << 2
            | (self.toggles[CLAP] as i32) << 3
    }

    /// The last object before now is a spinner (a new object then starts a combo).
    fn last_was_spinner(&self) -> bool {
        self.objs
            .iter()
            .enumerate()
            .filter(|(i, _)| self.end_time(*i) < self.time as i32)
            .last()
            .is_some_and(|(_, o)| matches!(o.h.kind, Kind::Spinner { .. }))
    }

    fn selected(&self) -> Vec<usize> {
        (0..self.objs.len()).filter(|&i| self.objs[i].sel).collect()
    }

    pub fn select_none(&mut self) {
        if self.objs.iter().any(|o| o.sel) {
            self.dd_set.select(0);
            self.dd_add.select(0)
        }
        let unified = if let [k] = self.selected()[..] {
            update_node_samples(&mut self.objs[k].h)
        } else {
            false
        };
        for o in &mut self.objs {
            o.set_sel(false)
        }
        for t in [WHISTLE, FINISH, CLAP, NEW_COMBO] {
            self.toggles[t] = false
        }
        if unified {
            self.rebuild()
        }
    }

    fn select(&mut self, i: usize) {
        if self.tool != Tool::Select {
            self.change_tool(Tool::Select)
        }
        self.objs[i].sel = true;
        self.sync_toggles();
    }

    /// The hit sound / new combo buttons show what every selected object has; the sample set drop-downs the set they all share (else
    /// Auto). With nodes of a slider selected, both show those nodes'.
    fn sync_toggles(&mut self) {
        let sel: Vec<&Obj> = self.objs.iter().filter(|o| o.sel).collect();
        let mut has: Vec<(i32, i32, i32)> = sel
            .iter()
            .map(|o| (o.h.hitsound, o.h.sample.normal_set, o.h.sample.addition_set))
            .collect();
        if let [o] = sel[..] {
            if let Kind::Slider {
                edge_hitsounds,
                edge_sets,
                ..
            } = &o.h.kind
            {
                if !edge_hitsounds.is_empty() && !o.nodes.is_empty() {
                    let own = has[0];
                    has = o
                        .nodes
                        .iter()
                        .map(|&n| {
                            let set = edge_sets.get(n).copied().unwrap_or((own.1, own.2));
                            (
                                edge_hitsounds.get(n).copied().unwrap_or(own.0),
                                set.0,
                                set.1,
                            )
                        })
                        .collect();
                }
            }
        }
        let Some(&first) = has.first() else { return };
        let on = [
            sel.iter().all(|o| o.h.new_combo),
            has.iter().all(|h| h.0 & 2 != 0),
            has.iter().all(|h| h.0 & 4 != 0),
            has.iter().all(|h| h.0 & 8 != 0),
        ];
        let set = if has.iter().all(|h| h.1 == first.1) {
            first.1
        } else {
            0
        };
        let add = if has.iter().all(|h| h.2 == first.2) {
            first.2
        } else {
            0
        };
        for (k, v) in [NEW_COMBO, WHISTLE, FINISH, CLAP].into_iter().zip(on) {
            self.toggles[k] = v
        }
        self.dd_set.select(set);
        self.dd_add.select(add);
    }

    pub fn change_tool(&mut self, t: Tool) {
        self.finish_placement();
        if self.tool == Tool::Select && t != Tool::Select {
            self.select_none()
        }
        self.tool = t;
        self.fade_tools(self.clock);
    }

    fn fade_alpha(f: (f32, f32, f64), now: f64) -> f32 {
        let k = ((now - f.2) / 100.0).clamp(0.0, 1.0) as f32;
        f.0 + (f.1 - f.0) * k
    }

    /// stable's tool change: the chosen one 1 -> 0.9, the others from where they are to 0.4, over 100 ms.
    fn fade_tools(&mut self, now: f64) {
        for k in 0..4 {
            self.tool_fade[k] = if self.tool as usize == k {
                (1.0, 0.9, now)
            } else {
                (Self::fade_alpha(self.tool_fade[k], now), 0.4, now)
            }
        }
    }

    fn fade_toggle(&mut self, k: usize, now: f64) {
        self.toggle_fade[k] = if self.toggles[k] {
            (1.0, 0.9, now)
        } else {
            (Self::fade_alpha(self.toggle_fade[k], now), 0.4, now)
        };
    }

    /// Every object's end time.
    pub fn end_times(&self) -> impl Iterator<Item = i32> + '_ {
        (0..self.objs.len()).map(|i| self.end_time(i))
    }

    pub fn finish_placement(&mut self) {
        self.slider_placement_end(true);
        self.spinner_placement_end(None);
    }

    fn remove_id(&mut self, id: u64) {
        self.objs.retain(|o| o.id != id)
    }

    fn slider_placement_end(&mut self, place_last: bool) {
        let Some(mut p) = self.placing.take() else {
            return;
        };
        let Some(i) = self.idx(p.id) else { return };
        let len = match &self.objs[i].h.kind {
            Kind::Slider { length, .. } => *length,
            _ => 0.0,
        };
        if self.control_points(i).len() == 1 || len == 0.0 {
            self.remove_id(p.id);
            if self.undo.last().is_some() {
                self.undo.pop();
            }
        } else if place_last {
            self.place_point(i, &mut p, true)
        }
        self.rebuild();
    }

    /// stable's PlacePoint: keeps the point under the mouse (a valid one), or, clicking where no point would lengthen the slider, doubles
    /// the last one (a red anchor). `last`: the slider is done.
    fn place_point(&mut self, i: usize, p: &mut Placing, last: bool) {
        let mut cp = self.control_points(i);
        if cp.len() > 1 {
            if p.valid {
                p.valid = false;
                p.success = true
            } else if cp[cp.len() - 1] != cp[cp.len() - 2] {
                cp.push(cp[cp.len() - 1]);
                self.set_control_points(i, &cp);
                p.success = true
            }
        }
        p.allow_new = !last;
        p.point = None;
        if last {
            let ct = match &self.objs[i].h.kind {
                Kind::Slider { curve_type, .. } => *curve_type,
                _ => 'P',
            };
            self.objs[i].ct = ct;
            self.update_slider(i, None);
        } else {
            self.objs[i].ct = 'P';
            self.update_slider(i, Some(p));
        }
    }

    fn spinner_placement_end(&mut self, end: Option<i32>) {
        let Some(id) = self.spinner_placing.take() else {
            return;
        };
        let end = end.unwrap_or_else(|| self.snapped_now());
        if let Some(i) = self.idx(id) {
            let start = self.objs[i].h.time;
            if let Kind::Spinner { end_time } = &mut self.objs[i].h.kind {
                *end_time = end.max(start)
            }
            if end <= start {
                self.remove_id(id)
            }
        }
        self.rebuild();
    }

    // ---- geometry ----

    fn ratio(h: usize) -> f32 {
        h as f32 / 480.0
    }

    fn field_origin(w: usize, h: usize) -> (f32, f32) {
        let r = Self::ratio(h);
        (
            (w as f32 - 512.0 * r) / 2.0,
            (h as f32 - 384.0 * r) / 4.0 * 3.0,
        )
    }

    fn to_field(&self, m: (f32, f32), w: usize, h: usize) -> (f32, f32) {
        let (o, r) = (Self::field_origin(w, h), Self::ratio(h));
        ((m.0 - o.0) / r, (m.1 - o.1) / r)
    }

    fn in_field(p: (f32, f32)) -> bool {
        p.0 >= 0.0 && p.0 <= 512.0 && p.1 >= 0.0 && p.1 <= 384.0
    }

    /// The timeline: (x0, y0, width, height) window px; its time range.
    fn timeline_rect(&self, w: usize, h: usize) -> (f32, f32, f32, f32) {
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        (
            (20.0 * r).trunc(),
            (25.0 * r).trunc(),
            (r * (vw.ceil() - 220.0)).trunc(),
            (35.0 * r).trunc(),
        )
    }
    fn timeline_range(&self) -> i32 {
        (6000.0 / self.zoom) as i32
    }
    fn timeline_left(&self) -> i32 {
        self.time as i32 - self.timeline_range() / 2
    }
    fn time_to_x(&self, t: f64, w: usize, h: usize) -> f32 {
        let (x, _, tw, _) = self.timeline_rect(w, h);
        ((x as f64 + (t - self.timeline_left() as f64) / self.timeline_range() as f64 * tw as f64)
            .clamp(x as f64, (x + tw) as f64)) as f32
    }
    /// Where the timeline's sprites sit at `t`: in 480ths of the window height, not on the whole pixels its lines are laid out on.
    fn timeline_x(&self, t: f64, w: usize, h: usize) -> f32 {
        let tw = (w as f32 / Self::ratio(h)).ceil() as f64 - 220.0;
        (20.0 + (t - self.timeline_left() as f64) / self.timeline_range() as f64 * tw)
            .clamp(20.0, 20.0 + tw) as f32
    }
    fn x_to_time(&self, x: f32, w: usize, h: usize) -> i32 {
        let (x0, _, tw, _) = self.timeline_rect(w, h);
        (self.timeline_left() as f64 + (x - x0) as f64 / tw as f64 * self.timeline_range() as f64)
            as i32
    }
    fn in_timeline(&self, m: (f32, f32), w: usize, h: usize) -> bool {
        let (x, y, tw, th) = self.timeline_rect(w, h);
        m.0 >= x && m.0 < x + tw && m.1 >= y && m.1 < y + th
    }
    fn seekbar_rect(h: usize, w: usize) -> (f32, f32, f32, f32) {
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        (
            (110.0 * r).trunc(),
            (460.0 * r).trunc(),
            (r * (vw.ceil() - 370.0)).trunc(),
            (20.0 * r).trunc(),
        )
    }

    /// Shown in the playfield now (stable's visibility for hover tests): from the preempt before to the fade after the end.
    fn visible(&self, i: usize) -> bool {
        let t = self.time as i32;
        let start = self.objs[i].h.time;
        let tail = match self.objs[i].h.kind {
            Kind::Circle => 240 + if self.hit_animations { 0 } else { 800 },
            _ => 240,
        };
        t >= start - self.scene.preempt && t <= self.end_time(i) + tail
    }

    /// The object under field point `p` (stable's FindObjectAt): its head or end within `radius`, or its slider path; the one nearest
    /// in time to now wins.
    fn object_at(&self, p: (f32, f32), radius: f32) -> Option<usize> {
        let t = self.time as i32;
        let mut best: Option<(usize, i32)> = None;
        for i in 0..self.objs.len() {
            if !self.visible(i) {
                continue;
            }
            let dt = (self.objs[i].h.time - t)
                .abs()
                .min((self.end_time(i) - t).abs());
            if best.is_some_and(|b| dt > b.1) {
                continue;
            }
            let o = &self.scene.objs[i];
            let d2 = |q: (f32, f32)| (q.0 - p.0).powi(2) + (q.1 - p.1).powi(2);
            let hit = if matches!(self.objs[i].h.kind, Kind::Spinner { .. }) {
                false
            } else if d2((o.x, o.y)) < radius * radius {
                true
            } else if let Some(sl) = &o.slider {
                let off = o.x - sl.path[0].0;
                Self::near_path(&sl.path, (p.0 - off, p.1 - off), radius)
            } else {
                false
            };
            if hit {
                best = Some((i, dt))
            }
        }
        best.map(|b| b.0)
    }

    /// Whether `p` is within `radius` of a slider's path.
    fn near_path(path: &[(f32, f32)], p: (f32, f32), radius: f32) -> bool {
        path.windows(2).any(|s| {
            let ((ax, ay), (dx, dy)) = (s[0], (s[1].0 - s[0].0, s[1].1 - s[0].1));
            let l2 = dx * dx + dy * dy;
            let k = if l2 > 0.0 {
                (((p.0 - ax) * dx + (p.1 - ay) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (ax + k * dx - p.0).hypot(ay + k * dy - p.1) < radius
        })
    }

    /// Dragging the selection with its first object (`first`) going to `p`: where that one goes for a selected object whose head or
    /// curve end is near another object's head or end to sit right on it. `skip`: not that object.
    fn meet_neighbour(
        &self,
        p: (f32, f32),
        first: usize,
        skip: Option<usize>,
    ) -> Option<(f32, f32)> {
        let near = self.radius() * 0.15;
        let head = |k: usize| (self.objs[k].h.x as f32, self.objs[k].h.y as f32);
        let dist = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let (t, preempt) = (self.time as i32, self.scene.preempt);
        let (lo, hi) = self.shown_range();
        for k in self.selected() {
            let (from, to) = (self.objs[k].h.time - preempt, self.end_time(k) + preempt);
            // of the objects around `q`, the one nearest in time to now
            let find = |q: (f32, f32)| {
                (0..self.objs.len())
                    .filter(|&j| {
                        let (s, e) = (self.objs[j].h.time, self.end_time(j));
                        !self.objs[j].sel
                            && Some(j) != skip
                            && e >= lo
                            && s <= hi
                            && (self.visible(j) || e > from && s < to)
                            && (dist(q, head(j)) < near
                                || dist(q, self.curve_end(j)) < near
                                || self.scene.objs[j]
                                    .slider
                                    .as_ref()
                                    .is_some_and(|s| Self::near_path(&s.path, q, near)))
                    })
                    .min_by_key(|&j| {
                        (
                            (self.objs[j].h.time - t)
                                .abs()
                                .min((self.end_time(j) - t).abs()),
                            std::cmp::Reverse(j),
                        )
                    })
            };
            let (a, b, f) = (head(k), self.curve_end(k), head(first));
            let rel = (a.0 - f.0, a.1 - f.1);
            let q = ((p.0 + rel.0).trunc(), (p.1 + rel.1).trunc());
            // (the end only counts when nothing is at the head)
            let (own, j) = match find(q) {
                Some(j) => (a, j),
                None if self.drag_point.is_some() || a == b => continue,
                None => match find((q.0 + (b.0 - a.0).trunc(), q.1 + (b.1 - a.1).trunc())) {
                    Some(j) => (b, j),
                    None => continue,
                },
            };
            if let Some(o) = [head(j), self.curve_end(j)]
                .into_iter()
                .find(|&o| dist(own, o) < near)
            {
                return Some((o.0 - (own.0 - f.0), o.1 - (own.1 - f.1)));
            }
        }
        None
    }

    /// The times objects are loaded for: from the shown ones' or the timeline's start to its end.
    fn shown_range(&self) -> (i32, i32) {
        let t = self.time as i32;
        (
            (t - if self.hit_animations {
                self.scene.preempt
            } else {
                800
            })
            .min(self.timeline_left()),
            (t + self.scene.preempt).max(self.timeline_left() + self.timeline_range()),
        )
    }

    /// The spacing from the object before (`previous`) or to the one after, as a line of the coordinates: the distance over the slider
    /// travel in the time between them. Nothing next to a spinner or over 3 s away.
    fn spacing_line(&self, t: i32, pos: (f32, f32), previous: bool) -> String {
        let n = self.objs.len();
        let k = if previous {
            (0..n).rev().find(|&k| self.end_time(k) < t - 1)
        } else {
            (0..n).find(|&k| self.objs[k].h.time > t + 1)
        };
        let Some(k) = k.filter(|&k| !matches!(self.objs[k].h.kind, Kind::Spinner { .. })) else {
            return String::new();
        };
        let (from, to, other) = if previous {
            (self.end_time(k), t, self.stacked_end(k))
        } else {
            (
                t,
                self.objs[k].h.time,
                (self.scene.objs[k].x, self.scene.objs[k].y),
            )
        };
        if to - from > 3000 {
            return String::new();
        }
        let spacing = (pos.0 - other.0).hypot(pos.1 - other.1) as f64
            / (self.velocity(to as f64) * (to - from) as f64);
        format!(
            "\n{}: {spacing:.2}x",
            if previous { "Prev" } else { "Next" }
        )
    }

    /// Where the ball stops / the object is, as drawn.
    fn stacked_end(&self, k: usize) -> (f32, f32) {
        let (e, o, h) = (self.end_position(k), &self.scene.objs[k], &self.objs[k].h);
        (e.0 + o.x - h.x as f32, e.1 + o.y - h.y as f32)
    }

    /// The coordinates (top right) and the spacings to the objects around: of the control point under the mouse (salmon), the selection
    /// (yellow), or the spot the mouse snaps to.
    fn update_coordinates(&mut self) {
        let xy = |p: (f32, f32)| format!("x:{:.0} y:{:.0}", p.0.round(), p.1.round());
        let pos = |k: usize| (self.scene.objs[k].x, self.scene.objs[k].y);
        let point = self.hover_point.and_then(|n| {
            let k = self.hover_slider()?;
            Some((k, *self.control_points(k).get(n)?))
        });
        let sel = self.selected();
        if let Some((k, p)) = point {
            self.coord_text = xy((p.0 as f32, p.1 as f32))
                + &self.spacing_line(self.objs[k].h.time, pos(k), true)
                + &self.spacing_line(self.end_time(k), self.stacked_end(k), false);
            self.coord_tint = [255, 160, 122];
        } else if let (Some(&a), Some(&b)) = (sel.first(), sel.last()) {
            let mut s = xy(pos(a));
            if !matches!(self.objs[a].h.kind, Kind::Spinner { .. }) {
                s += &(self.spacing_line(self.objs[a].h.time, pos(a), true)
                    + &self.spacing_line(self.end_time(b), self.stacked_end(b), false))
            }
            (self.coord_text, self.coord_tint) = (s, [255, 255, 0]);
        } else if self.placing.is_some() {
            // (left as it is while a slider is placed)
        } else if matches!(self.tool, Tool::Circle | Tool::Slider) {
            let t = self.time as i32;
            self.coord_text = xy(self.snapped)
                + &self.spacing_line(t, self.snapped, true)
                + &self.spacing_line(t, self.snapped, false);
        } else {
            (self.coord_text, self.coord_tint) = (xy(self.snapped), [255; 3])
        }
    }

    fn radius(&self) -> f32 {
        self.scene.radius
    }

    // ---- update ----

    pub fn update(&mut self, now: f64, i: &In, (w, h): (usize, usize)) -> Out {
        let mut out = Out::default();
        self.clock = now;
        self.mouse_held = i.left_down;
        let shown: [bool; 7] = self.toggles;
        if let Some(s) = i.song.filter(|_| self.playing) {
            self.time = s
        }
        if self.playing && self.time >= self.audio_len {
            self.playing = false;
            out.play = Some(false);
            self.time = self.audio_len
        }
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        let m = i.mouse;
        let mv = (m.0 / r, m.1 / r);
        let field = self.to_field(m, w, h);
        let in_tl = self.in_timeline(m, w, h);
        let (sx, sy, sw, sh) = Self::seekbar_rect(h, w);
        let in_seek = m.0 >= sx && m.0 < sx + sw && m.1 >= sy && m.1 < sy + sh;
        // the bookmark buttons fade in (200 ms) over the seek bar and stay while the mouse is over them or the bar
        let (rx, ry, rw, rh) = (
            (110.0 * r).trunc(),
            (430.0 * r).trunc(),
            (r * (vw.ceil() - 440.0)).trunc(),
            (40.0 * r).trunc(),
        );
        let in_seek2 = m.0 >= rx && m.0 < rx + rw && m.1 >= ry && m.1 < ry + rh;
        if in_seek && !self.bm_menu.0 {
            self.bm_menu = (true, now)
        } else if !in_seek && !in_seek2 && self.bm_menu.0 && now - self.bm_menu.1 >= 200.0 {
            self.bm_menu = (false, now)
        }
        // kiai alert
        let kiai = self.scene.kiai_at(self.time as i32);
        if kiai != self.kiai_on.0 {
            self.kiai_on = (kiai, now)
        }
        // keys
        for &(k, first) in &i.keys {
            self.key(k, first, i, &mut out, now, w, h)
        }
        // wheel: Alt zooms the timeline (over it) or changes the distance spacing; Ctrl the beat divisor; else seek a beat-snap step
        if i.wheel != 0.0 {
            let up = i.wheel > 0.0;
            if i.alt && in_tl {
                self.zoom = (self.zoom + if up { 0.1 } else { -0.1 }).clamp(0.1, 8.0)
            } else if i.alt && i.ctrl {
                let t = if up {
                    self.tool as i32 - 1
                } else {
                    self.tool as i32 + 1
                }
                .clamp(0, 3);
                self.change_tool(
                    [Tool::Select, Tool::Circle, Tool::Slider, Tool::Spinner][t as usize],
                )
            } else if i.alt {
                self.distance_spacing = ((self.distance_spacing
                    + if up { 1.0 } else { -1.0 } * if i.shift { 0.01 } else { 0.1 })
                .clamp(0.1, 6.0)
                    * 100.0)
                    .round()
                    / 100.0
            } else if i.ctrl {
                self.set_divisor(if up {
                    (self.divisor * 2).min(16)
                } else {
                    (self.divisor / 2).max(1)
                })
            } else if up {
                self.seek_left(if i.shift { 4 } else { 1 }, &mut out)
            } else {
                self.seek_right(if i.shift { 4 } else { 1 }, &mut out)
            }
        }
        // the hover (not while dragging)
        if self.drag == DragKind::None {
            self.hover_point = None;
            if let Some(si) = self.hover_slider() {
                if self.tool == Tool::Select {
                    self.hover_point = self
                        .control_points(si)
                        .iter()
                        .position(|q| (q.0 as f32 - field.0).hypot(q.1 as f32 - field.1) < 4.0)
                }
            }
            self.hovered = if in_tl {
                self.timeline_object_at(m, w, h)
            } else {
                self.selected()
                    .into_iter()
                    .find(|&k| {
                        (self.scene.objs[k].x - field.0).hypot(self.scene.objs[k].y - field.1)
                            < self.radius()
                    })
                    .or_else(|| self.object_at(field, self.radius() * 0.8))
            }
            .map(|k| self.objs[k].id);
        }
        let snapped = self.snapped_position(field, in_tl, i);
        self.preview = None;
        if self.drag == DragKind::None && !in_tl && Self::in_field(field) {
            match self.tool {
                Tool::Circle | Tool::Slider if self.placing.is_none() => {
                    self.preview = Some(snapped)
                }
                Tool::Slider => {
                    let mut p = self.placing.take().unwrap();
                    let k = self.idx(p.id);
                    if let Some(k) = k {
                        self.adjust_repeats_placing(k);
                        if p.allow_new {
                            let mut cp = self.control_points(k);
                            if p.valid && cp.last() == p.point.as_ref() {
                                cp.pop();
                                self.set_control_points(k, &cp)
                            }
                            (p.point, p.valid) = (Some(snapped), false);
                            self.update_slider(k, Some(&mut p));
                            if !p.valid {
                                p.point = None
                            }
                        }
                    }
                    self.placing = Some(p);
                    if k.is_some() {
                        self.rebuild()
                    }
                }
                Tool::Spinner => {
                    if let Some(k) = self.spinner_placing.and_then(|id| self.idx(id)) {
                        let end = self.snapped_now() + self.beat_length() as i32;
                        let start = self.objs[k].h.time;
                        if let Kind::Spinner { end_time } = &mut self.objs[k].h.kind {
                            if *end_time != end && end > start {
                                *end_time = end.max(start + 1);
                                self.rebuild()
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // the sample set drop-downs (an open one first: its rows cover the other's header)
        let mut dd_taken = false;
        if self.mode == Mode::Compose {
            for addition in if self.dd_add.is_open() {
                [true, false]
            } else {
                [false, true]
            } {
                let (dd, other) = if addition {
                    (&mut self.dd_add, &self.dd_set)
                } else {
                    (&mut self.dd_set, &self.dd_add)
                };
                let (pick, taken) = dd.update(
                    now,
                    if other.is_open() { (-1.0, -1.0) } else { mv },
                    i.left && !dd_taken,
                    &mut out.sounds,
                );
                dd_taken |= taken;
                if let Some(v) = pick {
                    self.set_sample_set(v, addition)
                }
            }
        }
        // mouse buttons: the top tabs, the buttons, the seek bar, then the mode
        if i.left {
            if dd_taken {
            } else if let Some(a) = self.click_ui(mv, vw, &mut out, now, i) {
                let _ = a;
            } else if mv.1 <= 16.0 && mv.0 >= 0.0 && mv.0 <= 400.0 {
                match (mv.0 / 100.0) as i32 {
                    0 => self.change_mode(Mode::Compose),
                    1 => out.not_ported = Some("Design"),
                    2 => self.change_mode(Mode::Timing),
                    _ => self.open_song_setup(false, true),
                }
            } else if in_seek {
                out.seek = Some(((m.0 - sx) / sw) as f64 * self.audio_len);
                self.drag = DragKind::Seekbar
            }
            // over the bookmark buttons' area (not the bar itself) clicks go nowhere while they show
            else if self.bm_menu.0 && in_seek2 {
            } else {
                self.left_click(field, snapped, in_tl, m, i, w, h)
            }
        }
        if i.right {
            self.right_click(in_tl.then(|| self.x_to_time(m.0, w, h)))
        }
        if i.double && self.selected().first().is_some() && (in_tl || self.tool == Tool::Select) {
            out.seek = Some(self.objs[self.selected()[0]].h.time as f64)
        }
        // drags
        if i.left_down
            && !i.left
            && self.drag == DragKind::None
            && !self.ignore_drag
            && (m.0 - self.drag_from.0).hypot(m.1 - self.drag_from.1) > 0.0
            && self.drag_from != (0.0, 0.0)
        {
            self.drag_start(field, in_tl, m, w, h);
        }
        if i.left_down && self.drag != DragKind::None {
            self.drag_update(field, snapped, m, i, w, h, &mut out)
        }
        if i.left_up {
            self.drag_end();
            self.ignore_drag = false;
            self.drag_from = (0.0, 0.0)
        }
        if i.left {
            self.drag_from = m
        }
        for k in 0..7 {
            if self.toggles[k] != shown[k] {
                self.fade_toggle(k, now)
            }
        }
        if self.mode == Mode::Timing {
            self.timing_update(i, &mut out)
        }
        // the coordinate readout (top right)
        self.update_coordinates();
        out
    }

    /// Where slider `k`'s ball stops / any other object is, without its stack offset.
    fn end_position(&self, k: usize) -> (f32, f32) {
        self.scene.objs[k].slider.as_ref().map_or(
            (self.objs[k].h.x as f32, self.objs[k].h.y as f32),
            |s| {
                if s.slides % 2 == 1 {
                    *s.path.last().unwrap()
                } else {
                    s.path[0]
                }
            },
        )
    }

    /// Where the curve of slider `k` ends / any other object is, without its stack offset.
    fn curve_end(&self, k: usize) -> (f32, f32) {
        self.scene.objs[k]
            .slider
            .as_ref()
            .map_or((self.objs[k].h.x as f32, self.objs[k].h.y as f32), |s| {
                *s.path.last().unwrap()
            })
    }

    /// Where a click would place an object, or a drag takes the first selected one (the mouse less where it was grabbed): on the grid
    /// (Shift flips grid snap), at the distance-spaced spot from the object before (a time's worth of slider travel times the spacing),
    /// onto that object when close, or (dragging) where a selected object meets the head or end of another one.
    fn snapped_position(&mut self, field: (f32, f32), in_tl: bool, i: &In) -> (i32, i32) {
        let mouse = (field.0.trunc(), field.1.trunc());
        let dist = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let first = self.selected().first().copied();
        let mut p = if first.is_some() {
            (mouse.0 - self.drag_offset.0, mouse.1 - self.drag_offset.1)
        } else {
            mouse
        };
        let grid_snap = self.toggles[GRID_SNAP] != i.shift;
        let dist_snap = self.toggles[DIST_SNAP] != i.alt;
        let mut apply_grid = grid_snap;
        let mut red = self.dist_red.0;
        self.snap_line = None;
        // (a slider's points after the first only snap to the grid, placed or dragged)
        let dragging = self.drag != DragKind::None;
        if (dragging || self.tool != Tool::Select && Self::in_field(field))
            && self.placing.is_none()
            && self.drag_point.is_none_or(|d| d.1 == 0)
            && !in_tl
        {
            let t = first.map_or(self.time as i32, |k| self.objs[k].h.time);
            let last = self.objs[..self.objs.partition_point(|o| o.h.time < t)]
                .len()
                .checked_sub(1)
                .filter(|&k| !matches!(self.objs[k].h.kind, Kind::Spinner { .. }));
            match last {
                Some(k) if dist_snap => {
                    let end = self.end_position(k);
                    let len = dist(p, end);
                    let travel = (self.velocity(t as f64)
                        * self.distance_spacing
                        * (t - self.end_time(k)) as f64) as f32;
                    let q = (
                        end.0 + (p.0 - end.0) / len * travel,
                        end.1 + (p.1 - end.1) / len * travel,
                    );
                    if Self::in_field(q) {
                        p = q;
                        // (the first selected object's stack offset taken out)
                        if let Some(f) = first {
                            p.0 -= self.scene.objs[f].x - self.objs[f].h.x as f32;
                            p.1 -= self.scene.objs[f].y - self.objs[f].h.y as f32
                        }
                        red = false;
                    } else if self.drag == DragKind::Field && !self.drag_select {
                        red = true
                    }
                    // Shift or Ctrl without grid snap: within 10 degrees of a multiple of 45, onto that angle
                    if !grid_snap && i.shift != i.ctrl && Self::in_field(field) {
                        let deg = ((q.0 - end.0) as f64)
                            .atan2((q.1 - end.1) as f64)
                            .to_degrees();
                        let near = (deg / 45.0).round_ties_even() * 45.0;
                        if (deg - near).abs() < 10.0 {
                            let (a, d) = ((90.0 - near).to_radians(), dist(p, end));
                            let v = (a.cos() as f32, a.sin() as f32);
                            p = (end.0 + v.0 * d, end.1 + v.1 * d);
                            self.snap_line =
                                Some((end, (end.0 + v.0 * d * 2.0, end.1 + v.1 * d * 2.0)));
                            apply_grid = false;
                        }
                    }
                    if dist(field, end) < self.radius() * 0.6 {
                        p = end;
                        apply_grid = false
                    }
                }
                Some(k) => {
                    let end = self.end_position(k);
                    match (first, self.stack_snap) {
                        (None, _) => self.stack_snap = None,
                        (Some(f), None) => {
                            if dist((self.objs[f].h.x as f32, self.objs[f].h.y as f32), end)
                                < self.radius() * 0.15
                            {
                                self.stack_snap = Some(mouse);
                                (p, apply_grid) = (end, false);
                            }
                        }
                        // held until the mouse gets 8 px away
                        (Some(_), Some(from)) => {
                            if dist(field, from) > 8.0 {
                                self.stack_snap = None
                            } else {
                                (p, apply_grid) = (end, false)
                            }
                        }
                    }
                }
                None => self.stack_snap = None,
            }
            if let Some(f) =
                first.filter(|_| dragging && !self.drag_select && self.stack_snap.is_none())
            {
                if let Some(q) = self.meet_neighbour(p, f, last.filter(|_| dist_snap)) {
                    (p, apply_grid) = (q, false)
                }
            }
        } else {
            red = false
        }
        if red != self.dist_red.0 {
            self.dist_red = (red, self.clock)
        }
        if apply_grid {
            let g = self.grid as f32;
            p = (
                (p.0 / g).round_ties_even() * g,
                (p.1 / g).round_ties_even() * g,
            )
        }
        self.snapped = p;
        let mut p = (p.0 as i32, p.1 as i32);
        // placing over an object: onto its head (or end) when close
        if matches!(self.tool, Tool::Circle | Tool::Slider)
            && self.placing.is_none()
            && self.drag == DragKind::None
        {
            let near = self.radius() * if dist_snap { 0.6 } else { 0.15 };
            if let Some(k) = self.hovered.and_then(|id| self.idx(id)) {
                let o = &self.objs[k].h;
                let end = self.scene.objs[k]
                    .slider
                    .as_ref()
                    .map(|s| *s.path.last().unwrap());
                let from = p;
                if (field.0 - o.x as f32).hypot(field.1 - o.y as f32) < near {
                    p = (o.x, o.y)
                } else if let Some(e) = end.filter(|e| (field.0 - e.0).hypot(field.1 - e.1) < near)
                {
                    p = (e.0 as i32, e.1 as i32)
                }
                if p != from {
                    self.snapped = (p.0 as f32, p.1 as f32)
                }
            }
        }
        p
    }

    fn hover_slider(&self) -> Option<usize> {
        let sel = self.selected();
        if sel.len() == 1 && matches!(self.objs[sel[0]].h.kind, Kind::Slider { .. }) {
            return Some(sel[0]);
        }
        if let Some(k) = self.placing.as_ref().and_then(|p| self.idx(p.id)) {
            return Some(k);
        }
        self.hovered
            .and_then(|id| self.idx(id))
            .filter(|&k| matches!(self.objs[k].h.kind, Kind::Slider { .. }))
    }

    /// While a slider is being placed: its passes grow to reach the current time.
    fn adjust_repeats_placing(&mut self, k: usize) {
        let (start, end) = (self.objs[k].h.time, self.end_time(k));
        let Kind::Slider { slides, .. } = &self.objs[k].h.kind else {
            return;
        };
        let seg = (end - start) / (*slides).max(1);
        let t = self.time as i32;
        if seg == 0 || t <= start || self.control_points(k).len() < 2 {
            return;
        }
        let (mut n, mut e) = (1, start + seg);
        while e < t {
            e += seg;
            n += 1
        }
        if let Kind::Slider { slides, .. } = &mut self.objs[k].h.kind {
            if *slides != n {
                *slides = n
            }
        }
    }

    fn timeline_object_at(&self, m: (f32, f32), w: usize, h: usize) -> Option<usize> {
        let t = self.x_to_time(m.0, w, h);
        let r = Self::ratio(h);
        let (left, right) = (
            self.timeline_left(),
            self.timeline_left() + self.timeline_range(),
        );
        let (mut last_t, mut stack) = (-60000, 0);
        let mut best: Option<(usize, f32)> = None;
        for k in 0..self.objs.len() {
            let (s, e) = (self.objs[k].h.time, self.end_time(k));
            stack = if s == last_t { stack + 1 } else { 0 };
            last_t = s;
            let inside = t > s && t < e;
            let passes = self.scene.objs[k]
                .slider
                .as_ref()
                .map_or(1, |s| s.slides as i32);
            for x in (0..=passes)
                .map(|n| s + ((e - s) as f64 / passes as f64 * n as f64) as i32)
                .filter(|x| (left..=right).contains(x))
            {
                let d = (self.timeline_x(x as f64, w, h) * r - m.0)
                    .hypot((45 - 2 * stack) as f32 * r - m.1);
                if inside
                    || d < self.circle_w * 0.4 * r / 5.0
                        && best.is_none_or(|b| d < b.1 || self.objs[k].sel)
                {
                    best = Some((k, d));
                    if self.objs[k].sel {
                        return Some(k);
                    }
                }
            }
        }
        best.map(|b| b.0)
    }

    fn click_ui(&mut self, m: (f32, f32), vw: f32, out: &mut Out, now: f64, i: &In) -> Option<()> {
        let hit = |s: &Option<Sp>, x: f32, y: f32, centre: bool| {
            s.as_ref().is_some_and(|s| {
                let (w, h) = size(s);
                if centre {
                    (m.0 - x).abs() <= w / 2.0 && (m.1 - y).abs() <= h / 2.0
                } else {
                    m.0 >= x && m.0 <= x + w && m.1 >= y && m.1 <= y + h
                }
            })
        };
        // timeline zoom
        if hit(&self.tex.plus, 10.0, 37.0, true) {
            self.zoom = (self.zoom + 0.1).clamp(0.1, 8.0);
            return Some(());
        }
        if hit(&self.tex.minus, 10.0, 53.0, true) {
            self.zoom = (self.zoom - 0.1).clamp(0.1, 8.0);
            return Some(());
        }
        // playback rate (top-right anchored), play / pause / stop / test
        for (k, (x, rate)) in [(85.0, 25.0), (62.0, 50.0), (41.0, 75.0), (18.0, 100.0)]
            .into_iter()
            .enumerate()
        {
            if hit(&self.tex.rate[k], vw - x, 470.0, true) {
                self.set_rate(rate, now);
                out.rate = Some(rate);
                return Some(());
            }
        }
        let bx = [175.0, 205.0, 225.0, 245.0];
        for k in 0..4 {
            if hit(&self.tex.buttons[k], vw - bx[k], 470.0, true) {
                match k {
                    0 => self.start_test(out),
                    1 => {
                        self.playing = false;
                        out.play = Some(false);
                        out.seek = Some(0.0)
                    }
                    2 => self.toggle_pause(out),
                    _ => {
                        if self.playing {
                            self.toggle_pause(out)
                        } else {
                            out.seek = Some(0.0);
                            self.playing = true;
                            out.play = Some(true)
                        }
                    }
                }
                return Some(());
            }
        }
        // the time (any mode) and the coordinates (compose) are typed in a window
        let mut on_text = |x: f32, y: f32, t: &str, size: f32| {
            m.0 >= x && m.0 < x + self.texts.width(t, size, 0, 480.0) && m.1 >= y && m.1 < y + size
        };
        if on_text(10.0, 463.0, &forms::form_time(self.time as i32), 14.0) {
            self.open_goto(self.form_mouse);
            return Some(());
        }
        if self.mode == Mode::Compose && on_text(vw.ceil() - 50.0, 36.0, &self.coord_text, 10.0) {
            self.open_coords(out);
            return Some(());
        }
        // bookmarks: add, delete, previous, next, reset
        if self.bm_menu.0 && now - self.bm_menu.1 >= 200.0 {
            let t = self.time as i32;
            let b = [
                &self.tex.plus,
                &self.tex.minus,
                &self.tex.bm_left,
                &self.tex.bm_right,
                &self.tex.bm_reset,
            ];
            let k = [150.0, 170.0, 190.0, 210.0, 242.0]
                .iter()
                .zip(b)
                .position(|(&x, s)| hit(s, x, 450.0, true));
            match k {
                Some(0) => self.bookmark_add(),
                Some(1) => self.bookmark_delete(),
                Some(2) => {
                    if let Some(&b) = self.settings.bookmarks.iter().rev().find(|&&b| b < t - 500) {
                        out.seek = Some(b as f64)
                    }
                }
                Some(3) => {
                    if let Some(&b) = self.settings.bookmarks.iter().find(|&&b| b > t + 50) {
                        out.seek = Some(b as f64)
                    }
                }
                Some(_) => self.ask(
                    "osu!",
                    "Remove all bookmarks?",
                    forms::OK_CANCEL,
                    forms::BOOKMARKS,
                ),
                None => {}
            }
            if k.is_some() {
                return Some(());
            }
        }
        if self.mode == Mode::Timing {
            return self.timing_click(m, vw, i, out).then_some(());
        }
        if self.mode != Mode::Compose {
            return None;
        }
        // the beat snap divisor's bar: a click sets it, a drag follows
        // shortcut: the bar is plain quads with a guessed 10-unit-high hit box, not stable's slider bar sprites; holding Alt doesn't turn it into the distance spacing bar yet
        if m.0 >= vw.ceil() - 190.0 && m.0 <= vw.ceil() - 50.0 && (m.1 - 30.0).abs() <= 5.0 {
            self.drag = DragKind::Divisor;
            self.divisor_from_bar(m.0, vw);
            return Some(());
        }
        // "Insert Break Time"
        if m.0 >= vw.ceil() - 190.0 && m.0 <= vw.ceil() - 60.0 && m.1 >= 40.0 && m.1 <= 62.5 {
            self.insert_break(out);
            return Some(());
        }
        // tools (left), toggles (right)
        if self.placing.is_none() && self.drag_point.is_none() {
            for k in 0..4 {
                if hit(&self.tex.tools[k], 0.0, 140.0 + 60.0 * k as f32, false) {
                    self.change_tool([Tool::Select, Tool::Circle, Tool::Slider, Tool::Spinner][k]);
                    return Some(());
                }
            }
            let ty = [80.0, 140.0, 180.0, 220.0, 260.0, 320.0, 380.0];
            // (top-right anchored: the position is mirrored, the TopLeft origin is not, so they run to the right edge)
            for k in 0..7 {
                if hit(&self.tex.toggles[k], vw - 50.0, ty[k], false) {
                    self.toggle(k, now, i);
                    return Some(());
                }
            }
        }
        None
    }

    /// The divisor from a spot on its bar (1 at the left end, 16 at the right).
    fn divisor_from_bar(&mut self, x: f32, vw: f32) {
        self.set_divisor(
            (1.0 + ((x - (vw.ceil() - 190.0)) / 140.0).clamp(0.0, 1.0) * 15.0).round() as i32,
        );
    }

    fn set_rate(&mut self, rate: f64, now: f64) {
        if !(25.0..=100.0).contains(&rate) {
            return;
        }
        self.rate_from = (self.rate_arrow_x(now), rate, now);
        self.rate = rate;
    }

    fn rate_arrow_x(&self, now: f64) -> f64 {
        let target = |r: f64| 640.0 - ((r - 25.0) / 75.0 * 66.0 + 567.0);
        let (from, to, t0) = self.rate_from;
        let len = if (from - target(to)).abs() > 8.8 {
            300.0
        } else {
            80.0
        };
        if t0 == f64::MIN {
            return target(to);
        }
        let k = ((now - t0) / len).clamp(0.0, 1.0);
        let k = 1.0 - (1.0 - k).powi(2);
        from + (target(to) - from) * k
    }

    fn toggle_pause(&mut self, out: &mut Out) {
        self.playing = !self.playing;
        out.play = Some(self.playing)
    }

    pub fn set_divisor(&mut self, d: i32) {
        let d = match d {
            d if d > 16 => 1,
            10 | 11 => 12,
            13..=15 => 16,
            d => d.max(1),
        };
        self.divisor = d;
    }

    /// A toggle button (or its key): hit sounds and new combo also apply to the selection.
    fn toggle(&mut self, k: usize, now: f64, _i: &In) {
        let _ = now;
        self.toggles[k] = !self.toggles[k];
        if k > CLAP || self.selected().is_empty() {
            return;
        }
        self.checkpoint();
        let v = self.toggles[k];
        let alone = self.selected().len() == 1;
        for o in self.objs.iter_mut().filter(|o| o.sel) {
            if k == NEW_COMBO {
                o.h.new_combo = v;
                if !v {
                    o.h.combo_skip = 0
                }
                continue;
            }
            let bit = 1 << k;
            // (switching a sound off flips it, as in stable: a node that doesn't have the slider's sound gets it)
            let set = |s: &mut i32| if v { *s |= bit } else { *s ^= bit };
            let nodes = alone && !o.nodes.is_empty();
            if nodes || o.body {
                node_samples(&mut o.h)
            }
            if let Kind::Slider { edge_hitsounds, .. } = &mut o.h.kind {
                if nodes {
                    for &n in &o.nodes {
                        if let Some(e) = edge_hitsounds.get_mut(n) {
                            set(e)
                        }
                    }
                    continue;
                }
                if !o.body {
                    edge_hitsounds.iter_mut().for_each(set)
                }
            }
            o.h.hitsound = if v {
                o.h.hitsound | bit
            } else {
                o.h.hitsound & !bit
            };
        }
        self.rebuild();
    }

    /// The mouse at window x `x` on the timeline is on the end of slider / spinner `k`, which drags its repeats / length.
    fn on_resize_end(&self, k: usize, x: f32, w: usize, h: usize) -> bool {
        self.selected().len() <= 1
            && matches!(
                self.objs[k].h.kind,
                Kind::Slider { .. } | Kind::Spinner { .. }
            )
            && (x - self.time_to_x(self.end_time(k) as f64, w, h)).abs() < 6.0
    }

    /// A click on the slider that is already selected selects the circles of it under the mouse, else its body alone. `tl_x`: the mouse
    /// on the timeline, where the first circle near it counts (those after it are tested in the field all the same, as in stable).
    fn click_nodes(&mut self, k: usize, field: (f32, f32), tl_x: Option<f32>, w: usize, h: usize) {
        let Some(sl) = &self.scene.objs[k].slider else {
            return;
        };
        let (o, start, span, radius) = (
            &self.scene.objs[k],
            self.objs[k].h.time,
            (self.end_time(k) - self.objs[k].h.time) as f64 / sl.slides as f64,
            self.radius(),
        );
        let end = *sl.path.last().unwrap();
        let end = (end.0 + o.x - sl.path[0].0, end.1 + o.y - sl.path[0].1);
        let mut nodes = vec![];
        for n in 0..=sl.slides as usize {
            let at = if n % 2 == 0 { (o.x, o.y) } else { end };
            let hit = match tl_x.filter(|_| nodes.is_empty()) {
                Some(x) => {
                    (self.time_to_x((start + (span * n as f64) as i32) as f64, w, h) - x).abs()
                        < radius * 0.5
                }
                None => (field.0 - at.0).powi(2) + (field.1 - at.1).powi(2) < radius * radius,
            };
            if hit {
                nodes.push(n)
            }
        }
        (self.objs[k].body, self.objs[k].nodes) = (nodes.is_empty(), nodes);
    }

    fn left_click(
        &mut self,
        field: (f32, f32),
        snapped: (i32, i32),
        in_tl: bool,
        m: (f32, f32),
        i: &In,
        w: usize,
        h: usize,
    ) {
        if in_tl && self.placing.is_none() && self.tool != Tool::Select {
            self.change_tool(Tool::Select)
        }
        if self.mode != Mode::Compose {
            return;
        }
        let now_t = self.snapped_now();
        match self.tool {
            Tool::Circle
                if Self::in_field(field)
                    && Self::in_field((snapped.0 as f32, snapped.1 as f32)) =>
            {
                self.checkpoint();
                let nc = self.toggles[NEW_COMBO] || self.last_was_spinner();
                let h = HitObject {
                    x: snapped.0,
                    y: snapped.1,
                    time: now_t,
                    new_combo: nc,
                    file_new_combo: nc,
                    combo_skip: 0,
                    hitsound: self.sound(),
                    sample: self.sample(),
                    kind: Kind::Circle,
                };
                self.place(h);
            }
            Tool::Slider => {
                self.ignore_drag = true;
                if let Some(mut p) = self.placing.take() {
                    let k = self.idx(p.id);
                    if let Some(k) = k {
                        self.place_point(k, &mut p, false)
                    }
                    self.placing = Some(p);
                    if k.is_some() {
                        self.rebuild()
                    }
                } else if Self::in_field(field)
                    && Self::in_field((snapped.0 as f32, snapped.1 as f32))
                {
                    self.checkpoint();
                    let nc = self.toggles[NEW_COMBO] || self.last_was_spinner();
                    let h = HitObject {
                        x: snapped.0,
                        y: snapped.1,
                        time: now_t,
                        new_combo: nc,
                        file_new_combo: nc,
                        combo_skip: 0,
                        hitsound: self.sound(),
                        sample: self.sample(),
                        kind: Kind::Slider {
                            curve_type: 'P',
                            points: vec![],
                            slides: 1,
                            length: 0.0,
                            edge_hitsounds: vec![],
                            edge_sets: vec![],
                        },
                    };
                    let id = self.place(h);
                    self.placing = Some(Placing {
                        id,
                        point: None,
                        valid: false,
                        success: false,
                        success_len: 0,
                        allow_new: true,
                    });
                }
            }
            Tool::Spinner if self.spinner_placing.is_none() && !in_tl => {
                self.checkpoint();
                let end = (now_t as f64 + self.beat_length()) as i32;
                let h = HitObject {
                    x: 256,
                    y: 192,
                    time: now_t,
                    new_combo: true,
                    file_new_combo: true,
                    combo_skip: 0,
                    hitsound: self.sound(),
                    sample: self.sample(),
                    kind: Kind::Spinner { end_time: end },
                };
                let id = self.place(h);
                self.spinner_placing = Some(id);
                // the object after a spinner starts a combo
                if let Some(k) = self.idx(id) {
                    if let Some(n) = self.objs.get_mut(k + 1) {
                        n.h.new_combo = true
                    }
                }
                self.rebuild();
            }
            Tool::Select => {
                let hov = self.hovered.and_then(|id| self.idx(id));
                if i.ctrl {
                    // Ctrl+click on a selected slider: a new control point on the nearest piece of it
                    if let Some(si) = self.hover_slider().filter(|&si| {
                        self.selected() == [si] && hov.is_none_or(|k| k == si) && !in_tl
                    }) {
                        if self.hover_point.is_none() {
                            let cp = self.control_points(si);
                            let mut best = (0.0f32, 0usize);
                            for j in 1..cp.len() {
                                let (a, b) = (
                                    (cp[j - 1].0 as f32, cp[j - 1].1 as f32),
                                    (cp[j].0 as f32, cp[j].1 as f32),
                                );
                                if a == b {
                                    continue;
                                }
                                let l2 = (b.0 - a.0).powi(2) + (b.1 - a.1).powi(2);
                                let t = (((field.0 - a.0) * (b.0 - a.0)
                                    + (field.1 - a.1) * (b.1 - a.1))
                                    / l2)
                                    .clamp(0.0, 1.0);
                                let d = (a.0 + t * (b.0 - a.0) - field.0).powi(2)
                                    + (a.1 + t * (b.1 - a.1) - field.1).powi(2);
                                if best.0 == 0.0 || d <= best.0 {
                                    best = (d, j)
                                }
                            }
                            self.checkpoint();
                            let mut cp = cp;
                            cp.insert(best.1, (field.0 as i32, field.1 as i32));
                            self.set_control_points(si, &cp);
                            self.objs[si].ct = 'P';
                            if let Kind::Slider { length, .. } = &mut self.objs[si].h.kind {
                                *length = 0.0
                            }
                            self.update_slider(si, None);
                            self.rebuild();
                            return;
                        }
                    }
                    if let Some(k) = hov {
                        if self.objs[k].sel && self.selected().len() > 1 {
                            self.objs[k].set_sel(false);
                            self.ignore_drag = true
                        } else {
                            self.select(k)
                        }
                        return;
                    }
                }
                // on a control point of a slider that isn't the selected one: it gets selected
                if self.hover_point.is_some() {
                    let sel = self.selected();
                    let single =
                        sel.len() == 1 && matches!(self.objs[sel[0]].h.kind, Kind::Slider { .. });
                    if !single {
                        if let Some(si) = self.hover_slider() {
                            self.select(si)
                        }
                    }
                    return;
                }
                match hov {
                    None => self.select_none(),
                    Some(k) if !self.objs[k].sel => {
                        self.select_none();
                        self.select(k)
                    }
                    Some(k)
                        if self.selected().len() == 1
                            && !(in_tl && self.on_resize_end(k, m.0, w, h)) =>
                    {
                        self.click_nodes(k, field, in_tl.then_some(m.0), w, h);
                        self.sync_toggles()
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Add a new object (the next ones keep their place in the sorted list).
    fn place(&mut self, h: HitObject) -> u64 {
        let id = self.new_obj(h);
        if self.toggles[NEW_COMBO] && self.tool != Tool::Spinner {
            self.toggles[NEW_COMBO] = false
        }
        self.rebuild();
        id
    }

    /// `tl`: the time under the mouse on the timeline.
    fn right_click(&mut self, tl: Option<i32>) {
        if self.mode != Mode::Compose {
            return;
        }
        if let Some(n) = tl.and_then(|t| self.break_at(t)) {
            return self.delete_break(n);
        }
        if let Some(p) = self.placing.as_ref() {
            let k = self.idx(p.id);
            let place_last = p.valid || k.is_none_or(|k| self.control_points(k).len() <= 1);
            self.slider_placement_end(place_last);
            return;
        }
        if self.spinner_placing.is_some() {
            self.spinner_placement_end(None);
            return;
        }
        if let (Some(pi), Some(si)) = (self.hover_point, self.hover_slider()) {
            let mut cp = self.control_points(si);
            if cp.len() > 2 {
                self.checkpoint();
                cp.remove(pi);
                self.set_control_points(si, &cp);
                if let Kind::Slider { length, .. } = &mut self.objs[si].h.kind {
                    *length = 0.0
                }
                self.update_slider(si, None);
                self.rebuild();
            }
            return;
        }
        match self.hovered.and_then(|id| self.idx(id)) {
            Some(k) if self.objs[k].sel => self.delete_selection(),
            Some(k) if !self.playing || self.tool == Tool::Select => {
                self.checkpoint();
                self.objs.remove(k);
                self.hovered = None;
                self.rebuild()
            }
            Some(_) => self.toggles[NEW_COMBO] = !self.toggles[NEW_COMBO],
            None => {
                if matches!(self.tool, Tool::Circle | Tool::Slider) {
                    self.toggles[NEW_COMBO] = !self.toggles[NEW_COMBO]
                }
            }
        }
    }

    pub fn delete_selection(&mut self) {
        if self.selected().is_empty() {
            return;
        }
        self.checkpoint();
        self.objs.retain(|o| !o.sel);
        self.hovered = None;
        self.rebuild();
    }

    fn drag_start(&mut self, field: (f32, f32), in_tl: bool, m: (f32, f32), w: usize, h: usize) {
        let _ = m;
        let hov = self.hovered.and_then(|id| self.idx(id));
        self.drag_moved = false;
        self.drag_snapshot = Some(self.snapshot());
        self.drag_break = None;
        if in_tl && self.drag_point.is_none() {
            self.drag = DragKind::Timeline;
            let t = self.x_to_time(self.drag_from.0, w, h);
            if let Some(k) = hov {
                let resize = self.on_resize_end(k, self.drag_from.0, w, h);
                self.resize = resize.then_some(self.objs[k].id);
                self.drag_time = t - self.objs[k].h.time;
                self.drag_select = false;
            } else if let Some(d) = self
                .break_end_at(t, m.0, w, h)
                .filter(|_| self.mode == Mode::Compose)
            {
                self.drag_break = Some(d)
            } else {
                self.timeline_drag = (t, t);
                self.drag_select = true;
                self.select_none()
            }
            return;
        }
        if self.mode != Mode::Compose {
            return;
        }
        self.drag = DragKind::Field;
        self.drag_to = self.drag_from;
        if let (Some(pi), Some(si)) = (self.hover_point, self.hover_slider()) {
            self.drag_point = Some((self.objs[si].id, pi));
            self.drag_select = false;
            return;
        }
        self.drag_select = self.placing.is_none()
            && hov.is_none_or(|k| matches!(self.objs[k].h.kind, Kind::Spinner { .. }));
        if self.toggles[NOTE_LOCK] {
            return;
        }
        if let Some(k) = hov.filter(|&k| self.objs[k].sel) {
            let first = self.selected()[0];
            self.drag_offset = (
                (field.0 - self.scene.objs[first].x).trunc(),
                (field.1 - self.scene.objs[first].y).trunc(),
            );
            let _ = k;
        }
    }

    fn drag_update(
        &mut self,
        field: (f32, f32),
        snapped: (i32, i32),
        m: (f32, f32),
        i: &In,
        w: usize,
        h: usize,
        out: &mut Out,
    ) {
        match self.drag {
            DragKind::Divisor => {
                let r = Self::ratio(h);
                self.divisor_from_bar(m.0 / r, w as f32 / r)
            }
            DragKind::Seekbar => {
                let (sx, _, sw, _) = Self::seekbar_rect(h, w);
                out.seek =
                    Some((((m.0 - sx) / sw) as f64 * self.audio_len).clamp(0.0, self.audio_len))
            }
            DragKind::Field if self.drag_select => {
                self.drag_to = m;
                let (o, r) = (Self::field_origin(w, h), Self::ratio(h));
                let (x0, x1, y0, y1) = (
                    self.drag_from.0.min(m.0),
                    self.drag_from.0.max(m.0),
                    self.drag_from.1.min(m.1),
                    self.drag_from.1.max(m.1),
                );
                for k in 0..self.objs.len() {
                    if !self.visible(k) {
                        continue;
                    }
                    let p = (
                        o.0 + (self.scene.objs[k].x as i32) as f32 * r,
                        o.1 + (self.scene.objs[k].y as i32) as f32 * r,
                    );
                    self.objs[k].set_sel(p.0 >= x0 && p.0 < x1 && p.1 >= y0 && p.1 < y1);
                }
                self.sync_toggles();
            }
            DragKind::Field => {
                if let Some((id, pi)) = self.drag_point {
                    let Some(si) = self.idx(id) else { return };
                    let mut cp = self.control_points(si);
                    if pi >= cp.len() || cp[pi] == snapped {
                        return;
                    }
                    let old = cp.clone();
                    if pi + 1 < cp.len() && cp[pi + 1] == cp[pi] {
                        cp[pi + 1] = snapped
                    }
                    cp[pi] = snapped;
                    self.set_control_points(si, &cp);
                    if let Kind::Slider { length, .. } = &mut self.objs[si].h.kind {
                        *length = 0.0
                    }
                    self.update_slider(si, None);
                    // a point that leaves no length is not taken
                    if matches!(self.objs[si].h.kind, Kind::Slider { length, .. } if length == 0.0)
                    {
                        self.set_control_points(si, &old);
                        self.update_slider(si, None)
                    }
                    self.drag_moved = true;
                    self.rebuild();
                    return;
                }
                if self.toggles[NOTE_LOCK]
                    || !self
                        .hovered
                        .and_then(|id| self.idx(id))
                        .is_some_and(|k| self.objs[k].sel)
                {
                    return;
                }
                let sel: Vec<usize> = self
                    .selected()
                    .into_iter()
                    .filter(|&k| !matches!(self.objs[k].h.kind, Kind::Spinner { .. }))
                    .collect();
                let Some(&first) = sel.first() else { return };
                let _ = field;
                let target = (snapped.0 as f32, snapped.1 as f32);
                let (dx, dy) = (
                    target.0.clamp(0.0, 512.0) - self.objs[first].h.x as f32,
                    target.1.clamp(0.0, 384.0) - self.objs[first].h.y as f32,
                );
                let (dx, dy) = (dx as i32, dy as i32);
                if dx == 0 && dy == 0 {
                    return;
                }
                // every object (and slider end) stays in the field
                let ok = sel.iter().all(|&k| {
                    let o = &self.objs[k].h;
                    let end = self.scene.objs[k]
                        .slider
                        .as_ref()
                        .map_or((o.x as f32, o.y as f32), |s| *s.path.last().unwrap());
                    Self::in_field(((o.x + dx) as f32, (o.y + dy) as f32))
                        && Self::in_field((end.0 + dx as f32, end.1 + dy as f32))
                });
                if !ok {
                    return;
                }
                for &k in &sel {
                    let cp: Vec<(i32, i32)> = if matches!(self.objs[k].h.kind, Kind::Slider { .. })
                    {
                        self.control_points(k)
                    } else {
                        vec![(self.objs[k].h.x, self.objs[k].h.y)]
                    };
                    let moved: Vec<(i32, i32)> = cp.iter().map(|p| (p.0 + dx, p.1 + dy)).collect();
                    if matches!(self.objs[k].h.kind, Kind::Slider { .. }) {
                        self.set_control_points(k, &moved)
                    } else {
                        (self.objs[k].h.x, self.objs[k].h.y) = moved[0]
                    }
                }
                self.drag_moved = true;
                self.rebuild();
            }
            DragKind::Timeline => {
                let t = self.x_to_time(m.0, w, h);
                self.timeline_drag.1 = t;
                // past the timeline's ends it scrolls (not while playing)
                if !self.playing {
                    let (l, rr) = (
                        self.timeline_left(),
                        self.timeline_left() + self.timeline_range(),
                    );
                    let d = if t > rr {
                        (t - rr) / 2
                    } else if t < l {
                        (t - l) / 2
                    } else {
                        0
                    };
                    if d != 0 {
                        out.seek = Some(self.time + d as f64)
                    }
                }
                if self.drag_break.is_some() {
                    self.select_none();
                    let t = self.snap(t as f64);
                    self.drag_moved |= self.drag_break_to(t);
                } else if let Some(id) = self.resize {
                    let Some(k) = self.idx(id) else { return };
                    let start = self.objs[k].h.time;
                    match &self.objs[k].h.kind {
                        Kind::Slider { slides, .. } => {
                            // stable's AdjustRepeats: a pass's length past the start plus half a pass before another one counts
                            let seg = (self.end_time(k) - start) / (*slides).max(1);
                            if seg != 0 && t > start {
                                let (mut n, mut e) = (1, start + (seg as f64 * 1.5) as i32);
                                while e < t {
                                    e += seg;
                                    n += 1
                                }
                                if let Kind::Slider { slides, .. } = &mut self.objs[k].h.kind {
                                    if *slides != n {
                                        *slides = n;
                                        self.objs[k].nodes.retain(|&n| n == 0);
                                        update_node_samples(&mut self.objs[k].h);
                                        self.drag_moved = true;
                                        self.rebuild();
                                    }
                                }
                            }
                        }
                        Kind::Spinner { .. } => {
                            let e = self.snap(t as f64);
                            if e > start {
                                if let Kind::Spinner { end_time } = &mut self.objs[k].h.kind {
                                    if *end_time != e {
                                        *end_time = e;
                                        self.drag_moved = true;
                                        self.rebuild()
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                } else if self.drag_select {
                    let t1 = t.clamp(
                        self.timeline_left(),
                        self.timeline_left() + self.timeline_range(),
                    );
                    let (a, b) = (self.timeline_drag.0.min(t1), self.timeline_drag.0.max(t1));
                    for k in 0..self.objs.len() {
                        let (s, e) = (self.objs[k].h.time, self.end_time(k));
                        self.objs[k].set_sel((a..=b).contains(&s) || (a..=b).contains(&e));
                    }
                    self.sync_toggles();
                } else if let Some(hk) = self
                    .hovered
                    .and_then(|id| self.idx(id))
                    .filter(|&k| self.objs[k].sel)
                {
                    let target = if i.shift {
                        t - self.drag_time
                    } else {
                        self.snap((t - self.drag_time) as f64)
                    };
                    let change = target - self.objs[hk].h.time;
                    let sel = self.selected();
                    if change != 0
                        && !self.toggles[NOTE_LOCK]
                        && sel.iter().all(|&k| {
                            (0..self.audio_len as i32).contains(&(self.objs[k].h.time + change))
                        })
                    {
                        for &k in &sel {
                            self.objs[k].h.time += change;
                            self.objs[k].nodes.retain(|&n| n == 0);
                            if let Kind::Spinner { end_time } | Kind::Hold { end_time } =
                                &mut self.objs[k].h.kind
                            {
                                *end_time += change
                            }
                        }
                        self.drag_moved = true;
                        // (a break left too short gives way at its end when the objects moved later, else at its start)
                        self.break_order = change > 0;
                        self.rebuild();
                    }
                }
            }
            DragKind::None => {}
        }
    }

    fn drag_end(&mut self) {
        let snap = self.drag_snapshot.take();
        if self.drag_moved {
            if let Some(s) = snap {
                self.undo.push(s);
                self.redo.clear();
                self.dirty = true
            }
        }
        let moved = self.drag_moved;
        self.drag = DragKind::None;
        (
            self.drag_point,
            self.resize,
            self.drag_select,
            self.drag_moved,
            self.drag_offset,
        ) = (None, None, false, false, (0.0, 0.0));
        // (a dragged break only goes when it ended up invalid; no other one is made for its gap)
        if self.drag_break.take().is_some() {
            if moved {
                self.drop_invalid_breaks()
            }
        } else if moved {
            self.update_breaks(false, false, true)
        }
    }

    fn seek_left(&mut self, rate: i32, out: &mut Out) {
        self.seek_by(-1, rate, out)
    }
    fn seek_right(&mut self, rate: i32, out: &mut Out) {
        self.seek_by(1, rate, out)
    }

    /// Wheel / arrow seeking: a beat-snap step (a whole beat, sped up, while playing); without timing, 1/divisor seconds.
    fn seek_by(&mut self, dir: i32, mut rate: i32, out: &mut Out) {
        let t = self.time as i32;
        let bl = self.beat_length();
        if !self.tps().is_empty() {
            if self.playing {
                rate *= 250 / (bl as i32).max(1) + 1
            }
            let div = if self.playing { 1 } else { self.divisor };
            let step = (bl / div as f64) as i32 * rate;
            out.seek = Some(self.snap_from((t + dir * step) as f64, t as f64) as f64);
        } else {
            let unit = 1000 / self.divisor;
            let n = t + dir * unit * rate;
            out.seek = Some(
                (n.div_euclid(unit) * unit
                    + if dir > 0 && n.rem_euclid(unit) != 0 {
                        unit
                    } else {
                        0
                    })
                .max(0) as f64,
            );
        }
    }

    fn binding(&self, i: &In, name: &str, k: &str) -> bool {
        i.binds.iter().any(|&(b, key)| b == name && key == k)
    }

    fn key(
        &mut self,
        k: &'static str,
        first: bool,
        i: &In,
        out: &mut Out,
        now: f64,
        w: usize,
        h: usize,
    ) {
        let _ = (w, h);
        // the mode first
        if self.mode == Mode::Compose && self.compose_key(k, first, i, out, now) {
            return;
        }
        if self.mode == Mode::Timing {
            match k {
                "T" if first && !i.ctrl => return self.tap(out),
                "R" if !i.ctrl => return self.timing_reset(out),
                _ => {}
            }
        }
        if i.ctrl {
            match k {
                "Down" => {
                    let r = (self.rate - if i.shift { 3.0 } else { 25.0 }).max(25.0);
                    self.set_rate(r, now);
                    out.rate = Some(r);
                    return;
                }
                "Up" => {
                    let r = (self.rate + if i.shift { 3.0 } else { 25.0 }).min(100.0);
                    self.set_rate(r, now);
                    out.rate = Some(r);
                    return;
                }
                _ => {}
            }
        } else {
            match k {
                "Left" => return self.seek_left(if i.shift { 4 } else { 1 }, out),
                "Right" => return self.seek_right(if i.shift { 4 } else { 1 }, out),
                "Down" => {
                    self.seek_timing_point(-1, out);
                    return;
                }
                "Up" => {
                    self.seek_timing_point(1, out);
                    return;
                }
                _ => {}
            }
        }
        if !first {
            return;
        }
        if i.ctrl {
            match k {
                "Left" => {
                    let t = self.time as i32;
                    if let Some(&b) = self.settings.bookmarks.iter().rev().find(|&&b| b < t - 500) {
                        out.seek = Some(b as f64)
                    }
                }
                "Right" => {
                    let t = self.time as i32;
                    if let Some(&b) = self.settings.bookmarks.iter().find(|&&b| b > t + 50) {
                        out.seek = Some(b as f64)
                    }
                }
                "B" if i.shift => self.bookmark_delete(),
                "B" => self.bookmark_add(),
                "S" if !i.shift => self.save(After::Shown, out),
                "S" => self.open_scale(),
                "D" if i.shift => self.open_polygon(),
                "F" if i.shift => self.open_stream(),
                "A" if i.shift => out.not_ported = Some("AiMod"),
                "U" if i.shift => out.not_ported = Some("Upload Beatmap"),
                "O" => self.open_difficulty(),
                "L" => self.ask_revert(i.shift, out),
                "Z" => self.undo(),
                "Y" => self.redo(),
                "C" => self.copy(out),
                "V" => self.paste(),
                "N" => self.ask_clear(),
                "P" => self.timing_add(!i.shift),
                "I" if !i.shift => self.timing_delete(),
                "D1" => self.grid = GRID[0],
                "D2" => self.grid = GRID[1],
                "D3" => self.grid = GRID[2],
                "D4" => self.grid = GRID[3],
                _ => {}
            }
            return;
        }
        let bound = |n: &str| self.binding(i, n, k);
        if bound("JumpToBegin") {
            let first_t = self.objs.first().map(|o| o.h.time);
            match first_t {
                Some(t) if t != self.time as i32 => out.seek = Some(t as f64),
                _ => {
                    self.playing = false;
                    out.play = Some(false);
                    out.seek = Some(0.0)
                }
            }
            return;
        }
        if bound("PlayFromBegin") {
            out.seek = Some(0.0);
            self.playing = true;
            out.play = Some(true);
            return;
        }
        if bound("JumpToEnd") {
            let last = (!self.objs.is_empty()).then(|| self.end_time(self.objs.len() - 1));
            out.seek = Some(match last {
                Some(e) if (self.time as i32) < e => e as f64,
                _ => (self.audio_len - 500.0).max(0.0),
            });
            return;
        }
        if bound("AudioPause") || k == "Space" {
            self.toggle_pause(out);
            return;
        }
        if bound("GridChange") && self.mode == Mode::Compose {
            self.grid = if self.grid * 2 > 32 { 4 } else { self.grid * 2 };
            out.notice = Some(format!("Grid Size: {}", grid_name(self.grid)));
            return;
        }
        if !i.alt {
            match k {
                "F1" => self.change_mode(Mode::Compose),
                "F2" => out.not_ported = Some("Design"),
                "F3" => self.change_mode(Mode::Timing),
                "F4" => self.open_song_setup(false, true),
                "F5" => self.start_test(out),
                "F6" => self.open_timing_setup(Focus::Bpm, true),
                "Escape" => self.escape(out),
                _ => {}
            }
        }
    }

    /// Esc: what `compose_escape` gives up, then the Difficulty window, then the editor.
    fn escape(&mut self, out: &mut Out) {
        if self.compose_escape() && !self.close_difficulty() {
            self.leave(out)
        }
    }

    /// Esc in compose: drop a slider / spinner being placed, else clear the selection, else back to the select tool; then the editor exits.
    fn compose_escape(&mut self) -> bool {
        if let Some(p) = self.placing.take() {
            self.remove_id(p.id);
            self.rebuild();
            return false;
        }
        if let Some(id) = self.spinner_placing.take() {
            self.remove_id(id);
            self.rebuild();
            return false;
        }
        if !self.selected().is_empty() {
            self.select_none();
            return false;
        }
        if self.tool != Tool::Select {
            self.change_tool(Tool::Select);
            return false;
        }
        true
    }

    fn compose_key(
        &mut self,
        k: &'static str,
        first: bool,
        i: &In,
        out: &mut Out,
        now: f64,
    ) -> bool {
        if first {
            if i.shift {
                if let Some(d) = k
                    .strip_prefix('D')
                    .and_then(|d| d.parse::<i32>().ok())
                    .filter(|d| (1..=9).contains(d))
                {
                    self.set_divisor(d);
                    return true;
                }
                // the sample set: Q auto, W normal, E soft, R drum
                match k {
                    "Q" | "W" | "E" => {
                        let v = match k {
                            "Q" => 0,
                            "W" => 1,
                            _ => 2,
                        };
                        if self.dd_set.selected != Some(v) {
                            self.key_sample_set(v, false)
                        }
                        return true;
                    }
                    "R" if i.ctrl => {
                        self.open_rotate();
                        return true;
                    }
                    "R" => {
                        self.key_sample_set(3, false);
                        return true;
                    }
                    _ => {}
                }
            } else if i.ctrl {
                match k {
                    // the addition's sample set
                    "Q" => {
                        self.key_sample_set(0, true);
                        return true;
                    }
                    "W" => {
                        self.key_sample_set(1, true);
                        return true;
                    }
                    "E" => {
                        self.key_sample_set(2, true);
                        return true;
                    }
                    "R" => {
                        self.key_sample_set(3, true);
                        return true;
                    }
                    "M" => {
                        self.set_divisor(self.divisor * 2 % 15);
                        return true;
                    }
                    "G" => {
                        self.reverse_selection();
                        return true;
                    }
                    "H" => {
                        self.flip(true);
                        return true;
                    }
                    "J" => {
                        self.flip(false);
                        return true;
                    }
                    "OemComma" => {
                        self.rotate(false);
                        return true;
                    }
                    "OemPeriod" => {
                        self.rotate(true);
                        return true;
                    }
                    "D" => {
                        self.clone_selection();
                        return true;
                    }
                    "V" => {
                        self.paste();
                        return true;
                    }
                    "X" => {
                        self.copy(out);
                        self.delete_selection();
                        return true;
                    }
                    "A" => {
                        self.change_tool(Tool::Select);
                        self.select_none();
                        for o in &mut self.objs {
                            o.sel = true
                        }
                        self.sync_toggles();
                        return true;
                    }
                    _ => {}
                }
            } else {
                let bound = |n: &str| self.binding(i, n, k);
                let toggle = [
                    ("NewComboToggle", NEW_COMBO),
                    ("WhistleToggle", WHISTLE),
                    ("FinishToggle", FINISH),
                    ("ClapToggle", CLAP),
                    ("GridSnapToggle", GRID_SNAP),
                    ("DistSnapToggle", DIST_SNAP),
                    ("NoteLockToggle", NOTE_LOCK),
                ];
                if let Some(&(_, t)) = toggle.iter().find(|(n, _)| bound(n)) {
                    self.toggle(t, now, i);
                    return true;
                }
                let tools = [
                    ("SelectTool", Tool::Select),
                    ("NormalTool", Tool::Circle),
                    ("SliderTool", Tool::Slider),
                    ("SpinnerTool", Tool::Spinner),
                ];
                if let Some(&(_, t)) = tools.iter().find(|(n, _)| bound(n)) {
                    self.change_tool(t);
                    return true;
                }
                if bound("NudgeLeft") {
                    self.nudge(-1);
                    return true;
                }
                if bound("NudgeRight") {
                    self.nudge(1);
                    return true;
                }
                if k == "Delete" {
                    self.delete_selection();
                    return true;
                }
            }
        }
        // Ctrl + arrows move the selection by a unit (half a grid step with grid snap)
        if i.ctrl && !self.selected().is_empty() && matches!(k, "Up" | "Down" | "Left" | "Right") {
            let step = if self.toggles[GRID_SNAP] != i.shift {
                self.grid / 2
            } else {
                1
            };
            let (dx, dy) = match k {
                "Up" => (0, -step),
                "Down" => (0, step),
                "Left" => (-step, 0),
                _ => (step, 0),
            };
            if first {
                self.checkpoint()
            }
            self.move_selection(dx, dy);
            let _ = out;
            return true;
        }
        false
    }

    fn move_selection(&mut self, dx: i32, dy: i32) {
        let sel: Vec<usize> = self
            .selected()
            .into_iter()
            .filter(|&k| !matches!(self.objs[k].h.kind, Kind::Spinner { .. }))
            .collect();
        let ok = sel.iter().all(|&k| {
            let o = &self.objs[k].h;
            Self::in_field(((o.x + dx) as f32, (o.y + dy) as f32))
        });
        if !ok {
            return;
        }
        for k in sel {
            let cp: Vec<(i32, i32)> = if matches!(self.objs[k].h.kind, Kind::Slider { .. }) {
                self.control_points(k)
            } else {
                vec![(self.objs[k].h.x, self.objs[k].h.y)]
            };
            let moved: Vec<(i32, i32)> = cp.iter().map(|p| (p.0 + dx, p.1 + dy)).collect();
            if matches!(self.objs[k].h.kind, Kind::Slider { .. }) {
                self.set_control_points(k, &moved)
            } else {
                (self.objs[k].h.x, self.objs[k].h.y) = moved[0]
            }
        }
        self.rebuild();
    }

    /// Move the selection a beat-snap step in time (Nudge).
    fn nudge(&mut self, dir: i32) {
        let sel = self.selected();
        let Some(&first) = sel.first() else { return };
        self.checkpoint();
        let step =
            beat_length_at(self.tps(), self.objs[first].h.time as f64, false) / self.divisor as f64;
        for k in sel {
            let t = self.objs[k].h.time;
            let nt = self.snap(t as f64) + (dir as f64 * step) as i32;
            self.shift_time(k, nt - t);
        }
        self.rebuild();
    }

    fn shift_time(&mut self, k: usize, d: i32) {
        self.objs[k].h.time += d;
        if let Kind::Spinner { end_time } | Kind::Hold { end_time } = &mut self.objs[k].h.kind {
            *end_time += d
        }
    }

    fn flip(&mut self, horizontal: bool) {
        if self.selected().is_empty() {
            return;
        }
        self.checkpoint();
        for k in self.selected() {
            let f = |p: (i32, i32)| {
                if horizontal {
                    (512 - p.0, p.1)
                } else {
                    (p.0, 384 - p.1)
                }
            };
            if matches!(self.objs[k].h.kind, Kind::Slider { .. }) {
                let cp: Vec<_> = self.control_points(k).into_iter().map(f).collect();
                self.set_control_points(k, &cp);
                self.update_slider(k, None)
            } else {
                let p = f((self.objs[k].h.x, self.objs[k].h.y));
                (self.objs[k].h.x, self.objs[k].h.y) = p
            }
        }
        self.rebuild();
    }

    /// Rotate the selection a quarter turn about the playfield centre.
    fn rotate(&mut self, clockwise: bool) {
        if self.selected().is_empty() {
            return;
        }
        self.checkpoint();
        for k in self.selected() {
            let f = |p: (i32, i32)| {
                let (x, y) = (p.0 - 256, p.1 - 192);
                if clockwise {
                    (256 - y, 192 + x)
                } else {
                    (256 + y, 192 - x)
                }
            };
            if matches!(self.objs[k].h.kind, Kind::Slider { .. }) {
                let cp: Vec<_> = self.control_points(k).into_iter().map(f).collect();
                self.set_control_points(k, &cp);
                self.update_slider(k, None)
            } else {
                let p = f((self.objs[k].h.x, self.objs[k].h.y));
                (self.objs[k].h.x, self.objs[k].h.y) = p
            }
        }
        self.rebuild();
    }

    /// Reverse the selection in time (the new combo flags stay in time order; sliders run backwards).
    fn reverse_selection(&mut self) {
        let sel = self.selected();
        if sel.is_empty() {
            return;
        }
        self.checkpoint();
        let start = sel.iter().map(|&k| self.objs[k].h.time).min().unwrap();
        let end = sel.iter().map(|&k| self.end_time(k)).max().unwrap();
        let nc: Vec<bool> = sel.iter().map(|&k| self.objs[k].h.new_combo).collect();
        for (n, &k) in sel.iter().enumerate() {
            self.objs[k].h.new_combo = nc[sel.len() - 1 - n];
            let e = self.end_time(k);
            let d = start + (end - e) - self.objs[k].h.time;
            if let Some(sl) = self.scene.objs[k].slider.clone() {
                self.reverse_slider(k, *sl.path.last().unwrap())
            }
            self.shift_time(k, d);
        }
        self.rebuild();
    }

    /// A slider run backwards (stable's Reverse): a perfect-circle arc gets three new points on its circle from its end back to its head;
    /// other curves get their points reversed, starting at where the slider really ends when its length cuts the curve short.
    fn reverse_slider(&mut self, k: usize, end: (f32, f32)) {
        let cp = self.control_points(k);
        let f: Vec<(f32, f32)> = cp.iter().map(|p| (p.0 as f32, p.1 as f32)).collect();
        let (ct, len) = match &self.objs[k].h.kind {
            Kind::Slider { length, .. } => (self.objs[k].ct, *length),
            _ => return,
        };
        let straight = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1) == 0.0
        };
        let new: Vec<(i32, i32)> = if ct == 'P' && f.len() == 3 && !straight(f[0], f[1], f[2]) {
            let (c, r, t0, t1) = osm_beatmap::curve::raw::circle_through(f[0], f[1], f[2]);
            let tau = std::f64::consts::TAU;
            let mut te = ((end.1 - c.1) as f64).atan2((end.0 - c.0) as f64);
            while te < t0 {
                te += tau
            }
            if t0 > t1 {
                te -= tau
            }
            let at = |t: f64| {
                (
                    (c.0 as f64 + t.cos() * r as f64) as f32 as i32,
                    (c.1 as f64 + t.sin() * r as f64) as f32 as i32,
                )
            };
            vec![at(te), at((te + t0) * 0.5), at(t0)]
        } else {
            let total =
                osm_beatmap::curve::EditorCurve::new(ct, &f, self.bm.format_version, false).total;
            let mut r: Vec<(i32, i32)> = cp.iter().rev().copied().collect();
            if total + 1.0 <= len || total - 1.0 >= len {
                r[0] = (end.0 as i32, end.1 as i32)
            }
            r
        };
        self.set_control_points(k, &new);
        self.update_slider(k, None);
    }

    /// Ctrl+C: the selection, and as text for a chat or a post: its time and combo numbers.
    fn copy(&mut self, out: &mut Out) {
        let sel = self.selected();
        self.copied = sel.iter().map(|&k| self.objs[k].clone()).collect();
        self.copied_points.clear();
        let t = forms::form_time(
            sel.first()
                .map_or(self.time as i32, |&k| self.objs[k].h.time),
        );
        let numbers: Vec<String> = sel
            .iter()
            .map(|&k| self.scene.objs[k].combo_no.to_string())
            .collect();
        out.clip = Some(if sel.is_empty() {
            format!("{t} - ")
        } else {
            format!("{t} ({}) - ", numbers.join(","))
        });
    }

    fn paste(&mut self) {
        if self.copied.is_empty() {
            return self.paste_points();
        }
        self.checkpoint();
        self.select_none();
        let mut c = self.copied.clone();
        c.sort_by_key(|o| o.h.time);
        let to = if self.tps().is_empty() {
            self.time as i32
        } else {
            self.snap(self.time)
        };
        let d = to - c[0].h.time;
        for mut o in c {
            o.h.time += d;
            if let Kind::Spinner { end_time } | Kind::Hold { end_time } = &mut o.h.kind {
                *end_time += d
            }
            o.sel = true;
            o.nodes.clear();
            o.id = self.next_id;
            self.next_id += 1;
            self.objs.push(o);
        }
        self.rebuild();
    }

    /// Ctrl+D: a copy of the selection one beat (snapped) after its end, selected.
    fn clone_selection(&mut self) {
        let sel = self.selected();
        if sel.is_empty() {
            return;
        }
        self.checkpoint();
        let start = sel.iter().map(|&k| self.objs[k].h.time).min().unwrap();
        let end = sel.iter().map(|&k| self.end_time(k)).max().unwrap();
        let to = self.snap(end as f64 + self.beat_length());
        let copies: Vec<Obj> = sel.iter().map(|&k| self.objs[k].clone()).collect();
        self.select_none();
        for mut o in copies {
            let d = to + (o.h.time - start) - o.h.time;
            o.h.time += d;
            if let Kind::Spinner { end_time } | Kind::Hold { end_time } = &mut o.h.kind {
                *end_time += d
            }
            o.nodes.clear();
            (o.sel, o.id) = (true, self.next_id);
            self.next_id += 1;
            self.objs.push(o);
        }
        self.rebuild();
    }

    fn bookmark_add(&mut self) {
        let t = self.snap(self.time);
        if self.settings.bookmarks.contains(&t) {
            return;
        }
        self.checkpoint();
        self.settings.bookmarks.push(t);
        self.settings.bookmarks.sort();
    }

    fn bookmark_delete(&mut self) {
        let t = self.time as i32;
        let near = self
            .settings
            .bookmarks
            .iter()
            .enumerate()
            .map(|(k, &b)| (k, (b - t).abs()))
            .filter(|&(_, d)| d < 2000)
            .min_by_key(|&(_, d)| d);
        if let Some((k, _)) = near {
            self.checkpoint();
            self.settings.bookmarks.remove(k);
        }
    }

    /// "Remove all bookmarks?" answered OK.
    fn reset_bookmarks(&mut self) {
        self.checkpoint();
        self.settings.bookmarks.clear()
    }

    fn seek_timing_point(&mut self, dir: i32, out: &mut Out) {
        let t = self.time as i32 as f64 + 5.0;
        let tps = self.tps();
        let idx = tps.iter().rposition(|p| p.time < t).unwrap_or(0);
        if dir > 0 {
            if idx + 1 < tps.len() {
                out.seek = Some(tps[idx + 1].time)
            }
        } else if !tps.is_empty() {
            if self.time - tps[idx].time > 1000.0 {
                out.seek = Some(tps[idx].time)
            } else if idx > 0 {
                out.seek = Some(tps[idx - 1].time)
            }
        }
    }

    /// The music moved (seek or playback): the editor's time.
    pub fn set_time(&mut self, t: f64) {
        self.time = t.clamp(0.0, self.audio_len)
    }

    // ---- drawing ----

    pub fn draw(
        &mut self,
        now: f64,
        (w, h): (usize, usize),
        sprites: &Sprites,
        mouse: (f32, f32),
    ) -> Canvas {
        self.drawn_at = now;
        let mut cv = Canvas::new(w, h, 0);
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        let t = self.time as i32;
        // the background, 30 % dimmed (the editor's dim level)
        if let Some(img) = &self.bg {
            let s = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: w as f32 / 2.0,
                cy: h as f32 / 2.0,
                w: img.w as f32 * s,
                h: img.h as f32 * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [0.7; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        if self.mode == Mode::Compose {
            self.draw_objects(&mut cv, sprites, t, w, h)
        }
        // the menu backgrounds and the top tabs
        if let Some(s) = &self.tex.menu_top {
            let (_, sh) = size(s);
            cv.cmds.push(Cmd::Sprite {
                img: s.img.clone(),
                cx: w as f32 / 2.0,
                cy: sh * r / 2.0,
                w: w as f32,
                h: sh * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            })
        }
        if let Some(s) = &self.tex.menu_bottom {
            let (_, sh) = size(s);
            cv.cmds.push(Cmd::Sprite {
                img: s.img.clone(),
                cx: w as f32 / 2.0,
                cy: h as f32 - sh * r / 2.0,
                w: w as f32,
                h: sh * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            })
        }
        if let Some(s) = &self.tex.topmenu {
            tl(&mut cv, s, 0.0, 0.0, r, 1.0, [255; 3], 1.0, false)
        }
        // the tab selection moves to its tab over 300 ms (ease out)
        let target = match self.mode {
            Mode::Compose => 0.0,
            Mode::Design => 100.0,
            Mode::Timing => 200.0,
        };
        let k = 1.0 - (1.0 - ((now - self.mode_changed) / 300.0).clamp(0.0, 1.0) as f32).powi(2);
        let sel_x = if self.mode_changed == f64::MIN {
            target
        } else {
            self.tab_from + (target - self.tab_from) * k
        };
        if k >= 1.0 {
            self.tab_from = target
        }
        if let Some(s) = &self.tex.topmenu_sel {
            tl(&mut cv, s, sel_x, 0.0, r, 1.0, [255; 3], 1.0, true)
        }
        self.draw_timeline(&mut cv, sprites, w, h);
        self.draw_seekbar(&mut cv, w, h);
        if self.mode == Mode::Compose {
            self.draw_compose(&mut cv, now, w, h, mouse)
        }
        if self.mode == Mode::Timing {
            self.draw_timing(&mut cv, w, h)
        }
        // the bottom bar: time, percentage, rate, buttons, kiai alert
        let time_text = forms::form_time(t);
        let pct = if t < 0 {
            "intro".to_string()
        } else if t as f64 > self.audio_len {
            "outro".into()
        } else {
            format!("{:.1}%", t as f64 / self.audio_len * 100.0)
        };
        if let Some(img) = self.texts.img(&time_text, 14.0, 0, true, h as f32) {
            put(&mut cv, &img, (10.0, 463.0), (0.0, 0.0), [255; 3], 1.0)
        }
        if let Some(img) = self.texts.img(&pct, 12.0, 0, true, h as f32) {
            put(&mut cv, &img, (70.0, 465.0), (0.0, 0.0), [255; 3], 1.0)
        }
        if let Some(s) = &self.tex.rate_bg {
            centre(&mut cv, s, vw - 77.0, 470.0, r, 1.0, [255; 3], 1.0, false)
        }
        for (k, x) in [85.0, 62.0, 41.0, 18.0].into_iter().enumerate() {
            let rate = 25.0 * (k + 1) as f64;
            let hov = self.tex.rate[k].as_ref().is_some_and(|s| {
                let (sw, sh) = size(s);
                ((mouse.0 / r) - (vw - x)).abs() <= sw / 2.0
                    && ((mouse.1 / r) - 470.0).abs() <= sh / 2.0
            });
            let a = if hov || self.rate == rate { 1.0 } else { 0.5 };
            if let Some(s) = &self.tex.rate[k] {
                centre(&mut cv, s, vw - x, 470.0, r, 1.0, [255; 3], a, false)
            }
        }
        if let Some(s) = &self.tex.rate_arrow {
            centre(
                &mut cv,
                s,
                vw - self.rate_arrow_x(now) as f32,
                473.0,
                r,
                1.0,
                [255; 3],
                1.0,
                false,
            )
        }
        for (k, x) in [175.0, 205.0, 225.0, 245.0].into_iter().enumerate() {
            if let Some(s) = &self.tex.buttons[k] {
                centre(&mut cv, s, vw - x, 470.0, r, 1.0, [255; 3], 1.0, false)
            }
        }
        if let Some(s) = &self.tex.plus {
            centre(&mut cv, s, 10.0, 37.0, r, 1.0, [255; 3], 1.0, false)
        }
        if let Some(s) = &self.tex.minus {
            centre(&mut cv, s, 10.0, 53.0, r, 1.0, [255; 3], 1.0, false)
        }
        // kiai: the alert slides in from the left over 160 ms (fade to 0.9), its additive copy beats with the music
        if let Some(s) = &self.tex.kiai {
            let k = ((now - self.kiai_on.1) / 160.0).clamp(0.0, 1.0) as f32;
            let (a, x) = if self.kiai_on.0 {
                (0.9 * k, -40.0 * (1.0 - k))
            } else if self.kiai_on.1 == f64::MIN {
                (0.0, 0.0)
            } else {
                (
                    0.9 * (1.0 - ((now - self.kiai_on.1) / 100.0).clamp(0.0, 1.0) as f32),
                    -40.0 * k,
                )
            };
            tl(&mut cv, s, x, 66.0, r, 1.0, [255; 3], a, false);
            if self.kiai_on.0 && k >= 1.0 {
                let beat = self.active_point().map_or(0.0, |p| {
                    if p.beat_length > 0.0 {
                        ((self.time - p.time) / p.beat_length).rem_euclid(1.0)
                    } else {
                        0.0
                    }
                }) as f32;
                tl(
                    &mut cv,
                    s,
                    x,
                    66.0,
                    r,
                    1.0,
                    [255; 3],
                    (0.4 - beat * 0.6).max(0.0),
                    true,
                );
            }
        }
        // the tip line (10 s, then fades over 500 ms)
        let ta = 1.0 - ((now - self.opened - 10000.0) / 500.0).clamp(0.0, 1.0) as f32;
        if ta > 0.0 && !self.tip.is_empty() {
            if let Some(img) = self.texts.img_aligned(
                &self.tip,
                10.0 * self.dpi * 768.0 / h as f32,
                0,
                true,
                h as f32,
                Some(vw - 140.0),
                true,
            ) {
                put(&mut cv, &img, (vw / 2.0, 70.0), (0.5, 0.0), [255; 3], ta)
            }
        }
        cv
    }

    fn line(cv: &mut Canvas, a: (f32, f32), b: (f32, f32), c: [u8; 4]) {
        // 1 px lines (stable's line batch): straight ones on whole pixels
        let rgb = [c[0] as f32, c[1] as f32, c[2] as f32];
        if a.0 == b.0 {
            let x = a.0.floor();
            return cv.rect(
                x,
                a.1.min(b.1),
                x + 1.0,
                a.1.max(b.1),
                rgb,
                c[3] as f32 / 255.0,
                false,
            );
        }
        if a.1 == b.1 {
            let y = a.1.floor();
            return cv.rect(
                a.0.min(b.0),
                y,
                a.0.max(b.0),
                y + 1.0,
                rgb,
                c[3] as f32 / 255.0,
                false,
            );
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy).max(0.001);
        let (nx, ny) = (-dy / l * 0.5, dx / l * 0.5);
        let p = [
            (a.0 + nx, a.1 + ny),
            (b.0 + nx, b.1 + ny),
            (b.0 - nx, b.1 - ny),
            (a.0 - nx, a.1 - ny),
        ];
        cv.cmds.push(Cmd::Tris {
            pts: vec![p[0], p[1], p[2], p[0], p[2], p[3]],
            rgb: [c[0] as f32, c[1] as f32, c[2] as f32],
            alpha: c[3] as f32 / 255.0,
            additive: false,
        });
    }

    fn quad(cv: &mut Canvas, a: (f32, f32), b: (f32, f32), c: [u8; 4]) {
        cv.rect(
            a.0.min(b.0),
            a.1.min(b.1),
            a.0.max(b.0),
            a.1.max(b.1),
            [c[0] as f32, c[1] as f32, c[2] as f32],
            c[3] as f32 / 255.0,
            false,
        )
    }

    /// An object's colour on the timeline: its combo colour, a spinner's grey.
    fn timeline_colour(&self, k: usize, sp: &Sprites) -> (u8, u8, u8) {
        let o = &self.scene.objs[k];
        if o.spinner {
            (128, 128, 128)
        } else {
            self.scene.col(o, sp)
        }
    }

    fn draw_timeline(&mut self, cv: &mut Canvas, sp: &Sprites, w: usize, h: usize) {
        let r = Self::ratio(h);
        let (x0, y0, tw, th) = self.timeline_rect(w, h);
        let (bottom, left, range) = (y0 + th, self.timeline_left(), self.timeline_range());
        let right = left + range;
        // spans of sliders / spinners on the timeline (under the circles): combo-coloured round-ended bars, fading at the ends
        let rad = 128.0 / 8.0 * r - 1.0;
        let cy = y0 + 3.0 * r + th / 2.0;
        let units = (w as f32 / r).ceil() - 220.0;
        let mid = 20.0 + (units / 2.0).trunc();
        let fade = |x: f32| ((x - 20.0).min(units - (x - 20.0)) / 40.0).clamp(0.0, 1.0);
        for k in (0..self.objs.len()).filter(|_| self.mode == Mode::Compose) {
            let (s, e) = (self.objs[k].h.time, self.end_time(k));
            if e == s
                || !(s >= left && s <= right || e >= left && e <= right || s < left && e > right)
            {
                continue;
            }
            let (ua, ub) = (
                self.timeline_x(s as f64, w, h),
                self.timeline_x(e as f64, w, h),
            );
            let (a, b) = ((ua * r).max(x0 + rad), (ub * r).min(x0 + tw - rad));
            if a > b {
                continue;
            }
            let c = self.timeline_colour(k, sp);
            // (fading within 40 units of the timeline's ends, from the side the object is on)
            let alpha = if self.objs[k].sel {
                255.0
            } else if ua > mid {
                170.0 * fade(ua)
            } else if ub < mid {
                170.0 * fade(ub)
            } else {
                170.0
            };
            round_line(cv, (a, cy), (b, cy), rad, [c.0, c.1, c.2, alpha as u8]);
        }
        if self.mode == Mode::Compose {
            self.draw_breaks(cv, w, h, false)
        }
        // the mode's timeline sprites (compose: the objects; timing: BPM / SV markers), under the lines
        // objects: hit circles at 0.4 scale on the timeline, faded towards its ends; ends and repeats of sliders; selection rings
        let (mut last_t, mut stack) = (-60000, 0);
        let mut layers: Vec<(i32, Vec<Cmd>)> = vec![];
        let shown = if self.mode == Mode::Compose {
            self.objs.len()
        } else {
            0
        };
        let unit = 0.4 * 128.0 * 0.625 / 128.0;
        for k in 0..shown {
            let (s, e) = (self.objs[k].h.time, self.end_time(k));
            stack = if s == last_t { stack + 1 } else { 0 };
            last_t = s;
            let y = (45 - 2 * stack) as f32;
            let c = self.timeline_colour(k, sp);
            // each sprite's place in the order: by its own time, the earlier on top; the ring over the number / arrow, over the overlay, over the circle
            let mut draw_at = |cv: &mut Canvas, tt: i32, node: usize, arrow: bool| {
                let x = self.timeline_x(tt as f64, w, h);
                let (a, x, y, u) = (fade(x), x * r, y * r, 128.0 * unit * r / 128.0);
                let (from, z) = (cv.cmds.len(), tt + 3 * stack);
                let mut put = |cv: &mut Canvas, z: i32| layers.push((z, cv.cmds.split_off(from)));
                blit(cv, &sp.circle, x, y, u, 1.0, c, a);
                put(cv, z);
                blit(cv, &sp.overlay, x, y, u, 1.0, (255, 255, 255), a);
                put(cv, z - 1);
                if arrow {
                    let bright = c.0 as u32 + c.1 as u32 + c.2 as u32 > 600 && sp.circle_builtin;
                    blit(
                        cv,
                        &sp.arrow,
                        x,
                        y,
                        u,
                        1.0,
                        if bright { (0, 0, 0) } else { (255, 255, 255) },
                        a,
                    )
                }
                if node == 0 {
                    crate::skinned::number(
                        cv,
                        sp,
                        x,
                        (45 - 3 * stack) as f32 * r,
                        u,
                        if self.scene.objs[k].spinner {
                            1
                        } else {
                            self.scene.objs[k].combo_no
                        },
                        a,
                        0.8,
                    )
                }
                put(cv, z - 2);
                // (a repeat only gets a ring when it is selected itself)
                if let Some(s) = self
                    .select_sp
                    .as_ref()
                    .filter(|_| self.objs[k].sel && !arrow || self.objs[k].nodes.contains(&node))
                {
                    blit(cv, s, x, y, u, 1.0, self.objs[k].ring(node), a);
                    put(cv, z - 3)
                }
            };
            if s >= left && s <= right {
                draw_at(cv, s, 0, false)
            }
            if e != s && e >= left && e <= right {
                draw_at(
                    cv,
                    e,
                    self.scene.objs[k]
                        .slider
                        .as_ref()
                        .map_or(1, |s| s.slides as usize),
                    false,
                )
            }
            if let Some(sl) = &self.scene.objs[k].slider {
                let span = (e - s) as f64 / sl.slides as f64;
                for rp in 1..sl.slides {
                    let rt = s + (span * rp as f64) as i32;
                    if rt >= left && rt <= right {
                        draw_at(cv, rt, rp as usize, true)
                    }
                }
            }
        }
        layers.sort_by_key(|l| std::cmp::Reverse(l.0));
        cv.cmds.extend(layers.into_iter().flat_map(|l| l.1));
        if self.mode == Mode::Compose {
            self.draw_breaks(cv, w, h, true)
        }
        if self.mode == Mode::Timing {
            self.draw_timing_markers(cv, w, h)
        }
        // timing lines and the preview point (not in timing), the centre line, beat ticks, bookmarks
        let pv = self.preview_time();
        if self.mode != Mode::Timing && pv >= 0 && pv >= left && pv <= right {
            let x = self.time_to_x(pv as f64, w, h);
            Self::line(cv, (x, y0), (x, bottom), [255, 247, 17, 150])
        }
        for p in self.tps().iter().filter(|_| self.mode != Mode::Timing) {
            if p.time >= left as f64 && p.time <= right as f64 {
                let x = self.time_to_x(p.time, w, h);
                Self::line(
                    cv,
                    (x, y0),
                    (x, bottom),
                    if p.uninherited {
                        [180, 20, 20, 150]
                    } else {
                        [156, 255, 0, 150]
                    },
                );
            }
        }
        Self::line(cv, (x0, bottom), (x0 + tw, bottom), [255; 4]);
        let mid = x0 + (tw / 2.0).trunc();
        Self::line(cv, (mid - 1.0, y0), (mid - 1.0, bottom), [255; 4]);
        Self::line(cv, (mid + 1.0, y0), (mid + 1.0, bottom), [255; 4]);
        let ap = self.active_point().cloned();
        let syncing = ap.as_ref().is_some_and(|p| p.beat_length > 0.0);
        let spacing = if syncing {
            ap.as_ref().unwrap().beat_length / self.divisor as f64
        } else {
            250.0
        };
        let (mut beat, mut t) = if let Some(p) = ap.as_ref().filter(|_| syncing) {
            let n = ((left as f64 - p.time) / p.beat_length).floor() as i32;
            (n, n as f64 * p.beat_length + p.time)
        } else {
            (0, left as f64 / spacing)
        };
        let sig = ap.as_ref().map_or(4, |p| p.meter.max(1));
        // (window px whatever its height; between the beats h / 8 * 7 in whole numbers: 7, and none in the timing mode)
        let (tick_h, sub_h) = if self.mode == Mode::Timing {
            (6.0f32, 0.0)
        } else {
            (12.0, 7.0)
        };
        let d = self.divisor;
        let mut n = 0;
        if spacing > 1e-5 {
            while t < right as f64 {
                let j = n % d;
                let c = if j == 0 {
                    [255, 255, 255, 220]
                } else if j * 2 % d == 0 {
                    [255, 0, 0, 225]
                } else if j * 3 % d == 0 {
                    [200, 0, 200, 225]
                } else if j * 4 % d == 0 {
                    [50, 128, 255, 225]
                } else if j * 5 % d == 0 {
                    [255, 255, 0, 225]
                } else if j * 6 % d == 0 {
                    [144, 64, 144, 225]
                } else if j * 7 % d == 0 || j * 8 % d == 0 || j * 9 % d == 0 {
                    [255, 255, 0, 225]
                } else {
                    [160, 160, 160, 225]
                };
                if t >= left as f64 {
                    let x = self.time_to_x(t, w, h);
                    let top = bottom
                        - if j != 0 {
                            sub_h
                        } else if beat % sig != 0 {
                            tick_h
                        } else {
                            tick_h * 2.0
                        };
                    Self::line(cv, (x, top), (x, bottom), c);
                }
                if j == 0 {
                    beat += 1
                }
                n += 1;
                t += spacing;
            }
        }
        for &b in &self.settings.bookmarks {
            if b >= left && b <= right {
                let x = self.time_to_x(b as f64, w, h);
                Self::line(cv, (x, y0), (x, bottom), [58, 110, 170, 240])
            }
        }
        // the drag box on the timeline
        if self.drag == DragKind::Timeline
            && self.drag_select
            && self.timeline_drag.0 != self.timeline_drag.1
        {
            let a = self
                .time_to_x(self.timeline_drag.0.min(self.timeline_drag.1) as f64, w, h)
                .max(x0);
            let b = self
                .time_to_x(self.timeline_drag.0.max(self.timeline_drag.1) as f64, w, h)
                .min(x0 + tw);
            Self::quad(cv, (a, y0), (b, bottom), [255, 255, 255, 50]);
        }
    }

    fn draw_seekbar(&mut self, cv: &mut Canvas, w: usize, h: usize) {
        let (x, y, sw, sh) = Self::seekbar_rect(h, w);
        let len = self.audio_len.max(1.0);
        let pos = |t: f64| x + sw * (t / len) as f32;
        let tps = self.tps().to_vec();
        for (k, p) in tps.iter().enumerate() {
            if p.effects & 1 != 0 {
                let e = tps.get(k + 1).map_or(len, |n| n.time);
                Self::quad(
                    cv,
                    (pos(p.time), y + sh * 0.36),
                    (pos(e), y + sh * 0.64),
                    [255, 146, 18, 140],
                )
            }
        }
        for b in &self.bm.breaks {
            Self::quad(
                cv,
                (pos(b.0 as f64), y + sh * 0.4),
                (pos(b.1 as f64), y + sh * 0.6),
                [255, 255, 255, 140],
            )
        }
        let mid = y + (sh / 2.0).trunc();
        Self::line(cv, (x, mid), (x + sw, mid), [255, 255, 255, 128]);
        let pv = self.preview_time();
        if pv >= 0 {
            Self::line(
                cv,
                (pos(pv as f64), y),
                (pos(pv as f64), y + sh),
                [255, 247, 17, 150],
            )
        }
        for &b in &self.settings.bookmarks {
            Self::line(
                cv,
                (pos(b as f64), mid),
                (pos(b as f64), y + sh),
                [58, 110, 170, 240],
            )
        }
        for p in &tps {
            Self::line(
                cv,
                (pos(p.time), y),
                (pos(p.time), mid),
                if p.uninherited {
                    [180, 20, 20, 150]
                } else {
                    [156, 255, 0, 100]
                },
            )
        }
        let now_a = |since: f64, shown: bool, now: f64| {
            let k = ((now - since) / 200.0).clamp(0.0, 1.0) as f32;
            if shown {
                k
            } else {
                1.0 - k
            }
        };
        let a = if self.bm_menu.1 == f64::MIN {
            0.0
        } else {
            now_a(self.bm_menu.1, self.bm_menu.0, self.drawn_at)
        };
        let r = Self::ratio(h);
        for (s, x) in [
            (&self.tex.plus, 150.0),
            (&self.tex.minus, 170.0),
            (&self.tex.bm_left, 190.0),
            (&self.tex.bm_right, 210.0),
            (&self.tex.bm_reset, 242.0),
        ] {
            if let Some(s) = s {
                centre(cv, s, x, 450.0, r, 1.0, [255; 3], a, false)
            }
        }
        if let Some(s) = &self.tex.seek_over {
            let (iw, ih) = size(s);
            let r = Self::ratio(h);
            cv.cmds.push(Cmd::Sprite {
                img: s.img.clone(),
                cx: pos(self.time),
                cy: mid,
                w: iw * r,
                h: ih * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: true,
            });
        }
    }

    fn draw_compose(&mut self, cv: &mut Canvas, now: f64, w: usize, h: usize, mouse: (f32, f32)) {
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        let (ox, oy) = Self::field_origin(w, h);
        // the grid: lines every grid step (the middle ones brighter)
        if self.toggles[GRID_SNAP] {
            let (fw, fh) = (512.0 * r, 384.0 * r);
            let step = r * self.grid as f32;
            let mut x = 0.0;
            let mut mid = false;
            while x <= fw + 1.0 {
                let c = if !mid && x >= fw / 2.0 - 1.0 {
                    mid = true;
                    [255, 255, 255, 75]
                } else {
                    [255, 255, 255, 25]
                };
                Self::line(cv, (ox + x, oy), (ox + x, oy + fh), c);
                x += step
            }
            let (mut y, mut mid) = (0.0, false);
            while y <= fh + 1.0 {
                let c = if !mid && y >= fh / 2.0 - 1.0 {
                    mid = true;
                    [255, 255, 255, 75]
                } else {
                    [255, 255, 255, 25]
                };
                Self::line(cv, (ox, oy + y), (ox + fw, oy + y), c);
                y += step
            }
        }
        // tools (left) and toggles (right): the active ones bright
        for k in 0..4 {
            if let Some(s) = &self.tex.tools[k] {
                tl(
                    cv,
                    s,
                    0.0,
                    140.0 + 60.0 * k as f32,
                    r,
                    1.0,
                    [255; 3],
                    Self::fade_alpha(self.tool_fade[k], now),
                    false,
                )
            }
        }
        // (the distance snap button turns red over 100 ms while the snapped spot is outside the field)
        let red = ((now - self.dist_red.1) / 100.0).clamp(0.0, 1.0);
        let gb = (255.0 * if self.dist_red.0 { 1.0 - red } else { red }) as u8;
        let ty = [80.0, 140.0, 180.0, 220.0, 260.0, 320.0, 380.0];
        for k in 0..7 {
            if let Some(s) = &self.tex.toggles[k] {
                tl(
                    cv,
                    s,
                    vw - 50.0,
                    ty[k],
                    r,
                    1.0,
                    if k == DIST_SNAP {
                        [255, gb, gb]
                    } else {
                        [255; 3]
                    },
                    Self::fade_alpha(self.toggle_fade[k], now),
                    false,
                )
            }
        }
        // beat snap divisor
        let title = format!("{}:", self.l("EditorModeCompose_BeatSnapDivisor"));
        if let Some(img) = self.texts.img(&title, 14.0, 0, true, h as f32) {
            put(
                cv,
                &img,
                (vw.ceil() - 200.0, 0.0),
                (0.0, 0.0),
                [255; 3],
                1.0,
            )
        }
        let d = format!("1/{}", self.divisor);
        if let Some(img) = self.texts.img(&d, 14.0, 0, true, h as f32) {
            put(
                cv,
                &img,
                (vw.ceil() - 40.0, 15.0),
                (0.0, 0.0),
                [255; 3],
                1.0,
            )
        }
        let (bx, by, bw) = (vw.ceil() - 190.0, 25.0, 140.0);
        Self::quad(
            cv,
            (bx * r, (by + 4.0) * r),
            ((bx + bw) * r, (by + 6.0) * r),
            [255, 255, 255, 120],
        );
        let kx = bx + bw * (self.divisor - 1) as f32 / 15.0;
        Self::quad(
            cv,
            ((kx - 2.0) * r, by * r),
            ((kx + 2.0) * r, (by + 10.0) * r),
            [255, 255, 255, 255],
        );
        if let Some(img) = self
            .texts
            .img(&self.coord_text.clone(), 10.0, 0, true, h as f32)
        {
            put(
                cv,
                &img,
                (vw.ceil() - 50.0, 36.0),
                (0.0, 0.0),
                self.coord_tint,
                1.0,
            )
        }
        // the drag box in the field
        if self.drag == DragKind::Field && self.drag_select && self.drag_from != self.drag_to {
            let (a, b) = (self.drag_from, self.drag_to);
            for (p, q) in [
                (a, (b.0, a.1)),
                ((b.0, a.1), b),
                (b, (a.0, b.1)),
                ((a.0, b.1), a),
            ] {
                Self::line(cv, p, q, [255, 255, 255, 180])
            }
            Self::quad(cv, a, b, [255, 255, 255, 20]);
        }
        // the 45-degree guide: blinking (600 ms), fading out along the line
        if let Some((a, b)) = self.snap_line {
            let blink = (now as i64 % 600 - 300).abs() as f32 / 300.0;
            let at = |k: f32| {
                (
                    ox + (a.0 + (b.0 - a.0) * k) * r,
                    oy + (a.1 + (b.1 - a.1) * k) * r,
                )
            };
            for k in 0..32 {
                Self::line(
                    cv,
                    at(k as f32 / 32.0),
                    at((k + 1) as f32 / 32.0),
                    [
                        255,
                        255,
                        255,
                        (255.0 * blink * (1.0 - (k as f32 + 0.5) / 32.0)) as u8,
                    ],
                )
            }
        }
        // the hovered / selected slider's control points (white; red where two meet; the hovered one bright)
        if let Some(si) = self
            .hover_slider()
            .filter(|_| self.tool == Tool::Select || self.placing.is_some())
        {
            let cp = self.control_points(si);
            let at = |p: (i32, i32)| (ox + p.0 as f32 * r, oy + p.1 as f32 * r);
            for j in 1..cp.len() {
                let c = |k: usize| {
                    if Some(k) == self.hover_point {
                        [255, 255, 255, 255]
                    } else {
                        [255, 255, 255, 150]
                    }
                };
                let _ = c(j);
                Self::line(
                    cv,
                    at(cp[j - 1]),
                    at(cp[j]),
                    if Some(j) == self.hover_point || Some(j - 1) == self.hover_point {
                        [255, 255, 255, 255]
                    } else {
                        [255, 255, 255, 150]
                    },
                );
            }
            for (j, &p) in cp.iter().enumerate() {
                let q = at(p);
                Self::quad(
                    cv,
                    (q.0 - 4.0, q.1 - 4.0),
                    (q.0 + 4.0, q.1 + 4.0),
                    [0, 0, 0, 100],
                );
                let red = j > 0 && cp[j] == cp[j - 1];
                Self::quad(
                    cv,
                    (q.0 - 3.0, q.1 - 3.0),
                    (q.0 + 3.0, q.1 + 3.0),
                    if red {
                        [255, 40, 40, 255]
                    } else if Some(j) == self.hover_point {
                        [255, 255, 255, 255]
                    } else {
                        [255, 255, 255, 150]
                    },
                );
            }
        }
        // "Insert Break Time"
        if let Some(c) = &self.timing.caps {
            crate::dialog::draw_button_sized(
                cv,
                c,
                vw.ceil() - 190.0,
                40.0,
                130.0,
                22.5,
                [112.0 / 255.0, 152.0 / 255.0, 252.0 / 255.0],
                1.0,
                r,
            )
        }
        let text = self.l("EditorModeCompose_InsertBreakTime");
        if let Some(img) = self.texts.img(&text, 12.0, 3, false, h as f32) {
            put(
                cv,
                &img,
                (vw.ceil() - 190.0 + 65.0, 40.0 + 11.25),
                (0.5, 0.5),
                [255; 3],
                1.0,
            )
        }
        // the sample set drop-downs under their labels (an open one over the other)
        for (text, y) in [("Sampleset", 84.0), ("Additions", 109.0)] {
            if let Some(img) = self.texts.img(text, 10.0, 0, false, h as f32) {
                put(cv, &img, (2.0, y), (0.0, 0.0), [255; 3], 1.0)
            }
        }
        let (first, second) = if self.dd_set.is_open() {
            (&self.dd_add, &self.dd_set)
        } else {
            (&self.dd_set, &self.dd_add)
        };
        first.draw(cv, now, &mut self.texts, 1.0);
        second.draw(cv, now, &mut self.texts, 1.0);
        let _ = mouse;
    }

    /// The mode a reloaded map goes back to (no tab animation).
    pub fn enter_mode(&mut self, m: Mode) {
        self.change_mode(m);
        self.mode_changed = f64::MIN
    }

    /// The playfield's objects as the editor shows them (stable's editor transforms: without hit animations a passed circle turns
    /// white and fades out over 800 ms; selected objects get a selection ring, a selected slider a blue body border).
    fn draw_objects(&self, cv: &mut Canvas, sp: &Sprites, t: i32, w: usize, h: usize) {
        let r = Self::ratio(h);
        let (ox, oy) = Self::field_origin(w, h);
        let sc = &self.scene;
        let rad = sc.radius * r;
        let unit = rad * 2.0 / 128.0;
        let at = |x: f32, y: f32| (ox + x * r, oy + y * r);
        let lerp = |a: f32, b: f32, t0: i32, t1: i32| {
            if t <= t0 {
                a
            } else if t >= t1 || t1 == t0 {
                b
            } else {
                a + (b - a) * (t - t0) as f32 / (t1 - t0) as f32
            }
        };
        let force = if self.hit_animations { 0 } else { 800 };
        if self.follow_points {
            sc.draw_follow_points(cv, sp, t, r, &at)
        }
        // spinners (under everything): the gameplay spinner, still
        sc.draw_spinners(cv, sp, t, r);
        let mut approaches = vec![];
        let mut items: Vec<(usize, (f32, f32))> = vec![];
        // the placement preview circle at the mouse (stable adds it to the list at the current time)
        let preview = self.preview.map(|p| (p, t));
        for (oi, o) in sc.objs.iter().enumerate().rev() {
            if o.spinner {
                continue;
            }
            if t < o.start - sc.preempt || t > o.end + 240 + force {
                continue;
            }
            let _ = (oi,);
            items.push((oi, (o.x, o.y)));
        }
        // selection rings: drawn whenever the object is in the manager's range (the sprite has no fade of its own), so also for selected
        // objects not shown yet / any more (those first, under the shown ones)
        let (lo, hi) = self.shown_range();
        if let Some(s) = &self.select_sp {
            for (k, o) in sc.objs.iter().enumerate().filter(|(k, o)| {
                self.objs[*k].sel
                    && !o.spinner
                    && o.end >= lo
                    && o.start <= hi
                    && !items.iter().any(|it| it.0 == *k)
            }) {
                if let Some(sl) = &o.slider {
                    let (p, end) = (sl.path[0], sl.path.last().unwrap());
                    let (ex, ey) = at(end.0 + o.x - p.0, end.1 + o.y - p.1);
                    blit(cv, s, ex, ey, unit, 1.0, self.objs[k].ring(1), 1.0);
                }
                let (cx, cy) = at(o.x, o.y);
                blit(cv, s, cx, cy, unit, 1.0, self.objs[k].ring(0), 1.0);
            }
        }
        for &(oi, (x, y)) in &items {
            let o = &sc.objs[oi];
            let c = sc.col(o, sp);
            let fade_in = lerp(0.0, 1.0, o.start - sc.preempt, o.start - sc.preempt + 400);
            let sel = self.objs[oi].sel;
            if let Some(sl) = &o.slider {
                let off = x - sl.path[0].0;
                let path: Vec<(f32, f32)> = sc
                    .body_path(oi, o.start, sl, t)
                    .iter()
                    .map(|&(px, py)| at(px + off, py + off))
                    .collect();
                let border = if self.objs[oi].body {
                    [229, 44, 44]
                } else if sel {
                    [49, 151, 255]
                } else {
                    sc.border(sp)
                };
                let tex = crate::slider_body::gradient(sc.track(o, sp), border, rad);
                let a = fade_in * lerp(1.0, 0.0, o.end, o.end + 240);
                cv.cmds.push(Cmd::Body {
                    path,
                    radius: rad,
                    tex: Box::new(tex),
                    alpha: a,
                    tint: [1.0; 3],
                    additive: false,
                });
                // the end circle (and the reverse arrows of the passes before it)
                let end_pt = *sl.path.last().unwrap();
                let (ex, ey) = at(end_pt.0 + off, end_pt.1 + off);
                let appear = o.start
                    - if self.snaking {
                        sc.preempt * 2 / 3
                    } else {
                        sc.preempt
                    };
                let ea = lerp(0.0, 1.0, appear, appear + 400) * lerp(1.0, 0.0, o.end, o.end + 240);
                blit(cv, &sp.tail.0, ex, ey, unit, 1.0, c, ea);
                if let Some(ov) = &sp.tail.1 {
                    blit(cv, ov, ex, ey, unit, 1.0, (255, 255, 255), ea)
                }
                if sl.slides > 1 {
                    let n = sl.path.len();
                    let prev = sl.path[n.saturating_sub(2)];
                    let ang = (prev.1 - end_pt.1).atan2(prev.0 - end_pt.0);
                    blit_rot(cv, &sp.arrow, ex, ey, unit, 1.0, ang, (255, 255, 255), ea);
                }
                // the rings: the first end always has one, the ones after it when selected (the earlier on top)
                if let Some(s) = self.select_sp.as_ref().filter(|_| sel) {
                    for n in (1..=sl.slides as usize)
                        .rev()
                        .filter(|n| *n == 1 || self.objs[oi].nodes.contains(n))
                    {
                        let (rx, ry) = if n % 2 == 1 { (ex, ey) } else { at(x, y) };
                        blit(cv, s, rx, ry, unit, 1.0, self.objs[oi].ring(n), 1.0);
                    }
                }
                // the ball while the slider runs
                if t >= o.start && t <= o.end {
                    let p = sl.ball_at(t);
                    let (bx, by) = at(p.0 + off, p.1 + off);
                    if let Some(b) = sp.ball.first() {
                        blit(
                            cv,
                            b,
                            bx,
                            by,
                            unit,
                            1.0,
                            if sp.ball_combo && sc.combo_ball {
                                c
                            } else {
                                sp.ball_tint
                            },
                            1.0,
                        )
                    }
                }
            }
            // head circle: fades in, at the hit time turns white and fades out over 800 ms (hit animations: scales up and fades like a hit)
            let (cx, cy) = at(x, y);
            let (body, ov) = if o.slider.is_some() {
                (&sp.head.0, sp.head.1.as_ref())
            } else {
                (&sp.circle, Some(&sp.overlay))
            };
            let (alpha, scale, tint) = if self.hit_animations {
                let k = ((t - o.start) as f32 / 240.0).clamp(0.0, 1.0);
                (
                    if t < o.start { fade_in } else { 1.0 - k },
                    if t < o.start {
                        1.0
                    } else {
                        1.0 + 0.4 * (1.0 - (1.0 - k).powi(2))
                    },
                    c,
                )
            } else {
                (
                    if t < o.start {
                        fade_in
                    } else {
                        fade_in * lerp(1.0, 0.0, o.start, o.start + 800)
                    },
                    1.0,
                    if t >= o.start - 5 { (255, 255, 255) } else { c },
                )
            };
            blit(cv, body, cx, cy, unit, scale, tint, alpha);
            crate::skinned::number(cv, sp, cx, cy, unit, o.combo_no, alpha, 0.8 * scale);
            if let Some(ov) = ov {
                blit(cv, ov, cx, cy, unit, scale, (255, 255, 255), alpha)
            }
            // the selection ring sits over the circle and its number
            if sel {
                if let Some(s) = &self.select_sp {
                    blit(cv, s, cx, cy, unit, 1.0, self.objs[oi].ring(0), 1.0)
                }
            }
            // approach circle: as in play until the hit time, then (no hit animations) grows to 1.1 over 100 ms and fades with the circle
            let f = crate::hitcircle::circle_frame(o.start, sc.preempt, false, t);
            let (aa, asc) = if t < o.start {
                (f.approach_alpha, f.approach_scale)
            } else if self.hit_animations {
                (0.0, 1.0)
            } else {
                (
                    0.9 * lerp(1.0, 0.0, o.start, o.start + 800),
                    lerp(1.0, 1.1, o.start, o.start + 100),
                )
            };
            approaches.push((cx, cy, c, aa, asc));
        }
        // the placement circle (stable adds it to the map at the current time): white already (its colour flash starts 5 ms before its
        // time), numbered in its combo, its approach circle at full size in the combo colour
        if let Some(((px, py), _)) = preview {
            let (cx, cy) = at(px as f32, py as f32);
            let prev = sc.objs.iter().rposition(|o| o.start <= t);
            let nc = self.toggles[NEW_COMBO]
                || prev.is_none()
                || prev.is_some_and(|k| sc.objs[k].spinner);
            let (ix, n) = prev.map_or((1, 1), |k| {
                let o = &sc.objs[k];
                if nc {
                    (o.combo_ix + 1, 1)
                } else {
                    (o.combo_ix, o.combo_no + 1)
                }
            });
            let c = crate::combo_colour(ix, sc.beatmap_skin && sc.bm_colours, &sc.bm_combo, sp);
            blit(cv, &sp.circle, cx, cy, unit, 1.0, (255, 255, 255), 1.0);
            crate::skinned::number(cv, sp, cx, cy, unit, n, 1.0, 0.8);
            blit(cv, &sp.overlay, cx, cy, unit, 1.0, (255, 255, 255), 1.0);
            approaches.push((cx, cy, c, 0.9, 1.0));
        }
        for (cx, cy, c, a, s) in approaches {
            blit(cv, &sp.approach, cx, cy, unit, s, c, a)
        }
    }
}

fn grid_name(g: i32) -> &'static str {
    match g {
        4 => "Tiny",
        8 => "Small",
        16 => "Medium",
        _ => "Large",
    }
}

/// A TopLeft-origin sprite at virtual (x, y).
fn tl(
    cv: &mut Canvas,
    s: &Sp,
    x: f32,
    y: f32,
    r: f32,
    scale: f32,
    tint: [u8; 3],
    a: f32,
    additive: bool,
) {
    let (w, h) = size(s);
    crate::skinned::sprite(
        cv,
        s,
        (x + w * scale / 2.0) * r,
        (y + h * scale / 2.0) * r,
        r * 0.625,
        scale,
        0.0,
        (tint[0], tint[1], tint[2]),
        a,
        additive,
    );
}

/// A Centre-origin sprite at virtual (x, y).
fn centre(
    cv: &mut Canvas,
    s: &Sp,
    x: f32,
    y: f32,
    r: f32,
    scale: f32,
    tint: [u8; 3],
    a: f32,
    additive: bool,
) {
    crate::skinned::sprite(
        cv,
        s,
        x * r,
        y * r,
        r * 0.625,
        scale,
        0.0,
        (tint[0], tint[1], tint[2]),
        a,
        additive,
    );
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(super) const MAP: &str = "osu file format v14\n\n[General]\nAudioFilename: a.mp3\n\n[Difficulty]\nSliderMultiplier:1.4\nSliderTickRate:1\n\n[TimingPoints]\n0,500,4,1,0,100,1,0\n\n[HitObjects]\n";

    pub(super) fn editor(src: &str) -> Editor {
        let res = osm_assets::builtin();
        let builtin: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &builtin,
            hires: false,
        };
        Editor::new(
            "t.osu".into(),
            src.into(),
            60000.0,
            &skin,
            &builtin,
            &crate::options::Cfg::default(),
            None,
            String::new(),
            0.0,
            Default::default(),
        )
    }

    /// Window px of field point `p` (1280x720: the field is 768x576 from (256, 108)).
    fn at(p: (f32, f32)) -> (f32, f32) {
        (256.0 + p.0 * 1.5, 108.0 + p.1 * 1.5)
    }

    fn frame(e: &mut Editor, mouse: (f32, f32), left: bool, right: bool) -> Out {
        e.update(
            0.0,
            &In {
                mouse: at(mouse),
                left,
                left_down: left,
                left_up: !left,
                right,
                ..Default::default()
            },
            (1280, 720),
        )
    }

    #[test]
    fn places_circles_and_undoes() {
        let mut e = editor(MAP);
        assert_eq!(e.tool, Tool::Circle); // an empty map starts with the circle tool
        e.set_time(1010.0);
        frame(&mut e, (256.0, 192.0), false, false);
        frame(&mut e, (256.0, 192.0), true, false);
        assert_eq!(e.bm.hit_objects.len(), 1);
        let h = &e.bm.hit_objects[0];
        // snapped to the beat
        assert_eq!((h.x, h.y, h.time), (256, 192, 1000));
        e.undo();
        assert!(e.bm.hit_objects.is_empty());
        e.redo();
        assert_eq!(e.bm.hit_objects.len(), 1);
        // (no new combo flag of its own: stable's loader gives the first object one)
        assert!(e
            .save_text()
            .contains("[HitObjects]\r\n256,192,1000,1,0,0:0:0:0:\r\n"));
    }

    #[test]
    fn places_a_slider_point_by_point() {
        let mut e = editor(MAP);
        e.toggles[DIST_SNAP] = false;
        e.change_tool(Tool::Slider);
        e.set_time(2000.0);
        frame(&mut e, (100.0, 100.0), false, false);
        frame(&mut e, (100.0, 100.0), true, false);
        frame(&mut e, (100.0, 100.0), false, false);
        // the point under the mouse lengthens the slider to whole beat-snap steps (140 px of travel a beat here)
        frame(&mut e, (300.0, 100.0), false, false);
        frame(&mut e, (300.0, 100.0), false, true);
        assert_eq!(e.bm.hit_objects.len(), 1);
        match &e.bm.hit_objects[0].kind {
            Kind::Slider {
                points,
                length,
                slides,
                curve_type,
                ..
            } => assert_eq!(
                (points.as_slice(), *length, *slides, *curve_type),
                (&[(300, 100)][..], 140.0, 1, 'L')
            ),
            k => panic!("{k:?}"),
        }
        assert!(e
            .save_text()
            .contains("100,100,2000,2,0,L|300:100,1,140\r\n"));
        // too short a slider is dropped
        e.set_time(5000.0);
        frame(&mut e, (100.0, 300.0), true, false);
        frame(&mut e, (110.0, 300.0), false, false);
        frame(&mut e, (110.0, 300.0), false, true);
        assert_eq!(e.bm.hit_objects.len(), 1);
    }

    #[test]
    fn clicking_twice_on_a_point_makes_an_anchor() {
        let mut e = editor(MAP);
        e.toggles[DIST_SNAP] = false;
        e.change_tool(Tool::Slider);
        e.set_time(2000.0);
        frame(&mut e, (100.0, 100.0), true, false);
        frame(&mut e, (200.0, 100.0), false, false);
        frame(&mut e, (200.0, 100.0), true, false);
        frame(&mut e, (200.0, 100.0), false, false);
        frame(&mut e, (200.0, 100.0), true, false);
        frame(&mut e, (200.0, 200.0), false, false);
        frame(&mut e, (200.0, 200.0), false, true);
        match &e.bm.hit_objects[0].kind {
            Kind::Slider {
                points, curve_type, ..
            } => assert_eq!(
                (points.as_slice(), *curve_type),
                (&[(200, 100), (200, 100), (200, 200)][..], 'B')
            ),
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn selects_moves_and_deletes() {
        let mut e = editor(&format!(
            "{MAP}100,100,1000,1,0,0:0:0:0:\n200,100,1500,1,0,0:0:0:0:\n"
        ));
        e.toggles[DIST_SNAP] = false;
        assert_eq!(e.tool, Tool::Select);
        e.set_time(1000.0);
        frame(&mut e, (100.0, 100.0), false, false);
        frame(&mut e, (100.0, 100.0), true, false);
        assert_eq!(e.selected(), [0]);
        // drag it: the drag starts with the first move (where the mouse then is grabs the object), then it follows
        e.update(
            0.0,
            &In {
                mouse: at((101.0, 100.0)),
                left_down: true,
                ..Default::default()
            },
            (1280, 720),
        );
        e.update(
            0.0,
            &In {
                mouse: at((121.0, 110.0)),
                left_down: true,
                ..Default::default()
            },
            (1280, 720),
        );
        frame(&mut e, (121.0, 110.0), false, false);
        assert_eq!((e.bm.hit_objects[0].x, e.bm.hit_objects[0].y), (120, 110));
        e.undo();
        assert_eq!(e.bm.hit_objects[0].x, 100);
        e.redo();
        e.delete_selection();
        assert_eq!(e.bm.hit_objects.len(), 1);
        assert_eq!(e.bm.hit_objects[0].time, 1500);
    }

    #[test]
    fn breaks_follow_the_objects() {
        // a gap of 5 s or more gets a break: 200 ms after the object before, a preempt (1200 ms at AR 5) before the next
        let mut e = editor(&format!("{MAP}100,100,1000,1,0\n100,100,10000,1,0\n"));
        assert_eq!(e.bm.breaks, vec![(1200, 8800)]);
        assert!(e.save_text().contains("//Break Periods\r\n2,1200,8800\r\n"));
        // an object placed inside it: the break shrinks to the gap it is left in, and never covers an object
        e.change_tool(Tool::Circle);
        e.set_time(7000.0);
        frame(&mut e, (256.0, 192.0), false, false);
        frame(&mut e, (256.0, 192.0), true, false);
        assert_eq!(e.bm.hit_objects.len(), 3);
        assert_eq!(e.bm.breaks, vec![(1200, 5800)]);
        e.undo();
        assert_eq!(e.bm.breaks, vec![(1200, 8800)]);
        // the button: no room for a second break in the same gap, and none outside the objects
        let mut out = Out::default();
        e.set_time(5000.0);
        e.insert_break(&mut out);
        assert!(out.big.is_none() && e.bm.breaks.len() == 1);
        e.set_time(20000.0);
        e.insert_break(&mut out);
        assert!(out.big.is_some());
    }

    #[test]
    fn a_files_custom_break_end_is_kept() {
        // the break ends earlier than the gap would put it: a custom end, kept; its start is refitted
        let e = editor(&format!(
            "{}100,100,1000,1,0\n100,100,10000,1,0\n",
            MAP.replace(
                "[TimingPoints]",
                "[Events]\n//Break Periods\n2,1300,7000\n\n[TimingPoints]"
            )
        ));
        assert_eq!(e.bm.breaks, vec![(1300, 7000)]);
        assert!(e.breaks[0].custom_start && e.breaks[0].custom_end);
        assert!(e
            .save_text()
            .contains("//Break Periods\r\n2,1300,7000\r\n\r\n[TimingPoints]"));
    }

    #[test]
    fn sample_set_keys_set_the_selection() {
        let mut e = editor(&format!(
            "{MAP}256,192,1000,1,0\n100,100,2000,2,0,L|200:100,1,100\n"
        ));
        e.set_time(1000.0);
        frame(&mut e, (256.0, 192.0), false, false);
        frame(&mut e, (256.0, 192.0), true, false);
        assert_eq!(e.selected(), [0]);
        let key = |e: &mut Editor, k: &'static str, shift: bool| {
            e.update(
                0.0,
                &In {
                    mouse: at((0.0, 0.0)),
                    left_up: true,
                    shift,
                    ctrl: !shift,
                    keys: vec![(k, true)],
                    ..Default::default()
                },
                (1280, 720),
            )
        };
        key(&mut e, "E", true);
        key(&mut e, "R", false);
        assert_eq!(
            (
                e.bm.hit_objects[0].sample.normal_set,
                e.bm.hit_objects[0].sample.addition_set
            ),
            (2, 3)
        );
        assert_eq!((e.dd_set.selected, e.dd_add.selected), (Some(2), Some(3)));
        // deselecting puts the drop-downs back on Auto; a slider takes the set on every node
        e.select_none();
        assert_eq!(e.dd_set.selected, Some(0));
        e.objs[1].sel = true;
        key(&mut e, "W", true);
        assert!(
            matches!(&e.bm.hit_objects[1].kind, Kind::Slider { edge_sets, .. } if edge_sets == &[(1, 0), (1, 0)])
        );
        // new objects get what the drop-downs show
        e.select_none();
        e.key_sample_set(2, false);
        assert_eq!(e.sample().normal_set, 2);
    }

    fn held(e: &mut Editor, m: (f32, f32)) -> Out {
        e.update(
            0.0,
            &In {
                mouse: m,
                left_down: true,
                ..Default::default()
            },
            (1280, 720),
        )
    }

    #[test]
    fn drags_a_breaks_end_on_the_timeline() {
        let mut e = editor(&format!("{MAP}100,100,1000,1,0\n100,100,10000,1,0\n"));
        assert_eq!(e.bm.breaks, vec![(1200, 8800)]);
        e.set_time(8000.0);
        let y = 60.0;
        let x = |e: &Editor, t: f64| e.time_to_x(t, 1280, 720);
        // press just inside its end, and drag it in: onto the beat
        let from = x(&e, 8800.0) - 4.0;
        e.update(
            0.0,
            &In {
                mouse: (from, y),
                left_up: true,
                ..Default::default()
            },
            (1280, 720),
        );
        e.update(
            0.0,
            &In {
                mouse: (from, y),
                left: true,
                left_down: true,
                ..Default::default()
            },
            (1280, 720),
        );
        held(&mut e, (from - 1.0, y));
        assert!(e.drag_break.is_some());
        let to = x(&e, 7010.0);
        held(&mut e, (to, y));
        e.update(
            0.0,
            &In {
                mouse: (to, y),
                left_up: true,
                ..Default::default()
            },
            (1280, 720),
        );
        assert_eq!(e.bm.breaks, vec![(1200, 7000)]);
        assert!(e.breaks[0].custom_end && !e.breaks[0].custom_start);
        // the custom end stays when objects change, and undo brings the old one back
        e.rebuild();
        assert_eq!(e.bm.breaks, vec![(1200, 7000)]);
        e.undo();
        assert_eq!(e.bm.breaks, vec![(1200, 8800)]);
        // 5 s or longer: a right click leaves it; a shorter one goes
        e.right_click(Some(5000));
        assert_eq!(e.bm.breaks.len(), 1);
        e.breaks[0].end = 5000;
        e.right_click(Some(4000));
        assert!(e.bm.breaks.is_empty());
    }

    #[test]
    fn dragged_objects_snap_onto_others() {
        let mut e = editor(&format!(
            "{MAP}300,300,500,1,0\n100,100,1000,1,0\n200,100,1500,1,0\n"
        ));
        e.toggles[DIST_SNAP] = false;
        e.set_time(1000.0);
        frame(&mut e, (100.0, 100.0), false, false);
        frame(&mut e, (100.0, 100.0), true, false);
        held(&mut e, at((101.0, 100.0)));
        // within 0.15 of a radius of the next object it sits right on it, once it is there itself
        held(&mut e, at((199.0, 102.0)));
        held(&mut e, at((199.0, 102.0)));
        assert_eq!((e.bm.hit_objects[1].x, e.bm.hit_objects[1].y), (200, 100));
        held(&mut e, at((230.0, 120.0)));
        assert_eq!((e.bm.hit_objects[1].x, e.bm.hit_objects[1].y), (229, 120));
    }

    #[test]
    fn a_sliders_later_points_ignore_distance_snap() {
        let mut e = editor(&format!("{MAP}256,192,1000,1,0\n"));
        assert!(e.toggles[DIST_SNAP]);
        e.change_tool(Tool::Slider);
        e.set_time(1500.0);
        frame(&mut e, (100.0, 192.0), false, false);
        frame(&mut e, (100.0, 192.0), true, false);
        // its head at the spaced spot (a beat's 140 px of travel at 0.8x)
        assert_eq!((e.objs[1].h.x, e.objs[1].h.y), (144, 192));
        frame(&mut e, (300.0, 300.0), false, false);
        assert_eq!(e.snapped, (300.0, 300.0));
    }

    #[test]
    fn coordinates_show_the_spacing() {
        // 70 px in a beat (140 px of travel)
        let mut e = editor(&format!(
            "{MAP}100,100,1000,1,0\n170,100,1500,1,0\n170,240,2000,1,0\n"
        ));
        e.objs[1].sel = true;
        e.update_coordinates();
        assert_eq!(e.coord_text, "x:170 y:100\nPrev: 0.50x\nNext: 1.00x");
        assert_eq!(e.coord_tint, [255, 255, 0]);
    }

    #[test]
    fn earlier_objects_are_on_top_on_the_timeline() {
        let mut e = editor(&format!(
            "{MAP}100,100,1000,1,0\n100,100,2000,2,0,L|380:100,2,280\n200,100,2500,1,0\n"
        ));
        e.set_time(2500.0);
        let res = osm_assets::builtin();
        let sp = Sprites::load(&SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &res.iter().collect::<Vec<_>>(),
            hires: false,
        })
        .unwrap();
        let mut cv = Canvas::new(1280, 720, 0);
        e.draw_timeline(&mut cv, &sp, 1280, 720);
        // the circles from the bottom up: the slider's end, its repeat, the last circle, the slider's head, the first circle
        let xs: Vec<f32> = cv
            .cmds
            .iter()
            .filter_map(|c| match c {
                Cmd::Sprite { img, cx, .. } if Arc::ptr_eq(img, &sp.circle.img) => Some(*cx),
                _ => None,
            })
            .collect();
        assert_eq!(
            xs,
            [4000.0, 3000.0, 2500.0, 2000.0, 1000.0].map(|t| e.timeline_x(t, 1280, 720) * 1.5)
        );
    }

    #[test]
    fn a_selected_sliders_nodes_are_selected_on_their_own() {
        let mut e = editor(&format!("{MAP}100,100,1000,2,0,L|240:100,2,140\n"));
        e.set_time(1000.0);
        let click = |e: &mut Editor, m: (f32, f32)| {
            e.update(
                0.0,
                &In {
                    mouse: m,
                    left_up: true,
                    ..Default::default()
                },
                (1280, 720),
            );
            e.update(
                0.0,
                &In {
                    mouse: m,
                    left: true,
                    left_down: true,
                    ..Default::default()
                },
                (1280, 720),
            );
            e.update(
                0.0,
                &In {
                    mouse: m,
                    left_up: true,
                    ..Default::default()
                },
                (1280, 720),
            );
        };
        let samples = |e: &Editor| match &e.bm.hit_objects[0].kind {
            Kind::Slider {
                edge_hitsounds,
                edge_sets,
                ..
            } => (edge_hitsounds.clone(), edge_sets.clone()),
            _ => panic!(),
        };
        // the first click selects the slider, the next one its end under the mouse; only that takes the sound and the set
        click(&mut e, at((240.0, 118.0)));
        assert!(e.objs[0].sel && e.objs[0].nodes.is_empty() && !e.objs[0].body);
        click(&mut e, at((240.0, 118.0)));
        assert_eq!(e.objs[0].nodes, [1]);
        e.toggle(WHISTLE, 0.0, &In::default());
        e.key_sample_set(2, false);
        assert_eq!(samples(&e), (vec![0, 2, 0], vec![(0, 0), (2, 0), (0, 0)]));
        assert_eq!(
            (
                e.bm.hit_objects[0].hitsound,
                e.bm.hit_objects[0].sample.normal_set
            ),
            (0, 0)
        );
        // the head's circle is its last end's too; the buttons show what the selected nodes have
        click(&mut e, at((100.0, 118.0)));
        assert_eq!(
            (
                e.objs[0].nodes.clone(),
                e.toggles[WHISTLE],
                e.dd_set.selected
            ),
            (vec![0, 2], false, Some(0))
        );
        // on the timeline: the repeat alone
        let x = e.time_to_x(1500.0, 1280, 720);
        click(&mut e, (x, 67.0));
        assert_eq!(
            (
                e.objs[0].nodes.clone(),
                e.toggles[WHISTLE],
                e.dd_set.selected
            ),
            (vec![1], true, Some(2))
        );
        // undo brings back the samples and keeps the node; without a difference left, deselecting drops the per-node samples
        e.undo();
        e.undo();
        assert_eq!(
            (
                samples(&e).0.len(),
                e.objs[0].nodes.clone(),
                e.toggles[WHISTLE]
            ),
            (0, vec![1], false)
        );
        e.toggle(CLAP, 0.0, &In::default());
        e.toggle(CLAP, 0.0, &In::default());
        assert_eq!(samples(&e).0, [0, 0, 0]);
        e.select_none();
        assert!(samples(&e).0.is_empty() && e.objs[0].nodes.is_empty());
        // the body alone: the nodes keep theirs
        click(&mut e, at((170.0, 100.0)));
        click(&mut e, at((170.0, 100.0)));
        assert!(e.objs[0].body);
        e.toggle(FINISH, 0.0, &In::default());
        assert_eq!(
            (e.bm.hit_objects[0].hitsound, samples(&e).0),
            (4, vec![0, 0, 0])
        );
    }

    #[test]
    fn stacking_can_be_switched_off() {
        let mut e = editor(&format!("{MAP}100,100,1000,1,0\n100,100,1200,1,0\n"));
        assert!(e.scene.objs[0].x < 100.0);
        e.view.stacking = false;
        e.rebuild();
        assert_eq!(e.scene.objs[0].x, 100.0);
    }

    #[test]
    fn divisor_clamps_like_stable() {
        let mut e = [1, 2, 10, 11, 13, 17].map(|d| {
            let d = match d {
                d if d > 16 => 1,
                10 | 11 => 12,
                13..=15 => 16,
                d => d,
            };
            d
        });
        e.sort();
        assert_eq!(e, [1, 1, 2, 12, 12, 16]);
    }
}
