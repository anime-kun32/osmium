//! usage: taiko_replays <dir of .osr> <songs dir> [-v]
//! Runs every osu!taiko replay in the folder (recorded by osu!(stable)) through the port's taiko judge and compares the result with the one
//! stored in the .osr header: counts, gekis / katus, max combo, score. Prints one line per replay and a summary.
use osm_beatmap::judge::{Input, Opts, Session};
use std::collections::HashMap;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let verbose = a.iter().any(|x| x == "-v");
    let mut maps: HashMap<String, std::path::PathBuf> = HashMap::new();
    for d in std::fs::read_dir(&a[1]).unwrap().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|x| x == "osu") {
                if let Ok(b) = std::fs::read(f.path()) {
                    maps.insert(md5(&b), f.path());
                }
            }
        }
    }
    let (mut n, mut ok) = (0, 0);
    let mut files: Vec<_> = std::fs::read_dir(&a[0])
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "osr"))
        .collect();
    files.sort();
    for p in files {
        let Ok(r) = osm_db::replay::parse_replay(&std::fs::read(&p).unwrap()) else {
            continue;
        };
        let s = &r.score;
        if s.mode != 1 {
            continue;
        }
        let Some(map) = maps.get(&s.beatmap_md5) else {
            continue;
        };
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(map).unwrap()));
        let mut t = 0i64;
        let inputs: Vec<Input> = r
            .frames
            .iter()
            .map(|f| {
                t += f.dt;
                Input {
                    t: t as i32,
                    x: f.x,
                    y: f.y,
                    keys: f.keys & 15,
                }
            })
            .collect();
        let mut sess = Session::new(
            &bm,
            s.mods,
            Opts {
                taiko: true,
                version: s.version,
                ..Opts::default()
            },
        );
        for i in inputs {
            sess.push(i)
        }
        sess.replay = true;
        let end = sess.t_end;
        sess.advance_to(end);
        let j = sess.snapshot(&bm, false);
        if std::env::var("EVENTS").is_ok_and(|v| p.to_string_lossy().contains(&v)) {
            for e in j
                .events
                .iter()
                .filter(|e| e.code < 0 || e.code & 0x7FF == 512)
            {
                println!(
                    "  {} obj {} {:?} code {} combo {}",
                    e.t, e.obj, e.part, e.code, e.combo
                )
            }
        }
        let e = j.events.last().copied();
        let mc = j.events.iter().map(|e| e.combo).max().unwrap_or(0);
        let fin = j
            .taiko
            .as_ref()
            .and_then(|t| t.final_score)
            .or(e.map(|e| e.score))
            .unwrap_or(0);
        let port = e.map_or((0, 0, 0, 0, 0), |e| {
            (e.n300, e.n100, e.miss, e.geki, e.katu)
        });
        let st = (
            s.n300 as i32,
            s.n100 as i32,
            s.miss as i32,
            s.geki as i32,
            s.katu as i32,
        );
        let same = port == st && mc == s.max_combo as i32 && fin == s.score;
        n += 1;
        if same {
            ok += 1
        }
        if !same || verbose {
            println!("{} {} mods {} v{} | stable 300/100/x {}/{}/{} geki/katu {}/{} combo {} score {} | port {}/{}/{} {}/{} combo {} score {} fail {:?}{}",
                if same { "ok  " } else { "DIFF" }, p.file_name().unwrap().to_string_lossy(), s.mods, s.version, st.0, st.1, st.2, st.3, st.4, s.max_combo, s.score,
                port.0, port.1, port.2, port.3, port.4, mc, fin, j.fail, map.file_name().map_or(String::new(), |f| format!(" | {}", f.to_string_lossy())));
        }
    }
    println!("{ok}/{n} taiko replays match stable");
}

fn md5(b: &[u8]) -> String {
    osm_render::bancho::md5_hex(b)
}
