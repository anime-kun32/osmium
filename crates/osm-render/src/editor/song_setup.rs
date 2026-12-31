//! Song Setup (stable's window): the map's metadata, difficulty, default samples, combo colours and options. OK saves the map and loads
//! it again; the same window names a new difficulty.
use super::forms::*;
use super::*;
use crate::form::{self, Ev, Form, Id, Kind as Ctl, Style};

const TABS: Id = 10;
const ARTIST: Id = 11;
const ARTIST_ROMAN: Id = 12;
const TITLE: Id = 13;
const TITLE_ROMAN: Id = 14;
const CREATOR: Id = 15;
const VERSION: Id = 16;
const SOURCE: Id = 17;
const TAGS: Id = 18;
const FAQ: Id = 19;
const CRITERIA: Id = 20;
const ARTIST_PANEL: Id = 21;
const TITLE_PANEL: Id = 22;
const HP: Id = 30;
const CS: Id = 31;
const AR: Id = 32;
const OD: Id = 33;
const COOP: Id = 34;
/// the circle size slider's name, its explanation, and the texts under its ends and middle
const CS_LABELS: [Id; 5] = [35, 36, 37, 38, 39];
const SAMPLE_SET: Id = 40;
const CUSTOM_SET: Id = 41;
const SAMPLE_LINK: Id = 42;
const VOLUME: Id = 43;
const PLAY: Id = 44; // + 0..4: normal, whistle, finish, clap
const SAMPLE_COVER: Id = 48;
const RESET_SET: Id = 49;
const VOLUME_COVER: Id = 50;
const RESET_VOLUME: Id = 51;
const MATCH_RATE: Id = 52;
const VOLUME_LABEL: Id = 53;
const COMBO: Id = 60; // + 0..8
const ADD_COMBO: Id = 68;
const REMOVE_COMBO: Id = 69;
const CUSTOM_COLOURS: Id = 70;
const BACKGROUND: Id = 71;
const COUNTDOWN: Id = 80;
const COUNTDOWN_LINK: Id = 81;
const COUNTDOWN_PANEL: Id = 82;
const HALF: Id = 83;
const NORMAL: Id = 84;
const DOUBLE: Id = 85;
const COUNTDOWN_OFFSET: Id = 86;
const WIDESCREEN: Id = 87;
const LETTERBOX: Id = 88;
const EPILEPSY: Id = 89;
const SKIN: Id = 90;
const LENIENCY: Id = 95;
const MODE: Id = 96;
const SPECIAL: Id = 97;

const SETS: [&str; 3] = ["Normal", "Soft", "Drum"];
const COVERED: &str = "This beatmap has timing-section dependent volume settings. \nYou can therefore not set beatmap-wide settings here.";

pub(super) struct Setup {
    new: bool,
    confirm: bool,
    changed: bool,
    /// the map's mode when the window opened
    mode: usize,
    /// the sample settings / volume are beatmap-wide (else the timing points keep their own)
    sets: bool,
    volume: bool,
    custom: [[u8; 3]; 16],
}

/// A hit sound played from a window: sample set, custom index, volume, additions (0: the plain hit).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitPreview {
    pub set: i32,
    pub index: i32,
    pub volume: i32,
    pub sound: i32,
}

/// Only characters up to '~'.
fn ascii(s: &str) -> String {
    s.chars().filter(|c| *c <= '~').collect()
}
fn is_ascii(s: &str) -> bool {
    ascii(s).trim() == s
}

/// A slider at `v` × `k`, its range widened to a value outside `min..=max`.
fn set_slider(f: &mut Form, id: Id, v: f64, min: f64, max: f64, k: f64) {
    let v = v.clamp(0.0, 10.0);
    f.set_range(
        id,
        (v.min(min) * k).round_ties_even(),
        (v.max(max) * k).round_ties_even(),
    );
    f.set_val(id, (v * k).round_ties_even());
}

