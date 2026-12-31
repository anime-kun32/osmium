//! Song select's background star ratings, as stable runs them: a single worker thread that always takes the highest-priority
//! map waiting (oldest first within a priority) and rates it for every mod combination.
//! shortcuts: the worker runs at normal thread priority (stable: below
//! normal) and has no one-minute timeout per map.
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{mpsc, Arc, Condvar, Mutex},
};

/// The combo colours the calculator's load sees: it parses only the objects, so the colours are the skin's (at least Combo1-4), or the
/// last fully loaded map's when it had a `[Colours]` section (stable's shared beatmap colours). Any count > 0 draws the same banana
/// randomness; only a last map with a `[Colours]` section listing no combo colours would give 0 (one draw less per banana), which this ignores.
pub(crate) const CATCH_COLOURS: usize = 4;

/// (priority, map, window height, play mode)
type Queue = (Mutex<(Vec<(u8, PathBuf, u32, i32)>, bool)>, Condvar);

pub struct StarCalc {
    queue: Arc<Queue>,
    done: mpsc::Receiver<(PathBuf, i32, Vec<(i32, f64)>)>,
    /// (map, mode) sent and not back yet
    pub waiting: HashSet<(PathBuf, i32)>,
}

/// Priorities: the library walk; the selected set (stable: 2 for the set that opens when it holds the selection, 1 for others).
pub const LOW: u8 = 0;
pub const HIGH: u8 = 2;

impl StarCalc {
    pub fn new() -> Self {
        let queue: Arc<Queue> = Arc::new((Mutex::new((vec![], false)), Condvar::new()));
        let (tx, done) = mpsc::channel();
        let q = queue.clone();
        std::thread::Builder::new()
            .name("star ratings".into())
            .spawn(move || loop {
                let (path, h, mode) = {
                    let mut g = q.0.lock().unwrap();
                    while g.0.is_empty() && !g.1 {
                        g = q.1.wait(g).unwrap()
                    }
                    if g.1 {
                        return;
                    }
                    let top = g.0.iter().map(|j| j.0).max().unwrap();
                    let at = g.0.iter().position(|j| j.0 == top).unwrap();
                    let (_, p, h, mode) = g.0.remove(at);
                    (p, h, mode)
                };
                let ratings = std::fs::read(&path)
                    .map(|b| {
                        let t = osm_beatmap::decode(&b);
                        match mode {
                            3 => osm_beatmap::stars::mania_all(&t),
                            2 => osm_beatmap::stars::catch_all(&t, h, CATCH_COLOURS),
                            1 => osm_beatmap::stars::taiko_all(&t),
                            _ => osm_beatmap::stars::osu_all(&t, h),
                        }
                    })
                    .unwrap_or_default();
                if tx
                    .send((
                        path,
                        mode,
                        ratings.into_iter().map(|(m, s)| (m, s as f64)).collect(),
                    ))
                    .is_err()
                {
                    return;
                }
            })
            .expect("star rating thread");
        Self {
            queue,
            done,
            waiting: HashSet::new(),
        }
    }

    /// Queues `map` for play mode `mode` (0 osu!, 1 taiko, 2 catch, 3 mania) unless it is already waiting; true if it was queued.
    pub fn schedule(&mut self, map: PathBuf, priority: u8, window_height: u32, mode: i32) -> bool {
        if !self.waiting.insert((map.clone(), mode)) {
            return false;
        }
        self.queue
            .0
            .lock()
            .unwrap()
            .0
            .push((priority, map, window_height, mode));
        self.queue.1.notify_one();
        true
    }

    /// Ratings finished since the last call: (map, mode, [(mods, stars)]).
    pub fn finished(&mut self) -> Vec<(PathBuf, i32, Vec<(i32, f64)>)> {
        let v: Vec<_> = self.done.try_iter().collect();
        for (p, m, _) in &v {
            self.waiting.remove(&(p.clone(), *m));
        }
        v
    }
}

impl Default for StarCalc {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for StarCalc {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().1 = true;
        self.queue.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_a_map_in_the_background() {
        let dir = std::env::temp_dir().join(format!("osm-starcalc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.osu");
        let objs: String = (0..20)
            .map(|i| format!("{},192,{},1,0\n", 64 + (i % 2) * 384, 1000 + i * 200))
            .collect();
        std::fs::write(&p, format!("osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n{objs}")).unwrap();
        let mut c = StarCalc::new();
        assert!(c.schedule(p.clone(), LOW, 480, 0) && !c.schedule(p.clone(), HIGH, 480, 0));
        let t = std::time::Instant::now();
        let got = loop {
            if let Some(r) = c.finished().pop() {
                break r;
            }
            assert!(t.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(got.0, p);
        assert_eq!(got.2.len(), 36);
        assert!(got.2.iter().find(|r| r.0 == 0).unwrap().1 > 0.0 && c.waiting.is_empty());
        // mania: a convert's 9 mod subsets × 13 key choices
        assert!(c.schedule(p.clone(), LOW, 480, 3));
        let got = loop {
            if let Some(r) = c.finished().pop() {
                break r;
            }
            assert!(t.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!((got.1, got.2.len()), (3, 9 * 13));
        std::fs::remove_dir_all(dir).ok();
    }
}
