//! The editor's menu (stable's EditorControl menu strip): its items with their checks and enabled states as stable sets them when a
//! menu opens, and what each one does.
use super::forms::{OK_CANCEL, YES_NO, YES_NO_CANCEL};
use super::*;
use crate::menubar::{Entry, Item};

// item ids (0: none, for menus with a drop-down)
const CLEAR: u32 = 1;
const OPEN_EDIT: u32 = 2;
const OPEN_REF: u32 = 3;
const SAVE: u32 = 4;
const SAVE_AS: u32 = 5;
const REVERT: u32 = 6;
const REVERT_FULL: u32 = 7;
const TEST: u32 = 8;
const AIMOD: u32 = 9;
const UPLOAD: u32 = 10;
const EXPORT: u32 = 11;
const EXTRACT: u32 = 12;
const BMS: u32 = 13;
const SONG_FOLDER: u32 = 14;
const OSU_TEXT: u32 = 15;
const OSB_TEXT: u32 = 16;
const EXIT: u32 = 17;
const UNDO: u32 = 20;
const REDO: u32 = 21;
const CUT: u32 = 22;
const COPY: u32 = 23;
const PASTE: u32 = 24;
const DELETE: u32 = 25;
const SELECT_ALL: u32 = 26;
const CLONE: u32 = 27;
const REVERSE: u32 = 28;
const FLIP_H: u32 = 29;
const FLIP_V: u32 = 30;
const ROT_CW: u32 = 31;
const ROT_ACW: u32 = 32;
const ROTATE_BY: u32 = 33;
const SCALE_BY: u32 = 34;
const RESET_SEL_SAMPLES: u32 = 35;
const RESET_ALL_SAMPLES: u32 = 36;
const RESET_COMBO: u32 = 37;
const RESET_BREAKS: u32 = 38;
const NUDGE_BACK: u32 = 39;
const NUDGE_FWD: u32 = 40;
const COMPOSE: u32 = 50;
const DESIGN: u32 = 51;
const TIMING: u32 = 52;
const SONG_SETUP: u32 = 53;
const TIMING_SETUP: u32 = 54;
const VOLUME: u32 = 55;
const GRID: u32 = 56; // + 0..4: most sparse .. most precise
const VIDEO: u32 = 61;
const DIM: u32 = 62;
const SAMPLE_NAMES: u32 = 63;
const SNAKING: u32 = 64;
const HIT_ANIMS: u32 = 65;
const FOLLOW: u32 = 66;
const STACKING: u32 = 67;
const DIVISOR: u32 = 70; // + the divisor
const RATE: u32 = 90; // + 0..4: 25 .. 100 %
const GRID_SNAPPING: u32 = 95;
const POLYGON: u32 = 96;
const STREAM: u32 = 97;
const LIVE: u32 = 98;
const SAMPLE_IMPORT: u32 = 99;
const MOVE_ELEMENTS: u32 = 100;
const SIG_44: u32 = 110;
const SIG_34: u32 = 111;
const METRONOME: u32 = 112;
const ADD_TIMING: u32 = 113;
const ADD_INHERITED: u32 = 114;
const RESET_SECTION: u32 = 115;
const DELETE_TIMING: u32 = 116;
const RESNAP_SECTION: u32 = 117;
const TIMING_SETUP2: u32 = 118;
const RESNAP_ALL: u32 = 119;
const MOVE_NOTES: u32 = 120;
const RECALC_SLIDERS: u32 = 121;
const DELETE_ALL_TIMING: u32 = 122;
const PREVIEW_POINT: u32 = 123;
const WEB_INFO: u32 = 130;
const WEB_THREAD: u32 = 131;
const HELP: u32 = 140;
const FAQ: u32 = 141;