fn general_page(f: &mut Form, names: &[(Id, String)]) {
    let t = |id: Id| {
        names
            .iter()
            .find(|n| n.0 == id)
            .map_or("", |n| n.1.as_str())
    };
    f.group(0, [6.0, 6.0, 365.0, 223.0], "Song and Map Metadata", |f| {
        let b = Style::Bold;
        f.label_right(32.0, 22.0, 105.0, "Artist", b);
        f.text_box(ARTIST, 141.0, 20.0, 218.0, t(ARTIST));
        f.within(ARTIST_PANEL, Ctl::Panel, [5.0, 45.0, 356.0, 23.0], "", |f| { f.label_right(1.0, 2.0, 131.0, "Romanised Artist", b); f.text_box(ARTIST_ROMAN, 136.0, 0.0, 218.0, t(ARTIST_ROMAN)); });
        f.label_right(32.0, 72.0, 105.0, "Title", b);
        f.text_box(TITLE, 141.0, 70.0, 218.0, t(TITLE));
        f.within(TITLE_PANEL, Ctl::Panel, [6.0, 95.0, 355.0, 23.0], "", |f| { f.label_right(0.0, 2.0, 131.0, "Romanised Title", b); f.text_box(TITLE_ROMAN, 135.0, 0.0, 218.0, t(TITLE_ROMAN)); });
        f.label_right(5.0, 122.0, 132.0, "Beatmap Creator", b);
        f.text_box(CREATOR, 141.0, 120.0, 218.0, t(CREATOR));
        f.label_right(32.0, 147.0, 105.0, "Difficulty", b);
        f.add(VERSION, Ctl::Combo { items: ["Easy", "Normal", "Hard", "Insane"].map(String::from).into(), sel: None, typed: Some(t(VERSION).into()) }, [141.0, 145.0, 218.0, 23.0], "").tip = "While defaults in the drop-down are well-known, you may use any difficulty name you like.".into();
        f.label_right(32.0, 172.0, 105.0, "Source", b);
        f.text_box(SOURCE, 141.0, 170.0, 218.0, t(SOURCE)).tip = "If this song is from a series/game, name it here.".into();
        f.label_right(32.0, 197.0, 105.0, "Tags", b);
        f.text_box(TAGS, 141.0, 195.0, 218.0, t(TAGS)).tip = "Any words which can be used to identify this beatmap. Separate with spaces.".into();
    });
    f.group(0, [6.0, 234.0, 365.0, 118.0], "A quick note", |f| {
        if let Ctl::Label { red, .. } = &mut f.note([6.0, 18.0, 353.0, 70.0], "Due to the large number of beatmap submissions, the standard of approval is relatively high. Please ensure your beatmap is at least timed properly, or it will likely be ignored!").kind { *red = true }
        f.link(FAQ, 31.0, 91.0, "Editor Guide/FAQ");
        f.link(CRITERIA, 182.0, 91.0, "Official Submission Criteria");
    });
}

fn difficulty_page(f: &mut Form) {
    let text = |right| Ctl::Label {
        style: Style::Regular,
        right,
        wrap: false,
        red: false,
    };
    f.group(0, [4.0, 6.0, 365.0, 351.0], "Difficulty", |f| {
        for (id, y) in [(HP, 19.0), (CS, 93.0), (AR, 168.0), (OD, 241.0)] {
            f.track(id, [118.0, y, 241.0, 45.0], 0, (0, 100), 10);
        }
        f.bold(10.0, 28.0, "HP Drain Rate");
        f.add(
            CS_LABELS[0],
            Ctl::Label {
                style: Style::Bold,
                right: false,
                wrap: false,
                red: false,
            },
            [10.0, 102.0, 0.0, 15.0],
            "Circle Size",
        );
        f.bold(10.0, 176.0, "Approach Rate");
        f.bold(10.0, 250.0, "Overall Difficulty");
        f.label(122.0, 47.0, "Easy");
        f.label_right(314.0, 47.0, 41.0, "Insane", Style::Regular);
        f.add(
            CS_LABELS[2],
            text(false),
            [122.0, 124.0, 0.0, 15.0],
            "Large",
        );
        f.add(
            CS_LABELS[3],
            text(false),
            [216.0, 124.0, 0.0, 15.0],
            "Normal",
        );
        f.add(
            CS_LABELS[4],
            text(true),
            [319.0, 124.0, 36.0, 15.0],
            "Small",
        );
        f.label(122.0, 196.0, "Slow");
        f.label_right(327.0, 196.0, 28.0, "Fast", Style::Regular);
        f.label(122.0, 270.0, "Easy");
        f.label_right(314.0, 270.0, 41.0, "Insane", Style::Regular);
        f.note(
            [9.0, 69.0, 350.0, 21.0],
            "The constant rate of health-bar drain throughout the song",
        );
        f.note(
            [9.0, 145.0, 350.0, 19.0],
            "The radial size of hit circles and sliders",
        )
        .id = CS_LABELS[1];
        f.note(
            [9.0, 218.0, 350.0, 19.0],
            "The speed at which objects appear",
        );
        f.note(
            [9.0, 293.0, 350.0, 25.0],
            "The harshness of the hit window and the difficulty of spinners",
        );
        f.styled(
            66.0,
            331.0,
            "Hold shift for precise difficulty adjustment.",
            Style::Italic,
        );
        f.check(COOP, 12.0, 124.0, false, "Co-op mode");
    });
}

