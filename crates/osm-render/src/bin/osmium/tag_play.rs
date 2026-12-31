//! A tag match's play (stable's tag ruleset) as the play loop drives it: the turns, the Autoplay stream that plays the others'
//! objects, the board, the team's combined score, and the fail rules.
use osm_beatmap::judge::{Input, Session, TAG_AUTO};
use osm_render::multi::{out, Effect, Team};
use osm_render::scoreboard::Scoreboard;
use osm_render::tag::{Look, Tag};
use std::sync::Arc;

pub(crate) struct TagPlay {
    pub tag: Tag,
    pub look: Arc<Look>,
    /// the Autoplay stream and the next frame of it
    frames: Vec<Input>,
    k: usize,
    /// the players' names by slot (the ranking text names the playing one), the own team's colour, a team mode (Tag Team VS)
    names: std::collections::HashMap<u8, String>,
    red: bool,
    pub team_mode: bool,
    /// the "#n" text's place: the playing player's name
    pub text: String,
    board_done: bool,
    /// the combined 50s, 100s, 300s and misses at the last frame
    counts: Option<(u16, u16, u16, u16)>,
    /// the own fail was sent; the play ends on the tag results (else the team results, after a team mode's fail)
    fail_sent: bool,
    pub tag_results: bool,
}

