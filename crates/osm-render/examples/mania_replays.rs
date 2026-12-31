//! usage: mania_replays <dir of .osr> <dir of maps> [-v]
//! Runs every osu!mania replay in the folder (recorded by osu!(stable)) through the port's mania judge and compares the result with the one
//! stored in the .osr header: 320/300/200/100/50/miss, max combo, score. Maps are found by MD5 anywhere below the maps folder.
//! Stable writes a replay frame on every update that changed the keys, combo, score or misses (plus every 60 Hz frame), so judging once
//! per frame, at its time and in list order (the clock can step back), replays every update of the live play that changed something;
//! between frames the live play's unrecorded updates are emulated with `Judge::idle` every ms (`NO_IDLE=1`: off).
//! `EVENTS=<name part>` lists that replay's judgements (`TICKS=1`: hold ticks too); `NOTES=<replay id>:<i>,<i>…` shows those notes
//! with their column's key changes around them.
use osm_beatmap::judge::Input;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let verbose = a.iter().any(|x| x == "-v");
    let mut maps: HashMap<String, PathBuf> = HashMap::new();
    walk(Path::new(&a[1]), &mut maps);
    let mut files: Vec<_> = std::fs::read_dir(&a[0])
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "osr"))
        .collect();
    files.sort();
    let (mut n, mut ok, mut panics, mut no_map, mut score_only) = (0, 0, 0, 0, 0);
    let start = std::time::Instant::now();
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(r) = osm_db::replay::parse_replay(&std::fs::read(&p).unwrap()) else {
            println!("PARSE {name}");
            continue;
        };
        let s = &r.score;
        if s.mode != 3 {
            continue;
        }
        let Some(map) = maps.get(&s.beatmap_md5) else {
            no_map += 1;
            continue;
        };
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(map).unwrap()));
        let keys = osm_beatmap::mania::keys(&bm, s.mods);
        let mask = (1i32 << keys) - 1;
        let mut t = 0i64;
        // a mania frame's x holds the pressed columns, y the scroll speed
        let inputs: Vec<Input> = r
            .frames
            .iter()
            .map(|f| {
                t += f.dt;
                Input {
                    t: t as i32,
                    x: 0.0,
                    y: f.y,
                    keys: f.x as i32 & mask,
                }
            })
            .collect();
        let relative_speed = inputs
            .iter()
            .skip(2)
            .map(|i| i.y as f64)
            .find(|&y| y > 0.0)
            .unwrap_or(10.0);
        let run = std::panic::catch_unwind(|| {
            let stage =
                osm_beatmap::mania::Stage::new(keys, false, osm_beatmap::mania::SpecialStyle::None);
            let notes = osm_beatmap::mania::notes(
                &bm,
                &stage,
                &stage.physical_map(s.mods, r.seed.unwrap_or(0)),
            )
            .unwrap_or_default();
            let mut j = osm_beatmap::mania::judge::Judge::new(
                &bm,
                s.mods,
                notes,
                stage.columns,
                relative_speed,
                402,
            );
            let last_end = j.notes().iter().map(|n| n.end).max().unwrap_or(0);
            let idle = std::env::var("NO_IDLE").is_err();
            // (the two leading placeholder frames skipped)
            let mut last = i32::MIN;
            for i in inputs.iter().skip(2) {
                // the live updates between two frames that changed nothing a frame would show (assumed every ms)
                if idle && last != i32::MIN {
                    for t in last + 1..i.t {
                        j.idle(t)
                    }
                }
                j.step(i.t, i.keys);
                if i.t > last_end + 200 {
                    j.complete()
                }
                last = last.max(i.t);
            }
            let held = inputs.last().map_or(0, |i| i.keys);
            for t in last + 1..=last_end + 500 {
                j.step(t, held);
                if t > last_end + 200 {
                    j.complete()
                }
            }
            (j.events.clone(), j.play.final_score, j.notes().to_vec())
        });
        n += 1;
        let Ok((events, final_score, notes)) = run else {
            panics += 1;
            println!("PANIC {name} | {}", map.display());
            continue;
        };
        if std::env::var("EVENTS").is_ok_and(|v| name.contains(&v)) {
            for e in events
                .iter()
                .filter(|e| e.code != 7 || std::env::var("TICKS").is_ok())
            {
                println!(
                    "  {} obj {} {:?} code {:#x} combo {}",
                    e.t, e.obj, e.part, e.code, e.combo
                )
            }
        }
        if let Some(list) = std::env::var("NOTES").ok().and_then(|v| {
            v.strip_prefix(&format!("{}:", name.trim_end_matches(".osr")))
                .map(str::to_string)
        }) {
            for i in list.split(',').filter_map(|x| x.parse::<usize>().ok()) {
                let nt = &notes[i];
                let res: Vec<String> = events
                    .iter()
                    .filter(|e| e.obj == i && e.code != 7)
                    .map(|e| format!("{}:{:#x}", e.t, e.code))
                    .collect();
                println!(
                    "  note {i} {}..{} col {} kind {:?} -> {}",
                    nt.start,
                    nt.end,
                    nt.column,
                    nt.kind,
                    res.join(" ")
                );
                let (mut last, mut ch) = (None, vec![]);
                for f in &inputs {
                    let d = f.keys >> nt.column & 1;
                    if f.t >= nt.start - 400 && f.t <= nt.end + 400 && last != Some(d) {
                        ch.push(format!("{}{}", if d == 1 { "v" } else { "^" }, f.t))
                    }
                    last = Some(d);
                }
                let near: Vec<String> = notes
                    .iter()
                    .enumerate()
                    .filter(|(k, x)| {
                        x.column == nt.column
                            && *k != i
                            && x.end >= nt.start - 400
                            && x.start <= nt.end + 400
                    })
                    .map(|(k, x)| format!("{k}:{}..{}", x.start, x.end))
                    .collect();
                println!(
                    "     keys {} | same column {}",
                    ch.join(" "),
                    near.join(" ")
                );
            }
        }
        let e = events.last();
        let mc = events.iter().map(|e| e.combo).max().unwrap_or(0);
        let fin = final_score.or(e.map(|e| e.score)).unwrap_or(0);
        let port = e.map_or((0, 0, 0, 0, 0, 0), |e| {
            (e.geki, e.n300, e.katu, e.n100, e.n50, e.miss)
        });
        let st = (
            s.geki as i32,
            s.n300 as i32,
            s.katu as i32,
            s.n100 as i32,
            s.n50 as i32,
            s.miss as i32,
        );
        let counts_ok = port == st && mc == s.max_combo as i32;
        let same = counts_ok && fin == s.score;
        if same {
            ok += 1
        } else if counts_ok {
            score_only += 1
        }
        if !same || verbose {
            println!("{} {name} mods {} {}K | stable {:?} combo {} score {} | port {:?} combo {} score {} | {}",
                if same { "ok  " } else { "DIFF" }, s.mods, keys, st, s.max_combo, s.score, port, mc, fin, map.file_name().unwrap().to_string_lossy());
        }
    }
    println!("{ok}/{n} mania replays match stable ({score_only} score only) | {panics} panics | {no_map} without their map | {:.1}s", start.elapsed().as_secs_f64());
}

fn walk(d: &Path, maps: &mut HashMap<String, PathBuf>) {
    for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = f.path();
        if p.is_dir() {
            walk(&p, maps)
        } else if p.extension().is_some_and(|x| x == "osu") {
            if let Ok(b) = std::fs::read(&p) {
                maps.insert(osm_render::bancho::md5_hex(&b), p);
            }
        }
    }
}