fn audio_page(f: &mut Form) {
    f.group(0, [6.0, 6.0, 365.0, 270.0], "Default Sample Settings", |f| {
        f.add(SAMPLE_SET, Ctl::List { items: SETS.map(String::from).into(), sel: None, top: 0 }, [11.0, 22.0, 133.0, 73.0], "");
        f.check(CUSTOM_SET, 153.0, 22.0, false, "Enable custom overrides");
        f.link(SAMPLE_LINK, 150.0, 45.0, "How to add custom sample overrides");
        f.add(VOLUME_LABEL, Ctl::Label { style: Style::Regular, right: false, wrap: false, red: false }, [8.0, 101.0, 0.0, 15.0], "Sample Volume");
        if let Ctl::Track { large, .. } = &mut f.track(VOLUME, [6.0, 119.0, 353.0, 45.0], 100, (0, 100), 10).kind { *large = 500 }
        for (k, (n, x, w)) in [("Normal", 5.0, 75.0), ("Whistle", 98.0, 75.0), ("Finish", 190.0, 75.0), ("Clap", 280.0, 79.0)].into_iter().enumerate() { f.button(PLAY + k as Id, [x, 170.0, w, 23.0], n) }
        f.note([6.0, 207.0, 353.0, 57.0], "Sample settings (sets and volume) can also be assigned independently for each timing section via the timing setup panel (F6 in the editor).");
        f.within(SAMPLE_COVER, Ctl::Panel, [8.0, 22.0, 353.0, 73.0], "", |f| { f.note([5.0, 4.0, 345.0, 34.0], COVERED); f.button(RESET_SET, [226.0, 40.0, 123.0, 23.0], "Reset Settings") });
        f.within(VOLUME_COVER, Ctl::Panel, [8.0, 101.0, 353.0, 65.0], "", |f| { f.note([4.0, 4.0, 345.0, 34.0], COVERED); f.button(RESET_VOLUME, [226.0, 40.0, 123.0, 23.0], "Reset Settings") });
    });
    f.group(0, [6.0, 282.0, 365.0, 44.0], "Misc. Toggles", |f| {
        f.check(
            MATCH_RATE,
            8.0,
            21.0,
            false,
            "Samples match playback rate (for fully-hitsounded maps)",
        );
    });
}

/// Where combo colour `k` stands.
fn combo_place(k: usize) -> [f32; 4] {
    [
        if k % 2 == 0 { 7.0 } else { 185.0 },
        19.0 + 34.0 * (k / 2) as f32,
        172.0,
        32.0,
    ]
}

fn colours_page(f: &mut Form) {
    f.group(
        0,
        [3.0, 3.0, 365.0, 202.0],
        "Hitcircle/Slider Combos",
        |f| {
            for k in 0..8 {
                f.add(
                    COMBO + k as Id,
                    Ctl::Swatch {
                        col: [240; 3],
                        flat: false,
                    },
                    combo_place(k),
                    &format!("Combo {}", k + 1),
                );
            }
            f.button(ADD_COMBO, combo_place(0), "New Combo Colour");
            f.button(
                REMOVE_COMBO,
                [185.0, 164.0, 172.0, 32.0],
                "Remove Combo Colour",
            );
            f.check(CUSTOM_COLOURS, 12.0, 171.0, false, "Enable Custom Colours");
        },
    );
    f.group(0, [3.0, 208.0, 365.0, 115.0], "Playfield Background", |f| {
        // (stable keeps this colour until the map is loaded again, which puts it back, and never writes it to the file)
        f.add(BACKGROUND, Ctl::Swatch { col: [163, 162, 255], flat: false }, [7.0, 19.0, 352.0, 32.0], "Background Colour");
        f.note([6.0, 57.0, 353.0, 52.0], "Please note that this colour is dimmed in both editor compose mode and in gameplay during playtime. It will be the exact shade of the chosen colour during breaks.");
    });
}

