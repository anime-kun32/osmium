//! The import overlay over osu!direct (osmium's own; stable has none): the beatmap sets of the user's osu!(stable) install or
//! osu!(lazer) library (`sources`) as osu!direct-style rows, picked in bulk and copied into osmium's Songs/. Laid out like the screen under it (virtual units, 480 high):
//! a black backdrop (alpha 0.6, osu!direct's controls fading out under it; everything fading in / out over 200 ms), the search box at (20, 20) filtering as you type (every word in
//! artist / title / creator / folder), the info line at (20, 40), pButtons Select all (YellowGreen) / Select none (Gray) / Import (Orange)
//! at (330 / 435 / 540, 20), "Import from:" and a tab per install found at (5, 55) (11 bold; the current one YellowGreen, hovered white,
//! others grey; each keeps its own list and picks; switching closes the beatmap dialog), the checkbox "Show already imported maps" at (320, 54), rows in the
//! same scroll area. A click on a row toggles it (selected: pink); maps osmium already has are blue and can't be picked. Back / Esc close it;
//! an import carries on in the background. Opening, the top bar (search box to checkbox) slides down from above (400 ms, ease out);
//! once a list is read its rows fade in over 300 ms (as osu!direct's) while moving 50 in from the left (linear, as its rows' exit). Closing only fades
//! everything out (200 ms).
use super::*;

const LABELS: [(&str, [u8; 3]); 3] = [("Select all", [154, 205, 50]), ("Select none", [128, 128, 128]), ("Import", [255, 165, 0])];
const CHECK_LABEL: &str = "Show already imported maps";

/// A listed set: picked, being imported (since), hover (as osu!direct's rows), thumbnail, lower-cased search text, slot y (from, to,
/// start, duration; ease out, as osu!direct's rows)
struct Item { set: LocalSet, selected: bool, importing: Option<f64>, hov: (bool, f64, f32), thumb: Option<(Arc<Image>, f64)>, thumb_asked: bool, key: String, y: (f32, f32, f64, f64) }

fn item_y(it: &Item, now: f64) -> f32 { let (a, b, t0, d) = it.y; a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) }) }

pub(super) struct Overlay {
    opened: f64, closing: Option<f64>,
    /// the installs found, the one shown, the others' lists while hidden, read errors, tab hovers
    sources: Vec<Source>, source: Source, stash: [Option<Vec<Item>>; 2], errors: [Option<String>; 2], tab_hov: Vec<(bool, f64)>,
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
    pub(super) fn new(now: f64, sources: Vec<Source>) -> Self {
        Self { opened: now, closing: None, source: sources[0], tab_hov: vec![(false, f64::MIN); sources.len()], sources, stash: [None, None], errors: [None, None], items: None, loaded_at: now, shown: vec![], gone: vec![], query: String::new(), edit: TextEdit::default(),
            scroll: Scroll { pos: 0.0, vel: 0.0, decay: -0.98, max: 0.0 }, drag: Drag::default(), thumb_a: Fade { from: 0.0, to: 0.0, t0: now, dur: 50.0 },
            thumb_shown: false, thumb_hov: false, show_have: false, check_at: f64::MIN, btn_hov: [(false, f64::MIN); 3], flash: [f64::MIN; 3], press: None,
            release_on: None, queued: 0, done: 0, failed: 0 }
    }

    pub(super) fn source(&self) -> Source { self.source }

    /// An install's list arrived (or couldn't be read: the error shows on the info line).
    pub(super) fn set_list(&mut self, now: f64, source: Source, sets: Result<Vec<LocalSet>, String>) {
        let (sets, err) = match sets { Ok(v) => (v, None), Err(e) => (vec![], Some(e)) };
        self.errors[source.index()] = err;
        let items = sets.into_iter().map(|set| {
            let m = &set.map;
            let key = format!("{} {} {} {}", m.artist, m.title, m.creator, set.folder).to_lowercase();
            Item { set, selected: false, importing: None, hov: (false, f64::MIN, 25.0), thumb: None, thumb_asked: false, key, y: (f32::NAN, f32::NAN, now, 0.0) }
        }).collect();
        if source != self.source { self.stash[source.index()] = Some(items); return }
        self.items = Some(items);
        self.loaded_at = now;
        self.refilter(now);
    }

