//! usage: load_check <Songs dir>: lists every .osu stable's loader would refuse or half-read (header pass stopped early).
use std::path::Path;

fn walk(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out)
        } else if p.extension().is_some_and(|x| x == "osu") {
            out.push(p)
        }
    }
}

fn main() {
    let mut files = vec![];
    walk(
        Path::new(&std::env::args().nth(1).expect("Songs dir")),
        &mut files,
    );
    let (mut bad, mut colour, mut empty) = (0, 0, 0);
    for f in &files {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(f).unwrap()));
        if let Some(e) = &bm.load_error {
            bad += 1;
            println!("ERROR {f:?}: {e}")
        }
        if bm.colour_error {
            colour += 1;
            println!("COLOUR {f:?}")
        }
        if bm.load_error.is_none() && (bm.hit_objects.is_empty() || bm.timing_points.is_empty()) {
            empty += 1;
            println!(
                "EMPTY {f:?} objects {} timing {}",
                bm.hit_objects.len(),
                bm.timing_points.len()
            )
        }
    }
    println!(
        "{} maps: {bad} load errors, {colour} colour errors, {empty} without objects/timing",
        files.len()
    );
}
