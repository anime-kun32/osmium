//! The editor's windows (stable's Windows forms, drawn with `form`): Rotate by, Scale by, Polygonal Circle Creation, Convert slider to
//! stream, the coordinates, Move all notes, Jump to time, Volume, Difficulty Selection, the colour window and the message boxes, and
//! what their answers do (saving, leaving, test play). The changes a window makes show at once; OK keeps them as one undo step.
use super::*;
use crate::form::{self, Ev, Form, Id, Kind as Ctl};
use std::path::PathBuf;

/// The buttons most windows share.
pub(super) const OK: Id = 1;
pub(super) const CANCEL: Id = 2;

pub(super) enum What {
    Rotate,
    Scale,
    /// the last point count that fitted, and the distance snap kept while the angle is dragged
    Polygon {
        count: f64,
        kept: Option<f64>,
    },
    /// the slider (at its index in the map before), the spacing the circles have now
    Stream {
        k: usize,
        spacing: f64,
    },
    /// the last coordinates applied
    Coords {
        last: (i32, i32),
    },
    MoveNotes,
    Goto,
    Volume,
    Difficulty {
        files: Vec<String>,
    },
    /// its question (`menu`'s ids and the ones here) and how many buttons; `cancel`: the one Esc means (0: none)
    Message {
        id: u32,
        cancel: Id,
    },
    Colour(Picker),
    Setup(Box<song_setup::Setup>),
    Timing(Box<timing_setup::Setup>),
}

/// An open window; `snap`: the map before its changes.
pub(super) struct Open {
    pub form: Form,
    pub what: What,
    pub snap: Option<Snapshot>,
}

impl Open {
    pub(super) fn new(form: Form, what: What) -> Self {
        Self {
            form,
            what,
            snap: None,
        }
    }
    fn modal(&self) -> bool {
        !matches!(
            self.what,
            What::Volume | What::Difficulty { .. } | What::Goto
        )
    }
}

/// What a save goes on to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum After {
    /// Ctrl+S: "Saved Beatmap"
    Shown,
    Exit,
    Test,
    Load(PathBuf),
    /// Song Setup: the file is loaded again
    Reload,
    /// Create a new Difficulty: the new file is loaded, then asks whether to clear the notes
    New,
    Nothing,
}

// the questions asked here (the menu's use their item ids)
pub(super) const SAY: u32 = 1000;
const LEAVE: u32 = 1001;
const TEST: u32 = 1002;
const OVERWRITE: u32 = 1003;
const SWITCH: u32 = 1004;
const CLEAR_COPY: u32 = 1005;
pub(super) const BOOKMARKS: u32 = 1006;
pub(super) const SETUP: u32 = 1007;
pub(super) const SETUP_MODE: u32 = 1008;

pub(super) const OK_ONLY: &[&str] = &["OK"];
pub(super) const OK_CANCEL: &[&str] = &["OK", "Cancel"];
pub(super) const YES_NO: &[&str] = &["Yes", "No"];
pub(super) const YES_NO_CANCEL: &[&str] = &["Yes", "No", "Cancel"];

/// A point turned by `a` degrees about `o` (clockwise on the screen).
fn turned(p: (f32, f32), o: (f32, f32), a: i32) -> (f32, f32) {
    let (s, c) = (a as f64 / 180.0 * std::f64::consts::PI).sin_cos();
    let d = ((p.0 - o.0) as f64, (p.1 - o.1) as f64);
    (
        (d.0 * c - d.1 * s) as f32 + o.0,
        (d.0 * s + d.1 * c) as f32 + o.1,
    )
}

/// Corner `i` of a regular polygon of `n` corners about the middle of the field.
fn corner(radius: f64, n: i32, angle: f64, i: i32) -> (f32, f32) {
    let a = (std::f32::consts::PI * 2.0 / n as f32 * i as f32) as f64 + angle;
    (
        (radius * a.cos()) as f32 + 256.0,
        (radius * a.sin()) as f32 + 192.0,
    )
}

/// The polygon radius whose sides are `len` long, and back.
fn radius_of(len: f64, n: i32) -> f64 {
    len / (2.0 * (std::f64::consts::PI / n as f64).sin())
}
fn side_of(radius: f64, n: i32) -> f64 {
    radius * 2.0 * (std::f64::consts::PI / n as f64).sin()
}

/// The largest radius up to `radius` with every corner in the field: a corner outside brings it back to where its spoke leaves the field.
fn fitting_radius(mut radius: f64, n: i32, angle: f64) -> f64 {
    for i in 0..n {
        let p = corner(radius, n, angle, i);
        if Editor::in_field(p) {
            continue;
        }
        let d = (p.0 - 256.0, p.1 - 192.0);
        // (the side it is past first left / right, then top / bottom)
        let k = if p.0 < 0.0 {
            -256.0 / d.0
        } else if p.0 > 512.0 {
            256.0 / d.0
        } else if p.1 < 0.0 {
            -192.0 / d.1
        } else {
            192.0 / d.1
        };
        let reach = (d.0 * k).hypot(d.1 * k) as f64;
        if reach < radius {
            radius = reach
        }
    }
    radius
}

/// The point `d` px along a path.
fn along(path: &[(f32, f32)], mut d: f32) -> (f32, f32) {
    for w in path.windows(2) {
        let l = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        if d <= l && l > 0.0 {
            let k = d / l;
            return (
                w[0].0 + (w[1].0 - w[0].0) * k,
                w[0].1 + (w[1].1 - w[0].1) * k,
            );
        }
        d -= l;
    }
    *path.last().unwrap_or(&(0.0, 0.0))
}

/// A number of the stream window's divisor list.
const STREAM_DIVISORS: [i32; 6] = [1, 2, 3, 4, 6, 8];

impl Editor {
    // ---- the open windows ----

    /// A window that takes all input is open.
    pub fn modal(&self) -> bool {
        self.forms.iter().any(Open::modal)
    }

    pub(super) fn open(&mut self, form: Form, what: What) {
        if self.drag != DragKind::None {
            self.drag_end()
        }
        self.forms.push(Open::new(form, what));
        self.form_focus = true;
    }

    /// Like `open`, for a window whose changes to the map can be taken back.
    pub(super) fn open_editing(&mut self, form: Form, what: What) {
        self.open(form, what);
        let s = self.snapshot();
        self.forms.last_mut().unwrap().snap = Some(s);
    }