fn design_page(f: &mut Form, skins: &[String]) {
    f.group(0, [6.0, 4.0, 365.0, 179.0], "Countdown", |f| {
        f.check(COUNTDOWN, 10.0, 19.0, false, "Enable countdown");
        f.link(COUNTDOWN_LINK, 201.0, 19.0, "Customising the countdown");
        f.note([3.0, 40.0, 356.0, 50.0], "If this is checked, an \"Are you ready? 3, 2, 1, GO!\" countdown will be inserted at the beginning of the beatmap, assuming there is enough time to do so.");
        f.within(COUNTDOWN_PANEL, Ctl::Panel, [3.0, 90.0, 359.0, 86.0], "", |f| {
            f.bold(3.0, 3.0, "Countdown Speed:");
            f.radio(HALF, 137.0, 1.0, false, "Half");
            f.radio(NORMAL, 206.0, 1.0, true, "Normal");
            f.radio(DOUBLE, 275.0, 1.0, false, "Double");
            f.bold(3.0, 29.0, "Countdown Offset:");
            f.num(COUNTDOWN_OFFSET, 137.0, 27.0, 49.0, 0.0, (0.0, 3.0), 1.0, 0);
            f.note([3.0, 50.0, 350.0, 32.0], "If the countdown sounds off-time, use this to make it appear\none or more beats early.");
        });
    });
    f.group(0, [6.0, 189.0, 365.0, 116.0], "Misc. Toggles", |f| {
        f.check(WIDESCREEN, 10.0, 22.0, false, "Widescreen Support");
        f.check(LETTERBOX, 10.0, 44.0, false, "Letterbox during breaks");
        f.check(
            EPILEPSY,
            10.0,
            66.0,
            false,
            "Display epilepsy warning (storyboard has quick strobing)",
        );
    });
    f.group(0, [6.0, 311.0, 365.0, 41.0], "Skinning", |f| {
        f.bold(6.0, 19.0, "Preferred Skin:");
        f.add(
            SKIN,
            Ctl::Combo {
                items: std::iter::once("User's preference (No Change)".to_string())
                    .chain(skins.iter().cloned())
                    .collect(),
                sel: Some(0),
                typed: None,
            },
            [95.0, 16.0, 263.0, 23.0],
            "",
        );
    });
}

fn advanced_page(f: &mut Form) {
    f.group(0, [6.0, 4.0, 365.0, 131.0], "Stacking", |f| {
        f.bold(6.0, 24.0, "Stack Leniency:");
        f.track(LENIENCY, [118.0, 21.0, 241.0, 45.0], 7, (0, 10), 1);
        f.label(122.0, 51.0, "Rarely Stack");
        f.label_right(279.0, 51.0, 75.0, "Always Stack", Style::Regular);
        f.note([7.0, 69.0, 351.0, 56.0], "In play mode, osu! automatically stacks notes which occur at the same location. Increasing this value means it is more likely to snap notes of further time-distance.");
    });
    f.group(0, [6.0, 141.0, 365.0, 158.0], "Mode Specific", |f| {
        f.bold(6.0, 22.0, "Allowed Modes:");
        f.add(
            MODE,
            Ctl::Combo {
                items: ["All", "osu!taiko", "osu!catch", "osu!mania"]
                    .map(String::from)
                    .into(),
                sel: Some(0),
                typed: None,
            },
            [118.0, 19.0, 236.0, 23.0],
            "",
        );
        f.check(
            SPECIAL,
            8.0,
            45.0,
            false,
            "Use special style(N+1 style) for mania",
        )
        .tip = "Notice: The left most column is used as special column".into();
    });
}

/// How many combo colours there are.
fn combos(f: &Form) -> usize {
    (0..8).filter(|&k| f.get(COMBO + k).visible).count()
}

/// The "New Combo Colour" button stands where the next colour goes.
fn place_combo_buttons(f: &mut Form) {
    let n = combos(f);
    f.show(ADD_COMBO, n < 8);
    if n < 8 {
        f.get_mut(ADD_COMBO).rect = f.get(COMBO + n as Id).rect
    }
    f.enable(REMOVE_COMBO, n > 2);
}

/// The sample settings or the volume are the timing points' own: a note with a button covers them.
fn show_covers(f: &mut Form, s: &Setup) {
    f.show(SAMPLE_COVER, !s.sets);
    for id in [SAMPLE_SET, CUSTOM_SET, SAMPLE_LINK] {
        f.show(id, s.sets)
    }
    f.show(VOLUME_COVER, !s.volume);
    for id in [VOLUME_LABEL, VOLUME] {
        f.show(id, s.volume)
    }
}

/// The value each slider shows while it is held.
fn slider_tips(f: &mut Form) {
    let keys = f.sel(MODE) == Some(3);
    for id in [HP, CS, AR, OD, VOLUME, LENIENCY] {
        let v = f.val(id);
        f.get_mut(id).tip = osm_beatmap::edit::dotnet_g(
            if matches!(id, VOLUME | LENIENCY) || (keys && id == CS) {
                v
            } else {
                v * 0.1
            },
            15,
        );
    }
}

impl Editor {
    fn general(&self, k: &str) -> &str {
        self.bm.general.get(k).map_or("", |v| v.trim())
    }
    fn general_on(&self, k: &str) -> bool {
        self.general(k).starts_with('1')
    }
    fn difficulty(&self, k: &str, def: f64) -> f64 {
        self.bm.difficulty.get(k).copied().unwrap_or(def)
    }

