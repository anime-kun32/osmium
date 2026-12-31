//! usage: replay_check <replay.osr> <map.osu> [-v]
//! Runs a replay recorded by the real osu!(stable) through the port's judge and compares with the result stable stored in the .osr header.
//! `-v`: print every judged event (time, object, part, code, combo, score). `-hp`: stable's HP graph vs the port.
//! If the `.osg` next to the replay exists (stable's score-frame list, written with local replays),
//! every frame of it is compared with the port's state at the same time and the first differences are listed.
use osm_beatmap::judge::{judge_with, Input, Opts};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = osm_db::replay::parse_replay(&std::fs::read(&a[0]).expect("read replay"))
        .expect("parse replay");
    let s = &r.score;
    let bm = osm_beatmap::parse_mods(
        &osm_beatmap::decode(&std::fs::read(&a[1]).expect("read map")),
        s.mods & 0x10 != 0,
    );
    // REPLAY_SHIFT=<ms>: shift every frame (experiment: which judging clock does stable use?)
    let shift: i64 = std::env::var("REPLAY_SHIFT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut t = shift;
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
    let j = judge_with(
        &bm,
        s.mods,
        &inputs,
        Opts {
            version: s.version,
            window_height: std::env::var("WINDOW_HEIGHT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(480),
            ..Opts::default()
        },
    );
    if a.iter().any(|x| x == "-v") {
        for e in j.events.iter() {
            println!(
                "{:>7} obj {:>4} {:?} {:>8} combo {:>4} score {:>9} hp {:>6.1}",
                e.t, e.obj, e.part, e.code, e.combo, e.score, e.hp
            )
        }
    }
    // stable's HP graph vs the port's HP at the same times
    if a.iter().any(|x| x == "-hp") {
        for e in r.hp_graph.split(',').filter(|e| !e.is_empty()) {
            let Some((t, hp)) = e.split_once('|') else {
                continue;
            };
            let (t, hp): (i32, f64) = (t.parse().unwrap(), hp.parse().unwrap());
            println!(
                "hp {t:>7} stable {:>6.1} port {:>6.1}",
                hp * 200.0,
                j.hp_at(t)
            );
        }
    }
    if let Ok(b) = std::fs::read(std::path::Path::new(&a[0]).with_extension("osg")) {
        let (mut bad, mut bad_hp, mut n) = (0, 0, 0);
        for f in osg(&b) {
            n += 1;
            // stable appends a score frame only when the time moved on, so two updates in the same ms leave the first one's state
            let k = j.events.partition_point(|e| e.t < f.t);
            let k = match j.events.get(k) {
                Some(e) if e.t == f.t => {
                    k + j.events[k..]
                        .iter()
                        .take_while(|x| x.update == e.update)
                        .count()
                }
                _ => k,
            };
            let (p300, p100, p50, pmiss, pscore, pcombo, php) =
                k.checked_sub(1).map_or((0, 0, 0, 0, 0, 0, 200.0), |i| {
                    let e = &j.events[i];
                    (e.n300, e.n100, e.n50, e.miss, e.score, e.combo, e.hp)
                });
            let port = (p300, p100, p50, pmiss, pscore, pcombo);
            let st = (f.n300, f.n100, f.n50, f.miss, f.score, f.combo);
            let show = |what: &str| {
                println!("osg t {:>7} {what}: stable 300/100/50/x {}/{}/{}/{} score {} combo {} hp {} | port {}/{}/{}/{} score {} combo {} hp {:.1}", f.t, st.0, st.1, st.2, st.3, st.4, st.5, f.hp, port.0, port.1, port.2, port.3, port.4, port.5, php)
            };
            if let Some((a, b)) = std::env::var("OSG_RANGE").ok().and_then(|v| {
                let (a, b) = v.split_once('-')?;
                Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?))
            }) {
                if f.t >= a && f.t <= b {
                    show("RANGE")
                }
            }
            if port != st {
                bad += 1;
                if bad
                    <= std::env::var("OSG_SHOW")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5)
                {
                    show("JUDGE")
                }
            }
            // HP: stable stores the clamped real HP truncated to a byte
            else if (php as i32 - f.hp).abs()
                > std::env::var("HP_TOL")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1)
            {
                bad_hp += 1;
                if bad_hp
                    <= std::env::var("OSG_SHOW")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5)
                {
                    show("HP")
                }
            }
        }
        println!("osg: {n} stable score frames | judgement fields differ in {bad} | (judgement equal but) HP off by >1 in {bad_hp}");
    }
    if let Some((a, b)) = std::env::var("SPIN_RANGE").ok().and_then(|v| {
        let (a, b) = v.split_once('-')?;
        Some((a.parse::<i32>().ok()?, b.parse::<i32>().ok()?))
    }) {
        for x in j.spins.iter().filter(|x| x.t >= a && x.t <= b) {
            println!(
                "spin {} rot {:.4} count {} vel {:.5}",
                x.t, x.rot, x.count, x.vel
            )
        }
    }
    let l = j.events.last().expect("no events");
    let max_combo = j.events.iter().map(|e| e.combo).max().unwrap_or(0);
    let row = |n: &str, st: i64, port: i64| {
        println!(
            "{n:<10} stable {st:>10}   port {port:>10}   {}",
            if st == port { "ok" } else { "DIFF" }
        )
    };
    println!(
        "player {} | mods {} | version {} | frames {} | objects {} | fail {:?}",
        s.player,
        s.mods,
        s.version,
        r.frames.len(),
        bm.hit_objects.len(),
        j.fail
    );
    row("300", s.n300 as i64, l.n300 as i64);
    row("100", s.n100 as i64, l.n100 as i64);
    row("50", s.n50 as i64, l.n50 as i64);
    row("miss", s.miss as i64, l.miss as i64);
    row("max combo", s.max_combo as i64, max_combo as i64);
    row("score", s.score as i64, l.score as i64);
}

struct OsgFrame {
    t: i32,
    n300: i32,
    n100: i32,
    n50: i32,
    miss: i32,
    score: i32,
    combo: i32,
    hp: i32,
}

/// version i32, count i32, then per frame: time i32, id u8, n300 n100 n50 geki katu miss u16, score i32, max combo u16, combo u16, perfect u8, hp u8, tag u8, scoreV2 u8 (+2 f64)
fn osg(b: &[u8]) -> Vec<OsgFrame> {
    let i32_at = |o: usize| i32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u16_at = |o: usize| u16::from_le_bytes(b[o..o + 2].try_into().unwrap()) as i32;
    let (n, mut o, mut v) = (i32_at(4) as usize, 8, vec![]);
    for _ in 0..n {
        v.push(OsgFrame {
            t: i32_at(o),
            n300: u16_at(o + 5),
            n100: u16_at(o + 7),
            n50: u16_at(o + 9),
            miss: u16_at(o + 15),
            score: i32_at(o + 17),
            combo: u16_at(o + 23),
            hp: b[o + 26] as i32,
        });
        o += 29 + if b[o + 28] != 0 { 16 } else { 0 };
    }
    v
}
