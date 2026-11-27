//! The "import from osu!(stable)" overlay over osu!direct (osmium's own; stable has none): the beatmap sets of the user's stable install
//! as osu!direct-style rows, picked in bulk and copied into osmium's Songs/. Laid out like the screen under it (virtual units, 480 high):
//! a black backdrop (alpha 0.6, osu!direct's controls fading out under it; everything fading in / out over 200 ms), the search box at (20, 20) filtering as you type (every word in
//! artist / title / creator / folder), the info line at (20, 40), pButtons Select all (YellowGreen) / Select none (Gray) / Import (Orange)
//! at (330 / 435 / 540, 20), "Import from osu!(stable)" at (5, 55), the checkbox "Show already imported maps" at (320, 54), rows in the
//! same scroll area. A click on a row toggles it (selected: pink); maps osmium already has are blue and can't be picked. Back / Esc close it;
//! an import carries on in the background. Opening, the top bar (search box to checkbox) slides down from above (400 ms, ease out) and
//! the rows slide in from the left once the list is read (500 ms each, ease out, 30 ms apart down the screen); closing slides both back out (200 ms).
use super::*;
use std::{fs, io, path::{Path, PathBuf}};

/// One beatmap set of the stable install: its folder under stable's Songs/, the row it shows as (`server_file` = the folder), whether
/// osmium has it already, its first difficulty's audio file and preview point (ms, −1: none).
#[derive(Clone, Debug, PartialEq)]
pub struct StableSet { pub folder: String, pub map: OnlineMap, pub exists: bool, pub audio: String, pub preview: i32 }

/// The sets in `install`'s Songs/ (osu!.db's entries, then folders it doesn't know read from their .osu files), by folder name.
/// `exists`: a folder of that name is in `songs` (osmium's Songs/) or the set id is in `have`.
// shortcut: stable's Songs folder is assumed at <install>/Songs; a custom BeatmapDirectory in the user's osu!.<user>.cfg isn't read
pub fn scan_stable(install: &Path, songs: &Path, have: &std::collections::HashSet<u32>) -> Vec<StableSet> {
    let src = install.join("Songs");
    let mut sets: std::collections::BTreeMap<String, StableSet> = Default::default();
    #[allow(clippy::too_many_arguments)]
    let add = |sets: &mut std::collections::BTreeMap<String, StableSet>, folder: &str, artist: &str, title: &str, creator: &str, status: u8, set_id: i32, diff: String, audio: &str, preview: i32| {
        let s = sets.entry(folder.to_lowercase()).or_insert_with(|| {
            let map = OnlineMap { server_file: folder.into(), artist: artist.into(), title: title.into(), creator: creator.into(), status, rating: 0.0, updated: String::new(),
                set_id: set_id.max(0) as u32, thread_id: 0, post_id: 0, has_video: false, has_storyboard: false, size: 0, size_no_video: 0, diffs: vec![] };
            StableSet { folder: folder.into(), map, exists: false, audio: audio.into(), preview }
        });
        s.map.diffs.push(diff);
    };
    let db = fs::read(install.join("osu!.db")).ok().and_then(|b| osm_db::parse_osu_db(&b).ok());
    let mut missing = std::collections::HashSet::new();
    for e in db.iter().flat_map(|d| &d.beatmaps) {
        if e.folder.is_empty() || missing.contains(&e.folder) { continue }
        if !src.join(&e.folder).join(&e.osu_file).is_file() { if !src.join(&e.folder).is_dir() { missing.insert(e.folder.clone()); } continue }
        add(&mut sets, &e.folder, &e.artist, &e.title, &e.creator, e.ranked_status, e.set_id, format!("{}@{}", e.version, e.mode), &e.audio_file, e.preview_time);
    }
    let known: std::collections::HashSet<String> = sets.keys().cloned().collect();
    let mut dirs: Vec<PathBuf> = fs::read_dir(&src).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        let folder = d.file_name().map_or(String::new(), |f| f.to_string_lossy().into_owned());
        if known.contains(&folder.to_lowercase()) || folder == "Failed" { continue }
        let mut files: Vec<PathBuf> = fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu"))).collect();
        files.sort();
        for f in files {
            let Ok(bytes) = fs::read(&f) else { continue };
            let bm = osm_beatmap::parse(&osm_beatmap::decode(&bytes));
            let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.trim()).to_string();
            let mode = bm.general.get("Mode").and_then(|v| v.trim().parse::<u8>().ok()).unwrap_or(0);
            let g = |k: &str| bm.general.get(k).map_or("", |s| s.trim()).to_string();
            add(&mut sets, &folder, &m("Artist"), &m("Title"), &m("Creator"), 0, m("BeatmapSetID").parse().unwrap_or(-1), format!("{}@{mode}", m("Version")), &g("AudioFilename"), g("PreviewTime").parse().unwrap_or(-1));
        }
    }
    let mut v: Vec<StableSet> = sets.into_values().collect();
    for s in &mut v { s.exists = songs.join(&s.folder).exists() || (s.map.set_id > 0 && have.contains(&s.map.set_id)) }
    v
}