    /// The circle size slider for the mode `mania` picked: keys, or the size.
    fn size_slider(&self, f: &mut Form, mania: bool) {
        let cs = self.difficulty("CircleSize", 5.0);
        if mania {
            set_slider(
                f,
                CS,
                cs / if f.on(COOP) { 2.0 } else { 1.0 },
                1.0,
                9.0,
                1.0,
            )
        } else {
            set_slider(f, CS, cs, 2.0, 7.0, 10.0)
        }
        f.show(COOP, mania);
        for (id, t) in CS_LABELS.into_iter().zip(if mania {
            ["Key Count", "The column count", "1", "", "9"]
        } else {
            [
                "Circle Size",
                "The radial size of hit circles and sliders",
                "Large",
                "Normal",
                "Small",
            ]
        }) {
            f.set_text(id, t)
        }
        if let Ctl::Track { tick, large, .. } = &mut f.get_mut(CS).kind {
            (*tick, *large) = (if mania { 1 } else { 10 }, 1)
        }
        f.enable(AR, !mania);
        self.size_changed(f);
    }

    fn size_changed(&self, f: &mut Form) {
        let on = self.general("Mode") == "3" && f.val(CS) >= 5.0;
        f.enable(COOP, on);
        if !on {
            f.set_on(COOP, false)
        }
    }

