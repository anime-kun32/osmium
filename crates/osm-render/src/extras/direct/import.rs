//! osu!direct's Import tab (osmium's own; stable has none): the beatmap sets of the user's osu!(stable) install or
//! osu!(lazer) library (`sources`) as osu!direct's rows, picked in bulk and copied into osmium's Songs/. Laid out like the osu!direct tab,
//! in its place (virtual units, 480 high): the search box at (20, 20), the info line at (20, 40), pButtons Select all (YellowGreen) / Select none (Gray)
//! (330 / 435, 20; importing is the osu!direct panel dialog's Import: every ticked set), "Mode:" at (180, 55) with osu!direct's Mode
//! dropdown (220, 54, 85 wide: sets with a difficulty of that ruleset), "Import from:" (11 bold, (5, 55)) and a dropdown of the installs found after it (osu!direct's
//! dropdowns: header, list motion, sounds; each install keeps its own list and picks; changing closes the beatmap dialog). The first visit reads
//! every install and shows the one with more sets (stable on a tie) unless one was picked meanwhile. The checkbox "Show
//! already imported maps" at (320, 54), rows in the same scroll area.
//! Switching tabs swaps the screens at once; picks, lists and filters stay for the next visit (the beatmap dialog closes on leaving and
//! the newest tick's comes back). Esc / Back leave osu!direct from either tab.
//!
//! Rows are osu!direct's (`Direct::draw_row`) 20 further right, with a pCheckbox (0.88) centred at (20, row + 14) for sets osmium doesn't
//! have; ticking one picks the set (the row turns pink) and makes it the osu!direct panel's beatmap dialog (image, Import / Cancel / View
//! Listing, preview), the earlier ticks listed under it newest first (the dialog's text lines only; `Panel::set_stack`); unticking the
//! dialog's set (or its Cancel) moves the dialog to the next newest tick, none left closes it. With nothing picked a row works as on osu!direct: a click opens the beatmap dialog
//! (preview), a click on the row whose dialog is up imports it (the row flashes green like a download start and says " [Importing]");
//! with anything picked, a click on a row ticks / unticks it like its checkbox. Animations are osu!direct's. A filter change (typing,
//! after 600 ms or at Enter; the checkbox; a tab change; opening) is a search like osu!direct's: "Searching...", the `searching`
//! spinner fades in over 200 ms and the rows shown dim out over 1000 ms (their thumbnails go at once); it answers once the spinner is in
//! (`SEARCH_MS`; the filter is instant) or the install's list is read: the dimmed rows leave (300 ms fade from where they got to, 50
//! right), the matches fade in over 300 ms, the spinner fades out over 200 ms. An imported row
//! fades out over 300 ms moving 50 right; the rows under a removed one move up over the row width in ms (ease out).
use super::*;

const LABELS: [(&str, [u8; 3]); 2] = [
    ("Select all", [154, 205, 50]),
    ("Select none", [128, 128, 128]),
];
const CHECK_LABEL: &str = "Show already imported maps";
/// the "Import from:" dropdown's width (osu!direct's Mode one is 85; the labels here are longer)
const DROP_W: f32 = 95.0;

/// An osu!direct dropdown (its Status / Mode ones) at (x, 54), `w` wide: open (since), closing (since, age at close), hovered list row,
/// header hover (on, since), pressed list row (and where).
struct Dropdown {
    x: f32,
    w: f32,
    open: Option<f64>,
    closing: Option<(f64, f64)>,
    hov: Option<usize>,
    head: (bool, f64),
    press: Option<(usize, (f32, f32))>,
}

impl Dropdown {
    const Y: f32 = 54.0;
    fn new(x: f32, w: f32) -> Self {
        Self {
            x,
            w,
            open: None,
            closing: None,
            hov: None,
            head: (false, f64::MIN),
            press: None,
        }
    }

    /// List row k of n: (y offset, alpha) while open or closing (osu!direct's row motion).
    fn row(&self, k: usize, n: usize, now: f64) -> Option<(f32, f32)> {
        match (self.open, self.closing) {
            (Some(t), _) => drop_row_motion(k, n, now - t, None),
            (_, Some((t, age))) => drop_row_motion(k, n, age, Some(now - t)),
            _ => None,
        }
    }

    fn shut(&mut self, now: f64) {
        if let Some(t) = self.open.take() {
            self.closing = Some((now, now - t))
        }
        self.hov = None;
    }

    /// The open list's row under `m` (hover "click-short" on a change).
    fn hover_list(
        &mut self,
        n: usize,
        (mx, my): (f32, f32),
        now: f64,
        sounds: &mut Vec<&'static str>,
    ) -> Option<usize> {
        let opt = self.open.and_then(|_| {
            (0..n).rev().find(|&k| {
                mx >= self.x
                    && mx <= self.x + self.w + 2.0
                    && self
                        .row(k, n, now)
                        .is_some_and(|(oy, _)| my >= Self::Y + oy && my < Self::Y + oy + 17.0)
            })
        });
        if self.open.is_some() && opt != self.hov {
            if opt.is_some() {
                sounds.push("click-short")
            }
            self.hov = opt
        }
        opt
    }

    /// The header's hover (`free`: no list row is under the mouse and no other list is open).
    fn hover_head(
        &mut self,
        (mx, my): (f32, f32),
        free: bool,
        now: f64,
        sounds: &mut Vec<&'static str>,
    ) {
        let on = free
            && mx >= self.x
            && mx < self.x + self.w + 2.0
            && my >= Self::Y
            && my < Self::Y + 15.0;
        if on != self.head.0 {
            self.head = (on, now);
            if on {
                sounds.push("click-short")
            }
        }
    }

    /// A release: the row pressed, when released over it within 10 units (the list closes, "click-short-confirm").
    fn release(
        &mut self,
        hov: Option<usize>,
        (mx, my): (f32, f32),
        now: f64,
        sounds: &mut Vec<&'static str>,
    ) -> Option<usize> {
        let (k, p) = self.press.take().filter(|_| self.open.is_some())?;
        if hov != Some(k) || (mx - p.0).hypot(my - p.1) >= 10.0 {
            return None;
        }
        sounds.push("click-short-confirm");
        self.shut(now);
        Some(k)
    }

    /// The header: (0,0,0,128) rounded box (hovered (187,17,119)), `label` 13 pt, chevron_down.
    fn draw_head(&self, d: &mut Direct, cv: &mut Canvas, label: &str, a: f32, r: f32) {
        let (bg, ba) = if self.head.0 {
            (DARK_PINK, 1.0)
        } else {
            ([0; 3], 128.0 / 255.0)
        };
        rrect(
            cv,
            self.x,
            Self::Y,
            self.x + self.w + 2.0,
            Self::Y + 15.0,
            [RAD; 4],
            bg,
            ba * a,
            r,
        );
        d.text(
            cv,
            label,
            13.0,
            Face::Regular,
            (self.x + 2.0, Self::Y),
            (0.0, 0.0),
            WHITE,
            a,
            false,
        );
        d.text(
            cv,
            "\u{f078}",
            14.0,
            Face::Awesome,
            (self.x + self.w - 8.0, Self::Y + 8.0),
            (0.5, 0.5),
            WHITE,
            a,
            false,
        );
    }

    /// The open (or closing) list: rows (width + 2) × 17, (0,0,0,240), hovered (187,17,119), 12 pt text padded (12, 3) × H/768 px, bold
    /// for `cur`, a black chevron_right 10 at (6, 9).
    #[allow(clippy::too_many_arguments)]
    fn draw_list(
        &self,
        d: &mut Direct,
        cv: &mut Canvas,
        labels: &[String],
        cur: usize,
        now: f64,
        a: f32,
        r: f32,
    ) {
        let n = labels.len();
        let hov = if self.open.is_some() { self.hov } else { None };
        for (k, label) in labels.iter().enumerate() {
            let Some((oy, fa)) = self.row(k, n, now) else {
                continue;
            };
            let (ry, fa) = (Self::Y + oy, fa * a);
            let (bg, ba) = if hov == Some(k) {
                (DARK_PINK, 1.0)
            } else {
                ([0; 3], 240.0 / 255.0)
            };
            let (top, bottom) = (
                if k == 0 { RAD } else { 0.0 },
                if k + 1 == n { RAD } else { 0.0 },
            );
            rrect(
                cv,
                self.x,
                ry,
                self.x + self.w + 2.0,
                ry + 17.0,
                [top, top, bottom, bottom],
                bg,
                ba * fa,
                r,
            );
            d.text(
                cv,
                label,
                12.0,
                if k == cur { Face::Bold } else { Face::Regular },
                (self.x + 12.0 * 480.0 / 768.0, ry + 3.0 * 480.0 / 768.0),
                (0.0, 0.0),
                WHITE,
                fa,
                false,
            );
            d.text(
                cv,
                "\u{f054}",
                10.0,
                Face::Awesome,
                (self.x + 6.0, ry + 9.0),
                (0.5, 0.5),
                [0; 3],
                fa,
                false,
            );
        }
    }
}
/// the row's left (the checkbox before it) and the checkbox's size
const ROW_X: f32 = 30.0;
const BOX: f32 = 0.88;