/// Copies the set folder `src` into `inst`'s Songs/ under its own name: built in Downloads/ first, then moved in whole, so the Songs
/// watcher sees one finished folder. Refuses a name Songs/ already has.
pub fn copy_stable_set(src: &Path, inst: &Path) -> io::Result<PathBuf> {
    let name = src.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dest = inst.join("Songs").join(name);
    if dest.exists() { return Err(io::ErrorKind::AlreadyExists.into()) }
    let stage = inst.join("Downloads").join(format!("{}.importing", name.to_string_lossy()));
    let _ = fs::remove_dir_all(&stage);
    let r = copy_dir(src, &stage).and_then(|_| fs::rename(&stage, &dest).or_else(|_| copy_dir(&stage, &dest).inspect_err(|_| { let _ = fs::remove_dir_all(&dest); })));
    let _ = fs::remove_dir_all(&stage);
    osm_assets::forget_listings();
    r.map(|_| dest)
}

fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let (p, to) = (e.path(), dst.join(e.file_name()));
        if p.is_dir() { copy_dir(&p, &to)? } else { fs::copy(&p, &to)?; }
    }
    Ok(())
}

const LABELS: [(&str, [u8; 3]); 3] = [("Select all", [154, 205, 50]), ("Select none", [128, 128, 128]), ("Import", [255, 165, 0])];
const CHECK_LABEL: &str = "Show already imported maps";

/// A listed set: picked, being imported (since), hover (as osu!direct's rows), thumbnail, lower-cased search text, slot y (from, to,
/// start, duration; ease out, as osu!direct's rows)
struct Item { set: StableSet, selected: bool, importing: Option<f64>, hov: (bool, f64, f32), thumb: Option<(Arc<Image>, f64)>, thumb_asked: bool, key: String, y: (f32, f32, f64, f64) }

fn item_y(it: &Item, now: f64) -> f32 { let (a, b, t0, d) = it.y; a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) }) }

pub(super) struct Overlay {
    opened: f64, closing: Option<f64>,
    /// `None` while the install is read; when the list arrived
    items: Option<Vec<Item>>, loaded_at: f64,
    /// the items shown (filter: the search words, imported maps only with the checkbox on)
    shown: Vec<usize>,
    /// imported rows sliding out: item, y, since (300 ms fade + 50 right, as a finished osu!direct download's)
    gone: Vec<(usize, f32, f64)>,
    query: String, edit: TextEdit,
    scroll: Scroll, drag: Drag, thumb_a: Fade, thumb_shown: bool, thumb_hov: bool,
    show_have: bool, check_at: f64,
    btn_hov: [(bool, f64); 3], flash: [f64; 3], press: Option<usize>, release_on: Option<(usize, (f32, f32))>,
    /// sets sent off to import, finished, failed
    queued: usize, done: usize, failed: usize,
}