    /// Show another install's list (read it first when it hasn't been); its rows slide in again.
    fn switch(&mut self, d: &mut Direct, now: f64, to: Source) {
        if to == self.source { return }
        self.stash[self.source.index()] = self.items.take();
        self.source = to;
        self.items = self.stash[to.index()].take();
        if self.items.is_none() { d.events.push(Event::ImportScan(to)) }
        (self.gone, self.loaded_at) = (vec![], now);
        d.events.push(Event::ImportClosed);
        self.refilter(now);
    }

    /// A folder finished importing: on success its row slides out and the rows under it move up (over the row width in ms).
    pub(super) fn imported(&mut self, now: f64, source: Source, folder: &str, ok: bool, vw: f32) {
        if source != self.source {
            if let Some(it) = self.stash[source.index()].iter_mut().flatten().find(|i| i.set.folder == folder) { it.importing = None; it.set.exists |= ok }
            if ok { self.done += 1 } else { self.failed += 1 }
            return;
        }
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
        for i in std::iter::once(&mut self.items).chain(self.stash.iter_mut()).flatten().flatten().filter(|i| i.set.map.set_id == set) { i.thumb = Some((img.clone(), now)) }
    }

    fn refilter(&mut self, now: f64) {
        let words: Vec<String> = self.query.to_lowercase().split_whitespace().map(String::from).collect();
        self.shown = self.items.iter().flatten().enumerate().filter(|(_, i)| (self.show_have || !i.set.exists) && words.iter().all(|w| i.key.contains(w.as_str()))).map(|(k, _)| k).collect();
        self.scroll = Scroll { pos: 0.0, vel: 0.0, decay: -0.98, max: (self.shown.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0) };
        self.slots(now, None);
    }

    pub(super) fn alpha(&self, now: f64) -> f32 { self.closing.map_or(prog(now, self.opened, 200.0), |t| 1.0 - prog(now, t, 200.0)) }

    /// How far the top bar has come down since opening (0 .. 1: 400 ms, ease out); closing only fades it.
    fn slide(&self, now: f64) -> f32 { ease_out(prog(now, self.opened, 400.0)) }

    /// Closing also closes the beatmap dialog it opened.
    fn close(&mut self, d: &mut Direct, now: f64) { if self.closing.is_none() { self.closing = Some(now); d.events.push(Event::ImportClosed) } }

