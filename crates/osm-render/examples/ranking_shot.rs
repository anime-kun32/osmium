// dev aid: the ranking screen, headless. usage: ranking_shot <install (unused: assets are built in)> <map.osu> <ms after open> <out.ppm> [w h] [miss every n-th press]
// OSM_CATCH=1: as a catch play
// OSM_SCROLL=<notches>: wheel down that many notches at 500 ms
// OSM_ONLINE=1: signed in and submitted: a rating answer at 300 ms, a bancho.py-shaped submission answer at 1000 ms with a medal (its
// image at 1500 ms; OSM_MEDAL=<png>: that image, else a stand-in)
// (a perfect play with every n-th key press dropped, default 7, so the counts / graph / grade are not all trivial)
use osm_assets::{Resources, SkinLookup};
use osm_render::ranking::{self, Ranking, Score};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    let path = std::path::Path::new(&a[1]);
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(path).unwrap()));
    let (t, w, h): (f64, usize, usize) = (
        a[2].parse().unwrap(),
        a.get(4).map_or(1280, |v| v.parse().unwrap()),
        a.get(5).map_or(720, |v| v.parse().unwrap()),
    );
    let every: usize = a.get(6).map_or(7, |v| v.parse().unwrap());
    let mut presses = 0;
    let inputs: Vec<_> = osm_beatmap::judge::auto_inputs(&bm, 0, 0)
        .into_iter()
        .map(|mut i| {
            if i.keys != 0 {
                presses += 1;
                if presses % every == 0 {
                    i.keys = 0
                }
            }
            i
        })
        .collect();
    let j = osm_beatmap::judge::judge(&bm, 0, &inputs);
    let mut s = rk_score(&j, &bm);
    // OSM_CATCH=1: the counts as a catch play's (its layout)
    if std::env::var_os("OSM_CATCH").is_some() {
        (s.catch, s.katu) = (true, s.n50 + 3)
    }
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    s.title = format!("{} - {} [{}]", m("Artist"), m("Title"), m("Version"));
    s.creator = m("Creator");
    s.player = "Guest".into();
    s.date = ranking::date_string(1_700_000_000);
    s.pp = Some(123.0);
    let bg = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(path.parent().unwrap().join(f)).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(std::sync::Arc::new);
    eprintln!(
        "{} 300 {} 100 {} 50 {} miss, combo {} / perfect {}, grade {}",
        s.n300,
        s.n100,
        s.n50,
        s.miss,
        s.max_combo,
        s.perfect,
        s.grade()
    );
    let loc: std::collections::HashMap<String, String> = osm_assets::loc::english()
        .into_iter()
        .map(|(k, v)| (k, v.replace("\\n", "\n")))
        .collect();
    let vs_on = std::env::var_os("OSM_TEAM").is_some();
    let mut rk = Ranking::new(
        s,
        &skin,
        &b,
        0.0,
        vs_on,
        !vs_on,
        bg,
        0.5,
        ranking::DialogText {
            local_rank: 1,
            name: "",
            loc: &loc,
            online: std::env::var_os("OSM_ONLINE").map(|_| ranking::OnlineSetup {
                logged_in: true,
                retrieval: true,
                done: None,
                favourite: Some(false),
                title: "Artist - Title [Diff]".into(),
                creator: "Mapper".into(),
                title_full: "Artist - Title [Diff]".into(),
                mode: 0,
                own_mode: true,
                ranked: true,
            }),
        },
    );
    let body = "beatmapId:1|beatmapSetId:2|beatmapPlaycount:120|beatmapPasscount:45|approvedDate:2021-03-04 00:00:00|\n|chartId:beatmap|chartUrl:https://x/s/2|chartName:Beatmap Ranking|rankBefore:12|rankAfter:3|rankedScoreBefore:900|rankedScoreAfter:1000|totalScoreBefore:900|totalScoreAfter:1000|maxComboBefore:40|maxComboAfter:50|accuracyBefore:97.1|accuracyAfter:98.5|ppBefore:10.2|ppAfter:12.3|onlineScoreId:77|\n|chartId:overall|chartUrl:https://x/u/1|chartName:Overall Ranking|rankBefore:10|rankAfter:8|rankedScoreBefore:100|rankedScoreAfter:1100|totalScoreBefore:100|totalScoreAfter:1100|maxComboBefore:40|maxComboAfter:50|accuracyBefore:90|accuracyAfter:91|ppBefore:5|ppAfter:17|achievements-new:osu-skill-pass-1+Rising Star+Can't go forward without the first steps.";
    // OSM_TEAM=1: as team VS's results (two players a team, scores from the play's counts)
    if std::env::var_os("OSM_TEAM").is_some() {
        use osm_render::scoreboard::{Scoreboard, VsOpts, VsRow};
        let rows = [
            (0u8, 1u8, "BluePlayer"),
            (1, 2, "RedPlayer"),
            (2, 1, "AVeryLongPlayerName"),
            (3, 2, "Someone"),
        ]
        .map(|(slot, team, n)| VsRow {
            slot,
            name: n.into(),
            team,
            mods: 0,
        })
        .into_iter()
        .collect();
        let mut board = Scoreboard::versus(
            &skin,
            &b,
            rows,
            0,
            4,
            VsOpts {
                scoring: 0,
                mode: 0,
                team: true,
            },
            (0.0, 150.0),
            true,
            0.0,
            h as f32,
        )
        .unwrap();
        let mut scores = std::collections::HashMap::new();
        for slot in 0..4u8 {
            let mut sc = rk_score(&j, &bm);
            sc.score = 400_000 + slot as i32 * 50_000;
            sc.hp = (0..50)
                .map(|i| {
                    (
                        i as f32 * 1000.0,
                        0.5 + 0.5 * ((i as f32 + slot as f32) / 5.0).sin(),
                    )
                })
                .collect();
            board.vs_frame(
                slot,
                &osm_db::ScoreFrame {
                    score: sc.score,
                    pass: true,
                    hp: 200,
                    n300: sc.n300 as u16,
                    n100: sc.n100 as u16,
                    miss: sc.miss as u16,
                    combo: 5,
                    max_combo: sc.max_combo as u16,
                    ..Default::default()
                },
                0.0,
            );
            scores.insert(slot, (sc, true));
        }
        rk = rk.into_versus(
            ranking::VsResults {
                board,
                scores,
                match_mods: 0,
                played_at: "23/11/14 10:13:20".into(),
                team_mode: true,
                tag_team: false,
                tag: false,
            },
            &skin,
            &b,
            0.0,
            (w, h),
        );
    }
    let online = std::env::var_os("OSM_ONLINE").is_some();
    let notches: f32 = std::env::var("OSM_SCROLL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    // frames up to `t` so the background darkness eases like on screen
    let mut now = 0.0;
    while now < t {
        if online && (now - 300.0).abs() < 8.0 {
            rk.rating_reply(now, Some("alreadyvoted\n7.53"))
        }
        if online && (now - 1000.0).abs() < 8.0 {
            rk.submission_done(now, Some(body), w as f32 / (h as f32 / 480.0))
        }
        // the medal's image (any picture stands in)
        if online && (now - 1500.0).abs() < 8.0 {
            rk.medal_image(
                now,
                "osu-skill-pass-1",
                std::env::var_os("OSM_MEDAL")
                    .and_then(|p| osm_assets::decode_any(&std::fs::read(p).ok()?))
                    .or_else(|| b.iter().find_map(|r| r.image_any("ranking-S"))),
            )
        }
        rk.update(
            now,
            (w as f32 / 2.0, h as f32 / 2.0),
            0,
            if (now - 500.0).abs() < 8.0 {
                -notches
            } else {
                0.0
            },
            &[],
            (w, h),
            false,
        );
        rk.draw(now, (w, h));
        now += 1000.0 / 60.0
    }
    let cv = rk.draw(t, (w, h));
    std::fs::write(&a[3], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}

fn rk_score(j: &osm_beatmap::judge::Judged, bm: &osm_beatmap::Beatmap) -> Score {
    Score::from_judged(j, ranking::map_max_combo(bm), 0)
}