impl Overlay {
    pub(super) fn new(now: f64) -> Self {
        Self { opened: now, closing: None, items: None, loaded_at: now, shown: vec![], gone: vec![], query: String::new(), edit: TextEdit::default(),
            scroll: Scroll { pos: 0.0, vel: 0.0, decay: -0.98, max: 0.0 }, drag: Drag::default(), thumb_a: Fade { from: 0.0, to: 0.0, t0: now, dur: 50.0 },
            thumb_shown: false, thumb_hov: false, show_have: false, check_at: f64::MIN, btn_hov: [(false, f64::MIN); 3], flash: [f64::MIN; 3], press: None,
            release_on: None, queued: 0, done: 0, failed: 0 }
    }

    pub(super) fn set_list(&mut self, now: f64, sets: Vec<StableSet>) {
        self.items = Some(sets.into_iter().map(|set| {
            let m = &set.map;
            let key = format!("{} {} {} {}", m.artist, m.title, m.creator, set.folder).to_lowercase();
            Item { set, selected: false, importing: None, hov: (false, f64::MIN, 25.0), thumb: None, thumb_asked: false, key, y: (f32::NAN, f32::NAN, now, 0.0) }
        }).collect());
        self.loaded_at = now;
        self.refilter(now);
    }

    /// A folder finished importing: on success its row slides out and the rows under it move up (over the row width in ms).
    pub(super) fn imported(&mut self, now: f64, folder: &str, ok: bool, vw: f32) {
        let Some(ix) = self.items.iter().flatten().position(|i| i.set.folder == folder) else { return };
        let items = self.items.as_mut().unwrap();
        items[ix].importing = None;
        if !ok { self.failed += 1; return }
        (items[ix].set.exists, self.done) = (true, self.done + 1);
        if let Some(k) = self.shown.iter().position(|&i| i == ix) {
            self.shown.remove(k);
            self.gone.push((ix, item_y(&items[ix], now), now));
            self.slots(now, Some(Direct::row_w(vw) as f64));
            self.scroll.max = (self.shown.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0);
        }
    }

    /// Picked from the beatmap dialog: import that folder now.
    pub(super) fn import_folder(&mut self, now: f64, folder: &str) -> bool {
        let Some(it) = self.items.iter_mut().flatten().find(|i| i.set.folder == folder && !i.set.exists && i.importing.is_none()) else { return false };
        (it.selected, it.importing) = (false, Some(now));
        self.queued += 1;
        true
    }

    /// The shown rows to their slots: at once, or moving over `dur` ms.
    fn slots(&mut self, now: f64, dur: Option<f64>) {
        let Some(items) = self.items.as_mut() else { return };
        for (k, &ix) in self.shown.iter().enumerate() {
            let (it, slot) = (&mut items[ix], k as f32 * 30.0);
            match dur { Some(d) if !it.y.1.is_nan() => if it.y.1 != slot { it.y = (item_y(it, now), slot, now, d) }, _ => it.y = (slot, slot, now, 0.0) }
        }
    }

    pub(super) fn thumb(&mut self, now: f64, set: u32, img: Arc<Image>) {
        for i in self.items.iter_mut().flatten().filter(|i| i.set.map.set_id == set) { i.thumb = Some((img.clone(), now)) }
    }

    fn refilter(&mut self, now: f64) {
        let words: Vec<String> = self.query.to_lowercase().split_whitespace().map(String::from).collect();
        self.shown = self.items.iter().flatten().enumerate().filter(|(_, i)| (self.show_have || !i.set.exists) && words.iter().all(|w| i.key.contains(w.as_str()))).map(|(k, _)| k).collect();
        self.scroll = Scroll { pos: 0.0, vel: 0.0, decay: -0.98, max: (self.shown.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0) };
        self.slots(now, None);
    }

    pub(super) fn alpha(&self, now: f64) -> f32 { self.closing.map_or(prog(now, self.opened, 200.0), |t| 1.0 - prog(now, t, 200.0)) }

    /// How far in the overlay has slid (0 out .. 1 in): 400 ms in, 200 ms back out (ease out both ways).
    fn slide(&self, now: f64) -> f32 { self.closing.map_or(ease_out(prog(now, self.opened, 400.0)), |t| 1.0 - ease_out(prog(now, t, 200.0))) }

    /// Closing also closes the beatmap dialog it opened.
    fn close(&mut self, d: &mut Direct, now: f64) { if self.closing.is_none() { self.closing = Some(now); d.events.push(Event::StableClosed) } }