    /// A message box; its answer comes to `boxed` with the button's number.
    pub(super) fn ask(&mut self, title: &str, text: &str, names: &'static [&'static str], id: u32) {
        // (Esc and the close button mean Cancel, or a lone OK; a Yes / No question has neither)
        let cancel = match names.last() {
            Some(&"Cancel") | Some(&"OK") => names.len() as Id,
            _ => 0,
        };
        self.open(
            form::message(title, text, names, cancel),
            What::Message { id, cancel },
        );
    }

    /// A message box with an OK only.
    pub fn say(&mut self, text: &str) {
        self.ask("osu!", text, OK_ONLY, SAY)
    }

    /// A frame's input for the windows: whether they took the mouse and the keyboard.
    pub fn update_forms(&mut self, i: &form::In, out: &mut Out) -> (bool, bool) {
        self.form_mouse = i.mouse;
        self.dpi = i.scale as f32;
        if self.forms.is_empty() {
            self.form_down = i.down;
            return (false, false);
        }
        let press = i.down && !std::mem::replace(&mut self.form_down, i.down);
        let modal = self.forms.iter().rposition(Open::modal);
        // the topmost window that takes all input, else the one under the mouse, else the last used one while it has the keyboard
        let over = self.forms.iter().rposition(|o| o.form.contains(i.mouse));
        if press && modal.is_none() {
            self.form_focus = over.is_some()
        }
        let Some(n) = modal
            .or(over)
            .or(self.form_focus.then(|| self.forms.len() - 1))
        else {
            // (the windows still follow the frame's size)
            for o in &mut self.forms {
                o.form.update(&form::In {
                    mouse: i.mouse,
                    now: i.now,
                    frame: i.frame,
                    scale: i.scale,
                    ..Default::default()
                });
            }
            return (false, false);
        };
        let mut o = self.forms.remove(n);
        let keys = modal.is_some() || self.form_focus;
        let none = form::In::default();
        let evs = o.form.update(&form::In {
            mouse: i.mouse,
            down: i.down && (modal.is_some() || over == Some(n) || o.form.contains(i.mouse)),
            right: i.right,
            wheel: if modal.is_some() || over == Some(n) {
                i.wheel
            } else {
                0.0
            },
            keys: if keys { i.keys.clone() } else { none.keys },
            edits: if keys { i.edits.clone() } else { none.edits },
            shift: i.shift,
            ctrl: i.ctrl,
            now: i.now,
            frame: i.frame,
            scale: i.scale,
            clip: i.clip.clone(),
        });
        let mut closed = false;
        for ev in evs {
            if self.form_event(&mut o, ev, i, out) {
                closed = true;
                break;
            }
        }
        if !closed {
            self.forms.insert(n.min(self.forms.len()), o)
        } else if self.forms.is_empty() {
            self.form_focus = false
        }
        (modal.is_some() || over.is_some(), keys)
    }

    pub fn draw_forms(&self, cv: &mut Canvas) {
        for o in &self.forms {
            o.form.draw(cv)
        }
    }

    /// The map is as `s` has it.
    fn same(&self, s: &Snapshot) -> bool {
        self.objs.len() == s.objs.len()
            && self.objs.iter().zip(&s.objs).all(|(a, b)| a.h == b.h)
            && self.breaks == s.breaks
            && self.settings.bookmarks == s.bookmarks
            && self.bm.timing_points == s.tps
            && self.bm.difficulty.get("SliderMultiplier").copied() == s.sm
            && self.bm.difficulty.get("SliderTickRate").copied() == s.tr
            && self.preview_time() == s.preview
    }

    /// A window's changes become an undo step (none when the map is as it was).
    pub(super) fn keep(&mut self, s: Option<Snapshot>) {
        let Some(s) = s.filter(|s| !self.same(s)) else {
            return;
        };
        self.undo.push(s);
        self.redo.clear();
        self.dirty = true;
    }

    /// One thing happened in a window; true: it closes.
    fn form_event(&mut self, o: &mut Open, ev: Ev, i: &form::In, out: &mut Out) -> bool {
        if let What::Message { id, cancel } = o.what {
            let pick = match ev {
                Ev::Click(b) => b,
                Ev::Cancel if cancel != 0 => cancel,
                _ => return false,
            };
            self.boxed(id, pick as usize, out);
            return true;
        }
        match &mut o.what {
            What::Setup(_) => return self.setup_event(o, ev, i, out),
            What::Timing(_) => return self.timing_setup_event(o, ev, i, out),
            What::Colour(p) => {
                let Some(done) = p.event(&mut o.form, &ev) else {
                    return false;
                };
                if done {
                    let (target, col, custom) = (p.target, p.rgb, p.custom);
                    self.colour_picked(target, col, custom)
                }
                return true;
            }
            _ => {}
        }
        match ev {
            // Cancel: the map as it was (the coordinates: as it was before the last change)
            Ev::Cancel => {
                if let Some(s) = o.snap.take() {
                    if !self.same(&s) {
                        self.restore(s)
                    }
                }
                return true;
            }
            Ev::Click(OK) => {
                if matches!(o.what, What::MoveNotes) {
                    if let Ok(ms) = o.form.text(10).trim().parse::<i32>() {
                        self.move_all_notes(ms)
                    }
                }
                self.keep(o.snap.take());
                return true;
            }
            _ => {}
        }
        match o.what {
            What::Rotate => self.rotate_event(o, &ev),
            What::Scale => self.scale_event(o, &ev),
            What::Polygon { .. } => self.polygon_event(o, &ev),
            What::Stream { .. } => self.stream_event(o, &ev),
            What::Coords { .. } => self.coords_event(o, &ev),
            What::MoveNotes => match ev {
                Ev::Change(10) => {
                    let v = o.form.text(10).trim().parse::<i32>();
                    o.form.enable(OK, v.is_ok());
                    if let Ok(v) = v {
                        o.form.set_val(11, v as f64)
                    }
                }
                Ev::Change(11) => {
                    let t = (o.form.val(11) as i32).to_string();
                    o.form.set_text(10, &t);
                    o.form.enable(OK, true)
                }
                _ => {}
            },
            What::Goto => {
                if let Ev::Change(10) = ev {
                    let t = o.form.text(10).trim().to_string();
                    self.go_to(&t, out)
                }
            }
            What::Volume => {
                if let Ev::Change(id @ (10 | 11)) = ev {
                    let v = o.form.val(id) as i32;
                    o.form.set_text(id + 2, &v.to_string());
                    out.volume = Some((o.form.val(10) as i32, o.form.val(11) as i32));
                }
            }
            What::Difficulty { ref files } => {
                if let Ev::Change(10) = ev {
                    let Some(f) = o.form.sel(10).map(|k| files[k].clone()) else {
                        return false;
                    };
                    let Some(dir) = self.path.parent().filter(|_| {
                        Some(f.as_str()) != self.path.file_name().and_then(|n| n.to_str())
                    }) else {
                        return false;
                    };
                    let to = dir.join(f);
                    if !self.dirty {
                        out.load = Some((to, false))
                    } else if o.form.on(11) {
                        self.save(After::Load(to), out)
                    } else {
                        self.after = Some(After::Load(to));
                        let t = self.l("HitObjectManager_LoadSave_SaveChangesDialog");
                        self.ask("osu!", &t, YES_NO_CANCEL, SWITCH)
                    }
                }
            }
            _ => {}
        }
        false
    }

    /// A message box was answered: `pick` is the button's number (1: the first).
    fn boxed(&mut self, id: u32, pick: usize, out: &mut Out) {
        match id {
            SAY => {}
            LEAVE => match pick {
                1 => self.save(After::Exit, out),
                2 => out.left = true,
                _ => {}
            },
            TEST => {
                if pick == 1 {
                    self.save(After::Test, out)
                }
            }
            OVERWRITE => {
                if let Some(after) = self.after.take() {
                    if pick == 1 {
                        return self.write(after, out);
                    }
                    match after {
                        // (stable says saved all the same, and forgets that there were changes)
                        After::Shown => {
                            self.dirty = false;
                            out.saved = true
                        }
                        After::Reload | After::New => out.load = Some((self.path.clone(), false)),
                        After::Load(_) => self.show_current_difficulty(),
                        _ => {}
                    }
                }
            }
            SWITCH => {
                if let Some(After::Load(to)) = self.after.take() {
                    match pick {
                        1 => self.save(After::Load(to), out),
                        2 => out.load = Some((to, false)),
                        _ => self.show_current_difficulty(),
                    }
                }
            }
            CLEAR_COPY => {
                if pick == 1 {
                    self.objs.clear();
                    self.rebuild();
                    self.save(After::Nothing, out)
                }
            }
            BOOKMARKS => {
                if pick == 1 {
                    self.reset_bookmarks()
                }
            }
            SETUP | SETUP_MODE => {
                if pick == 1 {
                    self.setup_confirmed(id == SETUP_MODE, out)
                }
            }
            _ => {
                if pick == 1 {
                    self.answered(id, out)
                }
            }
        }
    }

    // ---- saving, leaving ----

    /// The file name the metadata gives the map: "Artist - Title (Creator) [Version].osu" (the audio file's name without an artist).
    fn file_name(&self) -> String {
        let m = |k: &str| self.bm.metadata.get(k).map_or("", |v| v.as_str());
        let part = |v: &str, a: &str, b: &str| {
            if v.is_empty() {
                String::new()
            } else {
                format!(" {a}{v}{b}")
            }
        };
        let base =
            osm_beatmap::storyboard::osb_name(m("Artist"), m("Title"), "", &self.audio_stem());
        let tail = part(m("Creator"), "(", ")") + &part(m("Version"), "[", "]");
        let tail: String = tail
            .chars()
            .filter(|c| {
                !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    && !c.is_control()
            })
            .collect();
        format!("{}{tail}.osu", base.trim_end_matches(".osb"))
    }

    pub(super) fn audio_stem(&self) -> String {
        let audio = self
            .bm
            .general
            .get("AudioFilename")
            .map_or("", |a| a.trim());
        std::path::Path::new(audio)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned())
    }

    pub(super) fn osb_name(&self) -> String {
        let m = |k: &str| self.bm.metadata.get(k).map_or("", |v| v.as_str());
        osm_beatmap::storyboard::osb_name(m("Artist"), m("Title"), m("Creator"), &self.audio_stem())
    }

    /// Save the map, then go on to `after`. A file name that no longer fits the metadata changes with it, asking before it takes
    /// another file's place.
    pub(super) fn save(&mut self, after: After, out: &mut Out) {
        // (what is really in the folder now: nothing may be overwritten unasked)
        osm_assets::forget_listings();
        let name = self.file_name();
        let here = self
            .path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
        let moves = after == After::New || name.to_lowercase() != here;
        if moves
            && self
                .path
                .parent()
                .and_then(|d| crate::storyboard::find_ci(d, &name))
                .is_some()
        {
            self.after = Some(after);
            let t = self.l("HitObjectManager_LoadSave_FileAlreadyExistsDialog");
            return self.ask("osu!", &t, YES_NO, OVERWRITE);
        }
        self.write(after, out);
    }

    /// Write the file (through a temporary one, so a failed write leaves the old one).
    fn write(&mut self, after: After, out: &mut Out) {
        let text = self.save_text();
        let (name, old) = (self.file_name(), self.path.clone());
        let here = old
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let dir = old
            .parent()
            .unwrap_or(std::path::Path::new(""))
            .to_path_buf();
        let moves = after == After::New || name.to_lowercase() != here.to_lowercase();
        let to = if moves {
            crate::storyboard::find_ci(&dir, &name).unwrap_or_else(|| dir.join(&name))
        } else {
            old.clone()
        };
        let tmp = to.with_extension("osu.tmp");
        if let Err(e) = std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &to)) {
            let _ = std::fs::remove_file(&tmp);
            out.failed = Some(format!(
                "Unable to write to file {} ({e})",
                to.file_name().unwrap_or_default().to_string_lossy()
            ));
            if let After::Load(_) = after {
                self.show_current_difficulty()
            }
            return;
        }
        if moves && after != After::New {
            let _ = std::fs::remove_file(&old);
        }
        osm_assets::forget_listings();
        // the storyboard file's name follows the metadata too (stable writes it under the new one)
        let osb = self.osb_name();
        if let Some(from) = crate::storyboard::find_ci(&dir, &self.osb)
            .filter(|_| self.osb != osb && crate::storyboard::find_ci(&dir, &osb).is_none())
        {
            let _ = std::fs::copy(from, dir.join(&osb));
        }
        self.osb = osb;
        self.path = to;
        self.saved(text);
        match after {
            After::Shown => out.saved = true,
            After::Exit => out.left = true,
            After::Test => out.test = true,
            After::Load(p) => out.load = Some((p, false)),
            After::Reload => out.load = Some((self.path.clone(), false)),
            After::New => out.load = Some((self.path.clone(), true)),
            After::Nothing => {}
        }
    }

    /// Leave the editor: unsaved changes ask first (Yes / No / Cancel).
    pub fn leave(&mut self, out: &mut Out) {
        if self.modal() {
            return;
        }
        if !self.dirty {
            out.left = true;
            return;
        }
        let t = self.l("HitObjectManager_LoadSave_SaveChangesDialog");
        self.ask("osu!", &t, YES_NO_CANCEL, LEAVE);
    }

    /// The test play (F5): not without objects or a timing point; unsaved changes are saved first, asking.
    pub(super) fn start_test(&mut self, out: &mut Out) {
        if self.objs.is_empty() || self.modal() {
            return;
        }
        if self.playing {
            self.toggle_pause(out)
        }
        self.finish_placement();
        if self.beat_length() <= 0.0 {
            let t = self.l("EditorControl_OneSectionRequiredWarning");
            return self.say(&t);
        }
        // inherited points before the first timing point go
        while self
            .bm
            .timing_points
            .first()
            .is_some_and(|p| !p.uninherited)
        {
            self.bm.timing_points.remove(0);
        }
        if !self.dirty {
            out.test = true;
            return;
        }
        let t = self.l("HitObjectManager_LoadSave_TestModeDirtyDialog");
        self.ask("osu!", &t, OK_CANCEL, TEST);
    }

    /// The editor of a file loaded in place of `old`: the open windows and the mode stay (`new_copy`: a new difficulty was just made
    /// from the map, which asks whether to clear its notes).
    pub fn take_over(&mut self, old: Editor, new_copy: bool) {
        let mode = if self.mode == Mode::Timing {
            Mode::Timing
        } else {
            old.mode
        };
        let mut forms = old.forms;
        forms.append(&mut self.forms);
        (self.forms, self.form_focus, self.form_down) = (forms, old.form_focus, old.form_down);
        self.enter_mode(mode);
        self.show_current_difficulty();
        if new_copy && !self.objs.is_empty() {
            let t = self.l("Editor_FileOperations_SaveAsDialog");
            self.ask("osu!", &t, YES_NO, CLEAR_COPY)
        }
    }

    // ---- Difficulty Selection ----

    /// Ctrl+O: the difficulties of the folder by star rating; picking one opens it.
    pub(super) fn open_difficulty(&mut self) {
        if let Some(k) = self
            .forms
            .iter()
            .position(|o| matches!(o.what, What::Difficulty { .. }))
        {
            let o = self.forms.remove(k);
            self.forms.push(o);
            self.form_focus = true;
            return;
        }
        let Some(dir) = self.path.parent() else {
            return;
        };
        let mut list: Vec<(f64, String, String)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.to_lowercase().ends_with(".osu"))
            .map(|n| {
                match std::fs::read(dir.join(&n))
                    .map(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)))
                {
                    Ok(bm) => {
                        use osm_beatmap::stars;
                        let s = match bm
                            .general
                            .get("Mode")
                            .and_then(|m| m.trim().parse::<i32>().ok())
                        {
                            Some(1) => stars::taiko(&bm, 0),
                            Some(2) => stars::catch(&bm, 0, 480, 4),
                            Some(3) => stars::mania(&bm, 0),
                            _ => stars::osu(&bm, 0, 480),
                        };
                        (
                            s,
                            bm.metadata.get("Version").cloned().unwrap_or_default(),
                            n,
                        )
                    }
                    Err(_) => (10.0, format!("?NEW? {n}"), n),
                }
            })
            .collect();
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
        let mut f = Form::new("Difficulty Selection", 179.0, 166.0);
        f.label(4.0, 2.0, "Available Difficulties:");
        f.add(
            10,
            Ctl::List {
                items: list.iter().map(|d| d.1.clone()).collect(),
                sel: None,
                top: 0,
            },
            [7.0, 20.0, 165.0, 116.0],
            "",
        );
        f.check(11, 7.0, 142.0, false, "Save without prompting");
        f.pos = Some((2.0, 24.0));
        f.focus(10);
        self.open(
            f,
            What::Difficulty {
                files: list.into_iter().map(|d| d.2).collect(),
            },
        );
        self.show_current_difficulty();
    }

    /// The file picked to be opened can't be.
    pub fn load_failed(&mut self) {
        self.say("Cannot load this file!");
        self.show_current_difficulty()
    }

    /// The difficulty list shows the map being edited.
    fn show_current_difficulty(&mut self) {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        for o in &mut self.forms {
            if let What::Difficulty { files } = &o.what {
                let k = files.iter().position(|f| Some(f) == name.as_ref());
                o.form.set_sel(10, k);
                if let Some(k) = k {
                    o.form.ensure_visible(10, k)
                }
            }
        }
    }

    pub(super) fn close_difficulty(&mut self) -> bool {
        let n = self.forms.len();
        self.forms
            .retain(|o| !matches!(o.what, What::Difficulty { .. }));
        n != self.forms.len()
    }

    // ---- turning and scaling the selection ----

    /// Every selected object's points through `f` (cut to whole units, as they are saved); `relength`: sliders get a new length.
    fn map_selection(&mut self, relength: bool, f: impl Fn((f32, f32)) -> (f32, f32)) {
        for k in self.selected() {
            let g = |p: (i32, i32)| {
                let q = f((p.0 as f32, p.1 as f32));
                (q.0 as i32, q.1 as i32)
            };
            if let Kind::Slider { .. } = self.objs[k].h.kind {
                let cp: Vec<_> = self.control_points(k).into_iter().map(g).collect();
                self.set_control_points(k, &cp);
                if let Kind::Slider { length, .. } = &mut self.objs[k].h.kind {
                    if relength {
                        *length = 0.0
                    }
                }
                self.update_slider(k, None);
            } else {
                let h = &mut self.objs[k].h;
                (h.x, h.y) = g((h.x, h.y))
            }
        }
        self.rebuild();
    }

    /// The middle of the field, or of the selected objects' positions.
    fn origin(&self, field: bool) -> (f32, f32) {
        let sel = self.selected();
        if field || sel.is_empty() {
            return (256.0, 192.0);
        }
        let sum = sel.iter().fold((0.0, 0.0), |a, &k| {
            (a.0 + self.objs[k].h.x as f32, a.1 + self.objs[k].h.y as f32)
        });
        (sum.0 / sel.len() as f32, sum.1 / sel.len() as f32)
    }

    pub(super) fn open_rotate(&mut self) {
        if self.mode != Mode::Compose || self.selected().is_empty() {
            return;
        }
        let mut f = Form::new("Rotate by", 297.0, 201.0);
        f.label(22.0, 11.0, "Enter an angle to rotate by:");
        f.track(11, [20.0, 30.0, 174.0, 42.0], 0, (-180, 180), 45);
        f.text_box(10, 200.0, 31.0, 48.0, "0");
        f.label(250.0, 32.0, "°");
        f.group(0, [12.0, 76.0, 132.0, 73.0], "Direction", |f| {
            f.radio(12, 15.0, 20.0, true, "Clockwise");
            f.radio(13, 15.0, 41.0, false, "Anti-Clockwise")
        });
        f.group(0, [154.0, 76.0, 134.0, 73.0], "Origin", |f| {
            f.radio(14, 15.0, 20.0, true, "Playfield Centre");
            f.radio(15, 15.0, 41.0, false, "Selection Centre")
        });
        f.button(OK, [12.0, 155.0, 182.0, 34.0], "OK");
        f.button(CANCEL, [202.0, 155.0, 86.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(10);
        self.open_editing(f, What::Rotate);
    }

    fn rotate_event(&mut self, o: &mut Open, ev: &Ev) {
        let Ev::Change(id) = ev else { return };
        if *id == 11 {
            let t = (o.form.val(11) as i32).to_string();
            o.form.set_text(10, &t)
        }
        let angle = o.form.text(10).trim().parse::<i32>();
        o.form.enable(OK, angle.is_ok());
        let Ok(a) = angle else { return };
        if *id == 10 && (-180..=180).contains(&a) {
            o.form.set_val(11, a as f64)
        }
        self.restore(o.snap.clone().unwrap());
        let at = self.origin(o.form.on(14));
        let a = if o.form.on(13) { -a } else { a };
        self.map_selection(false, |p| turned(p, at, a));
    }

    /// The largest factor that keeps the selection in the field (about its middle).
    fn max_scale(&self) -> Option<f32> {
        let (mut lo, mut hi) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        for k in self.selected() {
            let o = &self.objs[k].h;
            let end = self.scene.objs[k]
                .slider
                .as_ref()
                .map(|s| *s.path.last().unwrap());
            for p in std::iter::once((o.x as f32, o.y as f32)).chain(end) {
                let d = (p.0 - 256.0, p.1 - 192.0);
                lo = (lo.0.min(d.0), lo.1.min(d.1));
                hi = (hi.0.max(d.0), hi.1.max(d.1))
            }
        }
        let sides = [(-256.0, lo.0), (256.0, hi.0), (-192.0, lo.1), (192.0, hi.1)];
        sides
            .into_iter()
            .filter(|s| s.1 != 0.0)
            .map(|s| s.0 / s.1)
            .reduce(f32::min)
    }

    pub(super) fn open_scale(&mut self) {
        if self.mode != Mode::Compose || self.selected().is_empty() {
            return;
        }
        let max = self.max_scale().unwrap_or(5.0).max(1.0);
        let mut f = Form::new("Scale by", 268.0, 198.0);
        f.label(14.0, 9.0, "Scale the selected objects’ spacing by:");
        f.track(
            11,
            [12.0, 28.0, 174.0, 45.0],
            1000,
            (500, (max * 1000.0) as i32),
            100,
        );
        f.text_box(10, 192.0, 29.0, 48.0, "1.000");
        f.label(242.0, 30.0, "×");
        f.group(0, [12.0, 73.0, 144.0, 73.0], "Origin", |f| {
            f.radio(14, 10.0, 20.0, true, "Playfield Centre");
            f.radio(15, 10.0, 41.0, false, "Selection Centre")
        });
        f.group(0, [162.0, 73.0, 94.0, 73.0], "Apply to", |f| {
            f.check(16, 9.0, 20.0, true, "X-axis");
            f.check(17, 9.0, 42.0, true, "Y-axis");
        });
        f.button(OK, [12.0, 152.0, 144.0, 34.0], "OK");
        f.button(CANCEL, [162.0, 152.0, 95.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(10);
        self.open_editing(f, What::Scale);
    }

    fn scale_event(&mut self, o: &mut Open, ev: &Ev) {
        let f = &mut o.form;
        match ev {
            Ev::Change(10) => {
                let Ok(v) = f.text(10).trim().parse::<f32>() else {
                    return;
                };
                if !v.is_finite() {
                    return;
                }
                f.set_val(11, (v.clamp(0.0, 1000.0) * 1000.0).trunc() as f64)
            }
            Ev::Change(11) => {
                let t = format!("{:.3}", f.val(11) as f32 * 0.001);
                f.set_text(10, &t)
            }
            Ev::Change(16 | 17) => {
                let on = f.on(16) || f.on(17);
                f.enable(OK, on)
            }
            Ev::Change(_) => {}
            _ => return,
        }
        let k = f.val(11) as f32 * 0.001;
        let (kx, ky) = (
            if f.on(16) { k } else { 1.0 },
            if f.on(17) { k } else { 1.0 },
        );
        let field = f.on(14);
        self.restore(o.snap.clone().unwrap());
        let at = self.origin(field);
        self.map_selection(true, |p| {
            (p.0 * kx + at.0 * (1.0 - kx), p.1 * ky + at.1 * (1.0 - ky))
        });
    }

    // ---- new circles ----

    /// The time of the editor, its snap step (ms, without slider velocity) and what `1×` distance snap is in px over it.
    fn snap_step(&self) -> (i32, f64, f64) {
        let t = self.snapped_now();
        let step = beat_length_at(self.tps(), t as f64, false) / self.divisor as f64;
        (t, step, self.velocity(self.time) * step)
    }

    /// A selected circle, in place of what starts at the same time.
    fn put_circle(&mut self, at: (f32, f32), time: i32, nc: bool, hitsound: i32) {
        self.objs.retain(|o| o.h.time != time);
        let id = self.new_obj(HitObject {
            x: at.0 as i32,
            y: at.1 as i32,
            time,
            new_combo: nc,
            file_new_combo: nc,
            combo_skip: 0,
            hitsound,
            sample: Sample::default(),
            kind: Kind::Circle,
        });
        if let Some(k) = self.idx(id) {
            self.objs[k].sel = true
        }
    }

    pub(super) fn open_polygon(&mut self) {
        if self.mode != Mode::Compose {
            return;
        }
        self.change_tool(Tool::Select);
        let mut f = Form::new("Polygonal Circle Creation", 349.0, 213.0);
        f.label(
            15.0,
            13.0,
            "Try smaller distance snap if you need more points",
        );
        f.label(12.0, 45.0, "Distance snap");
        f.add(
            20,
            Ctl::Label {
                style: form::Style::Regular,
                right: false,
                wrap: false,
                red: false,
            },
            [110.0, 46.0, 0.0, 15.0],
            "",
        );
        f.track(10, [138.0, 40.0, 205.0, 45.0], 10, (1, 60), 5);
        f.label(12.0, 81.0, "Offset angle");
        f.add(
            21,
            Ctl::Label {
                style: form::Style::Regular,
                right: false,
                wrap: false,
                red: false,
            },
            [110.0, 81.0, 0.0, 15.0],
            "0°",
        );
        f.track(11, [138.0, 77.0, 205.0, 45.0], 0, (0, 180), 45);
        f.label(27.0, 127.0, "Repeat");
        f.num(12, 76.0, 124.0, 62.0, 1.0, (1.0, 10.0), 1.0, 0);
        f.label(186.0, 127.0, "Points");
        f.num(13, 253.0, 125.0, 77.0, 3.0, (3.0, 100.0), 1.0, 0);
        f.button(OK, [10.0, 163.0, 226.0, 34.0], "OK");
        f.button(CANCEL, [242.0, 163.0, 95.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(13);
        self.open_editing(
            f,
            What::Polygon {
                count: 3.0,
                kept: None,
            },
        );
        self.select_none();
        let mut o = self.forms.pop().unwrap();
        let ds = self.distance_spacing;
        self.polygon_ds(&mut o.form, ds);
        self.make_polygon(&mut o);
        self.forms.push(o);
    }

    /// The distance snap slider at `ds`, no further than the field lets the polygon grow.
    fn polygon_ds(&self, f: &mut Form, ds: f64) {
        let (_, _, unit) = self.snap_step();
        let (n, angle) = (f.val(13) as i32, f.val(11).to_radians());
        let most = if unit > 0.0 {
            side_of(fitting_radius(radius_of(ds * unit, n), n, angle), n) / unit
        } else {
            ds
        };
        f.set_val(10, (most * 10.0 + 1e-6).min(ds * 10.0).trunc());
        let v = f.val(10) / 10.0;
        f.set_text(20, &format!("{v:.1}×"));
    }

    fn make_polygon(&mut self, o: &mut Open) {
        let f = &o.form;
        let (n, repeat, angle, ds) = (
            f.val(13) as i32,
            f.val(12) as i32,
            f.val(11).to_radians(),
            f.val(10) / 10.0,
        );
        if let What::Polygon { count, .. } = &mut o.what {
            *count = n as f64
        }
        // (the new combo toggle and the sounds as they were when the window opened)
        let toggles = self.toggles;
        self.restore(o.snap.clone().unwrap());
        for x in &mut self.objs {
            x.set_sel(false)
        }
        let (mut t, step, unit) = self.snap_step();
        let radius = radius_of(ds * unit, n);
        let (nc, sound, spinner) = (toggles[NEW_COMBO], self.sound(), self.last_was_spinner());
        for i in 1..=n * repeat {
            self.put_circle(
                corner(radius, n, angle, i),
                t,
                spinner || (i == 1 && nc),
                sound,
            );
            t = self.snap((t as f64 + step) as i32 as f64);
        }
        self.rebuild();
    }

    fn polygon_event(&mut self, o: &mut Open, ev: &Ev) {
        match ev {
            Ev::Change(10) => {
                let ds = o.form.val(10) / 10.0;
                self.polygon_ds(&mut o.form, ds);
                self.make_polygon(o)
            }
            Ev::Change(11) => {
                let now = o.form.val(10) / 10.0;
                let What::Polygon { kept, .. } = &mut o.what else {
                    return;
                };
                let ds = *kept.get_or_insert(now);
                self.polygon_ds(&mut o.form, ds);
                let t = format!("{}°", o.form.val(11) as i32);
                o.form.set_text(21, &t);
                self.make_polygon(o);
            }
            Ev::Release(11) => {
                if let What::Polygon { kept, .. } = &mut o.what {
                    *kept = None
                }
            }
            Ev::Change(12) => self.make_polygon(o),
            Ev::Change(13) => {
                let n = o.form.val(13) as i32;
                let r = radius_of(o.form.val(10) / 10.0 * self.snap_step().2, n);
                // a count that doesn't fit is refused
                if (0..n).all(|i| Self::in_field(corner(r, n, o.form.val(11).to_radians(), i))) {
                    self.make_polygon(o)
                } else if let What::Polygon { count, .. } = o.what {
                    o.form.set_val(13, count)
                }
            }
            _ => {}
        }
    }

    pub(super) fn open_stream(&mut self) {
        let sel = self.selected();
        let Some(&k) = sel.first().filter(|&&k| {
            self.mode == Mode::Compose
                && sel.len() == 1
                && matches!(self.objs[k].h.kind, Kind::Slider { .. })
        }) else {
            return;
        };
        let mut f = Form::new("Convert to stream", 310.0, 184.0);
        f.radio(10, 12.0, 12.0, false, "By object count");
        f.track(12, [125.0, 7.0, 104.0, 45.0], 5, (1, 17), 4)
            .enabled = false;
        f.num(13, 236.0, 12.0, 50.0, 5.0, (1.0, 100.0), 1.0, 0)
            .enabled = false;
        f.radio(11, 12.0, 57.0, true, "By distance snap");
        f.track(14, [125.0, 52.0, 104.0, 45.0], 100, (10, 500), 50);
        f.num(15, 236.0, 57.0, 50.0, 1.0, (0.1, 9.0), 0.1, 2);
        f.label(286.0, 54.0, "x");
        f.label(130.0, 104.0, "Beat snap divisor:");
        f.add(
            16,
            Ctl::Domain {
                items: STREAM_DIVISORS.iter().map(|d| format!("1/{d}")).collect(),
                sel: if matches!(self.divisor, 3 | 6) { 2 } else { 3 },
            },
            [236.0, 102.0, 50.0, 23.0],
            "",
        );
        f.button(OK, [12.0, 138.0, 170.0, 34.0], "OK");
        f.button(CANCEL, [188.0, 138.0, 110.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(15);
        self.open_editing(f, What::Stream { k, spacing: 0.0 });
        let mut o = self.forms.pop().unwrap();
        self.make_stream(&mut o);
        self.forms.push(o);
    }

    fn stream_event(&mut self, o: &mut Open, ev: &Ev) {
        let f = &mut o.form;
        match ev {
            Ev::Change(10 | 11) => {
                let by_count = f.on(10);
                for id in [12, 13] {
                    f.enable(id, by_count)
                }
                for id in [14, 15] {
                    f.enable(id, !by_count)
                }
            }
            Ev::Change(12) => {
                let v = f.val(12);
                f.set_val(13, v)
            }
            Ev::Change(13) => {
                let v = f.val(13);
                f.set_val(12, v)
            }
            Ev::Change(14) => {
                let v = f.val(14);
                f.set_val(15, v * 0.01)
            }
            Ev::Change(15) => {
                let v = f.val(15);
                f.set_val(14, (v * 100.0 + 1e-6).trunc())
            }
            Ev::Change(16) => {}
            _ => return,
        }
        self.make_stream(o);
    }

    /// Circles along the slider in its place.
    fn make_stream(&mut self, o: &mut Open) {
        let (Some(snap), What::Stream { k, spacing }) = (&o.snap, &mut o.what) else {
            return;
        };
        let h = snap.objs[*k].h.clone();
        let Kind::Slider { length, .. } = h.kind else {
            return;
        };
        let f = &o.form;
        let step = beat_length_at(&snap.tps, h.time as f64, false)
            / STREAM_DIVISORS[f.sel(16).unwrap_or(3)] as f64;
        let (n, gap) = if f.on(10) {
            let n = f.val(13) as i32;
            (n, length / (n - 1).max(1) as f64)
        } else {
            let gap = self.velocity(h.time as f64) * step * f.val(15);
            (((length + 1.0) / gap) as i32 + 1, gap)
        };
        // (the same spacing leaves them as they are, even with another divisor; no more than fit in the song)
        if gap == *spacing || n == 0 || !gap.is_finite() || n > 100_000 {
            return;
        }
        *spacing = gap;
        let k = *k;
        self.restore(snap.clone());
        let path = self
            .scene
            .objs
            .get(k)
            .and_then(|s| s.slider.as_ref())
            .map_or(vec![(h.x as f32, h.y as f32)], |s| s.path.clone());
        self.objs.remove(k);
        for x in &mut self.objs {
            x.set_sel(false)
        }
        for i in 0..n {
            self.put_circle(
                along(&path, (gap * i as f64) as f32),
                (h.time as f64 + step * i as f64) as i32,
                i == 0 && h.new_combo,
                0,
            )
        }
        self.rebuild();
        self.sync_toggles();
    }

    // ---- coordinates, times, volume ----

    /// The coordinate text was clicked: the selected notes' place, typed.
    pub(super) fn open_coords(&mut self, out: &mut Out) {
        let sel = self.selected();
        let Some(&first) = sel.first() else {
            out.big = Some((self.l("EditorModeCompose_SelectNotesMessage"), 1000.0));
            return;
        };
        let one = sel.len() == 1;
        let mut f = Form::new("Coordinate ", 282.0, 128.0);
        f.label(12.0, 9.0, "Move note(s) to...");
        f.label(12.0, 35.0, "X:");
        f.num(
            10,
            33.0,
            33.0,
            98.0,
            0.0,
            (if one { 0.0 } else { -512.0 }, 512.0),
            1.0,
            0,
        );
        f.label(150.0, 35.0, "Y:");
        f.num(
            11,
            171.0,
            33.0,
            98.0,
            0.0,
            (if one { 0.0 } else { -384.0 }, 384.0),
            1.0,
            0,
        );
        f.check(12, 15.0, 63.0, !one, "Relative movement");
        f.button(OK, [13.0, 90.0, 152.0, 32.0], "OK");
        f.button(CANCEL, [171.0, 90.0, 98.0, 32.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(10);
        self.open(f, What::Coords { last: (0, 0) });
        if one {
            // stable fills in Y, then X, and each moves the note: Cancel takes back the second move only, leaving it at the left edge
            let (x, y) = (self.objs[first].h.x, self.objs[first].h.y);
            let mut o = self.forms.pop().unwrap();
            if y != 0 {
                o.form.set_val(11, y as f64);
                self.move_to_coords(&mut o)
            }
            if x != 0 {
                o.form.set_val(10, x as f64);
                self.move_to_coords(&mut o)
            }
            self.forms.push(o);
        }
    }

    fn coords_event(&mut self, o: &mut Open, ev: &Ev) {
        match ev {
            Ev::Change(12) => {
                let rel = o.form.on(12);
                let (x, y) = (o.form.val(10), o.form.val(11));
                o.form.set_range(10, if rel { -512.0 } else { 0.0 }, 512.0);
                o.form.set_range(11, if rel { -384.0 } else { 0.0 }, 384.0);
                if (x, y) != (o.form.val(10), o.form.val(11)) {
                    self.move_to_coords(o)
                }
            }
            Ev::Change(_) => self.move_to_coords(o),
            _ => {}
        }
    }

    /// Each change is an undo step of its own.
    fn move_to_coords(&mut self, o: &mut Open) {
        self.keep(o.snap.take());
        o.snap = Some(self.snapshot());
        let (x, y, rel) = (o.form.val(10) as i32, o.form.val(11) as i32, o.form.on(12));
        let What::Coords { last } = &mut o.what else {
            return;
        };
        let by = (x - last.0, y - last.1);
        *last = (x, y);
        for k in self.selected() {
            let h = &self.objs[k].h;
            let d = if rel { by } else { (x - h.x, y - h.y) };
            let moved: Vec<(i32, i32)> = if let Kind::Slider { .. } = h.kind {
                self.control_points(k)
            } else {
                vec![(h.x, h.y)]
            }
            .iter()
            .map(|p| (p.0 + d.0, p.1 + d.1))
            .collect();
            if let Kind::Slider { .. } = self.objs[k].h.kind {
                self.set_control_points(k, &moved)
            } else {
                (self.objs[k].h.x, self.objs[k].h.y) = moved[0]
            }
        }
        self.rebuild();
    }

    pub(super) fn open_move_notes(&mut self) {
        let mut f = Form::new("Move all notes...", 309.0, 127.0);
        f.label(9.0, 9.0, "Enter the number of milliseconds to shift by:");
        let t = f.track(11, [7.0, 28.0, 174.0, 45.0], 0, (-60000, 60000), 5000);
        if let Ctl::Track { large, .. } = &mut t.kind {
            *large = 45
        }
        f.text_box(10, 187.0, 29.0, 83.0, "0");
        f.label(274.0, 33.0, "ms");
        f.button(OK, [12.0, 81.0, 169.0, 34.0], "OK");
        f.button(CANCEL, [187.0, 81.0, 110.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(10);
        self.open_editing(f, What::MoveNotes);
    }

    /// Every object `ms` later, within the song; the breaks are made anew.
    fn move_all_notes(&mut self, ms: i32) {
        for k in 0..self.objs.len() {
            let t = self.objs[k].h.time;
            let to = t.saturating_add(ms).max(0).min(self.audio_len as i32);
            self.shift_time(k, to - t)
        }
        self.breaks.clear();
        self.rebuild();
        self.refill_breaks();
    }

    /// The time text was clicked: "Jump to time".
    pub(super) fn open_goto(&mut self, at: (f32, f32)) {
        if self.forms.iter().any(|o| matches!(o.what, What::Goto)) {
            return;
        }
        let t = self.time as i32;
        let mut f = Form::new("Jump to time: [mm:ss:ms] (combonumbers,...)", 311.0, 47.0);
        f.text_box(10, 12.0, 12.0, 287.0, &form_time(t));
        f.button(OK, [-200.0, 0.0, 1.0, 1.0], "");
        f.accept = OK;
        f.pos = Some((at.0, at.1 - 78.0));
        f.focus(10);
        self.open(f, What::Goto);
    }

    /// What was typed there (or linked to): a time in ms, "mm:ss(:ms)", or "mm:ss:ms (1,2,3)" with the combo numbers of the notes from
    /// there on, which get selected.
    pub(super) fn go_to(&mut self, link: &str, out: &mut Out) {
        if self.playing {
            self.toggle_pause(out)
        }
        let mut seek = |t: i32, len: f64| out.seek = Some((t as f64).clamp(0.0, len));
        if let Ok(t) = link.parse::<i32>() {
            return seek(t, self.audio_len);
        }
        let Some(open) = link.find('(').filter(|&p| p > 0) else {
            let parts: Option<Vec<i32>> = link
                .replace('-', "")
                .trim()
                .split(':')
                .map(|p| p.trim().parse().ok())
                .collect();
            if let Some(p) = parts.filter(|p| matches!(p.len(), 2 | 3)) {
                seek(
                    (p[0].saturating_mul(60000))
                        .saturating_add(p[1].saturating_mul(1000))
                        .saturating_add(p.get(2).copied().unwrap_or(0)),
                    self.audio_len,
                )
            }
            return;
        };
        let n = |r: std::ops::Range<usize>| link.get(r).and_then(|s| s.parse::<i32>().ok());
        let bad = self.l("Editor_FileOperations_InvalidFormat");
        let (Some(m), Some(s), Some(ms)) = (n(0..2), n(3..5), n(6..9)) else {
            out.failed = Some(bad);
            return;
        };
        let t = m * 60000 + s * 1000 + ms - 20;
        let first = self.objs.iter().position(|o| o.h.time > t);
        let (Some(first), Some(close)) = (first, link.find(')')) else {
            return seek(t + 20, self.audio_len);
        };
        seek(self.objs[first].h.time, self.audio_len);
        self.select_none();
        self.change_mode(Mode::Compose);
        let numbers: Option<Vec<usize>> = link
            .get(open + 1..close)
            .unwrap_or("")
            .split(',')
            .map(|c| c.trim().parse().ok())
            .collect();
        let Some(numbers) = numbers else {
            out.failed = Some(bad);
            return;
        };
        if numbers.len() == 1 {
            return self.select(first);
        }
        // the notes from there on, each taken when its combo number is the next one of the list
        let mut next = numbers.into_iter().peekable();
        for k in first..self.objs.len() {
            if next.peek() == Some(&(self.scene.objs[k].combo_no as usize)) {
                self.select(k);
                next.next();
            }
        }
    }

    /// View > Volume.
    pub(super) fn open_volume(&mut self) {
        let mut f = Form::new("Volume", 324.0, 89.0);
        let label = || Ctl::Label {
            style: form::Style::Regular,
            right: false,
            wrap: false,
            red: false,
        };
        for (k, (name, x, y, v)) in [
            ("Music", 8.0, 12.0, self.env.volumes.0),
            ("Sample", 7.0, 47.0, self.env.volumes.1),
        ]
        .into_iter()
        .enumerate()
        {
            f.label(x, y + 5.0, name);
            f.track(10 + k as Id, [51.0, y, 240.0, 45.0], v, (0, 100), 0);
            f.add(
                12 + k as Id,
                label(),
                [296.0, y + 5.0, 0.0, 15.0],
                &v.to_string(),
            );
        }
        f.focus(10);
        self.open(f, What::Volume);
    }

    /// The colour window for the colour button `target` of the window under it.
    pub(super) fn open_colour(&mut self, target: Id, col: [u8; 3], custom: [[u8; 3]; 16]) {
        let (p, f) = Picker::new(target, col, custom);
        self.open(f, What::Colour(p));
    }
}

/// "mm:ss:ms" as the editor's clock shows it.
pub(super) fn form_time(t: i32) -> String {
    if t >= 0 {
        format!("{:02}:{:02}:{:03}", t / 60000, t % 60000 / 1000, t % 1000)
    } else {
        format!(
            "-{:02}:{:02}:{:03}",
            -t / 60000,
            -t % 60000 / 1000,
            -t % 1000
        )
    }
}

// ---- the colour window ----

/// Windows' basic colours, row by row.
const BASIC: [u32; 48] = [
    0xFF8080, 0xFFFF80, 0x80FF80, 0x00FF80, 0x80FFFF, 0x0080FF, 0xFF80C0, 0xFF80FF, 0xFF0000,
    0xFFFF00, 0x80FF00, 0x00FF40, 0x00FFFF, 0x0080C0, 0x8080C0, 0xFF00FF, 0x804040, 0xFF8040,
    0x00FF00, 0x008080, 0x004080, 0x8080FF, 0x800040, 0xFF0080, 0x800000, 0xFF8000, 0x008000,
    0x008040, 0x0000FF, 0x0000A0, 0x800080, 0x8000FF, 0x400000, 0x804000, 0x004000, 0x004040,
    0x000080, 0x000040, 0x400040, 0x400080, 0x000000, 0x808000, 0x808040, 0x808080, 0x408080,
    0xC0C0C0, 0x400040, 0xFFFFFF,
];

/// Hue, saturation and luminosity 0..=240 (Windows').
fn to_hls(c: [u8; 3]) -> (i32, i32, i32) {
    let [r, g, b] = c.map(|v| v as i32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = ((max + min) * 240 + 255) / 510;
    if max == min {
        return (160, 0, l);
    }
    let d = max - min;
    let s = if l <= 120 {
        (d * 240 + (max + min) / 2) / (max + min)
    } else {
        (d * 240 + (510 - max - min) / 2) / (510 - max - min)
    };
    let part = |v: i32| ((max - v) * 40 + d / 2) / d;
    let h = if r == max {
        part(b) - part(g)
    } else if g == max {
        80 + part(r) - part(b)
    } else {
        160 + part(g) - part(r)
    };
    (h.rem_euclid(240), s, l)
}

fn from_hls(h: i32, s: i32, l: i32) -> [u8; 3] {
    if s == 0 {
        return [(l * 255 / 240) as u8; 3];
    }
    let m2 = if l <= 120 {
        (l * (240 + s) + 120) / 240
    } else {
        l + s - (l * s + 120) / 240
    };
    let m1 = 2 * l - m2;
    let part = |h: i32| {
        let h = h.rem_euclid(240);
        let v = if h < 40 {
            m1 + ((m2 - m1) * h + 20) / 40
        } else if h < 120 {
            m2
        } else if h < 160 {
            m1 + ((m2 - m1) * (160 - h) + 20) / 40
        } else {
            m1
        };
        ((v * 255 + 120) / 240).clamp(0, 255) as u8
    };
    [part(h + 80), part(h), part(h - 80)]
}

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// The colour window's state: what it was opened for, the colour, its hue / saturation / luminosity, the custom colours and the next to fill.
pub(super) struct Picker {
    pub target: Id,
    pub rgb: [u8; 3],
    hls: (i32, i32, i32),
    pub custom: [[u8; 3]; 16],
    slot: usize,
}

impl Picker {
    fn new(target: Id, col: [u8; 3], custom: [[u8; 3]; 16]) -> (Self, Form) {
        // (laid out in dialog units, 1.5 x 1.625 px)
        let r = |x: f32, y: f32, w: f32, h: f32| {
            [
                (x * 1.5).round(),
                (y * 1.625).round(),
                (w * 1.5).round(),
                (h * 1.625).round(),
            ]
        };
        let mut f = Form::new("Color", 447.0, 299.0);
        f.label(6.0, 7.0, "Basic colors:");
        for (k, &c) in BASIC.iter().enumerate() {
            f.add(
                100 + k as Id,
                Ctl::Swatch {
                    col: rgb(c),
                    flat: true,
                },
                [
                    9.0 + (k % 8) as f32 * 26.0,
                    26.0 + (k / 8) as f32 * 23.0,
                    20.0,
                    17.0,
                ],
                "",
            );
        }
        f.label(6.0, 172.0, "Custom colors:");
        for (k, &c) in custom.iter().enumerate() {
            f.add(
                150 + k as Id,
                Ctl::Swatch { col: c, flat: true },
                [
                    9.0 + (k % 8) as f32 * 26.0,
                    191.0 + (k / 8) as f32 * 23.0,
                    20.0,
                    17.0,
                ],
                "",
            );
        }
        f.add(
            13,
            Ctl::Button,
            r(4.0, 150.0, 138.0, 14.0),
            "Define Custom Colors >>",
        )
        .enabled = false;
        f.button(OK, r(4.0, 166.0, 44.0, 14.0), "OK");
        f.button(CANCEL, r(52.0, 166.0, 44.0, 14.0), "Cancel");
        f.add(
            3,
            Ctl::Area {
                img: Some(Arc::new(osm_assets::Image {
                    w: 240,
                    h: 121,
                    rgba: (0..121)
                        .flat_map(|y| {
                            (0..240).flat_map(move |x| {
                                let c = from_hls(x, 240 - y * 2, 120);
                                [c[0], c[1], c[2], 255]
                            })
                        })
                        .collect(),
                })),
                mark: (0.0, 0.0),
            },
            r(152.0, 4.0, 118.0, 116.0),
            "",
        );
        f.add(
            4,
            Ctl::Area {
                img: None,
                mark: (0.0, 0.0),
            },
            r(280.0, 4.0, 8.0, 116.0),
            "",
        );
        f.add(
            5,
            Ctl::Swatch { col, flat: true },
            r(152.0, 124.0, 40.0, 26.0),
            "",
        )
        .enabled = false;
        f.label(
            r(152.0, 151.0, 0.0, 0.0)[0],
            r(0.0, 151.0, 0.0, 0.0)[1],
            "Color|Solid",
        );
        for (k, n) in ["Hue:", "Sat:", "Lum:", "Red:", "Green:", "Blue:"]
            .into_iter()
            .enumerate()
        {
            let (x, y) = (
                if k < 3 { 194.0 } else { 243.0 },
                126.0 + (k % 3) as f32 * 14.0,
            );
            let a = r(x, y, 20.0, 9.0);
            f.label_right(a[0], a[1], a[2] + 3.0, n, form::Style::Regular);
            let b = r(if k < 3 { 216.0 } else { 269.0 }, y - 2.0, 18.0, 12.0);
            f.text_box(6 + k as Id, b[0], b[1], b[2] + 1.0, "");
        }
        f.button(12, r(152.0, 166.0, 142.0, 14.0), "Add to Custom Colors");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.focus(OK);
        let mut p = Self {
            target,
            rgb: col,
            hls: to_hls(col),
            custom,
            slot: 0,
        };
        p.show(&mut f, 0);
        (p, f)
    }

    /// The controls show the colour (not the box being typed in).
    fn show(&mut self, f: &mut Form, typing: Id) {
        let (h, s, l) = self.hls;
        for (k, v) in [
            h,
            s,
            l,
            self.rgb[0] as i32,
            self.rgb[1] as i32,
            self.rgb[2] as i32,
        ]
        .into_iter()
        .enumerate()
        {
            if typing != 6 + k as Id {
                f.set_text(6 + k as Id, &v.to_string())
            }
        }
        f.set_swatch(5, self.rgb);
        if let Ctl::Area { mark, .. } = &mut f.get_mut(3).kind {
            *mark = (h as f32 / 239.0, 1.0 - s as f32 / 240.0)
        }
        if let Ctl::Area { img, mark } = &mut f.get_mut(4).kind {
            *img = Some(Arc::new(osm_assets::Image {
                w: 1,
                h: 121,
                rgba: (0..121)
                    .flat_map(|y| {
                        let c = from_hls(h, s, 240 - y * 2);
                        [c[0], c[1], c[2], 255]
                    })
                    .collect(),
            }));
            *mark = (0.0, 1.0 - l as f32 / 240.0);
        }
    }

    /// None: stays open; Some(true): OK.
    fn event(&mut self, f: &mut Form, ev: &Ev) -> Option<bool> {
        match *ev {
            Ev::Cancel => return Some(false),
            Ev::Click(OK) => return Some(true),
            Ev::Click(12) => {
                self.custom[self.slot] = self.rgb;
                f.set_swatch(150 + self.slot as Id, self.rgb);
                self.slot = (self.slot + 1) % 16
            }
            Ev::Click(k @ 100..=165) => {
                if k >= 150 {
                    self.slot = k as usize - 150
                }
                self.rgb = f.swatch(k);
                self.hls = to_hls(self.rgb);
                self.show(f, 0)
            }
            Ev::Drag(3, x, y) => {
                self.hls = (
                    (x * 239.0).round() as i32,
                    ((1.0 - y) * 240.0).round() as i32,
                    self.hls.2,
                );
                self.rgb = from_hls(self.hls.0, self.hls.1, self.hls.2);
                self.show(f, 0)
            }
            Ev::Drag(4, _, y) => {
                self.hls.2 = ((1.0 - y) * 240.0).round() as i32;
                self.rgb = from_hls(self.hls.0, self.hls.1, self.hls.2);
                self.show(f, 0)
            }
            Ev::Change(id @ 6..=11) => {
                let Ok(v) = f.text(id).trim().parse::<i32>() else {
                    return None;
                };
                let v = v.clamp(
                    0,
                    match id {
                        6 => 239,
                        7 | 8 => 240,
                        _ => 255,
                    },
                );
                match id {
                    6 => self.hls.0 = v,
                    7 => self.hls.1 = v,
                    8 => self.hls.2 = v,
                    _ => self.rgb[id as usize - 9] = v as u8,
                }
                if id <= 8 {
                    self.rgb = from_hls(self.hls.0, self.hls.1, self.hls.2)
                } else {
                    self.hls = to_hls(self.rgb)
                }
                self.show(f, id);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::{editor, MAP};

    /// One event for the topmost window, as `update_forms` hands it on.
    fn send(e: &mut Editor, ev: Ev) -> Out {
        let mut out = Out::default();
        let n = e.forms.len() - 1;
        let mut o = e.forms.remove(n);
        if !e.form_event(&mut o, ev, &form::In::default(), &mut out) {
            e.forms.insert(n, o)
        }
        out
    }
    fn form(e: &mut Editor) -> &mut Form {
        &mut e.forms.last_mut().unwrap().form
    }
    fn spots(e: &Editor) -> Vec<(i32, i32)> {
        e.objs.iter().map(|o| (o.h.x, o.h.y)).collect()
    }
    fn with(objects: &str) -> Editor {
        let mut e = editor(&format!("{MAP}{objects}"));
        for o in &mut e.objs {
            o.sel = true
        }
        e
    }

    #[test]
    fn rotates_and_scales_with_one_undo_step() {
        let mut e = with("356,192,1000,1,0\n256,292,1500,1,0\n");
        e.open_rotate();
        // (each change starts from the map as it was)
        for a in ["30", "90"] {
            form(&mut e).set_text(10, a);
            send(&mut e, Ev::Change(10));
        }
        assert_eq!(spots(&e), [(256, 292), (156, 192)]);
        send(&mut e, Ev::Click(OK));
        assert!(e.forms.is_empty() && e.undo.len() == 1 && e.dirty);
        e.undo();
        assert_eq!(spots(&e), [(356, 192), (256, 292)]);
        for o in &mut e.objs {
            o.sel = true
        }
        e.open_scale();
        form(&mut e).set_val(11, 500.0);
        send(&mut e, Ev::Change(11));
        assert_eq!(spots(&e), [(306, 192), (256, 242)]);
        send(&mut e, Ev::Cancel);
        assert_eq!(spots(&e), [(356, 192), (256, 292)]);
        assert!(e.undo.is_empty());
    }

    #[test]
    fn a_polygon_keeps_to_the_field() {
        let mut e = with("");
        e.distance_spacing = 1.0;
        e.divisor = 1;
        e.open_polygon();
        form(&mut e).set_val(13, 4.0);
        send(&mut e, Ev::Change(13));
        // a square of 140 px sides (a beat of slider travel), a beat apart
        assert_eq!(
            e.objs.iter().map(|o| o.h.time).collect::<Vec<_>>(),
            [0, 500, 1000, 1500]
        );
        let s = spots(&e);
        let side = ((s[1].0 - s[0].0) as f32).hypot((s[1].1 - s[0].1) as f32);
        assert!((side - 140.0).abs() < 2.0, "{side}");
        // the largest one that fits; a hundred points don't
        form(&mut e).set_val(10, 60.0);
        send(&mut e, Ev::Change(10));
        assert!(
            spots(&e)
                .iter()
                .all(|p| Editor::in_field((p.0 as f32, p.1 as f32)))
                && form(&mut e).val(10) < 60.0
        );
        form(&mut e).set_val(13, 100.0);
        send(&mut e, Ev::Change(13));
        assert_eq!((form(&mut e).val(13), e.objs.len()), (4.0, 4));
        send(&mut e, Ev::Cancel);
        assert!(e.objs.is_empty());
    }

    #[test]
    fn a_slider_becomes_a_stream() {
        let mut e = with("100,100,1000,6,0,L|240:100,1,140\n");
        e.open_stream();
        // 1/4 at 1×: 35 px a step over 140
        assert_eq!(
            spots(&e),
            [(100, 100), (135, 100), (170, 100), (205, 100), (240, 100)]
        );
        assert_eq!(
            e.objs
                .iter()
                .map(|o| (o.h.time, o.h.new_combo))
                .collect::<Vec<_>>()[..2],
            [(1000, true), (1125, false)]
        );
        form(&mut e).set_on(11, false);
        form(&mut e).set_on(10, true);
        form(&mut e).set_val(13, 3.0);
        send(&mut e, Ev::Change(13));
        assert_eq!(spots(&e), [(100, 100), (170, 100), (240, 100)]);
        send(&mut e, Ev::Click(OK));
        e.undo();
        assert!(matches!(e.objs[0].h.kind, Kind::Slider { .. }));
    }

    #[test]
    fn jumps_to_a_link() {
        let mut e = with(
            "10,10,1000,5,0\n20,10,1500,1,0\n30,10,2000,1,0\n40,10,2500,5,0\n50,10,3000,1,0\n",
        );
        let mut go = |e: &mut Editor, l: &str| {
            let mut out = Out::default();
            e.go_to(l, &mut out);
            (out.seek, out.failed.is_some(), e.selected())
        };
        e.select_none();
        assert_eq!(go(&mut e, "1234"), (Some(1234.0), false, vec![]));
        assert_eq!(go(&mut e, "00:02:500"), (Some(2500.0), false, vec![]));
        assert_eq!(
            go(&mut e, "00:01:500 (2,3,1) - "),
            (Some(1500.0), false, vec![1, 2, 3])
        );
        assert_eq!(go(&mut e, "00:01:500 (9)"), (Some(1500.0), false, vec![1]));
        assert!(go(&mut e, "00:01:500 (2,x)").1);
        assert_eq!(go(&mut e, "nonsense"), (None, false, vec![]));
    }

    #[test]
    fn song_setup_saves_under_the_new_name() {
        let dir = std::env::temp_dir().join(format!("osm-setup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut e = with("256,192,1000,1,0\n");
        e.path = dir.join("old.osu");
        std::fs::write(&e.path, e.save_text()).unwrap();
        e.env = Env {
            user: "me".into(),
            skins: vec!["Default".into(), "A skin".into()],
            combo: vec![(1, 2, 3), (4, 5, 6), (7, 8, 9)],
            volumes: (50, 50),
        };
        e.open_song_setup(false, true);
        let f = form(&mut e);
        // no names yet: no OK; the creator is the player
        assert!(!f.get(OK).enabled && f.text(15) == "me" && !f.get(15).enabled);
        f.set_text(11, "Artist");
        f.set_text(13, "Title");
        f.set_text(16, "Hard?");
        for id in [11, 13, 16] {
            send(&mut e, Ev::Change(id));
        }
        // another script leaves the romanised name as it was, to be typed
        form(&mut e).set_text(11, "Ártist");
        send(&mut e, Ev::Change(11));
        let f = form(&mut e);
        assert!(
            f.get(OK).enabled
                && f.text(12) == "Artist"
                && f.text(14) == "Title"
                && !f.get(22).enabled
                && f.get(21).enabled
        );
        // a circle size between whole steps goes to the nearest without Shift; the second skin colour shows first
        f.set_val(31, 37.0);
        send(&mut e, Ev::Change(31));
        assert_eq!(form(&mut e).val(31), 40.0);
        assert_eq!(form(&mut e).swatch(60), [4, 5, 6]);
        form(&mut e).set_on(70, true);
        form(&mut e).set_sel(90, Some(2));
        send(&mut e, Ev::Change(90));
        // OK asks, then saves and loads the file again
        send(&mut e, Ev::Click(OK));
        assert_eq!(e.forms.len(), 2);
        let out = send(&mut e, Ev::Click(1));
        assert!(e.forms.is_empty() && out.failed.is_none());
        assert_eq!(
            out.load,
            Some((dir.join("Artist - Title (me) [Hard].osu"), false))
        );
        let text = std::fs::read_to_string(&e.path).unwrap();
        for l in [
            "ArtistUnicode:Ártist",
            "Artist:Artist",
            "Version:Hard?",
            "Creator:me",
            "CircleSize:4",
            "Combo1 : 1,2,3",
            "Combo2 : 4,5,6",
            "Combo3 : 7,8,9",
            "SkinPreference:A skin",
        ] {
            assert!(text.contains(&format!("{l}\r\n")), "{l}\n{text}")
        }
        assert!(!dir.join("old.osu").exists());
        // a new difficulty of it leaves the old file
        e.open_song_setup(true, false);
        form(&mut e).set_text(16, "Easy");
        send(&mut e, Ev::Change(16));
        let out = send(&mut e, Ev::Click(OK));
        assert_eq!(
            out.load,
            Some((dir.join("Artist - Title (me) [Easy].osu"), true))
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        // the same name again asks before it overwrites
        e.open_song_setup(true, false);
        form(&mut e).set_text(16, "Hard");
        send(&mut e, Ev::Change(16));
        assert!(send(&mut e, Ev::Click(OK)).load.is_none());
        assert!(send(&mut e, Ev::Click(1)).load.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leaving_with_changes_asks() {
        let mut e = with("256,192,1000,1,0\n");
        let mut out = Out::default();
        e.leave(&mut out);
        assert!(out.left);
        e.checkpoint();
        out = Out::default();
        e.leave(&mut out);
        assert!(!out.left && e.modal());
        assert!(!send(&mut e, Ev::Cancel).left && e.forms.is_empty());
        e.leave(&mut out);
        assert!(send(&mut e, Ev::Click(2)).left);
    }

    #[test]
    fn the_colour_window_keeps_its_colours() {
        for c in [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [0, 0, 0],
            [255, 255, 255],
        ] {
            let (h, l, s) = {
                let t = to_hls(c);
                (t.0, t.2, t.1)
            };
            assert_eq!(from_hls(h, s, l), c)
        }
        for c in BASIC.map(rgb) {
            let (h, s, l) = to_hls(c);
            let back = from_hls(h, s, l);
            assert!(
                (0..3).all(|k| (back[k] as i32 - c[k] as i32).abs() <= 3),
                "{c:?} {back:?}"
            )
        }
    }
}