impl Editor {
    fn map_ids(&self) -> (i32, i32) {
        let m = |k: &str| {
            self.bm
                .metadata
                .get(k)
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0)
        };
        (m("BeatmapID"), m("BeatmapSetID"))
    }

    /// The menu as stable shows it now.
    pub fn menu(&self) -> Vec<Item> {
        let l = |k: &str| self.l(k);
        let it = |id: u32, k: &str, sc: &'static str| Item::new(id, self.l(k), sc);
        let sel = self.mode == Mode::Compose && !self.selected().is_empty();
        let compose = self.mode == Mode::Compose;
        let osb = self
            .path
            .parent()
            .is_some_and(|d| crate::storyboard::find_ci(d, &self.osb_name()).is_some());
        let (map_id, _) = self.map_ids();
        let meter = self.active_point().map_or(4, |p| p.meter);
        let single_slider = {
            let s = self.selected();
            s.len() == 1 && matches!(self.objs[s[0]].h.kind, Kind::Slider { .. })
        };
        let sep = || Entry::Sep;
        vec![
            Item::new(0, l("General_File"), "").sub(vec![
                it(CLEAR, "EditorMenuItem_File_ClearAllNotes", "Ctrl+N").into(),
                it(0, "EditorMenuItem_File_OpenDifficulty", "Ctrl+O")
                    .sub(vec![
                        it(OPEN_EDIT, "EditorMenuItem_File_ForEditing", "").into(),
                        // (mania only)
                        it(OPEN_REF, "EditorMenuItem_File_ForReference", "")
                            .enabled(false)
                            .into(),
                    ])
                    .into(),
                it(SAVE, "General_Save", "Ctrl+S").into(),
                it(SAVE_AS, "EditorMenuItem_File_SaveAsNewDifficulty", "").into(),
                sep(),
                it(REVERT, "EditorMenuItem_File_RevertToSaved", "Ctrl+L").into(),
                it(
                    REVERT_FULL,
                    "EditorMenuItem_File_RevertToSavedFull",
                    "Ctrl+Shift+L",
                )
                .into(),
                sep(),
                it(TEST, "EditorMenuItem_File_TestBeatmap", "F5").into(),
                it(AIMOD, "EditorMenuItem_File_OpenAiMod", "Ctrl+Shift+A").into(),
                sep(),
                it(UPLOAD, "EditorMenuItem_File_UploadBeatmap", "Ctrl+Shift+U").into(),
                it(EXPORT, "EditorMenuItem_File_ExportPackage", "").into(),
                // (osz2 packages only, which the port doesn't open)
                it(EXTRACT, "EditorMenuItem_File_ExtractMapPackage", "")
                    .enabled(false)
                    .into(),
                it(0, "EditorMenuItem_File_ImportFrom", "")
                    .sub(vec![Item::new(BMS, "bms/bme", "").into()])
                    .into(),
                sep(),
                it(SONG_FOLDER, "EditorMenuItem_File_OpenSongFolder", "").into(),
                it(OSU_TEXT, "EditorMenuItem_File_OpenOsuInNotepad", "").into(),
                it(OSB_TEXT, "EditorMenuItem_File_OpenOsbInNotepad", "")
                    .enabled(osb)
                    .into(),
                sep(),
                it(EXIT, "EditorMenuItem_File_Exit", "Esc").into(),
            ]),
            Item::new(0, l("SongSelection_Edit"), "").sub(vec![
                it(UNDO, "EditorMenuItem_Edit_Undo", "Ctrl+Z")
                    .enabled(!self.undo.is_empty())
                    .into(),
                it(REDO, "EditorMenuItem_Edit_Redo", "Ctrl+Y")
                    .enabled(!self.redo.is_empty())
                    .into(),
                sep(),
                it(CUT, "EditorMenuItem_Edit_Cut", "Ctrl+X").into(),
                it(COPY, "EditorMenuItem_Edit_Copy", "Ctrl+C").into(),
                it(PASTE, "EditorMenuItem_Edit_Paste", "Ctrl+V").into(),
                it(DELETE, "General_Delete", "Del").into(),
                sep(),
                it(SELECT_ALL, "EditorMenuItem_Edit_SelectAll", "Ctrl+A").into(),
                it(CLONE, "EditorMenuItem_Edit_Clone", "Ctrl+D")
                    .enabled(sel)
                    .into(),
                sep(),
                it(REVERSE, "EditorMenuItem_Edit_ReverseSelection", "Ctrl+G")
                    .enabled(sel)
                    .into(),
                it(FLIP_H, "EditorMenuItem_Edit_FlipHorizontally", "Ctrl+H")
                    .enabled(sel)
                    .into(),
                it(FLIP_V, "EditorMenuItem_Edit_FlipVertically", "Ctrl+J")
                    .enabled(sel)
                    .into(),
                it(ROT_CW, "EditorMenuItem_Edit_Rotate90Clockwise", "Ctrl+>")
                    .enabled(sel)
                    .into(),
                it(
                    ROT_ACW,
                    "EditorMenuItem_Edit_Rotate90Anticlockwise",
                    "Ctrl+<",
                )
                .enabled(sel)
                .into(),
                it(ROTATE_BY, "EditorMenuItem_Edit_RotateBy", "Ctrl+Shift+R")
                    .enabled(sel)
                    .into(),
                it(SCALE_BY, "EditorMenuItem_Edit_ScaleBy", "Ctrl+Shift+S")
                    .enabled(sel)
                    .into(),
                sep(),
                it(
                    RESET_SEL_SAMPLES,
                    "EditorMenuItem_Edit_ResetSelectedObjectsSamples",
                    "",
                )
                .into(),
                it(RESET_ALL_SAMPLES, "EditorMenuItem_Edit_ResetAllSamples", "")
                    .red()
                    .into(),
                it(RESET_COMBO, "EditorMenuItem_Edit_ResetComboColours", "")
                    .red()
                    .into(),
                it(RESET_BREAKS, "EditorMenuItem_Edit_ResetBreaks", "")
                    .red()
                    .into(),
                sep(),
                it(NUDGE_BACK, "EditorMenuItem_Edit_NudgeBackward", "J")
                    .enabled(sel)
                    .into(),
                it(NUDGE_FWD, "EditorMenuItem_Edit_NudgeForward", "K")
                    .enabled(sel)
                    .into(),
            ]),
            Item::new(0, l("General_View"), "").sub(vec![
                it(COMPOSE, "Editor_Compose", "F1")
                    .checked(self.mode == Mode::Compose)
                    .into(),
                it(DESIGN, "Editor_Design", "F2")
                    .checked(self.mode == Mode::Design)
                    .into(),
                it(TIMING, "Editor_Timing", "F3")
                    .checked(self.mode == Mode::Timing)
                    .into(),
                sep(),
                it(SONG_SETUP, "EditorMenuItem_View_SongSetup", "F4").into(),
                it(TIMING_SETUP, "EditorMenuItem_View_TimingSetup", "F6").into(),
                sep(),
                it(VOLUME, "Options_Audio_Volume", "").into(),
                it(0, "EditorMenuItem_View_GridLevel", "G")
                    .enabled(compose)
                    .sub(
                        [
                            (32, l("EditorMenuItem_View_MostSparse")),
                            (16, "2".into()),
                            (8, "3".into()),
                            (4, l("EditorMenuItem_View_MostPrecise")),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(k, (g, t))| {
                            Item::new(GRID + k as u32, t, "")
                                .checked(self.grid == g)
                                .into()
                        })
                        .collect(),
                    )
                    .into(),
                it(VIDEO, "EditorMenuItem_View_ShowVideo", "")
                    .checked(self.view.video)
                    .into(),
                Item::new(DIM, "Dim Background", "")
                    .checked(self.view.dim)
                    .into(),
                it(SAMPLE_NAMES, "EditorMenuItem_View_ShowSampleName", "")
                    .checked(self.view.sample_names)
                    .into(),
                it(SNAKING, "Options_Editor_Snaking_Sliders", "")
                    .checked(self.view.snaking)
                    .into(),
                it(HIT_ANIMS, "Options_Editor_Hit_Animations", "")
                    .checked(self.hit_animations)
                    .into(),
                it(FOLLOW, "Options_Editor_Follow_Points", "")
                    .checked(self.follow_points)
                    .into(),
                it(STACKING, "Options_Editor_Stacking", "")
                    .checked(self.view.stacking)
                    .into(),
            ]),
            Item::new(0, l("Editor_Compose"), "").sub(vec![
                it(0, "EditorMenuItem_Compose_SnapDivisor", "M")
                    .sub(
                        [
                            (1, "FullBeats"),
                            (2, "HalfBeats"),
                            (4, "QuarterBeats"),
                            (8, "EighthBeats"),
                            (3, "Triplets"),
                            (6, "DoubleTriplets"),
                        ]
                        .into_iter()
                        .map(|(d, k)| {
                            it(DIVISOR + d, &format!("EditorMenuItem_Compose_{k}"), "")
                                .checked(self.divisor == d as i32)
                                .into()
                        })
                        .collect(),
                    )
                    .into(),
                it(0, "EditorMenuItem_Compose_AudioRate", "")
                    .sub(
                        (0..4)
                            .map(|k| {
                                Item::new(RATE + k, format!("{}%", 25 * (k + 1)), "")
                                    .checked(self.rate == 25.0 * (k + 1) as f64)
                                    .into()
                            })
                            .collect(),
                    )
                    .into(),
                it(GRID_SNAPPING, "EditorMenuItem_Compose_GridSnapping", "T")
                    .checked(self.toggles[GRID_SNAP])
                    .into(),
                sep(),
                it(
                    POLYGON,
                    "EditorMenuItem_Compose_CreatePolygonCircles",
                    "Ctrl+Shift+D",
                )
                .enabled(compose)
                .into(),
                it(
                    STREAM,
                    "EditorMenuItem_Compose_ConvertSliderToStream",
                    "Ctrl+Shift+F",
                )
                .enabled(compose && single_slider)
                .into(),
                it(
                    LIVE,
                    "EditorMenuItem_Compose_EnableLiveMappingMode",
                    "Ctrl+Tab",
                )
                .checked(false)
                .into(),
                // (mania only; its "Auto volume balance" is hidden elsewhere)
                it(
                    SAMPLE_IMPORT,
                    "EditorMenuItem_Compose_SampleImport",
                    "Ctrl+Shift+I",
                )
                .enabled(false)
                .into(),
            ]),
            Item::new(0, l("Editor_Design"), "").sub(vec![it(
                MOVE_ELEMENTS,
                "EditorMenuItem_Design_MoveAllElementsInTime",
                "",
            )
            .enabled(self.mode == Mode::Design)
            .into()]),
            Item::new(0, l("Editor_Timing"), "").sub(vec![
                it(0, "EditorMenuItem_Timing_TimeSignature", "")
                    .sub(vec![
                        it(SIG_44, "EditorMenuItem_Timing_44Time", "")
                            .checked(meter == 4)
                            .into(),
                        it(SIG_34, "EditorMenuItem_Timing_34Time", "")
                            .checked(meter == 3)
                            .into(),
                    ])
                    .into(),
                it(METRONOME, "EditorMenuItem_Timing_MetronomeClicks", "")
                    .checked(self.timing.metronome)
                    .into(),
                sep(),
                it(
                    ADD_TIMING,
                    "EditorMenuItem_Timing_AddTimingSection",
                    "Ctrl+P",
                )
                .into(),
                it(
                    ADD_INHERITED,
                    "EditorMenuItem_Timing_AddInheritingSection",
                    "Ctrl+Shift+P",
                )
                .into(),
                it(
                    RESET_SECTION,
                    "EditorMenuItem_Timing_ResetCurrentSection",
                    "",
                )
                .into(),
                it(
                    DELETE_TIMING,
                    "EditorMenuItem_Timing_DeleteTimingSection",
                    "Ctrl+I",
                )
                .into(),
                it(
                    RESNAP_SECTION,
                    "EditorMenuItem_Timing_ResnapCurrentSection",
                    "",
                )
                .into(),
                sep(),
                it(TIMING_SETUP2, "EditorMenuItem_View_TimingSetup", "F6").into(),
                sep(),
                it(RESNAP_ALL, "EditorMenuItem_Timing_ResnapAllNotes", "")
                    .red()
                    .into(),
                it(MOVE_NOTES, "EditorMenuItem_Timing_MoveAllNotesInTime", "")
                    .red()
                    .into(),
                it(
                    RECALC_SLIDERS,
                    "EditorMenuItem_Timing_RecalculateSliderLengths",
                    "",
                )
                .red()
                .into(),
                it(
                    DELETE_ALL_TIMING,
                    "EditorMenuItem_Timing_DeleteAllTimingSections",
                    "",
                )
                .red()
                .into(),
                sep(),
                it(
                    PREVIEW_POINT,
                    "EditorMenuItem_Timing_SetCurrentPositionAsPreviewPoint",
                    "",
                )
                .into(),
            ]),
            Item::new(0, l("General_Web"), "").sub(vec![
                it(
                    WEB_INFO,
                    "EditorMenuItem_Web_ThisBeatmapsInformationPage",
                    "",
                )
                .enabled(map_id != 0)
                .into(),
                it(WEB_THREAD, "EditorMenuItem_Web_ThisBeatmapsThread", "")
                    .enabled(map_id != 0)
                    .into(),
            ]),
            Item::new(0, l("General_Help"), "").sub(vec![
                it(HELP, "EditorMenuItem_Help_ShowInGameHelp", "").into(),
                it(FAQ, "EditorMenuItem_Help_ViewFAQ", "").into(),
            ]),
        ]
    }

    fn ask_key(&mut self, key: &str, ok_cancel: bool, id: u32) {
        let t = self.l(key);
        self.ask("osu!", &t, if ok_cancel { OK_CANCEL } else { YES_NO }, id)
    }

    /// A menu item was picked.
    pub fn menu_pick(&mut self, id: u32, out: &mut Out) {
        let now = self.clock;
        let web = crate::bancho::web("osu");
        let (map_id, set_id) = self.map_ids();
        match id {
            CLEAR => self.ask_clear(),
            OPEN_EDIT | OPEN_REF => self.open_difficulty(),
            SAVE => self.save(After::Shown, out),
            SAVE_AS => self.open_song_setup(true, false),
            REVERT | REVERT_FULL => self.ask_revert(id == REVERT_FULL, out),
            TEST => self.start_test(out),
            AIMOD => out.not_ported = Some("AiMod"),
            UPLOAD => out.not_ported = Some("Upload Beatmap"),
            EXPORT => out.not_ported = Some("Export Package"),
            EXTRACT => {}
            BMS => out.big = Some((self.l("EditorControl_OnlyAvailableForMania"), 2000.0)),
            SONG_FOLDER => {
                out.open = self
                    .path
                    .parent()
                    .map(|d| (d.to_string_lossy().into_owned(), false))
            }
            OSU_TEXT => out.open = Some((self.path.to_string_lossy().into_owned(), true)),
            OSB_TEXT => {
                out.open = self
                    .path
                    .parent()
                    .and_then(|d| crate::storyboard::find_ci(d, &self.osb_name()))
                    .map(|p| (p.to_string_lossy().into_owned(), true))
            }
            EXIT => self.escape(out),
            UNDO => self.undo(),
            REDO => self.redo(),
            CUT => {
                if !self.selected().is_empty() {
                    self.copy(out);
                    self.delete_selection()
                }
            }
            COPY => self.copy(out),
            PASTE => self.paste(),
            DELETE => self.delete_selection(),
            SELECT_ALL => {
                if self.mode == Mode::Compose {
                    self.change_tool(Tool::Select);
                    self.select_none();
                    for o in &mut self.objs {
                        o.sel = true
                    }
                    self.sync_toggles()
                }
            }
            CLONE => self.clone_selection(),
            REVERSE => self.reverse_selection(),
            FLIP_H => self.flip(true),
            FLIP_V => self.flip(false),
            ROT_CW => self.rotate(true),
            ROT_ACW => self.rotate(false),
            ROTATE_BY => self.open_rotate(),
            SCALE_BY => self.open_scale(),
            RESET_SEL_SAMPLES => {
                let s = self.selected();
                self.reset_samples(&s)
            }
            RESET_ALL_SAMPLES => {
                self.ask_key("EditorControl_ResetSamplesWarning", true, RESET_ALL_SAMPLES)
            }
            RESET_COMBO => {
                if self.objs.iter().any(|o| o.h.combo_skip > 0) {
                    self.checkpoint();
                    for o in &mut self.objs {
                        o.h.combo_skip = 0
                    }
                    self.rebuild()
                }
            }
            RESET_BREAKS => self.reset_breaks(),
            NUDGE_BACK => self.nudge(-1),
            NUDGE_FWD => self.nudge(1),
            COMPOSE => self.change_mode(Mode::Compose),
            DESIGN => out.not_ported = Some("Design"),
            TIMING => self.change_mode(Mode::Timing),
            SONG_SETUP => self.open_song_setup(false, true),
            TIMING_SETUP | TIMING_SETUP2 => self.open_timing_setup(Focus::Bpm, true),
            VOLUME => self.open_volume(),
            g if (GRID..GRID + 4).contains(&g) => {
                self.grid = [32, 16, 8, 4][(g - GRID) as usize];
                out.big = Some((
                    format!("Grid Size: {}", super::grid_name(self.grid)),
                    1000.0,
                ))
            }
            VIDEO => self.view.video = !self.view.video,
            DIM => self.view.dim = !self.view.dim,
            SAMPLE_NAMES => self.view.sample_names = !self.view.sample_names,
            SNAKING => {
                self.view.snaking = !self.view.snaking;
                self.snaking = self.view.snaking && self.view.snaking_option;
                self.rebuild()
            }
            HIT_ANIMS => self.hit_animations = !self.hit_animations,
            FOLLOW => self.follow_points = !self.follow_points,
            STACKING => {
                self.view.stacking = !self.view.stacking;
                self.rebuild()
            }
            d if (DIVISOR + 1..=DIVISOR + 16).contains(&d) => {
                self.set_divisor((d - DIVISOR) as i32)
            }
            r if (RATE..RATE + 4).contains(&r) => {
                let v = 25.0 * (r - RATE + 1) as f64;
                self.set_rate(v, now);
                out.rate = Some(v)
            }
            GRID_SNAPPING => {
                let i = In::default();
                self.toggle(GRID_SNAP, now, &i)
            }
            POLYGON => self.open_polygon(),
            STREAM => self.open_stream(),
            LIVE => out.not_ported = Some("Live mapping"),
            SAMPLE_IMPORT => {}
            MOVE_ELEMENTS => out.not_ported = Some("Move in time"),
            MOVE_NOTES => self.open_move_notes(),
            SIG_44 => self.set_meter(4),
            SIG_34 => self.set_meter(3),
            METRONOME => self.timing.metronome = !self.timing.metronome,
            ADD_TIMING => self.timing_add(true),
            ADD_INHERITED => self.timing_add(false),
            RESET_SECTION => self.ask_key(
                "EditorControl_ResetCurrentTimingWarning",
                false,
                RESET_SECTION,
            ),
            DELETE_TIMING => self.timing_delete(),
            RESNAP_SECTION => {
                if self.syncing() {
                    self.ask_key(
                        "EditorControl_SnapNotesCurrentTimingWarning",
                        false,
                        RESNAP_SECTION,
                    )
                } else {
                    let t = self.l("EditorControl_OneSectionRequiredWarning");
                    self.say(&t)
                }
            }
            RESNAP_ALL => self.ask_key("EditorControl_SnapAllNotesWarning", false, RESNAP_ALL),
            RECALC_SLIDERS => self.ask_key(
                "EditorControl_RecalculateSlidersMessage",
                true,
                RECALC_SLIDERS,
            ),
            DELETE_ALL_TIMING => self.ask_key(
                "EditorControl_ResetTimingsWarning",
                false,
                DELETE_ALL_TIMING,
            ),
            PREVIEW_POINT => {
                let t = self.time as i32;
                let pv = self.preview_time();
                if t >= 0 && t != pv {
                    self.checkpoint();
                    self.bm.general.insert("PreviewTime".into(), t.to_string());
                }
            }
            WEB_INFO => out.open = Some((format!("{web}/beatmaps/{map_id}"), false)),
            WEB_THREAD => {
                out.open = Some((
                    format!("{web}/beatmapsets/{set_id}/discussion/{map_id}"),
                    false,
                ))
            }
            // (stable's in-game help does nothing)
            HELP => {}
            FAQ => out.open = Some((format!("{web}/help/wiki/Beatmapping"), false)),
            _ => {}
        }
    }

    /// Ctrl+N / Clear All Notes: asks first (OK / Cancel) when there are objects.
    pub(super) fn ask_clear(&mut self) {
        if !self.objs.is_empty() {
            self.ask(
                "osu!",
                "Are you sure you want to clear all objects in the current difficulty?",
                OK_CANCEL,
                CLEAR,
            )
        }
    }

    /// Ctrl+L / Revert to Saved (`full`: the map's skin is loaded again too): changes ask first (Yes / No / Cancel).
    pub(super) fn ask_revert(&mut self, full: bool, out: &mut Out) {
        // (what counts is whether a save would change the file)
        let same =
            std::fs::read(&self.path).is_ok_and(|b| osm_beatmap::decode(&b) == self.save_text());
        if !same {
            let t = self.l("Editor_FileOperations_RevertFileToLastSavedState");
            self.ask(
                "osu!",
                &t,
                YES_NO_CANCEL,
                if full { REVERT_FULL } else { REVERT },
            )
        } else {
            out.revert = Some(full)
        }
    }

    /// The question `id` was answered yes / OK.
    pub fn answered(&mut self, id: u32, out: &mut Out) {
        match id {
            REVERT | REVERT_FULL => out.revert = Some(id == REVERT_FULL),
            CLEAR => {
                self.checkpoint();
                self.objs.clear();
                self.rebuild()
            }
            RESET_ALL_SAMPLES => {
                let all: Vec<usize> = (0..self.objs.len()).collect();
                self.reset_samples(&all)
            }
            RESET_SECTION => self.timing_reset(out),
            RESNAP_SECTION => self.resnap(true),
            RESNAP_ALL => self.resnap(false),
            RECALC_SLIDERS => {
                self.checkpoint();
                for k in 0..self.objs.len() {
                    if let Kind::Slider { length, .. } = &mut self.objs[k].h.kind {
                        *length = 0.0;
                        self.update_slider(k, None)
                    }
                }
                self.rebuild();
            }
            DELETE_ALL_TIMING => {
                if !self.tps().is_empty() {
                    self.checkpoint();
                    self.bm.timing_points.clear();
                    self.rebuild()
                }
            }
            _ => {}
        }
    }

    /// Objects' hit sounds and samples back to none (stable's reset: no additions, no sets, no custom index / volume / file).
    fn reset_samples(&mut self, which: &[usize]) {
        if which.is_empty() {
            return;
        }
        self.checkpoint();
        for &k in which {
            let h = &mut self.objs[k].h;
            (h.hitsound, h.sample) = (0, Sample::default());
            if let Kind::Slider {
                edge_hitsounds,
                edge_sets,
                ..
            } = &mut h.kind
            {
                edge_hitsounds.clear();
                edge_sets.clear()
            }
        }
        self.rebuild();
    }

    /// Time signature: the active timing point and the inherited ones after it up to the one in effect.
    fn set_meter(&mut self, m: i32) {
        if self.tps().is_empty() {
            return;
        }
        self.checkpoint();
        self.fix_meters(Some(m));
        self.rebuild();
    }

    /// The active timing point and the inherited ones after it, up to the one in effect, get its time signature (or `m`).
    pub(super) fn fix_meters(&mut self, m: Option<i32>) {
        let (Some(a), Some(b)) = (self.active_index(), self.active_any_index()) else {
            return;
        };
        let m = m.unwrap_or(self.tps()[a].meter);
        for p in &mut self.bm.timing_points[a..=b.max(a)] {
            p.meter = m
        }
    }

    /// Resnap (stable's BeatSnapSong at the beat snap divisor): object starts (and spinner ends) to the nearest grid line of their timing
    /// section; `current`: one section only, which stable takes as the timing point that is the first control point (so with an
    /// inherited point first, nothing happens).
    fn resnap(&mut self, current: bool) {
        self.checkpoint();
        self.snap_objects(current, self.divisor);
        self.rebuild();
    }

    /// `resnap` at 1/`div`.
    pub(super) fn snap_objects(&mut self, current: bool, div: i32) {
        let reds: Vec<osm_beatmap::TimingPoint> = self
            .tps()
            .iter()
            .filter(|p| p.uninherited)
            .cloned()
            .collect();
        if reds.is_empty() {
            return;
        }
        let first = if current {
            match reds.iter().position(|p| *p == self.tps()[0]) {
                Some(i) => i,
                None => return,
            }
        } else {
            0
        };
        let last = if current { first + 1 } else { reds.len() };
        let (from, to) = (
            reds[first].time,
            if last == reds.len() {
                self.audio_len
            } else {
                reds[last].time
            },
        );
        let div = div as f64;
        let snap = |t: f64, cp: &osm_beatmap::TimingPoint| {
            let step = cp.beat_length / div;
            cp.time + ((t - cp.time) / step).round_ties_even() * step
        };
        let point = |t: f64| {
            if current {
                &reds[first]
            } else {
                reds.iter().rfind(|p| p.time <= t).unwrap_or(&reds[0])
            }
        };
        for k in 0..self.objs.len() {
            let t = self.objs[k].h.time as f64;
            if t < from || t > to {
                continue;
            }
            let cp = point(t).clone();
            self.objs[k].h.time = snap(t, &cp) as i32;
            if let Kind::Spinner { end_time } | Kind::Hold { end_time } = &mut self.objs[k].h.kind {
                *end_time = snap(*end_time as f64, &cp) as i32
            }
        }
    }
}