    /// One frame (`m`: the mouse in virtual units); false once it closed and faded out.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(&mut self, d: &mut Direct, now: f64, i: &In, (mx, my): (f32, f32), buttons: i32, pressed: i32, released: i32, taken: bool, dtf: f32, h: f32, sounds: &mut Vec<&'static str>) -> bool {
        if let Some(t) = self.closing { return now - t < 200.0 }
        let inside = |b: [f32; 4]| mx >= b[0] && mx < b[2] && my >= b[1] && my < b[3];
        let before = self.query.clone();
        sounds.extend(self.edit.apply(&mut self.query, i.edits, true, 0));
        if self.query != before { self.refilter(now) }
        if i.escape { sounds.push("menuback"); self.close(d, now) }
        let (_, back) = d.back.update(now, (mx, my), pressed != 0, None, sounds);
        if back { self.close(d, now) }
        for b in 0..3 {
            let on = inside(Direct::button_rect(b));
            if on != self.btn_hov[b].0 { self.btn_hov[b] = (on, now); if on { sounds.push("click-short") } }
        }
        let check = d.check_rect_for(CHECK_LABEL, h);
        // the rows: wheel, drag, hover and clicks as on osu!direct
        let dt = (dtf * 1000.0 / 60.0).max(0.0);
        let pane = [0.0, 82.0, d.vw - 124.0, 432.0];
        if inside(pane) && i.wheel != 0.0 {
            if self.scroll.vel < 0.0 && i.wheel < 0.0 { self.scroll.vel = 0.0 }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        let bar = scrollbar_of(&self.scroll, d.vw);
        self.drag.update(&mut self.scroll, buttons, pressed, (mx, my), inside(pane), taken, pane, bar, dt);
        if self.drag.grab.is_none() { self.scroll.step(dt) }
        self.thumb_hov = !taken && scrollbar_of(&self.scroll, d.vw).is_some_and(|(x, y, h)| mx >= x && mx < x + 6.0 && my >= y && my < y + h);
        let shown = bar.is_some() && (inside(pane) || self.scroll.vel.abs() > 0.01 || self.drag.grab.is_some());
        if shown != self.thumb_shown { self.thumb_shown = shown; self.thumb_a.go(if shown { 1.0 } else { 0.0 }, 50.0, now) }
        let rw = Direct::row_w(d.vw);
        let over = if inside(pane) && mx >= 10.0 && mx < 10.0 + rw { self.items.as_ref().and_then(|items| self.shown.iter().position(|&ix| {
            let y = 82.0 + item_y(&items[ix], now) - self.scroll.pos;
            my >= y && my < y + 28.0
        })) } else { None };
        if let Some(items) = self.items.as_mut() {
            for (k, &ix) in self.shown.iter().enumerate() {
                let it = &mut items[ix];
                let on = over == Some(k);
                if on != it.hov.0 && !it.set.exists {
                    if on { sounds.push("click-short") }
                    it.hov = (on, now, hover_alpha(it.hov, now));
                }
            }
        }
        if pressed != 0 {
            if let Some(b) = (0..3).find(|&b| self.btn_hov[b].0) { self.press = Some(b) }
            else if inside(check) { self.press = Some(3) }
            else if let Some(k) = over { self.release_on = Some((k, (mx, my))) }
        }
        if released != 0 {
            // a row toggles on release over it within 10 units of the press (a drag-scroll doesn't)
            if let (Some((k, p)), Some(items)) = (self.release_on.take(), self.items.as_mut()) {
                if over == Some(k) && (mx - p.0).hypot(my - p.1) < 10.0 {
                    // it is picked (or dropped), and the osu!direct panel shows it with its preview
                    let it = &mut items[self.shown[k]];
                    if !it.set.exists && it.importing.is_none() { it.selected = !it.selected; sounds.push(if it.selected { "check-on" } else { "check-off" }) }
                    d.events.push(Event::RespondStable(it.set.clone()));
                }
            }
            match self.press.take() {
                Some(b) if b < 3 && inside(Direct::button_rect(b)) => {
                    sounds.push("!click-short-confirm");
                    self.flash[b] = now;
                    let items = self.items.get_or_insert_with(Vec::new);
                    match b {
                        0 => for &ix in &self.shown { let it = &mut items[ix]; it.selected = !it.set.exists && it.importing.is_none() },
                        1 => for it in items.iter_mut() { it.selected = false },
                        _ => {
                            let mut folders = vec![];
                            for it in items.iter_mut().filter(|it| it.selected) { (it.selected, it.importing) = (false, Some(now)); folders.push(it.set.folder.clone()) }
                            self.queued += folders.len();
                            if !folders.is_empty() { d.events.push(Event::ImportStable(folders)) }
                        }
                    }
                }
                Some(3) if inside(check) => {
                    self.show_have = !self.show_have;
                    self.check_at = now;
                    sounds.push(if self.show_have { "!check-on" } else { "!check-off" });
                    self.refilter(now);
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn draw(&mut self, d: &mut Direct, cv: &mut Canvas, now: f64) {
        let a = self.alpha(now);
        if a <= 0.0 { return }
        let (w, h, r) = (cv.w as f32, cv.h as f32, cv.h as f32 / 480.0);
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 0.6 * a, false);
        let slide = self.slide(now);
        let top = cv.cmds.len();
        let selected = self.items.iter().flatten().filter(|i| i.selected).count();
        let busy = self.done + self.failed < self.queued;
        let info = match &self.items {
            None => d.l.get("General_Loading").cloned().unwrap_or_else(|| "Loading...".into()),
            Some(v) if v.is_empty() => "No beatmaps found in osu!(stable)".into(),
            Some(_) if busy => format!("Importing {} of {}...", self.done + self.failed + 1, self.queued),
            Some(_) => {
                let mut s = format!("{} {}, {selected} selected", self.shown.len(), if self.shown.len() == 1 { "map" } else { "maps" });
                if self.done > 0 { s += &format!(", {} imported", self.done) }
                if self.failed > 0 { s += &format!(", {} failed", self.failed) }
                s
            }
        };
        d.text(cv, &info, 11.0, Face::Bold, (20.0, 40.0), (0.0, 0.0), [154, 205, 50], a, false);
        d.text(cv, "Import from osu!(stable)", 11.0, Face::Bold, (5.0, 55.0), (0.0, 0.0), WHITE, a, false);
        let mut labels: Vec<(String, [u8; 3])> = LABELS.iter().map(|&(l, c)| (l.to_string(), c)).collect();
        if selected > 0 { labels[2].0 = format!("Import ({selected})") }
        d.draw_buttons(cv, &labels, self.btn_hov, self.flash, a, now);
        d.draw_checkbox(cv, self.show_have, self.check_at, CHECK_LABEL, a, now);
        let q = self.query.clone();
        let before = self.edit.before_caret(&q).to_string();
        d.draw_search_box(cv, &q, &before, a, now);
        // the top bar comes down from above the screen
        crate::draw::shift_from(cv, top, (0.0, -80.0 * (1.0 - slide) * r));
        // rows, clipped to the scroll area; only those on screen are drawn
        cv.cmds.push(Cmd::Clip(Some([0.0, 82.0 * r, (d.vw - 124.0) * r, 432.0 * r])));
        let ra = a * prog(now, self.loaded_at, 300.0);
        self.gone.retain(|g| now - g.2 < 300.0);
        let rows: Vec<(usize, f32, f32, f32)> = self.gone.iter().map(|&(ix, y, t)| { let k = prog(now, t, 300.0); (ix, y, 50.0 * k, 1.0 - k) })
            .chain(self.shown.iter().filter_map(|&ix| Some((ix, item_y(&self.items.as_ref()?[ix], now), 0.0, 1.0)))).collect();
        let away = Direct::row_w(d.vw) + 20.0;
        for (ix, y, dx, fade) in rows {
            let y = 82.0 + y - self.scroll.pos;
            if y > 432.0 || y + 30.0 < 82.0 { continue }
            // in from the left, each row on screen 30 ms after the one above it; out with the overlay
            let lag = ((y - 82.0) / 30.0).max(0.0).round() as f64 * 30.0;
            let dx = dx - away * (1.0 - ease_out(prog(now, self.loaded_at + lag, 500.0))) - away * (1.0 - if self.closing.is_some() { slide } else { 1.0 });
            let Some(it) = self.items.as_mut().map(|v| &mut v[ix]) else { break };
            let ha = hover_alpha(it.hov, now);
            let bg = if it.set.exists { ([134, 180, 255], 100.0 / 255.0) } else if it.importing.is_some() { ([154, 205, 50], 100.0 / 255.0) }
                else if it.selected { (PINK, (ha + 100.0) / 255.0) } else { (WHITE, ha / 255.0) };
            let n = it.set.map.diffs.len();
            let sub = format!("{n} {}", if n == 1 { "difficulty" } else { "difficulties" });
            let suffix = if it.importing.is_some() { " [Importing]" } else if it.set.exists { " [Imported]" } else { "" };
            // thumbnails (osmium's or stable's Data/bt cache, else the web) asked for once a row has been on screen 500 ms
            let ask = it.set.map.set_id > 0 && !it.thumb_asked && now - self.loaded_at >= 500.0;
            if ask { it.thumb_asked = true; d.events.push(Event::Thumb(it.set.map.set_id)) }
            let (map, thumb) = (it.set.map.clone(), it.thumb.clone());
            d.draw_row(cv, (10.0 + dx, y), ra * fade, &map, bg, None, thumb, self.loaded_at, suffix, &sub, false, now);
        }
        d.draw_scrollbar(cv, scrollbar_of(&self.scroll, d.vw), self.thumb_a.at(now) * a, self.thumb_hov);
        cv.cmds.push(Cmd::Clip(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_and_copies_a_stable_install() {
        let root = std::env::temp_dir().join(format!("osm-stable-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (stable, inst) = (root.join("stable"), root.join("osmium"));
        let osu = |artist: &str, ver: &str, mode: u8, set: i32| format!("osu file format v14\n[General]\nMode: {mode}\n[Metadata]\nTitle:T\nArtist:{artist}\nCreator:C\nVersion:{ver}\nBeatmapSetID:{set}\n");
        fs::create_dir_all(stable.join("Songs/1 A - T/sb")).unwrap();
        fs::write(stable.join("Songs/1 A - T/a.osu"), osu("A", "Easy", 0, 1)).unwrap();
        fs::write(stable.join("Songs/1 A - T/b.osu"), osu("A", "Hard", 3, 1)).unwrap();
        fs::write(stable.join("Songs/1 A - T/sb/x.png"), b"png").unwrap();
        fs::create_dir_all(stable.join("Songs/2 B - T")).unwrap();
        fs::write(stable.join("Songs/2 B - T/a.osu"), osu("B", "Normal", 1, 2)).unwrap();
        fs::create_dir_all(stable.join("Songs/empty")).unwrap();
        for d in ["Songs/2 B - T", "Downloads"] { fs::create_dir_all(inst.join(d)).unwrap() }
        let sets = scan_stable(&stable, &inst.join("Songs"), &Default::default());
        assert_eq!(sets.iter().map(|s| (s.folder.as_str(), s.exists, s.map.diffs.len())).collect::<Vec<_>>(), [("1 A - T", false, 2), ("2 B - T", true, 1)]);
        assert_eq!((sets[0].map.artist.as_str(), sets[0].map.set_id, sets[0].map.diffs[1].as_str()), ("A", 1, "Hard@3"));
        assert_eq!((sets[0].map.server_file.as_str(), sets[0].audio.as_str(), sets[0].preview), ("1 A - T", "", -1));
        // set ids osmium has count as imported too
        assert!(scan_stable(&stable, &inst.join("Songs"), &[1].into())[0].exists);
        let dest = copy_stable_set(&stable.join("Songs/1 A - T"), &inst).unwrap();
        assert!(dest.join("sb/x.png").is_file() && dest.join("b.osu").is_file() && stable.join("Songs/1 A - T/a.osu").is_file());
        assert_eq!(fs::read_dir(inst.join("Downloads")).unwrap().count(), 0);
        assert!(copy_stable_set(&stable.join("Songs/2 B - T"), &inst).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    fn set(folder: &str, artist: &str, exists: bool) -> StableSet {
        let map = OnlineMap::parse("x|a|t|c|1|0|d|5|1|0|0|0").unwrap();
        StableSet { folder: folder.into(), map: OnlineMap { artist: artist.into(), server_file: folder.into(), ..map }, exists, audio: "a.mp3".into(), preview: -1 }
    }

    #[test]
    fn rows_toggle_filter_and_import() {
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: true };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_stable_import(true);
        let mut t = 0.0;
        let mut step = |d: &mut Direct, (x, y): (f32, f32), buttons: i32, edits: &[Edit], escape: bool| {
            t += 16.0;
            d.update(t, &In { mouse: (x, y), buttons, wheel: 0.0, edits, enter: false, escape, taken: false, leaving: false, chat: false }, (640, 480));
        };
        let mut click = |d: &mut Direct, at: (f32, f32)| for b in [0, 1, 0] { step(d, at, b, &[], false) };
        // the icon (4:3: right of the checkbox row) opens the overlay and asks for the list
        click(&mut d, (620.0, 63.0));
        assert!(d.import.is_some() && d.take_events().contains(&Event::StableScan));
        d.stable_sets(100.0, vec![set("1 a", "Alpha", false), set("2 b", "Beta", false), set("3 c", "Gamma", true)]);
        // the imported one is hidden; a click on the first row picks it
        assert_eq!(d.import.as_ref().unwrap().shown, [0, 1]);
        click(&mut d, (100.0, 95.0));
        assert!(d.import.as_ref().unwrap().items.as_ref().unwrap()[0].selected);
        assert!(matches!(&d.take_events()[..], [Event::RespondStable(s)] if s.folder == "1 a"));
        // typing filters; Select all picks what is shown, Import sends every picked folder
        let step2 = |d: &mut Direct, edits: &[Edit], escape: bool| d.update(2000.0, &In { mouse: (0.0, 0.0), buttons: 0, wheel: 0.0, edits, enter: false, escape, taken: false, leaving: false, chat: false }, (640, 480));
        step2(&mut d, &[Edit::typed("bet")], false);
        assert_eq!(d.import.as_ref().unwrap().shown, [1]);
        click(&mut d, (380.0, 30.0));
        click(&mut d, (590.0, 30.0));
        assert_eq!(d.take_events(), [Event::ImportStable(vec!["1 a".into(), "2 b".into()])]);
        d.stable_imported(1900.0, "1 a", true);
        d.stable_imported(1900.0, "2 b", false);
        let o = d.import.as_ref().unwrap();
        assert_eq!((o.done, o.failed, o.items.as_ref().unwrap()[0].set.exists), (1, 1, true));
        // the imported row slid out of the list (the filter shows Beta only)
        assert_eq!((o.shown.as_slice(), o.gone.len()), (&[1][..], 0));
        // Esc closes it (fading out over 200 ms), then osu!direct has the screen again
        step2(&mut d, &[], true);
        d.update(2300.0, &In { mouse: (0.0, 0.0), buttons: 0, wheel: 0.0, edits: &[], enter: false, escape: false, taken: false, leaving: false, chat: false }, (640, 480));
        assert!(d.import.is_none() && d.take_events().contains(&Event::StableClosed));
    }

    #[test]
    fn an_imported_row_slides_out_and_the_rest_move_up() {
        let mut o = Overlay::new(0.0);
        o.set_list(0.0, vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]);
        o.imported(100.0, "1 a", true, 640.0);
        let items = o.items.as_ref().unwrap();
        // gone at its slot, fading 300 ms; Beta moves from 30 to 0 over the row width (490 ms), ease out
        assert_eq!((o.shown.as_slice(), o.gone.as_slice()), (&[1][..], &[(0, 0.0, 100.0)][..]));
        assert_eq!(items[1].y, (30.0, 0.0, 100.0, 490.0));
        assert!(item_y(&items[1], 345.0) > 0.0 && item_y(&items[1], 590.0) == 0.0);
    }
}
