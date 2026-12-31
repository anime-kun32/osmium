//! Dev check: parse a map's storyboard (.osu + its .osb) and step every sprite through the song; prints counts and the busiest frame.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let osu = std::fs::read_to_string(&a[1]).unwrap();
    let dir = std::path::Path::new(&a[1]).parent().unwrap();
    let osb = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|e| e.path().extension().is_some_and(|x| x == "osb"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap());
    let t0 = std::time::Instant::now();
    let mut sb = osm_beatmap::storyboard::parse(&osu, osb.as_deref());
    println!("parsed in {:?}: {} sprites, {} samples, {} videos, bg {:?} (replaced {}), widescreen {}, end {}, earliest {}, triggers {}",
        t0.elapsed(), sb.sprites.len(), sb.samples.len(), sb.videos.len(), sb.background, sb.replaces_bg, sb.widescreen, sb.end, sb.earliest,
        sb.sprites.iter().map(|s| s.triggers.len()).sum::<usize>());
    let t0 = std::time::Instant::now();
    let (mut most, mut at, mut frames) = (0, 0, 0);
    for t in (sb.earliest.min(0)..sb.end + 100).step_by(16) {
        let n = sb
            .sprites
            .iter_mut()
            .map(|s| s.update(t) as usize)
            .sum::<usize>();
        if n > most {
            (most, at) = (n, t)
        }
        frames += 1;
    }
    println!(
        "{frames} frames in {:?} ({:?}/frame), at most {most} visible at {at} ms",
        t0.elapsed(),
        t0.elapsed() / frames
    );
}