    /// The tabs' hit boxes (virtual units), after "Import from:".
    fn tab_rects(&self, d: &mut Direct, h: f32) -> Vec<[f32; 4]> {
        let mut x = 5.0 + d.text_w("Import from:", 11.0, Face::Bold, h) + 8.0;
        self.sources.iter().map(|s| { let w = d.text_w(s.label(), 11.0, Face::Bold, h); let r = [x, 55.0, x + w, 69.0]; x += w + 10.0; r }).collect()
    }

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
        let tabs = self.tab_rects(d, h);
        for (k, &r) in tabs.iter().enumerate() {
            let on = inside(r) && self.sources[k] != self.source;
            if on != self.tab_hov[k].0 { self.tab_hov[k] = (on, now); if on { sounds.push("click-short") } }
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
            else if let Some(k) = (0..tabs.len()).find(|&k| self.tab_hov[k].0) { self.press = Some(4 + k) }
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
                    d.events.push(Event::RespondLocal(self.source, it.set.clone()));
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
                            if !folders.is_empty() { d.events.push(Event::Import(self.source, folders)) }
                        }
                    }
                }
                Some(3) if inside(check) => {
                    self.show_have = !self.show_have;
                    self.check_at = now;
                    sounds.push(if self.show_have { "!check-on" } else { "!check-off" });
                    self.refilter(now);
                }
                Some(t) if t >= 4 && tabs.get(t - 4).is_some_and(|&r| inside(r)) => {
                    sounds.push("click-short-confirm");
                    self.switch(d, now, self.sources[t - 4]);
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
            Some(_) if self.errors[self.source.index()].is_some() => format!("Couldn't read {}: {}", self.source.label(), self.errors[self.source.index()].as_deref().unwrap_or("")),
            Some(v) if v.is_empty() => format!("No beatmaps found in {}", self.source.label()),
            Some(_) if busy => format!("Importing {} of {}...", self.done + self.failed + 1, self.queued),
            Some(_) => {
                let mut s = format!("{} {}, {selected} selected", self.shown.len(), if self.shown.len() == 1 { "map" } else { "maps" });
                if self.done > 0 { s += &format!(", {} imported", self.done) }
                if self.failed > 0 { s += &format!(", {} failed", self.failed) }
                s
            }
        };
        d.text(cv, &info, 11.0, Face::Bold, (20.0, 40.0), (0.0, 0.0), [154, 205, 50], a, false);
        d.text(cv, "Import from:", 11.0, Face::Bold, (5.0, 55.0), (0.0, 0.0), WHITE, a, false);
        for (k, r) in self.tab_rects(d, h).into_iter().enumerate() {
            let c = if self.sources[k] == self.source { [154, 205, 50] } else if self.tab_hov[k].0 { WHITE } else { [160, 160, 160] };
            d.text(cv, self.sources[k].label(), 11.0, Face::Bold, (r[0], 55.0), (0.0, 0.0), c, a, false);
        }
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
        for (ix, y, dx, fade) in rows {
            let y = 82.0 + y - self.scroll.pos;
            if y > 432.0 || y + 30.0 < 82.0 { continue }
            // in like an osu!direct row (its 300 ms linear fade in), coming 50 from the left: a finished download's way out (50 right,
            // 300 ms, linear), mirrored
            let dx = dx - 50.0 * (1.0 - prog(now, self.loaded_at, 300.0));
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

    fn set(folder: &str, artist: &str, exists: bool) -> LocalSet {
        let map = OnlineMap::parse("x|a|t|c|1|0|d|5|1|0|0|0").unwrap();
        LocalSet { folder: folder.into(), map: OnlineMap { artist: artist.into(), server_file: folder.into(), ..map }, exists, audio: "a.mp3".into(), preview: -1 }
    }

    #[test]
    fn rows_toggle_filter_and_import() {
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: true };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable, Source::Lazer]);
        let mut t = 0.0;
        let mut step = |d: &mut Direct, (x, y): (f32, f32), buttons: i32, edits: &[Edit], escape: bool| {
            t += 16.0;
            d.update(t, &In { mouse: (x, y), buttons, wheel: 0.0, edits, enter: false, escape, taken: false, leaving: false, chat: false }, (640, 480));
        };
        let mut click = |d: &mut Direct, at: (f32, f32)| for b in [0, 1, 0] { step(d, at, b, &[], false) };
        // the icon (4:3: right of the checkbox row) opens the overlay and asks for the list
        click(&mut d, (620.0, 63.0));
        assert!(d.import.is_some() && d.take_events().contains(&Event::ImportScan(Source::Stable)));
        d.import_list(100.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false), set("3 c", "Gamma", true)]));
        // the imported one is hidden; a click on the first row picks it
        assert_eq!(d.import.as_ref().unwrap().shown, [0, 1]);
        click(&mut d, (100.0, 95.0));
        assert!(d.import.as_ref().unwrap().items.as_ref().unwrap()[0].selected);
        assert!(matches!(&d.take_events()[..], [Event::RespondLocal(Source::Stable, s)] if s.folder == "1 a"));
        // typing filters; Select all picks what is shown, Import sends every picked folder
        let step2 = |d: &mut Direct, edits: &[Edit], escape: bool| d.update(2000.0, &In { mouse: (0.0, 0.0), buttons: 0, wheel: 0.0, edits, enter: false, escape, taken: false, leaving: false, chat: false }, (640, 480));
        step2(&mut d, &[Edit::typed("bet")], false);
        assert_eq!(d.import.as_ref().unwrap().shown, [1]);
        click(&mut d, (380.0, 30.0));
        click(&mut d, (590.0, 30.0));
        assert_eq!(d.take_events(), [Event::Import(Source::Stable, vec!["1 a".into(), "2 b".into()])]);
        d.imported(1900.0, Source::Stable, "1 a", true);
        d.imported(1900.0, Source::Stable, "2 b", false);
        let o = d.import.as_ref().unwrap();
        assert_eq!((o.done, o.failed, o.items.as_ref().unwrap()[0].set.exists), (1, 1, true));
        // the imported row slid out of the list (the filter shows Beta only)
        assert_eq!((o.shown.as_slice(), o.gone.len()), (&[1][..], 0));
        // Esc closes it (fading out over 200 ms), then osu!direct has the screen again
        step2(&mut d, &[], true);
        d.update(2300.0, &In { mouse: (0.0, 0.0), buttons: 0, wheel: 0.0, edits: &[], enter: false, escape: false, taken: false, leaving: false, chat: false }, (640, 480));
        assert!(d.import.is_none() && d.take_events().contains(&Event::ImportClosed));
    }

    #[test]
    fn an_imported_row_slides_out_and_the_rest_move_up() {
        let mut o = Overlay::new(0.0, vec![Source::Stable]);
        o.set_list(0.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]));
        o.imported(100.0, Source::Stable, "1 a", true, 640.0);
        let items = o.items.as_ref().unwrap();
        // gone at its slot, fading 300 ms; Beta moves from 30 to 0 over the row width (490 ms), ease out
        assert_eq!((o.shown.as_slice(), o.gone.as_slice()), (&[1][..], &[(0, 0.0, 100.0)][..]));
        assert_eq!(items[1].y, (30.0, 0.0, 100.0, 490.0));
        assert!(item_y(&items[1], 345.0) > 0.0 && item_y(&items[1], 590.0) == 0.0);
        // closing fades; the top bar stays down (it only slides in on opening)
        o.closing = Some(1000.0);
        assert_eq!((o.slide(1100.0), o.alpha(1100.0)), (1.0, 0.5));
    }

    #[test]
    fn tabs_switch_installs_keeping_each_list() {
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: true };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable, Source::Lazer]);
        d.import = Some(Box::new(Overlay::new(0.0, vec![Source::Stable, Source::Lazer])));
        d.import_list(10.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false)]));
        d.import.as_mut().unwrap().items.as_mut().unwrap()[0].selected = true;
        // a lazer answer before its tab is shown waits for it; switching shows it, the stable list (with its pick) waits
        d.import_list(20.0, Source::Lazer, Err("broken".into()));
        let mut o = d.import.take().unwrap();
        o.switch(&mut d, 30.0, Source::Lazer);
        assert_eq!((o.source(), o.items.as_ref().map(Vec::len), o.errors[1].as_deref()), (Source::Lazer, Some(0), Some("broken")));
        assert_eq!(d.take_events(), [Event::ImportClosed]);
        // back: the stable list as it was; a lazer import finishing meanwhile is counted
        o.switch(&mut d, 40.0, Source::Stable);
        assert!(o.items.as_ref().unwrap()[0].selected);
        o.imported(50.0, Source::Lazer, "x", true, 640.0);
        assert_eq!(o.done, 1);
        // a tab never read asks for its list
        let mut o2 = Overlay::new(0.0, vec![Source::Stable, Source::Lazer]);
        o2.switch(&mut d, 60.0, Source::Lazer);
        assert!(d.take_events().contains(&Event::ImportScan(Source::Lazer)));
    }
}
