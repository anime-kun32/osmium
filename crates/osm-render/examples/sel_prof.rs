// dev aid: time what opening song select costs (its load, and frames over 4 ms). usage: sel_prof <install> (WAIT=1: 2 s between building
// it and its first frame, as when its fonts were preloaded)
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    select::{scan, SongSelect},
    skinned::Sprites,
};
use std::time::Instant;
fn main() {
    let inst = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    let sprites = Sprites::load(&skin).unwrap();
    let sets = scan(&inst, "Title");
    let t = Instant::now();
    let loaded = SongSelect::load(&skin, &b).unwrap();
    println!("load {:?}", t.elapsed());
    let t = Instant::now();
    let mut s = SongSelect::with(sets, loaded, 0).unwrap();
    println!("with {:?}", t.elapsed());
    if std::env::var_os("WAIT").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(2))
    }
    let t = Instant::now();
    s.enter(0.0, None, false);
    println!("enter {:?}", t.elapsed());
    let mut now = 0.0;
    for i in 0..40 {
        let t = Instant::now();
        s.update(now, (640.0, 360.0), 0, 0.0, &[], (1280, 720), false);
        let u = t.elapsed();
        let t = Instant::now();
        s.draw(now, (1280, 720), &sprites);
        let d = t.elapsed();
        if u.as_micros() + d.as_micros() > 4000 {
            println!("frame {i}: update {u:?} draw {d:?}")
        }
        now += 16.0;
    }
}
