//! osmium's own on the ranking screen (a child module of `ranking.rs`): the play's pp, worked out locally, and when Quick Retry works there.
use super::*;

impl Score {
    /// This play's pp on the `.osu` file `bytes` (osmium's own: none with `extras` off).
    pub fn performance(&self, bytes: &[u8]) -> Option<f64> {
        // (none for Target Practice: its circles aren't the map's)
        if !crate::extras::enabled() || self.target.is_some() {
            return None;
        }
        let u = |v: i32| v.max(0) as u32;
        let h = osm_beatmap::pp::Hits {
            n300: u(self.n300),
            n100: u(self.n100),
            n50: u(self.n50),
            geki: u(self.geki),
            katu: u(self.katu),
            miss: u(self.miss),
            max_combo: u(self.max_combo),
            lazer_ticks: self.lazer.map(|l| l.1),
        };
        // ScoreV2's total isn't the classic score rosu-pp estimates slider breaks from
        let classic = (self.mods & crate::modselect::SCORE_V2 == 0).then_some(self.score);
        osm_beatmap::pp::performance(
            bytes,
            if self.mania {
                3
            } else if self.catch {
                2
            } else if self.taiko {
                1
            } else {
                0
            },
            self.mods,
            h,
            classic,
        )
    }
}

impl Ranking {
    /// Whether Quick Retry works here: the Retry button is there and could be clicked (no medal still to be shown, which takes the screen).
    pub fn can_retry(&self) -> bool {
        !self.replay_view && !self.loading && self.medals_seen()
    }

    /// The play's pp (osmium's own; stable shows none offline): the number in the skin's score font at the counts' size (0.625 · 1.12),
    /// "pp" after it in the screen's text face at the digits' height (score fonts have no letters). Right of the score bar on the score's
    /// line (y 94), 12 after the panel, when it fits before the grade (8 to spare); else (4:3) in the free space left of the HP graph,
    /// centred on x 80, its bottom 4 above the back button (no higher than y 280). Without score-font digits: plain 24 pt text.
    pub(super) fn draw_pp(
        &mut self,
        out: &mut Vec<(f32, Cmd)>,
        pp: f64,
        alpha: f32,
        vw: f32,
        h: f32,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let r = h / 480.0;
        let num = format!("{pp:.0}");
        let mult = 0.625 * 1.12;
        let Some((nw, nh)) = self.score_text_size(&num, mult, 0.0) else {
            let y = (self.back.top() - 14.0).clamp(280.0, 425.0);
            self.text_at(
                out,
                0.95,
                &format!("{num}pp"),
                24.0,
                (80.0, y),
                (0.5, 0.5),
                [255.0; 3],
                alpha,
                h,
            );
            return;
        };
        // "pp" at the digits' height (its line box ≈ 1.2 em: size in pt so the box matches)
        let pt = nh / (480.0 / 768.0 * 4.0 / 3.0 * 1.2);
        let pw = self.text_w("pp", pt, h);
        let tw = nw + 2.0 + pw;
        let size = |sp: &Option<Sp>| {
            sp.as_ref().map_or((0.0, 0.0), |g| {
                (
                    g.img.w as f32 / g.scale as f32 * 0.625,
                    g.img.h as f32 / g.scale as f32 * 0.625,
                )
            })
        };
        let (x0, grade_left) = (
            size(&self.panel).0 + 12.0,
            vw - 120.0 - size(&self.grade).0 / 2.0,
        );
        let (x, y) = if x0 + tw <= grade_left - 8.0 {
            (x0, 94.0)
        } else {
            (
                80.0 - tw / 2.0,
                (self.back.top() - 4.0 - nh / 2.0).clamp(280.0, 425.0),
            )
        };
        self.score_text(
            out,
            0.95,
            &num,
            (x, y),
            (0.0, 0.5),
            mult,
            0.0,
            false,
            alpha,
            r,
        );
        self.text_at(
            out,
            0.95,
            "pp",
            pt,
            (x + nw + 2.0, y + nh * 0.08),
            (0.0, 0.5),
            [255.0; 3],
            alpha,
            h,
        );
    }
}
