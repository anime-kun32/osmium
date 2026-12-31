//! usage: std_replays <dir of .osr> <dir of maps> [-v]
//! Runs every osu! (standard) replay in the folder (recorded by osu!(stable)) through the port's judge and compares the result with the one
//! stored in the .osr header: 300/100/50/miss, gekis / katus, max combo, score. Maps are found by MD5, either named `<md5>.osu` or anywhere
//! below the maps folder. Prints one line per mismatch (every replay with -v), panics included, and a summary with the judge's run time.
//! `TICK_AUDIT=1`: checks every slider score point against the replay frames (stable writes a frame on each score change, so a frame
//! one ms before a point but none on it means stable's point was earlier); prints the off ones (all with -v) and a tally.
use osm_beatmap::judge::{judge_with, Input, Opts};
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
    let (mut n, mut ok, mut panics, mut no_map) = (0, 0, 0, 0);
    let mut slowest = (0.0f64, String::new());
    let start = std::time::Instant::now();
    let mut audit: std::collections::BTreeMap<&str, i32> = Default::default();
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(r) = osm_db::replay::parse_replay(&std::fs::read(&p).unwrap()) else {
            println!("PARSE {name}");
            continue;
        };
        let s = &r.score;
        if s.mode != 0 {
            continue;
        }
        let Some(map) = maps.get(&s.beatmap_md5) else {
            no_map += 1;
            continue;
        };
        let bm = osm_beatmap::parse_mods(
            &osm_beatmap::decode(&std::fs::read(map).unwrap()),
            s.mods & 0x10 != 0,
        );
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
        if std::env::var("TICK_AUDIT").is_ok() {
            // a replay frame lands exactly on each slider score point stable hit or missed with a combo change: one at point - 1 instead means stable's point was earlier
            let at: std::collections::HashSet<i32> = inputs.iter().map(|i| i.t).collect();
            for i in 0..bm.hit_objects.len() {
                let Some(sl) = osm_beatmap::slider::SliderInfo::new(&bm, i) else {
                    continue;
                };
                for (k, &p) in sl.score_points.iter().enumerate() {
                    let v = if at.contains(&p) {
                        "on"
                    } else if at.contains(&(p - 1)) {
                        "early"
                    } else if at.contains(&(p + 1)) {
                        "late"
                    } else {
                        continue;
                    };
                    let plen: f64 = sl
                        .path
                        .windows(2)
                        .map(|w| {
                            (((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()) as f64
                        })
                        .sum();
                    let raw = sl.start as f64
                        + ((plen * sl.slides as f64) as f32) as f64 / sl.velocity * 1000.0;
                    if v != "on" || verbose {
                        println!(
                            "TICK {v} {name} obj {i} t {} point {k}/{} at {p} frac {:.7}",
                            bm.hit_objects[i].time,
                            sl.score_points.len(),
                            raw - raw.floor()
                        )
                    }
                    *audit.entry(v).or_insert(0) += 1;
                }
            }
        }
        let t0 = std::time::Instant::now();
        let j = std::panic::catch_unwind(|| {
            judge_with(
                &bm,
                s.mods,
                &inputs,
                Opts {
                    version: s.version,
                    ..Opts::default()
                },
            )
        });
        let secs = t0.elapsed().as_secs_f64();
        if secs > slowest.0 {
            slowest = (secs, name.clone())
        }
        n += 1;
        let Ok(j) = j else {
            panics += 1;
            println!("PANIC {name} | {}", map.display());
            continue;
        };
        let e = j.events.last();
        let mc = j.events.iter().map(|e| e.combo).max().unwrap_or(0);
        let port = e.map_or((0, 0, 0, 0, 0, 0, 0), |e| {
            (e.n300, e.n100, e.n50, e.miss, e.geki, e.katu, e.score)
        });
        let st = (
            s.n300 as i32,
            s.n100 as i32,
            s.n50 as i32,
            s.miss as i32,
            s.geki as i32,
            s.katu as i32,
            s.score,
        );
        let same = port == st && mc == s.max_combo as i32;
        if same {
            ok += 1
        }
        if !same || verbose {
            println!("{} {name} mods {} v{} | stable {}/{}/{}/{} g/k {}/{} combo {} score {} | port {}/{}/{}/{} g/k {}/{} combo {} score {} fail {:?} | {}",
                if same { "ok  " } else { "DIFF" }, s.mods, s.version, st.0, st.1, st.2, st.3, st.4, st.5, s.max_combo, st.6,
                port.0, port.1, port.2, port.3, port.4, port.5, mc, port.6, j.fail, map.file_name().unwrap().to_string_lossy());
        }
    }
    if !audit.is_empty() {
        println!("slider score points with a frame: {audit:?}")
    }
    println!("{ok}/{n} std replays match stable | {panics} panics | {no_map} without their map | {:.1}s total, slowest {:.2}s ({})", start.elapsed().as_secs_f64(), slowest.0, slowest.1);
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
