//! The star rating at a custom Double Time / Nightcore / Half Time speed (osmium's own speeds; stable's table only has 1.5x and 0.75x): the
//! map whose info is shown is rated again on a thread each time its speed, mods or play mode change.
//! shortcut: only the shown map; sorting, grouping and the star filter keep the ratings at stable's speeds, as they would need the whole
//! library rated again for every speed. Rate the library in the background if that is ever wanted.
use crate::select::Diff;
use std::{
    path::PathBuf,
    sync::{Condvar, Mutex},
};

/// What a rating is for: the map (its file and MD5), play mode, mods and speed.
#[derive(Clone, PartialEq)]
struct Key {
    path: PathBuf,
    md5: String,
    mode: i32,
    mods: i32,
    rate: f64,
}

impl Key {
    /// The same map, mode and mods, at any speed.
    fn same_map(&self, o: &Key) -> bool {
        Key {
            rate: o.rate,
            ..self.clone()
        } == *o
    }
}

struct State {
    asked: Option<Key>,
    /// not taken by the thread yet
    waiting: bool,
    started: bool,
    done: Option<(Key, f64)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    asked: None,
    waiting: false,
    started: false,
    done: None,
});
static WAKE: Condvar = Condvar::new();

/// `d`'s star rating with `mods` at the player's speed. None: the usual rating applies (stable's speed, or a beatmap source's map, which
/// is never calculated) or it isn't known yet. While a new speed is being rated, the previous speed's rating stays.
pub fn get(d: &Diff, mods: i32) -> Option<f64> {
    if !super::enabled()
        || super::source_ratings::active()
        || !osm_beatmap::score::custom_rate(mods)
        || !(0..=3).contains(&d.app_mode)
    {
        return None;
    }
    let key = Key {
        path: d.path.clone(),
        md5: d.md5.clone(),
        mode: d.app_mode,
        mods: d.rating_mods(mods),
        rate: osm_beatmap::score::rate(mods),
    };
    ask(key)
}

/// The rating known for `key`'s map; a key not asked for yet goes to the thread.
fn ask(key: Key) -> Option<f64> {
    let mut s = STATE.lock().unwrap();
    let stars = s
        .done
        .as_ref()
        .filter(|(k, _)| k.same_map(&key))
        .map(|r| r.1);
    if s.asked.as_ref() != Some(&key) {
        (s.asked, s.waiting) = (Some(key), true);
        if !s.started {
            s.started = std::thread::Builder::new()
                .name("speed stars".into())
                .spawn(work)
                .is_ok()
        }
        WAKE.notify_one();
    }
    stars
}

/// Rates what was asked for last (the speeds a drag passed meanwhile are skipped).
fn work() {
    loop {
        let key = {
            let mut s = STATE.lock().unwrap();
            while !s.waiting {
                s = WAKE.wait(s).unwrap()
            }
            s.waiting = false;
            s.asked.clone().unwrap()
        };
        let Ok(b) = std::fs::read(&key.path) else {
            continue;
        };
        // (the window's height only moves a rating's last bits)
        let stars = osm_beatmap::stars::at_rate(
            &osm_beatmap::decode(&b),
            key.mode,
            key.mods,
            key.rate,
            768,
            crate::starcalc::CATCH_COLOURS,
        );
        STATE.lock().unwrap().done = Some((key, stars));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_speed_rates_the_shown_map_and_keeps_the_old_number_meanwhile() {
        if !crate::extras::enabled() {
            return;
        }
        let p = std::env::temp_dir().join(format!("osm-speedstars-{}.osu", std::process::id()));
        let objs: String = (0..100)
            .map(|i| format!("{},192,{},1,0\n", 64 + (i % 2) * 384, 1000 + i * 200))
            .collect();
        std::fs::write(&p, format!("osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n{objs}")).unwrap();
        let d = Diff {
            path: p.clone(),
            md5: "speed".into(),
            ..Default::default()
        };
        let key = |rate: f64| Key {
            path: d.path.clone(),
            md5: d.md5.clone(),
            mode: 0,
            mods: 64,
            rate,
        };
        let rated = |rate: f64| {
            let t = std::time::Instant::now();
            loop {
                let got = ask(key(rate));
                if STATE
                    .lock()
                    .unwrap()
                    .done
                    .as_ref()
                    .is_some_and(|r| r.0.rate == rate)
                {
                    return ask(key(rate)).unwrap();
                }
                assert!(t.elapsed().as_secs() < 10, "{got:?}");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let slow = rated(1.2);
        assert!(
            ask(key(1.4)).is_some(),
            "the last speed's rating stays while the new one is worked out"
        );
        assert!(rated(1.4) > slow && slow > 0.0);
        std::fs::remove_file(p).ok();
    }
}