/// A listed set: ticked (and when it changed), being imported (since), hover (as osu!direct's rows), thumbnail, shown since (fade in),
/// lower-cased search text, slot y (from, to, start, duration; ease out, as osu!direct's rows)
struct Item {
    /// `tick`: when it was ticked (a running count: the newest tick is the panel's dialog)
    set: LocalSet,
    selected: bool,
    check_at: f64,
    tick: u64,
    importing: Option<f64>,
    hov: (bool, f64, f32),
    thumb: Option<(Arc<Image>, f64)>,
    thumb_asked: bool,
    born: f64,
    key: String,
    y: (f32, f32, f64, f64),
    /// the share of it copied in so far (osu!direct's green download bar)
    progress: Option<f64>,
}

/// A set's osu!direct panel row id: `IMPORT_ROW` (never a download's) | FNV-1a of install + folder.
pub(super) fn row_id(source: Source, folder: &str) -> u64 {
    let h = std::iter::once(source as u8)
        .chain(folder.bytes())
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
        });
    IMPORT_ROW | (h >> 1)
}

fn item_y(it: &Item, now: f64) -> f32 {
    let (a, b, t0, d) = it.y;
    a + (b - a) * ease_out(if d <= 0.0 { 1.0 } else { prog(now, t0, d) })
}

/// A row's look, kept for a row that is leaving.
#[derive(Clone)]
struct Look {
    map: OnlineMap,
    thumb: Option<(Arc<Image>, f64)>,
    born: f64,
    bg: ([u8; 3], f32),
    sub: String,
    suffix: &'static str,
    check: Option<(bool, f64)>,
    progress: Option<f64>,
}

/// A row leaving: its look, y, since, dimmed (1000 ms fade in place) or removed (300 ms fade + 50 right), the alpha it fades from
/// (a dimmed row removed when the search answers fades on from where its dimming got to, as stable's FadeOut does)
struct Gone {
    look: Look,
    y: f32,
    t0: f64,
    dim: bool,
    from: f32,
}

/// How long a search takes before its results show: the spinner's fade in (the filter itself is instant)
const SEARCH_MS: f64 = 200.0;

pub(super) struct ImportTab {
    /// the installs found, the one shown, the others' lists while hidden, read errors (`Some("")` once read without one); `auto`: the
    /// one shown is still the automatic pick (the install with more sets, decided once every list is read)
    sources: Vec<Source>,
    source: Source,
    stash: [Option<Vec<Item>>; 2],
    errors: [Option<String>; 2],
    read: [bool; 2],
    auto: bool,
    /// the "Import from:" dropdown (installs) and the "Mode:" one (osu!direct's: All / osu! / osu!taiko / osu!catch / osu!mania), the mode
    /// shown (0 All, else ruleset + 1)
    src_drop: Dropdown,
    mode_drop: Dropdown,
    mode: usize,
    /// `None` while the install is read
    items: Option<Vec<Item>>,
    /// the items shown (filter: the search words, imported maps only with the checkbox on), rows leaving
    shown: Vec<usize>,
    gone: Vec<Gone>,
    /// the text, when the filter follows it (−1: no change waiting); a search running (since), the `searching` spinner's alpha
    query: String,
    edit: TextEdit,
    next_filter: f64,
    searching: Option<f64>,
    spinner_a: Fade,
    scroll: Scroll,
    drag: Drag,
    thumb_a: Fade,
    thumb_shown: bool,
    thumb_hov: bool,
    show_have: bool,
    check_at: f64,
    btn_hov: [(bool, f64); 3],
    flash: [f64; 3],
    press: Option<usize>,
    release_on: Option<(usize, bool, (f32, f32))>,
    /// the set whose beatmap dialog this opened (a click on it while the dialog is up imports it), whether that is the newest tick's,
    /// the tick count
    responding: Option<String>,
    dialog_ticked: bool,
    ticks: u64,
    /// sets sent off to import, finished, failed
    queued: usize,
    done: usize,
    failed: usize,
}

impl ImportTab {
    pub(super) fn new(now: f64, sources: Vec<Source>) -> Self {
        Self {
            source: sources[0],
            sources,
            stash: [None, None],
            errors: [None, None],
            read: [false; 2],
            auto: true,
            src_drop: Dropdown::new(70.0, DROP_W),
            mode_drop: Dropdown::new(DROPS[1].0, DROPS[1].2),
            mode: 0,
            items: None,
            shown: vec![],
            gone: vec![],
            query: String::new(),
            edit: TextEdit::default(),
            next_filter: -1.0,
            // opening is a search: the spinner until the install's list is read
            searching: Some(now),
            spinner_a: Fade {
                from: 0.0,
                to: 1.0,
                t0: now,
                dur: 200.0,
            },
            scroll: Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            drag: Drag::default(),
            thumb_a: Fade {
                from: 0.0,
                to: 0.0,
                t0: now,
                dur: 50.0,
            },
            thumb_shown: false,
            thumb_hov: false,
            show_have: false,
            check_at: f64::MIN,
            btn_hov: [(false, f64::MIN); 3],
            flash: [f64::MIN; 3],
            press: None,
            release_on: None,
            responding: None,
            dialog_ticked: false,
            ticks: 0,
            queued: 0,
            done: 0,
            failed: 0,
        }
    }

    /// An install's list arrived (or couldn't be read: the error shows on the info line).
    pub(super) fn set_list(
        &mut self,
        now: f64,
        source: Source,
        sets: Result<Vec<LocalSet>, String>,
    ) {
        let (sets, err) = match sets {
            Ok(v) => (v, None),
            Err(e) => (vec![], Some(e)),
        };
        (self.errors[source.index()], self.read[source.index()]) = (err, true);
        let items = sets
            .into_iter()
            .map(|set| {
                let m = &set.map;
                let key =
                    format!("{} {} {} {}", m.artist, m.title, m.creator, set.folder).to_lowercase();
                Item {
                    set,
                    selected: false,
                    check_at: f64::MIN,
                    tick: 0,
                    importing: None,
                    hov: (false, f64::MIN, 25.0),
                    thumb: None,
                    thumb_asked: false,
                    born: now,
                    key,
                    y: (f32::NAN, f32::NAN, now, 0.0),
                    progress: None,
                }
            })
            .collect();
        if source != self.source {
            self.stash[source.index()] = Some(items)
        } else {
            self.items = Some(items)
        }
        // every install read and none picked by hand: show the one with more sets (stable on a tie)
        if self.auto && self.sources.iter().all(|s| self.read[s.index()]) {
            self.auto = false;
            let count = |o: &Self, s: Source| {
                if s == o.source {
                    o.items.as_ref()
                } else {
                    o.stash[s.index()].as_ref()
                }
                .map_or(0, Vec::len)
            };
            let best = self.sources.iter().copied().fold(self.source, |b, s| {
                if count(self, s) > count(self, b) {
                    s
                } else {
                    b
                }
            });
            if best != self.source {
                self.stash[self.source.index()] = self.items.take();
                (self.source, self.items) = (best, self.stash[best.index()].take());
            }
        }
        // (the search waiting for it answers on the next frame, once its spinner faded in)
        if self.searching.is_none() && source == self.source {
            self.finish_search(now)
        }
    }

    /// The search is waiting for lists: the shown install's, and while the pick is automatic, every install's.
    fn waiting(&self) -> bool {
        self.items.is_none() || (self.auto && !self.sources.iter().all(|s| self.read[s.index()]))
    }

    /// Show another install's list (read it first when it hasn't been): a search, answered once that list is there.
    fn switch(&mut self, d: &mut Direct, now: f64, to: Source, vw: f32) {
        self.auto = false;
        if to == self.source {
            return;
        }
        self.search(now, vw);
        self.stash[self.source.index()] = self.items.take();
        self.source = to;
        self.items = self.stash[to.index()].take();
        if self.items.is_none() {
            d.events.push(Event::ImportScan(to))
        }
        d.events.push(Event::ImportClosed);
        self.responding = None;
    }

