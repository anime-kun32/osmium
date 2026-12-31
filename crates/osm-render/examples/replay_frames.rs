//! usage: replay_frames <replay.osr> <from> <to>: prints the frames (absolute time, x, y, keys) in [from, to]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = osm_db::replay::parse_replay(&std::fs::read(&a[0]).expect("read replay"))
        .expect("parse replay");
    let (from, to): (i64, i64) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let mut t = 0i64;
    for f in &r.frames {
        t += f.dt;
        if t >= from && t <= to {
            println!("{t} {} {} {}", f.x, f.y, f.keys)
        }
    }
}