    /// Open Song Setup; `new`: for a new difficulty made from the map; `confirm`: OK asks before it saves.
    pub(super) fn open_song_setup(&mut self, new: bool, confirm: bool) {
        self.close_difficulty();
        let m = |k: &str| self.bm.metadata.get(k).cloned().unwrap_or_default();
        let roman = |plain: String, unicode: &str| {
            if plain.is_empty() {
                ascii(unicode).trim().to_string()
            } else {
                plain
            }
        };
        let either =
            |unicode: String, plain: String| if unicode.is_empty() { plain } else { unicode };
        let (artist, title) = (
            either(m("ArtistUnicode"), m("Artist")),
            either(m("TitleUnicode"), m("Title")),
        );
        let user = self.env.user.clone();
        let creator = either(m("Creator"), user.clone());
        let names = [
            (ARTIST, artist.clone()),
            (ARTIST_ROMAN, roman(m("Artist"), &artist)),
            (TITLE, title.clone()),
            (TITLE_ROMAN, roman(m("Title"), &title)),
            (CREATOR, creator.clone()),
            (VERSION, if new { String::new() } else { m("Version") }),
            (SOURCE, m("Source")),
            (TAGS, m("Tags")),
        ];
        let mode = self.general("Mode").parse::<usize>().unwrap_or(0).min(3);
        let mut f = Form::new("Song Setup", 385.0, 430.0);
        let tabs = [0.0, 0.0, 385.0, 386.0];
        f.add(
            TABS,
            Ctl::Tabs {
                names: [
                    "General",
                    "Difficulty",
                    "Audio",
                    "Colours",
                    "Design",
                    "Advanced",
                ]
                .map(String::from)
                .into(),
                sel: 0,
            },
            tabs,
            "",
        );
        f.page(TABS, 0, tabs, |f| general_page(f, &names));
        f.page(TABS, 1, tabs, difficulty_page);
        f.page(TABS, 2, tabs, audio_page);
        f.page(TABS, 3, tabs, colours_page);
        f.page(TABS, 4, tabs, |f| design_page(f, &self.env.skins));
        f.page(TABS, 5, tabs, advanced_page);
        f.button(OK, [4.0, 392.0, 232.0, 34.0], "OK");
        f.button(CANCEL, [242.0, 392.0, 139.0, 34.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);
        f.enable(ARTIST_PANEL, !is_ascii(&artist));
        f.enable(TITLE_PANEL, !is_ascii(&title));
        f.enable(CREATOR, user.is_empty() || creator != user);
        // difficulty
        let od = self.difficulty("OverallDifficulty", 5.0);
        f.set_on(
            COOP,
            mode == 3 && self.difficulty("CircleSize", 5.0) >= 10.0,
        );
        for (id, v) in [
            (HP, self.difficulty("HPDrainRate", 5.0)),
            (AR, self.difficulty("ApproachRate", od)),
            (OD, od),
        ] {
            set_slider(&mut f, id, v, 0.0, 10.0, 10.0)
        }
        f.set_sel(MODE, Some(mode));
        self.size_slider(&mut f, mode == 3);
        // samples: the first timing point's, unless the points differ
        let mut s = Setup {
            new,
            confirm,
            changed: false,
            mode,
            sets: true,
            volume: true,
            custom: [[255; 3]; 16],
        };
        let set = self.active_any_index().map_or_else(
            || {
                SETS.iter()
                    .position(|n| n.eq_ignore_ascii_case(self.general("SampleSet")))
                    .map_or(1, |k| k as i32 + 1)
            },
            |k| self.tps()[k].sample_set,
        );
        f.set_sel(SAMPLE_SET, usize::try_from(set - 1).ok().filter(|&k| k < 3));
        f.set_on(
            CUSTOM_SET,
            self.active_any_index()
                .is_some_and(|k| self.tps()[k].sample_index == 1),
        );
        if let Some(p) = self.tps().first() {
            s.sets = self.tps().iter().all(|q| {
                (q.sample_set, q.sample_index) == (p.sample_set, p.sample_index)
                    && q.sample_index < 2
            });
            s.volume = self.tps().iter().all(|q| q.volume == p.volume);
            f.set_val(VOLUME, p.volume as f64);
        }
        show_covers(&mut f, &s);
        f.set_on(MATCH_RATE, self.general_on("SamplesMatchPlaybackRate"));
        // combo colours: the second first, as combos count from it
        let own = |k: usize| self.bm.colours.get(&format!("Combo{}", k + 1)).copied();
        let mut cols: Vec<[u8; 3]> = (0..8)
            .filter_map(|k| {
                if self.bm.has_colours {
                    own(k)
                } else {
                    self.env.combo.get(k).copied()
                }
            })
            .map(|c| [c.0, c.1, c.2])
            .collect();
        while cols.len() < 2 {
            cols.push([240; 3])
        }
        cols.rotate_left(1);
        for k in 0..8 {
            f.show(COMBO + k as Id, k < cols.len());
            if let Some(&c) = cols.get(k) {
                f.set_swatch(COMBO + k as Id, c)
            }
        }
        place_combo_buttons(&mut f);
        f.set_on(CUSTOM_COLOURS, self.bm.has_colours);
        // design, advanced
        let countdown = self.general("Countdown").parse().unwrap_or(1);
        f.set_on(COUNTDOWN, countdown != 0);
        for (id, v) in [(HALF, 2), (NORMAL, 1), (DOUBLE, 3)] {
            f.set_on(id, countdown == v || (countdown == 0 && v == 1))
        }
        f.enable(COUNTDOWN_PANEL, countdown != 0);
        f.set_val(
            COUNTDOWN_OFFSET,
            self.general("CountdownOffset").parse().unwrap_or(0.0),
        );
        f.set_on(WIDESCREEN, self.general_on("WidescreenStoryboard") || new);
        f.set_on(LETTERBOX, self.general_on("LetterboxInBreaks"));
        f.set_on(EPILEPSY, self.general_on("EpilepsyWarning"));
        let skin = self.general("SkinPreference");
        f.set_sel(
            SKIN,
            if skin.is_empty() {
                Some(0)
            } else {
                self.env.skins.iter().position(|k| k == skin).map(|k| k + 1)
            },
        );
        f.set_val(
            LENIENCY,
            (self.general("StackLeniency").parse::<f64>().unwrap_or(0.7) * 10.0)
                .round_ties_even()
                .max(0.0),
        );
        f.set_on(SPECIAL, self.general_on("SpecialStyle"));
        if new {
            f.focus(VERSION);
            f.enable(ARTIST, false);
            f.enable(TITLE, false)
        } else {
            f.focus(ARTIST)
        }
        let full = [TITLE, ARTIST, VERSION, CREATOR]
            .iter()
            .all(|&id| !f.text(id).is_empty());
        f.enable(OK, full);
        slider_tips(&mut f);
        self.open(f, What::Setup(Box::new(s)));
    }

    /// What the sample buttons play now.
    fn setup_sample(&self, f: &Form, s: &Setup) -> HitPreview {
        let a = self.active_any_index().map(|k| self.tps()[k].clone());
        let (set, index) = if s.sets {
            (
                f.sel(SAMPLE_SET).map_or(0, |k| k as i32 + 1),
                f.on(CUSTOM_SET) as i32,
            )
        } else {
            a.as_ref()
                .map_or((1, 0), |p| (p.sample_set, p.sample_index))
        };
        HitPreview {
            set,
            index,
            volume: if s.volume {
                f.val(VOLUME) as i32
            } else {
                a.map_or(100, |p| p.volume)
            },
            sound: 0,
        }
    }

    /// True: the window closes.
    pub(super) fn setup_event(
        &mut self,
        o: &mut Open,
        ev: Ev,
        i: &form::In,
        out: &mut Out,
    ) -> bool {
        let What::Setup(s) = &mut o.what else {
            return true;
        };
        let f = &mut o.form;
        let wiki = |p: &str| {
            Some((
                format!("{}/help/wiki/{p}", crate::bancho::web("osu")),
                false,
            ))
        };
        match ev {
            Ev::Cancel => return true,
            Ev::Click(OK) => {
                if !s.changed {
                    return true;
                }
                let mode = f.sel(MODE).unwrap_or(0);
                if mode != s.mode && (mode == 3 || s.mode == 3) {
                    self.ask(
                        "Song Setup",
                        "You changed play mode, do you want to save changes and clear all notes?",
                        OK_CANCEL,
                        SETUP_MODE,
                    );
                    return false;
                }
                if s.confirm {
                    self.ask(
                        "Song Setup",
                        "Do you want to save changes to this beatmap?",
                        OK_CANCEL,
                        SETUP,
                    );
                    return false;
                }
                self.apply_setup(f, s);
                let after = if s.new { After::New } else { After::Reload };
                self.save(after, out);
                return true;
            }
            Ev::Click(FAQ) => out.open = wiki("Beatmapping"),
            Ev::Click(CRITERIA) => out.open = wiki("Ranking_Criteria"),
            Ev::Click(SAMPLE_LINK) => out.open = wiki("Guides/Custom_Sample_Overrides"),
            Ev::Click(COUNTDOWN_LINK) => out.open = wiki("Skinning/Sounds#countdown"),
            Ev::Click(id @ 44..=47) => {
                let p = self.setup_sample(f, s);
                out.hit = Some(HitPreview {
                    sound: if id == PLAY { 0 } else { 1 << (id - PLAY) },
                    ..p
                })
            }
            Ev::Click(RESET_SET | RESET_VOLUME) => {
                if ev == Ev::Click(RESET_SET) {
                    s.sets = true
                } else {
                    s.volume = true
                }
                show_covers(f, s);
                s.changed = true
            }
            Ev::Click(id @ 60..=67) => {
                let (c, custom) = (f.swatch(id), s.custom);
                self.open_colour(id, c, custom)
            }
            Ev::Click(id @ (ADD_COMBO | BACKGROUND)) => {
                let custom = s.custom;
                self.open_colour(id, [240; 3], custom)
            }
            Ev::Click(REMOVE_COMBO) => {
                let n = combos(f);
                f.show(COMBO + n as Id - 1, false);
                place_combo_buttons(f);
                f.set_on(CUSTOM_COLOURS, true);
                s.changed = true
            }
            Ev::Change(TABS) => {}
            Ev::Change(id) => {
                s.changed = true;
                match id {
                    ARTIST | TITLE => {
                        let (roman, panel) = if id == ARTIST {
                            (ARTIST_ROMAN, ARTIST_PANEL)
                        } else {
                            (TITLE_ROMAN, TITLE_PANEL)
                        };
                        let t = f.text(id).to_string();
                        if is_ascii(&t) {
                            f.set_text(roman, &t)
                        } else {
                            let r = ascii(f.text(roman));
                            f.set_text(roman, &r)
                        }
                        f.enable(panel, !is_ascii(&t));
                    }
                    ARTIST_ROMAN | TITLE_ROMAN => {
                        let r = ascii(f.text(id));
                        if r != f.text(id) {
                            f.set_text(id, &r)
                        }
                    }
                    HP | CS | AR | OD => {
                        let keys = id == CS && f.sel(MODE) == Some(3);
                        // (whole steps, unless Shift is held)
                        if !keys && !i.shift {
                            let v = f.val(id);
                            f.set_val(id, (v / 10.0).round_ties_even() * 10.0)
                        }
                        if id == CS {
                            self.size_changed(f)
                        }
                    }
                    COUNTDOWN => {
                        let on = f.on(COUNTDOWN);
                        f.enable(COUNTDOWN_PANEL, on)
                    }
                    MODE => {
                        let mania = f.sel(MODE) == Some(3);
                        self.size_slider(f, mania)
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        let full = [TITLE, ARTIST, VERSION, CREATOR]
            .iter()
            .all(|&id| !f.text(id).is_empty());
        f.enable(OK, full);
        slider_tips(f);
        false
    }

    /// A colour was picked for the colour button `target` (or for a new combo).
    pub(super) fn colour_picked(&mut self, target: Id, rgb: [u8; 3], custom: [[u8; 3]; 16]) {
        let Some((f, s)) = self.forms.iter_mut().find_map(|o| {
            if let What::Setup(s) = &mut o.what {
                Some((&mut o.form, s))
            } else {
                None
            }
        }) else {
            return;
        };
        (s.custom, s.changed) = (custom, true);
        let to = if target == ADD_COMBO {
            COMBO + combos(f) as Id
        } else {
            target
        };
        f.set_swatch(to, rgb);
        f.show(to, true);
        if target != BACKGROUND {
            f.set_on(CUSTOM_COLOURS, true)
        }
        place_combo_buttons(f);
    }

    /// The question before saving was answered OK (`clear`: the play mode changed, the notes go).
    pub(super) fn setup_confirmed(&mut self, clear: bool, out: &mut Out) {
        let Some(k) = self
            .forms
            .iter()
            .position(|o| matches!(o.what, What::Setup(_)))
        else {
            return;
        };
        let o = self.forms.remove(k);
        let What::Setup(s) = &o.what else { return };
        if clear {
            self.objs.clear()
        }
        self.apply_setup(&o.form, s);
        self.save(if s.new { After::New } else { After::Reload }, out);
    }

    /// The window's values into the map.
    fn apply_setup(&mut self, f: &Form, s: &Setup) {
        let mode = f.sel(MODE).unwrap_or(0);
        let sample = self.setup_sample(f, s);
        let flag = |on: bool| (on as i32).to_string();
        let meta = &mut self.bm.metadata;
        if s.new {
            meta.insert("BeatmapID".into(), "0".into());
        }
        for (k, id) in [
            ("Title", TITLE_ROMAN),
            ("TitleUnicode", TITLE),
            ("Artist", ARTIST_ROMAN),
            ("ArtistUnicode", ARTIST),
            ("Creator", CREATOR),
            ("Version", VERSION),
            ("Source", SOURCE),
            ("Tags", TAGS),
        ] {
            meta.insert(k.into(), f.text(id).to_string());
        }
        let tenth = |id: Id| f.val(id) / 10.0;
        let cs = if mode == 3 {
            (f.val(CS) * if f.on(COOP) { 2.0 } else { 1.0 }).clamp(1.0, 18.0)
        } else {
            tenth(CS)
        };
        for (k, v) in [
            ("HPDrainRate", tenth(HP)),
            ("OverallDifficulty", tenth(OD)),
            ("CircleSize", cs),
            ("ApproachRate", tenth(AR)),
        ] {
            self.bm.difficulty.insert(k.into(), v);
        }
        for p in &mut self.bm.timing_points {
            if s.sets {
                (p.sample_set, p.sample_index) = (sample.set, sample.index)
            }
            if s.volume {
                p.volume = sample.volume
            }
        }
        self.bm.has_colours = f.on(CUSTOM_COLOURS);
        if self.bm.has_colours {
            let mut cols: Vec<[u8; 3]> =
                (0..combos(f)).map(|k| f.swatch(COMBO + k as Id)).collect();
            cols.rotate_right(1);
            for k in 0..8 {
                let key = format!("Combo{}", k + 1);
                match cols.get(k) {
                    Some(c) => {
                        self.bm.colours.insert(key, (c[0], c[1], c[2]));
                    }
                    None => {
                        self.bm.colours.remove(&key);
                    }
                }
            }
        }
        let countdown = if !f.on(COUNTDOWN) {
            0
        } else if f.on(HALF) {
            2
        } else if f.on(DOUBLE) {
            3
        } else {
            1
        };
        let set = f.sel(SAMPLE_SET).map(|k| SETS[k].to_string());
        let skin = f
            .sel(SKIN)
            .filter(|&k| k > 0)
            .map_or(String::new(), |_| f.text(SKIN).to_string());
        let general = &mut self.bm.general;
        for (k, v) in [
            ("Mode", mode.to_string()),
            ("SamplesMatchPlaybackRate", flag(f.on(MATCH_RATE))),
            ("SkinPreference", skin),
            ("LetterboxInBreaks", flag(f.on(LETTERBOX))),
            ("WidescreenStoryboard", flag(f.on(WIDESCREEN))),
            ("Countdown", countdown.to_string()),
            ("EpilepsyWarning", flag(f.on(EPILEPSY))),
            ("CountdownOffset", f.val(COUNTDOWN_OFFSET).to_string()),
            ("StackLeniency", tenth(LENIENCY).to_string()),
        ] {
            general.insert(k.into(), v);
        }
        if let Some(v) = set {
            general.insert("SampleSet".into(), v);
        }
        if mode == 3 {
            general.insert("SpecialStyle".into(), flag(f.on(SPECIAL)));
        }
        self.finish_placement();
        self.dirty = true;
        self.rebuild();
    }
}