impl TagPlay {
    /// A tag match's play, or None (another team type, or the own slot isn't playing). `objs`: per object (start, end, new combo,
    /// spinner); `colour`: the match setup's tag combo colour.
    pub(crate) fn new(
        m: &osm_render::multi::Match,
        me_id: i32,
        bm: &osm_beatmap::Beatmap,
        mods: i32,
        start: i32,
        windows: [i32; 3],
        colour: Option<[u8; 3]>,
        name: impl Fn(i32) -> String,
    ) -> Option<Self> {
        use osm_render::multi::{slot, team_type, SLOTS};
        if !matches!(m.team_type, team_type::TAG_COOP | team_type::TAG_TEAM_VS) {
            return None;
        }
        let me = m.slot_of(me_id)?;
        let team: Vec<u8> = (0..SLOTS)
            .filter(|&i| m.status[i] & slot::PLAYING != 0 && m.team[i] == m.team[me])
            .map(|i| i as u8)
            .collect();
        let objs: Vec<(i32, i32, bool, bool)> = bm
            .hit_objects
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let end = match o.kind {
                    osm_beatmap::Kind::Spinner { end_time }
                    | osm_beatmap::Kind::Hold { end_time } => end_time,
                    osm_beatmap::Kind::Slider { .. } => {
                        osm_beatmap::slider::SliderInfo::new(bm, i).map_or(o.time, |s| s.end_time)
                    }
                    osm_beatmap::Kind::Circle => o.time,
                };
                (
                    o.time,
                    end,
                    o.new_combo,
                    matches!(o.kind, osm_beatmap::Kind::Spinner { .. }),
                )
            })
            .collect();
        let tag = Tag::new(&objs, team, me as u8, windows[2])?;
        // another player's objects grey, the own ones (and spinners) in the tag colour when one was picked
        let colours = tag
            .owner
            .iter()
            .map(|&o| {
                if o != tag.me && o != -2 {
                    Some((128, 128, 128))
                } else {
                    colour.map(|c| (c[0], c[1], c[2]))
                }
            })
            .collect();
        let frames = osm_beatmap::judge::auto_inputs(bm, mods, start)
            .into_iter()
            .map(|f| Input {
                keys: f.keys | TAG_AUTO,
                ..f
            })
            .collect();
        let names = (0..SLOTS)
            .filter(|&i| m.user[i] >= 0)
            .map(|i| (i as u8, name(m.user[i])))
            .collect();
        Some(Self {
            tag,
            look: Arc::new(Look {
                colours,
                live: Default::default(),
            }),
            frames,
            k: 0,
            names,
            red: m.team_mode() && m.team[me] == Team::Red,
            team_mode: m.team_mode(),
            text: String::new(),
            board_done: false,
            counts: None,
            fail_sent: false,
            tag_results: true,
        })
    }

    /// The turns' warning arrows (5 blinks from 900 ms before each turn) in place of the play's own.
    pub(crate) fn warnings(&self) -> Vec<(i32, i32)> {
        self.tag
            .turns
            .iter()
            .map(|&(from, _)| (from - 900, 5))
            .collect()
    }

    /// One update (`Update`), then the input: the Autoplay stream's frames due by `t` while it plays, else false (the live input goes in).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update(
        &mut self,
        session: &mut Session,
        board: Option<&mut Scoreboard>,
        t: i32,
        now: f64,
        break_mode: bool,
        idle: bool,
        passed: bool,
        mouse: Input,
        last_in: &mut (f32, f32, i32, i32),
    ) -> bool {
        if let Some(c) = self
            .tag
            .update(t, break_mode, idle, passed, |i| session.judged(i))
        {
            self.text = if c.active < 0 {
                String::new()
            } else {
                self.names
                    .get(&(c.active as u8))
                    .cloned()
                    .unwrap_or_default()
            };
            // the cursor fades to grey (white) over 50 ms from where it is
            let from = (1.0 - self.look.cursor(now)) / (1.0 - 128.0 / 255.0);
            self.look.live.lock().unwrap().grey = (from, if c.local { 0.0 } else { 1.0 }, now);
            if let Some(b) = board {
                b.vs_set_text(self.text.clone());
                if c.active == -2 {
                    b.tag_active_all(now)
                } else {
                    b.tag_active((c.active >= 0).then_some(c.active as u8), now)
                }
            }
            if c.auto == Some(true) {
                self.tag
                    .take_over(&mut self.frames, &mut self.k, t, |i| session.judged(i))
            }
        }
        self.look.live.lock().unwrap().mouse(Input {
            keys: if self.tag.auto { 0 } else { mouse.keys },
            ..mouse
        });
        if !self.tag.auto {
            return false;
        }
        // shortcut: the stream's frames go through the live judge (one update per game frame, a rewound frame at the current time), not
        // stable's replay playback (each frame its own update at its own time); give `Session` a per-frame replay mode to match it
        while self.k < self.frames.len() && self.frames[self.k].t <= t {
            let f = self.frames[self.k];
            let ft = f.t.max(last_in.3);
            session.push(Input { t: ft, ..f });
            *last_in = (f.x, f.y, f.keys, ft);
            self.k += 1;
        }
        true
    }

    /// The board was made: it becomes a tag board.
    pub(crate) fn board(
        &mut self,
        b: &mut Scoreboard,
        skin: &osm_assets::SkinLookup,
        now: f64,
        h: f32,
    ) {
        if !std::mem::replace(&mut self.board_done, true) {
            b.into_tag(skin, self.red, now, h)
        }
    }

    /// The team's combined score from the board's last frames (`UpdateVisibleScore`); a teammate's frame that showed a 50 / 100 / miss on
    /// a circle bends the Autoplay stream the same way (`AlterReplay`), a slider's result its next slider (`AlterReplaySlider`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(
        &mut self,
        b: &Scoreboard,
        slot: u8,
        f: &osm_db::ScoreFrame,
        session: &Session,
        t: i32,
        idle: bool,
    ) {
        let mut sum = osm_db::ScoreFrame::default();
        for (s, _, _, _, fr) in b.vs_standings() {
            let Some(fr) = fr.filter(|_| self.tag.team.contains(&s)) else {
                continue;
            };
            (sum.n300, sum.n100, sum.n50, sum.miss) = (
                sum.n300 + fr.n300,
                sum.n100 + fr.n100,
                sum.n50 + fr.n50,
                sum.miss + fr.miss,
            );
            sum.score += fr.score;
        }
        let total = sum.n300 as i32 + sum.n100 as i32 + sum.n50 as i32 + sum.miss as i32;
        let acc = if total == 0 {
            100.0
        } else {
            osm_beatmap::score::accuracy(
                sum.n300 as i32,
                sum.n100 as i32,
                sum.n50 as i32,
                sum.miss as i32,
            ) as f64
                * 100.0
        };
        self.look
            .live
            .lock()
            .unwrap()
            .score
            .push((t, sum.score as f64, acc));
        let before = self.counts.replace((sum.n50, sum.n100, sum.n300, sum.miss));
        if slot as i32 == self.tag.me || !self.tag.team.contains(&slot) {
            return;
        }
        let Some((n50, n100, n300, miss)) = before else {
            return;
        };
        let k = self.k.saturating_sub(1);
        if f.tag & 1 != 0 {
            let result = if sum.n50 > n50 {
                50
            } else if sum.n100 > n100 {
                100
            } else if sum.miss > miss {
                0
            } else {
                return;
            };
            let w = session.hit_windows();
            self.tag
                .alter(&mut self.frames, k, result, (w[0], w[1]), t, idle, |i| {
                    session.judged(i)
                });
        } else if f.tag & 2 != 0 {
            let result = if sum.n50 > n50 {
                50
            } else if sum.n100 > n100 {
                100
            } else if sum.n300 > n300 {
                300
            } else if sum.miss > miss {
                0
            } else {
                return;
            };
            self.tag.alter_slider(
                &mut self.frames,
                k,
                result,
                t,
                idle,
                |i| session.judged(i),
                |at| {
                    session
                        .slider_at(at)
                        .map(|(p, hit, end)| (p.to_vec(), hit, end))
                },
            );
        }
    }

    /// The own bar emptied (`OnFailableHp`, no continuous play): the server hears of the fail and the completion, once.
    pub(crate) fn failed(
        &mut self,
        v: &mut osm_render::multi::Versus,
        now: f64,
        fx: &mut Vec<Effect>,
    ) {
        if std::mem::replace(&mut self.fail_sent, true) {
            return;
        }
        fx.push(Effect::Send(out::FAILED, vec![]));
        v.complete(now, fx);
    }
}