    /// The osu!direct panel's rows for this tab: the sets being imported ("importing..."), in list order; ids `IMPORT_ROW` | a hash
    /// of install + folder.
    pub(super) fn panel_rows(&self) -> Vec<crate::downloads::Item> {
        use crate::downloads::{Item as Row, Status};
        self.items
            .iter()
            .flatten()
            .filter(|it| it.importing.is_some())
            .map(|it| {
                let m = &it.set.map;
                let title = if m.artist.is_empty() {
                    m.title.clone()
                } else {
                    format!("{} - {}", m.artist, m.title)
                };
                Row {
                    id: row_id(self.source, &it.set.folder),
                    title,
                    status: Status::Importing,
                    progress: None,
                }
            })
            .collect()
    }

    /// The ticked sets under the panel's dialog (which shows the newest tick): the others, newest first.
    pub(super) fn panel_stack(&self) -> Vec<(u64, OnlineMap)> {
        let mut v: Vec<&Item> = self
            .items
            .iter()
            .flatten()
            .filter(|it| it.selected)
            .collect();
        v.sort_by_key(|it| std::cmp::Reverse(it.tick));
        v.into_iter()
            .skip(1)
            .map(|it| (row_id(self.source, &it.set.folder), it.set.map.clone()))
            .collect()
    }

    /// Tick / untick item `ix` (a tick is the newest).
    fn set_tick(&mut self, ix: usize, on: bool, now: f64) {
        self.ticks += on as u64;
        let (n, it) = (self.ticks, &mut self.items.as_mut().unwrap()[ix]);
        if it.selected != on {
            (it.selected, it.check_at) = (on, now)
        }
        if on {
            it.tick = n
        }
    }

    /// The panel's dialog follows the ticks: the newest tick's set (with its preview) after any change; none left: it closes (a dialog
    /// opened by a plain click, with nothing ticked, is left alone).
    fn sync_dialog(&mut self, d: &mut Direct) {
        let top = self
            .items
            .iter()
            .flatten()
            .filter(|it| it.selected)
            .max_by_key(|it| it.tick);
        // (the panel already showing it, e.g. a plain click's dialog then its checkbox: kept as it is, its preview playing on)
        // (one this opened as the ticked dialog counts as shown: the panel only reports it a frame later)
        let shown = |it: &Item| {
            self.responding.as_deref() == Some(it.set.folder.as_str())
                && (self.dialog_ticked || d.responding == Some(it.set.map.set_id))
        };
        match top {
            Some(it) if shown(it) => self.dialog_ticked = true,
            Some(it) => {
                // (the dialog it replaces collapses into the list when its set is still ticked)
                let collapse = self.responding.as_deref().is_some_and(|f| {
                    self.items
                        .iter()
                        .flatten()
                        .any(|i| i.selected && i.set.folder == f)
                });
                d.events
                    .push(Event::RespondLocal(self.source, it.set.clone(), collapse));
                (self.responding, self.dialog_ticked) = (Some(it.set.folder.clone()), true);
            }
            None if self.dialog_ticked => {
                d.events.push(Event::ImportClosed);
                (self.responding, self.dialog_ticked) = (None, false);
            }
            _ => {}
        }
    }

    /// A stacked set (or the dialog's Cancel) asked to untick it (false: no such ticked set).
    pub(super) fn unpick(&mut self, d: &mut Direct, now: f64, id: u64) -> bool {
        let source = self.source;
        let Some(ix) = self
            .items
            .iter()
            .flatten()
            .position(|it| it.selected && row_id(source, &it.set.folder) == id)
        else {
            return false;
        };
        self.set_tick(ix, false, now);
        self.sync_dialog(d);
        true
    }

    /// A folder finished importing: on success its row leaves (300 ms fade, 50 right) and the rows under it move up (over the row
    /// width in ms); a failure ends its green flash.
    pub(super) fn imported(&mut self, now: f64, source: Source, folder: &str, ok: bool, vw: f32) {
        if source != self.source {
            if let Some(it) = self.stash[source.index()]
                .iter_mut()
                .flatten()
                .find(|i| i.set.folder == folder)
            {
                it.importing = None;
                it.set.exists |= ok
            }
            if ok {
                self.done += 1
            } else {
                self.failed += 1
            }
            return;
        }
        let Some(ix) = self
            .items
            .iter()
            .flatten()
            .position(|i| i.set.folder == folder)
        else {
            return;
        };
        if !ok {
            let it = &mut self.items.as_mut().unwrap()[ix];
            (it.importing, it.progress) = (None, None);
            self.failed += 1;
            return;
        }
        self.done += 1;
        // done: the bar full green as it leaves (a finished osu!direct download's)
        self.items.as_mut().unwrap()[ix].progress = Some(1.0);
        if let Some(k) = self.shown.iter().position(|&i| i == ix) {
            let g = Gone {
                look: self.look(ix, now, vw),
                y: item_y(&self.items.as_ref().unwrap()[ix], now),
                t0: now,
                dim: false,
                from: 1.0,
            };
            self.gone.push(g);
            self.shown.remove(k);
            self.slots(now, Some(Direct::row_w(vw) as f64));
            self.scroll.max = (self.shown.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0);
        }
        let it = &mut self.items.as_mut().unwrap()[ix];
        (it.importing, it.set.exists) = (None, true);
    }

    /// The beatmap dialog's Import: every ticked set when its set is one of them (the dialog closes), else that set alone. False: nothing
    /// to import.
    pub(super) fn import_from_dialog(&mut self, d: &mut Direct, now: f64, folder: &str) -> bool {
        let ticked = self
            .items
            .iter()
            .flatten()
            .any(|it| it.selected && it.set.folder == folder);
        if !ticked {
            if !self.import_folder(now, folder) {
                return false;
            }
            d.events
                .push(Event::Import(self.source, vec![folder.into()]));
            return true;
        }
        let mut folders = vec![];
        for it in self
            .items
            .as_mut()
            .unwrap()
            .iter_mut()
            .filter(|it| it.selected)
        {
            (it.selected, it.importing) = (false, Some(now));
            folders.push(it.set.folder.clone())
        }
        self.queued += folders.len();
        d.events.push(Event::Import(self.source, folders));
        self.sync_dialog(d);
        true
    }

    /// The share of a set copied in so far.
    pub(super) fn copy_progress(&mut self, source: Source, folder: &str, p: f64) {
        let list = if source == self.source {
            self.items.as_mut()
        } else {
            self.stash[source.index()].as_mut()
        };
        if let Some(it) = list
            .into_iter()
            .flatten()
            .find(|i| i.set.folder == folder && i.importing.is_some())
        {
            it.progress = Some(p)
        }
    }

    /// Start importing that folder of the install shown (the beatmap dialog's Import, a second click on a row): its row flashes green.
    pub(super) fn import_folder(&mut self, now: f64, folder: &str) -> bool {
        let Some(it) = self
            .items
            .iter_mut()
            .flatten()
            .find(|i| i.set.folder == folder && !i.set.exists && i.importing.is_none())
        else {
            return false;
        };
        (it.selected, it.importing) = (false, Some(now));
        self.queued += 1;
        true
    }

    /// The shown rows to their slots: at once, or moving over `dur` ms.
    fn slots(&mut self, now: f64, dur: Option<f64>) {
        let Some(items) = self.items.as_mut() else {
            return;
        };
        for (k, &ix) in self.shown.iter().enumerate() {
            let (it, slot) = (&mut items[ix], k as f32 * 30.0);
            match dur {
                Some(d) if !it.y.1.is_nan() => {
                    if it.y.1 != slot {
                        it.y = (item_y(it, now), slot, now, d)
                    }
                }
                _ => it.y = (slot, slot, now, 0.0),
            }
        }
    }

    /// A set's loaded row thumbnail.
    pub(super) fn row_thumb(&self, set: u32) -> Option<Arc<Image>> {
        std::iter::once(&self.items)
            .chain(self.stash.iter())
            .flatten()
            .flatten()
            .find(|i| set > 0 && i.set.map.set_id == set)
            .and_then(|i| i.thumb.as_ref().map(|t| t.0.clone()))
    }

    pub(super) fn thumb(&mut self, now: f64, set: u32, img: Arc<Image>) {
        for i in std::iter::once(&mut self.items)
            .chain(self.stash.iter_mut())
            .flatten()
            .flatten()
            .filter(|i| i.set.map.set_id == set)
        {
            i.thumb = Some((img.clone(), now))
        }
    }

    /// A row's look now (row width from the virtual width `vw`).
    fn look(&self, ix: usize, now: f64, vw: f32) -> Look {
        let it = &self.items.as_ref().unwrap()[ix];
        let n = it.set.map.diffs.len();
        let pickable = !it.set.exists && it.importing.is_none();
        // a ticked row is pink (osu!direct's white at the hover alpha + 100)
        let bg = if it.selected {
            (PINK, (hover_alpha(it.hov, now) + 100.0) / 255.0)
        } else {
            bg_colour(
                it.set.exists,
                hover_alpha(it.hov, now),
                it.importing,
                now,
                Direct::row_w(vw) - 20.0,
            )
        };
        Look {
            map: it.set.map.clone(),
            thumb: it.thumb.clone(),
            born: it.born,
            bg,
            sub: format!("{n} {}", if n == 1 { "difficulty" } else { "difficulties" }),
            suffix: if it.importing.is_some() {
                " [Importing]"
            } else if it.set.exists {
                " [Imported]"
            } else {
                ""
            },
            check: pickable.then_some((it.selected, it.check_at)),
            progress: it.progress,
        }
    }

    /// Every shown row dims out (a new filter).
    fn dim_all(&mut self, now: f64, vw: f32) {
        for k in 0..self.shown.len() {
            let ix = self.shown[k];
            let mut look = self.look(ix, now, vw);
            // a dimmed osu!direct row loses its thumbnail at once
            look.thumb = None;
            self.gone.push(Gone {
                look,
                y: item_y(&self.items.as_ref().unwrap()[ix], now),
                t0: now,
                dim: true,
                from: 1.0,
            });
        }
        self.shown.clear();
    }

    /// A search starts (as osu!direct's: "Searching...", the spinner fades in over 200 ms, the rows shown dim out over 1000 ms); it
    /// answers after `SEARCH_MS`, or once the install's list is read (`finish_search`).
    fn search(&mut self, now: f64, vw: f32) {
        self.dim_all(now, vw);
        if self.searching.is_none() {
            self.spinner_a.go(1.0, 200.0, now)
        }
        self.searching = Some(now);
    }

    /// The search answers (as osu!direct's results: the dimmed rows leave, 300 ms fade from where they are + 50 right; the matches
    /// fade in over 300 ms; the spinner fades out over 200 ms).
    fn finish_search(&mut self, now: f64) {
        self.searching = None;
        self.spinner_a.go(0.0, 200.0, now);
        for g in self.gone.iter_mut().filter(|g| g.dim) {
            (g.from, g.t0, g.dim) = (g.from * (1.0 - prog(now, g.t0, 1000.0)), now, false)
        }
        let words: Vec<String> = self
            .query
            .to_lowercase()
            .split_whitespace()
            .map(String::from)
            .collect();
        let (show_have, shown) = (self.show_have, &mut self.shown);
        // the mode: sets with a difficulty of that ruleset ("name@ruleset")
        let mode = (self.mode > 0).then(|| (self.mode - 1).to_string());
        let in_mode = |i: &Item| {
            mode.as_ref().is_none_or(|m| {
                i.set
                    .map
                    .diffs
                    .iter()
                    .any(|d| d.rsplit_once('@').is_some_and(|(_, r)| r == m))
            })
        };
        *shown = self
            .items
            .iter()
            .flatten()
            .enumerate()
            .filter(|(_, i)| {
                (show_have || !i.set.exists)
                    && in_mode(i)
                    && words.iter().all(|w| i.key.contains(w.as_str()))
            })
            .map(|(k, _)| k)
            .collect();
        for &ix in shown.iter() {
            let it = &mut self.items.as_mut().unwrap()[ix];
            (it.born, it.hov, it.y) = (now, (false, f64::MIN, 25.0), (f32::NAN, f32::NAN, now, 0.0))
        }
        self.scroll = Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: (self.shown.len() as f32 * 30.0 + 30.0 - 350.0).max(0.0),
        };
        self.slots(now, None);
    }

    /// Leaving the tab: an open list shuts and the beatmap dialog this opened closes (picks, lists and filters stay).
    pub(super) fn hide(&mut self, d: &mut Direct, now: f64) {
        self.src_drop.shut(now);
        self.mode_drop.shut(now);
        d.events.push(Event::ImportClosed);
        (self.responding, self.dialog_ticked) = (None, false);
    }

    /// Back on the tab: the newest tick's dialog again.
    pub(super) fn show(&mut self, d: &mut Direct) {
        self.sync_dialog(d)
    }

    /// The install dropdown's x (virtual): after "Import from:", as osu!direct's Status one after its label.
    fn src_x(d: &mut Direct, h: f32) -> f32 {
        5.0 + d.text_w("Import from:", 11.0, Face::Bold, h) + 5.0
    }

    /// One frame (`m`: the mouse in virtual units); true when Esc / Back asks to leave osu!direct.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update(
        &mut self,
        d: &mut Direct,
        now: f64,
        i: &In,
        (mx, my): (f32, f32),
        buttons: i32,
        pressed: i32,
        released: i32,
        taken: bool,
        dtf: f32,
        h: f32,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let vw = d.vw;
        let inside = |b: [f32; 4]| mx >= b[0] && mx < b[2] && my >= b[1] && my < b[3];
        // typing filters 600 ms after the last change, Enter at once (as osu!direct's search)
        let before = self.query.clone();
        sounds.extend(self.edit.apply(&mut self.query, i.edits, true, 0));
        if self.query != before {
            self.next_filter = now + 600.0
        }
        if i.enter && self.next_filter >= 0.0 {
            self.next_filter = now
        }
        if self.next_filter >= 0.0 && self.next_filter <= now {
            self.next_filter = -1.0;
            self.search(now, vw)
        }
        if self.searching.is_some_and(|t| now - t >= SEARCH_MS) && !self.waiting() {
            self.finish_search(now)
        }
        let mut leave = i.escape;
        if leave {
            sounds.push("menuback")
        }
        let (_, back) = d.back.update(now, (mx, my), pressed != 0, None, sounds);
        leave |= back;
        for b in 0..2 {
            let on = inside(Direct::button_rect(b, vw));
            if on != self.btn_hov[b].0 {
                self.btn_hov[b] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        // the dropdowns (osu!direct's): an open list is on top, its hovered row lights up with a "click-short"
        self.src_drop.x = Self::src_x(d, h);
        let (src_opt, mode_opt) = (
            self.src_drop
                .hover_list(self.sources.len(), (mx, my), now, sounds),
            self.mode_drop
                .hover_list(MODES.len(), (mx, my), now, sounds),
        );
        let (src_open, mode_open) = (self.src_drop.open.is_some(), self.mode_drop.open.is_some());
        let free = src_opt.is_none() && mode_opt.is_none();
        self.src_drop
            .hover_head((mx, my), free && !mode_open, now, sounds);
        self.mode_drop
            .hover_head((mx, my), free && !src_open, now, sounds);
        let open = src_open || mode_open;
        let check = d.check_rect_for(CHECK_LABEL, h);
        // the rows: wheel, drag, hover and clicks as on osu!direct
        let dt = (dtf * 1000.0 / 60.0).max(0.0);
        let pane = [0.0, 82.0, vw - 124.0, 432.0];
        // (an open list takes the rows' hover and clicks, as on osu!direct)
        let in_pane = !open && inside(pane);
        if in_pane && i.wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if self.scroll.vel * i.wheel > 0.0 {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * i.wheel;
            self.scroll.go(to, 0.0);
        }
        let bar = scrollbar_of(&self.scroll, vw);
        self.drag.update(
            &mut self.scroll,
            buttons,
            pressed,
            (mx, my),
            in_pane,
            taken,
            pane,
            bar,
            dt,
        );
        if self.drag.grab.is_none() {
            self.scroll.step(dt)
        }
        self.thumb_hov = !taken
            && scrollbar_of(&self.scroll, vw)
                .is_some_and(|(x, y, h)| mx >= x && mx < x + 6.0 && my >= y && my < y + h);
        let shown = bar.is_some()
            && (inside(pane) || self.scroll.vel.abs() > 0.01 || self.drag.grab.is_some());
        if shown != self.thumb_shown {
            self.thumb_shown = shown;
            self.thumb_a.go(if shown { 1.0 } else { 0.0 }, 50.0, now)
        }
        // the row under the mouse, and whether that is on its checkbox
        let rw = Direct::row_w(vw) - 20.0;
        let over = if in_pane && mx >= 10.0 && mx < ROW_X + rw {
            self.items.as_ref().and_then(|items| {
                self.shown.iter().position(|&ix| {
                    let y = 82.0 + item_y(&items[ix], now) - self.scroll.pos;
                    my >= y && my < y + 28.0
                })
            })
        } else {
            None
        };
        let on_box = over.is_some() && mx < ROW_X;
        if let Some(items) = self.items.as_mut() {
            for (k, &ix) in self.shown.iter().enumerate() {
                let it = &mut items[ix];
                let on = over == Some(k) && !on_box;
                if on != it.hov.0 && !it.set.exists {
                    if on {
                        sounds.push("click-short")
                    }
                    if on || it.importing.is_none() {
                        it.hov = (on, now, hover_alpha(it.hov, now))
                    }
                }
            }
        }
        if pressed != 0 {
            // a list's row waits for its release within 10 units; anywhere else closes the list. A header opens its list
            if open {
                if let Some(k) = src_opt {
                    self.src_drop.press = Some((k, (mx, my)));
                    crate::click::landed()
                } else if let Some(k) = mode_opt {
                    self.mode_drop.press = Some((k, (mx, my)));
                    crate::click::landed()
                } else {
                    self.src_drop.shut(now);
                    self.mode_drop.shut(now)
                }
            } else if let Some(dd) = [&mut self.src_drop, &mut self.mode_drop]
                .into_iter()
                .find(|dd| dd.head.0)
            {
                (dd.open, dd.closing) = (Some(now), None);
                sounds.push("select-expand")
            } else if let Some(b) = (0..2).find(|&b| self.btn_hov[b].0) {
                self.press = Some(b);
                crate::click::landed()
            } else if inside(check) {
                self.press = Some(3);
                crate::click::landed()
            } else if let Some(k) = over {
                self.release_on = Some((k, on_box, (mx, my)))
            }
        }
        if released != 0 {
            if let Some(k) = self.src_drop.release(src_opt, (mx, my), now, sounds) {
                self.switch(d, now, self.sources[k], vw)
            }
            // a mode: a search (osu!direct's Mode list restarts its search)
            if let Some(k) = self.mode_drop.release(mode_opt, (mx, my), now, sounds) {
                if k != self.mode {
                    self.mode = k;
                    self.search(now, vw)
                }
            }
            // a row clicks on release over the same place within 10 units of the press (a drag-scroll doesn't)
            if let (Some((k, boxed, p)), Some(items)) =
                (self.release_on.take(), self.items.as_mut())
            {
                if over == Some(k) && on_box == boxed && (mx - p.0).hypot(my - p.1) < 10.0 {
                    let picking = items.iter().any(|it| it.selected);
                    let it = &mut items[self.shown[k]];
                    let pickable = !it.set.exists && it.importing.is_none();
                    if boxed || picking {
                        // the checkbox, or a row while anything is ticked: tick it (the osu!direct panel's dialog shows it, with its preview;
                        // earlier ticks are listed under it) / untick it
                        if pickable {
                            let (ix, on) = (self.shown[k], !it.selected);
                            sounds.push(if on { "check-on" } else { "check-off" });
                            self.set_tick(ix, on, now);
                            self.sync_dialog(d);
                        }
                    } else {
                        // as an osu!direct row: its dialog, or (it is up) import it
                        sounds.push("click-short-confirm");
                        let folder = it.set.folder.clone();
                        if d.responding.is_some_and(|s| s == it.set.map.set_id)
                            && self.responding.as_deref() == Some(folder.as_str())
                        {
                            // (its dialog closes, as with the dialog's own Import)
                            if self.import_folder(now, &folder) {
                                d.events.extend([
                                    Event::Import(self.source, vec![folder]),
                                    Event::ImportClosed,
                                ]);
                                self.responding = None
                            }
                        } else {
                            d.events
                                .push(Event::RespondLocal(self.source, it.set.clone(), false));
                            (self.responding, self.dialog_ticked) = (Some(folder), false);
                        }
                    }
                }
            }
            match self.press.take() {
                Some(b) if b < 2 && inside(Direct::button_rect(b, vw)) => {
                    sounds.push("!click-short-confirm");
                    self.flash[b] = now;
                    self.items.get_or_insert_with(Vec::new);
                    match b {
                        // (ticked in list order: the last shown is the newest, the dialog's)
                        0 => {
                            for k in 0..self.shown.len() {
                                let ix = self.shown[k];
                                let it = &self.items.as_ref().unwrap()[ix];
                                let on = !it.set.exists && it.importing.is_none();
                                if on != it.selected {
                                    self.set_tick(ix, on, now)
                                }
                            }
                        }
                        _ => {
                            for ix in 0..self.items.as_ref().unwrap().len() {
                                if self.items.as_ref().unwrap()[ix].selected {
                                    self.set_tick(ix, false, now)
                                }
                            }
                        }
                    }
                    self.sync_dialog(d);
                }
                Some(3) if inside(check) => {
                    self.show_have = !self.show_have;
                    self.check_at = now;
                    sounds.push(if self.show_have {
                        "!check-on"
                    } else {
                        "!check-off"
                    });
                    self.search(now, vw);
                }
                _ => {}
            }
        }
        leave
    }

    /// One row: its checkbox and the osu!direct row 20 further right.
    #[allow(clippy::too_many_arguments)]
    fn draw_look(
        d: &mut Direct,
        cv: &mut Canvas,
        l: &Look,
        (dx, y): (f32, f32),
        rw: f32,
        a: f32,
        now: f64,
    ) {
        if let Some((on, at)) = l.check {
            d.draw_check(cv, (20.0 + dx, y + 14.0), BOX, on, at, a, now)
        }
        // (an import's copy fills osu!direct's green download bar)
        d.draw_row(
            cv,
            (ROW_X + dx, y),
            rw,
            a,
            &l.map,
            l.bg,
            l.progress,
            l.thumb.clone(),
            l.born,
            l.suffix,
            &l.sub,
            false,
            now,
        );
    }

    pub(super) fn draw(&mut self, d: &mut Direct, cv: &mut Canvas, now: f64) {
        // (full alpha: the helpers take one for osu!direct's own fades)
        let a = 1.0;
        let (h, r) = (cv.h as f32, cv.h as f32 / 480.0);
        // (the layout's width, not the canvas': NXUI's panel is narrower)
        let w = d.vw * r;
        {
            let selected = self.items.iter().flatten().filter(|i| i.selected).count();
            let busy = self.done + self.failed < self.queued;
            let info = match &self.items {
                _ if self.searching.is_some() => {
                    d.l.get("General_Searching")
                        .cloned()
                        .unwrap_or_else(|| "Searching...".into())
                }
                None => {
                    d.l.get("General_Loading")
                        .cloned()
                        .unwrap_or_else(|| "Loading...".into())
                }
                Some(_) if self.errors[self.source.index()].is_some() => format!(
                    "Couldn't read {}: {}",
                    self.source.label(),
                    self.errors[self.source.index()].as_deref().unwrap_or("")
                ),
                Some(v) if v.is_empty() => format!("No beatmaps found in {}", self.source.label()),
                Some(_) if busy => format!(
                    "Importing {} of {}...",
                    self.done + self.failed + 1,
                    self.queued
                ),
                Some(_) => {
                    format!(
                        "{} {}, {selected} selected",
                        self.shown.len(),
                        if self.shown.len() == 1 { "map" } else { "maps" }
                    )
                }
            };
            d.text(
                cv,
                &info,
                11.0,
                Face::Bold,
                (20.0, 40.0),
                (0.0, 0.0),
                [154, 205, 50],
                a,
                false,
            );
            d.text(
                cv,
                "Import from:",
                11.0,
                Face::Bold,
                (5.0, 55.0),
                (0.0, 0.0),
                WHITE,
                a,
                false,
            );
            self.src_drop.x = Self::src_x(d, h);
            self.src_drop.draw_head(d, cv, self.source.label(), a, r);
            // "Mode:" where osu!direct has it (180, 55)
            let mode_l =
                d.l.get("OnlineSelection_Mode")
                    .cloned()
                    .unwrap_or_else(|| "Mode:".into());
            d.text(
                cv,
                &mode_l,
                11.0,
                Face::Bold,
                (180.0, 55.0),
                (0.0, 0.0),
                WHITE,
                a,
                false,
            );
            self.mode_drop.draw_head(d, cv, MODES[self.mode], a, r);
            let labels: Vec<(String, [u8; 3])> =
                LABELS.iter().map(|&(l, c)| (l.to_string(), c)).collect();
            d.draw_buttons(cv, &labels, self.btn_hov, self.flash, a, now);
            d.draw_checkbox(cv, self.show_have, self.check_at, CHECK_LABEL, a, now);
            let q = self.query.clone();
            let before = self.edit.before_caret(&q).to_string();
            d.draw_search_box(cv, &q, &before, a, now);
        }
        // the `searching` spinner at the centre of the 4:3 field (osu!direct's)
        if let Some(sp) = d.spinner.clone() {
            Direct::sprite(
                cv,
                &sp,
                (w / 2.0, 240.0 * r),
                1.0,
                WHITE,
                self.spinner_a.at(now),
            )
        }
        // rows, clipped to the scroll area; only those on screen are drawn; they animate on their own (as osu!direct's)
        let vw = d.vw;
        let rw = Direct::row_w(vw) - 20.0;
        cv.cmds.push(Cmd::Clip(Some([
            0.0,
            82.0 * r,
            (vw - 124.0) * r,
            432.0 * r,
        ])));
        self.gone
            .retain(|g| now - g.t0 < if g.dim { 1000.0 } else { 300.0 });
        for g in &self.gone {
            let k = prog(now, g.t0, if g.dim { 1000.0 } else { 300.0 });
            let y = 82.0 + g.y - self.scroll.pos;
            if y > 432.0 || y + 30.0 < 82.0 {
                continue;
            }
            let fade = prog(now, g.look.born, 300.0) * g.from * (1.0 - k);
            Self::draw_look(
                d,
                cv,
                &g.look,
                (if g.dim { 0.0 } else { 50.0 * k }, y),
                rw,
                fade,
                now,
            );
        }
        for k in 0..self.shown.len() {
            let ix = self.shown[k];
            let it = &self.items.as_ref().unwrap()[ix];
            let y = 82.0 + item_y(it, now) - self.scroll.pos;
            if y > 432.0 || y + 30.0 < 82.0 {
                continue;
            }
            // a thumbnail (osmium's or stable's Data/bt cache, else the web) is asked for 500 ms after the row appears
            let (set_id, ask) = (it.set.map.set_id, !it.thumb_asked && now - it.born >= 500.0);
            if ask {
                self.items.as_mut().unwrap()[ix].thumb_asked = true;
                if set_id > 0 {
                    d.events.push(Event::Thumb(set_id))
                }
            }
            let look = self.look(ix, now, vw);
            Self::draw_look(d, cv, &look, (0.0, y), rw, prog(now, look.born, 300.0), now);
        }
        d.draw_scrollbar(
            cv,
            scrollbar_of(&self.scroll, vw),
            self.thumb_a.at(now) * a,
            self.thumb_hov,
        );
        cv.cmds.push(Cmd::Clip(None));
        // the open lists over the rows (osu!direct's)
        let src_labels: Vec<String> = self.sources.iter().map(|s| s.label().to_string()).collect();
        let cur = self
            .sources
            .iter()
            .position(|&s| s == self.source)
            .unwrap_or(0);
        self.src_drop.draw_list(d, cv, &src_labels, cur, now, a, r);
        let mode_labels: Vec<String> = MODES.iter().map(|m| m.to_string()).collect();
        self.mode_drop
            .draw_list(d, cv, &mode_labels, self.mode, now, a, r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(folder: &str, artist: &str, exists: bool) -> LocalSet {
        let map = OnlineMap::parse("x|a|t|c|1|0|d|5|1|0|0|0").unwrap();
        LocalSet {
            folder: folder.into(),
            map: OnlineMap {
                artist: artist.into(),
                server_file: folder.into(),
                ..map
            },
            exists,
            audio: "a.mp3".into(),
            preview: -1,
        }
    }

    fn frame(
        t: f64,
        (x, y): (f32, f32),
        buttons: i32,
        edits: &[Edit],
        enter: bool,
        escape: bool,
    ) -> In<'_> {
        let _ = t;
        In {
            mouse: (x, y),
            buttons,
            wheel: 0.0,
            edits,
            enter,
            escape,
            taken: false,
            leaving: false,
            chat: false,
        }
    }

    /// A click (press, release) at `at` window px, 16 ms a frame from `*t`.
    fn click(d: &mut Direct, t: &mut f64, at: (f32, f32)) {
        for b in [0, 1, 0] {
            *t += 16.0;
            d.update(*t, &frame(*t, at, b, &[], false, false), (640, 480));
        }
    }

    #[test]
    fn rows_work_like_osu_direct_until_something_is_ticked() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable, Source::Lazer]);
        // osu!direct's own rows (one result)
        d.response(
            0.0,
            Some("1\n9 x.osz|A|T|m|1|9|2024-01-01 00:00:00|9|1|0|0|1|1|E@0"),
        );
        let mut t = 0.0;
        // the Import tab (top right) asks for the lists
        click(&mut d, &mut t, (600.0, 10.0));
        let ev = d.take_events();
        assert!(
            d.import.is_some()
                && ev.contains(&Event::ImportScan(Source::Stable))
                && ev.contains(&Event::ImportScan(Source::Lazer))
        );
        d.import_list(
            t,
            Source::Stable,
            Ok(vec![
                set("1 a", "Alpha", false),
                set("2 b", "Beta", false),
                set("3 c", "Gamma", true),
            ]),
        );
        // (lazer has fewer sets: stable stays shown)
        d.import_list(t, Source::Lazer, Ok(vec![set("9 z", "Zeta", false)]));
        assert_eq!(d.import.as_ref().unwrap().source, Source::Stable);
        // opening's search answers once its spinner faded in (200 ms)
        t += 250.0;
        d.update(t, &frame(t, (0.0, 0.0), 0, &[], false, false), (640, 480));
        // the imported one is hidden
        assert_eq!(d.import.as_ref().unwrap().shown, [0, 1]);
        // nothing ticked: a row click opens its dialog, a second one with the dialog up imports it
        click(&mut d, &mut t, (100.0, 95.0));
        assert!(
            matches!(&d.take_events()[..], [Event::RespondLocal(Source::Stable, s, false)] if s.folder == "1 a")
        );
        d.set_responding(Some(5));
        click(&mut d, &mut t, (100.0, 95.0));
        // (its dialog closes)
        assert_eq!(
            d.take_events(),
            [
                Event::Import(Source::Stable, vec!["1 a".into()]),
                Event::ImportClosed
            ]
        );
        d.set_responding(None);
        assert!(d.import.as_ref().unwrap().items.as_ref().unwrap()[0]
            .importing
            .is_some());
        // the checkbox ticks (pink, shown in the panel); then a row click unticks it too, closing the panel's dialog of it
        click(&mut d, &mut t, (20.0, 125.0));
        let o = d.import.as_ref().unwrap();
        assert!(o.items.as_ref().unwrap()[1].selected && o.look(1, t, 640.0).bg.0 == PINK);
        assert!(
            matches!(&d.take_events()[..], [Event::RespondLocal(Source::Stable, s, _)] if s.folder == "2 b")
        );
        click(&mut d, &mut t, (100.0, 125.0));
        assert!(!d.import.as_ref().unwrap().items.as_ref().unwrap()[1].selected);
        assert_eq!(d.take_events(), [Event::ImportClosed]);
        // typing filters 600 ms later (Enter: at once); the old rows dim out, the new ones fade in
        t += 16.0;
        d.update(
            t,
            &frame(t, (0.0, 0.0), 0, &[Edit::typed("bet")], false, false),
            (640, 480),
        );
        assert_eq!(d.import.as_ref().unwrap().shown, [0, 1]);
        t += 16.0;
        d.update(t, &frame(t, (0.0, 0.0), 0, &[], true, false), (640, 480));
        let o = d.import.as_ref().unwrap();
        assert_eq!(
            (
                o.shown.len(),
                o.gone.len(),
                o.gone.iter().all(|g| g.dim && g.look.thumb.is_none()),
                o.searching
            ),
            (0, 2, true, Some(t))
        );
        t += 200.0;
        d.update(t, &frame(t, (0.0, 0.0), 0, &[], false, false), (640, 480));
        let o = d.import.as_ref().unwrap();
        assert_eq!(
            (
                o.shown.as_slice(),
                o.searching,
                o.gone.iter().any(|g| g.dim)
            ),
            (&[1][..], None, false)
        );
        assert_eq!(o.items.as_ref().unwrap()[1].born, t);
        // Select all ticks what is shown ("2 b" becomes the dialog); the dialog's Import sends every ticked set and closes it
        click(&mut d, &mut t, (380.0, 30.0));
        d.import_pick(t, "2 b");
        let ev = d.take_events();
        assert!(
            matches!(&ev[..], [Event::RespondLocal(_, s, _), Event::Import(Source::Stable, f), Event::ImportClosed] if s.folder == "2 b" && f == &["2 b"])
        );
        d.imported(t, Source::Stable, "1 a", true);
        d.imported(t, Source::Stable, "2 b", false);
        let o = d.import.as_ref().unwrap();
        assert_eq!(
            (
                o.done,
                o.failed,
                o.items.as_ref().unwrap()[0].set.exists,
                o.queued
            ),
            (1, 1, true, 2)
        );
        // Esc leaves osu!direct (from either tab)
        t += 16.0;
        assert_eq!(
            d.update(t, &frame(t, (0.0, 0.0), 0, &[], false, true), (640, 480))
                .1,
            crate::direct::Action::Back
        );
    }

    #[test]
    fn offline_opens_on_import_with_the_osu_direct_tab_greyed_out() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable]);
        d.online = false;
        let mut t = 0.0;
        t += 16.0;
        d.update(t, &frame(t, (0.0, 0.0), 0, &[], false, false), (640, 480));
        // no search: straight to Import, its lists asked for
        let ev = d.take_events();
        assert!(
            d.import_tab()
                && ev.contains(&Event::ImportScan(Source::Stable))
                && !ev.iter().any(|e| matches!(e, Event::Search(_)))
        );
        // the osu!direct tab takes no click
        click(&mut d, &mut t, (540.0, 10.0));
        assert!(d.import_tab());
    }

    #[test]
    fn switching_tabs_keeps_the_import_tab() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable]);
        d.online = true;
        let mut t = 0.0;
        click(&mut d, &mut t, (600.0, 10.0));
        assert!(d.import_tab() && d.take_events().contains(&Event::ImportScan(Source::Stable)));
        d.import_list(
            t,
            Source::Stable,
            Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]),
        );
        d.import.as_mut().unwrap().set_tick(1, true, t);
        // the current tab does nothing; the other one switches at once, closing the Import tab's dialog
        click(&mut d, &mut t, (600.0, 10.0));
        assert!(d.import_tab());
        d.take_events();
        click(&mut d, &mut t, (540.0, 10.0));
        assert!(!d.import_tab() && d.take_events() == [Event::ImportClosed]);
        // back: no new read, the pick kept, its dialog again
        click(&mut d, &mut t, (600.0, 10.0));
        let ev = d.take_events();
        assert!(d.import.as_ref().unwrap().items.as_ref().unwrap()[1].selected);
        assert!(
            !ev.iter().any(|e| matches!(e, Event::ImportScan(_)))
                && ev
                    .iter()
                    .any(|e| matches!(e, Event::RespondLocal(_, s, _) if s.folder == "2 b"))
        );
    }

    #[test]
    fn an_imported_row_slides_out_and_the_rest_move_up() {
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        o.set_list(
            0.0,
            Source::Stable,
            Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]),
        );
        o.finish_search(0.0);
        o.imported(100.0, Source::Stable, "1 a", true, 640.0);
        let items = o.items.as_ref().unwrap();
        // gone from its slot (300 ms fade, 50 right); Beta moves from 30 to 0 over the row width (490 ms), ease out
        assert_eq!(
            (o.shown.as_slice(), o.gone.len(), o.gone[0].y, o.gone[0].dim),
            (&[1][..], 1, 0.0, false)
        );
        assert_eq!(items[1].y, (30.0, 0.0, 100.0, 490.0));
        assert!(item_y(&items[1], 345.0) > 0.0 && item_y(&items[1], 590.0) == 0.0);
    }
    #[test]
    fn tabs_switch_installs_keeping_each_list() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        d.set_import_sources(vec![Source::Stable, Source::Lazer]);
        d.import = Some(Box::new(ImportTab::new(
            0.0,
            vec![Source::Stable, Source::Lazer],
        )));
        d.on_import = true;
        d.import_list(10.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false)]));
        d.import.as_mut().unwrap().items.as_mut().unwrap()[0].selected = true;
        // a lazer answer before its tab is shown waits for it; switching shows it, the stable list (with its pick) waits
        d.import_list(20.0, Source::Lazer, Err("broken".into()));
        let mut o = d.import.take().unwrap();
        o.switch(&mut d, 30.0, Source::Lazer, 640.0);
        assert_eq!(
            (
                o.source,
                o.items.as_ref().map(Vec::len),
                o.errors[1].as_deref()
            ),
            (Source::Lazer, Some(0), Some("broken"))
        );
        assert_eq!(d.take_events(), [Event::ImportClosed]);
        // back: the stable list as it was; a lazer import finishing meanwhile is counted
        o.switch(&mut d, 40.0, Source::Stable, 640.0);
        assert!(o.items.as_ref().unwrap()[0].selected);
        o.imported(50.0, Source::Lazer, "x", true, 640.0);
        assert_eq!(o.done, 1);
        // a tab never read asks for its list
        let mut o2 = ImportTab::new(0.0, vec![Source::Stable, Source::Lazer]);
        o2.switch(&mut d, 60.0, Source::Lazer, 640.0);
        assert!(d.take_events().contains(&Event::ImportScan(Source::Lazer)));
    }

    #[test]
    fn a_search_dims_spins_then_answers_like_osu_direct() {
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        // opening: "Searching..." and the spinner until the list is read and the spinner is in
        assert_eq!((o.searching, o.spinner_a.at(100.0)), (Some(0.0), 0.5));
        o.set_list(
            50.0,
            Source::Stable,
            Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]),
        );
        assert!(o.shown.is_empty());
        o.finish_search(200.0);
        assert_eq!(
            (o.shown.as_slice(), o.spinner_a.at(300.0)),
            (&[0, 1][..], 0.5)
        );
        // a new search: the rows dim (1000 ms, in place) while the spinner comes back
        o.search(1000.0, 640.0);
        assert!(
            o.shown.is_empty() && o.gone.iter().all(|g| g.dim) && o.spinner_a.at(1100.0) == 0.5
        );
        // it answers 200 ms in: the dimmed rows leave from where they got to (0.8), sliding right over 300 ms; the matches fade in
        o.finish_search(1200.0);
        assert!(o
            .gone
            .iter()
            .all(|g| !g.dim && g.t0 == 1200.0 && (g.from - 0.8).abs() < 1e-6));
        assert_eq!(o.items.as_ref().unwrap()[0].born, 1200.0);
    }

    #[test]
    fn opens_on_the_install_with_more_sets_and_the_dropdown_switches() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        let mut o = ImportTab::new(0.0, vec![Source::Stable, Source::Lazer]);
        // stable answers first; the search waits for lazer, which has more sets: lazer is shown
        o.set_list(10.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false)]));
        assert!(o.waiting() && o.source == Source::Stable);
        o.set_list(
            20.0,
            Source::Lazer,
            Ok(vec![
                set("8 y", "Ypsilon", false),
                set("9 z", "Zeta", false),
            ]),
        );
        assert_eq!(
            (
                o.source,
                o.waiting(),
                o.items.as_ref().map(Vec::len),
                o.stash[0].as_ref().map(Vec::len)
            ),
            (Source::Lazer, false, Some(2), Some(1))
        );
        // a read error counts as none
        let mut o2 = ImportTab::new(0.0, vec![Source::Stable, Source::Lazer]);
        o2.set_list(10.0, Source::Lazer, Err("broken".into()));
        o2.set_list(20.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false)]));
        assert_eq!(o2.source, Source::Stable);
        // picked by hand before the lists are in: kept
        let mut o3 = ImportTab::new(0.0, vec![Source::Stable, Source::Lazer]);
        o3.switch(&mut d, 5.0, Source::Stable, 640.0);
        o3.set_list(10.0, Source::Stable, Ok(vec![set("1 a", "Alpha", false)]));
        o3.set_list(
            20.0,
            Source::Lazer,
            Ok(vec![
                set("8 y", "Ypsilon", false),
                set("9 z", "Zeta", false),
            ]),
        );
        assert_eq!((o3.source, o3.waiting()), (Source::Stable, false));
        // the dropdown: the header opens the list, its second row picks lazer (as osu!direct's dropdowns)
        d.import = Some(Box::new(o3));
        d.on_import = true;
        let (x, y) = (ImportTab::src_x(&mut d, 480.0), Dropdown::Y);
        let mut t = 100.0;
        click(&mut d, &mut t, (x + 20.0, y + 5.0));
        assert!(d.import.as_ref().unwrap().src_drop.open.is_some());
        let ry = y + 16.5 * 2.0 + 5.0;
        t += 500.0;
        for b in [0, 1, 0] {
            t += 16.0;
            d.update(
                t,
                &frame(t, (x + 20.0, ry), b, &[], false, false),
                (640, 480),
            );
        }
        let o = d.import.as_ref().unwrap();
        assert_eq!(
            (o.source, o.src_drop.open.is_none(), o.searching.is_some()),
            (Source::Lazer, true, true)
        );
    }

    #[test]
    fn ticks_stack_under_the_dialog_newest_on_top() {
        use crate::downloads::Status;
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        o.set_list(
            0.0,
            Source::Stable,
            Ok(vec![
                set("1 a", "Alpha", false),
                set("2 b", "Beta", false),
                set("3 c", "Gamma", false),
            ]),
        );
        o.finish_search(0.0);
        d.import = Some(Box::new(o));
        d.on_import = true;
        let mut t = 1000.0;
        let dialog = |e: &[Event]| {
            e.iter().find_map(|e| {
                if let Event::RespondLocal(_, s, _) = e {
                    Some(s.folder.clone())
                } else {
                    None
                }
            })
        };
        // each tick becomes the dialog; the earlier ones are listed under it, newest first
        click(&mut d, &mut t, (20.0, 95.0));
        assert_eq!(
            (
                dialog(&d.take_events()).as_deref(),
                d.import_panel_stack().len()
            ),
            (Some("1 a"), 0)
        );
        click(&mut d, &mut t, (20.0, 125.0));
        assert_eq!(
            (
                dialog(&d.take_events()).as_deref(),
                d.import_panel_stack().len()
            ),
            (Some("2 b"), 1)
        );
        click(&mut d, &mut t, (100.0, 155.0));
        assert_eq!(dialog(&d.take_events()).as_deref(), Some("3 c"));
        let stack = d.import_panel_stack();
        assert_eq!(
            stack
                .iter()
                .map(|s| s.1.artist.as_str())
                .collect::<Vec<_>>(),
            ["Beta", "Alpha"]
        );
        assert!(stack.iter().all(|s| s.0 & IMPORT_ROW != 0));
        assert!(d.import_panel_rows().is_empty());
        // a stacked one unticked: it leaves the list, the dialog stays
        assert!(d.import_unpick(t, stack[1].0) && d.take_events().is_empty());
        assert_eq!(d.import_panel_stack().len(), 1);
        // the dialog's set unticked (its Cancel): the next newest becomes the dialog
        assert!(d.import_unpick(t, Direct::import_row_id(Source::Stable, "3 c")));
        assert_eq!(
            (
                dialog(&d.take_events()).as_deref(),
                d.import_panel_stack().len()
            ),
            (Some("2 b"), 0)
        );
        // tick the first again: the dialog's Import sends both ticked sets, the dialog closes, they show as "importing..." until done
        click(&mut d, &mut t, (20.0, 95.0));
        d.take_events();
        d.import_pick(t, "1 a");
        let ev = d.take_events();
        assert!(
            ev.contains(&Event::ImportClosed)
                && ev
                    .iter()
                    .any(|e| matches!(e, Event::Import(_, f) if f.len() == 2))
        );
        assert_eq!(d.import_panel_rows().len(), 2);
        d.imported(t, Source::Stable, "1 a", true);
        assert!(
            d.import_panel_rows()
                .iter()
                .all(|r| r.status == Status::Importing)
                && d.import_panel_rows().len() == 1
        );
        d.imported(t, Source::Stable, "2 b", true);
        assert!(d.import_panel_rows().is_empty());
    }

    #[test]
    fn the_mode_picker_filters_by_ruleset_and_a_plain_dialog_imports_one() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        let with = |f: &str, diffs: &[&str]| {
            let mut s = set(f, f, false);
            s.map.diffs = diffs.iter().map(|x| x.to_string()).collect();
            s
        };
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        o.set_list(
            0.0,
            Source::Stable,
            Ok(vec![
                with("std", &["Easy@0"]),
                with("mania", &["4K@3", "7K@3"]),
                with("mixed", &["Hard@0", "Oni@1"]),
            ]),
        );
        o.finish_search(0.0);
        d.import = Some(Box::new(o));
        d.on_import = true;
        // "Mode:" header at (220, 54): open it, pick osu!taiko (row 2)
        let mut t = 100.0;
        click(&mut d, &mut t, (240.0, 60.0));
        assert!(d.import.as_ref().unwrap().mode_drop.open.is_some());
        t += 500.0;
        let y = 54.0 + 16.5 * 3.0 + 5.0;
        for b in [0, 1, 0] {
            t += 16.0;
            d.update(t, &frame(t, (240.0, y), b, &[], false, false), (640, 480));
        }
        let o = d.import.as_ref().unwrap();
        assert_eq!(
            (o.mode, o.searching.is_some(), o.mode_drop.open.is_none()),
            (2, true, true)
        );
        t += 250.0;
        d.update(t, &frame(t, (0.0, 0.0), 0, &[], false, false), (640, 480));
        let o = d.import.as_mut().unwrap();
        assert_eq!(o.shown, [2]);
        // osu!mania: one; All: every set
        (o.mode, o.searching) = (4, None);
        o.finish_search(t);
        assert_eq!(o.shown, [1]);
        (o.mode, o.searching) = (0, None);
        o.finish_search(t);
        assert_eq!(o.shown, [0, 1, 2]);
        // nothing ticked: the dialog's Import takes its set alone
        d.import_pick(t, "mania");
        assert_eq!(
            d.take_events(),
            [Event::Import(Source::Stable, vec!["mania".into()])]
        );
    }

    #[test]
    fn an_import_fills_the_green_bar_and_leaves_full() {
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        o.set_list(
            0.0,
            Source::Stable,
            Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]),
        );
        o.finish_search(0.0);
        assert!(o.import_folder(10.0, "1 a") && o.import_folder(10.0, "2 b"));
        // the copy's progress fills osu!direct's green download bar
        o.copy_progress(Source::Stable, "1 a", 0.4);
        assert_eq!(
            (
                o.look(0, 20.0, 640.0).progress,
                o.look(1, 20.0, 640.0).progress
            ),
            (Some(0.4), None)
        );
        // done: the row leaves with the bar full; a failure clears its bar
        o.imported(30.0, Source::Stable, "1 a", true, 640.0);
        assert_eq!(o.gone.last().map(|g| g.look.progress), Some(Some(1.0)));
        o.copy_progress(Source::Stable, "2 b", 0.5);
        o.imported(40.0, Source::Stable, "2 b", false, 640.0);
        assert_eq!(o.look(1, 50.0, 640.0).progress, None);
    }

    #[test]
    fn ticking_the_set_whose_dialog_is_up_keeps_that_dialog() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: true,
        };
        let mut d = Direct::new(&skin, &[], |k| k.to_string(), None, 0.0);
        let mut o = ImportTab::new(0.0, vec![Source::Stable]);
        o.set_list(
            0.0,
            Source::Stable,
            Ok(vec![set("1 a", "Alpha", false), set("2 b", "Beta", false)]),
        );
        o.finish_search(0.0);
        d.import = Some(Box::new(o));
        d.on_import = true;
        let mut t = 1000.0;
        // a plain click: its dialog (the panel shows set 5, as every test set's id)
        click(&mut d, &mut t, (100.0, 95.0));
        assert!(matches!(&d.take_events()[..], [Event::RespondLocal(..)]));
        d.set_responding(Some(5));
        // its checkbox: no new dialog (the preview plays on), but it is the ticked dialog now
        click(&mut d, &mut t, (20.0, 95.0));
        assert!(d.take_events().is_empty() && d.import.as_ref().unwrap().dialog_ticked);
        // closed meanwhile (Cancel) then ticked again: opened again
        click(&mut d, &mut t, (20.0, 95.0));
        d.take_events();
        d.set_responding(None);
        click(&mut d, &mut t, (20.0, 95.0));
        assert!(matches!(&d.take_events()[..], [Event::RespondLocal(..)]));
    }
}
