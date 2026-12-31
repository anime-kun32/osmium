//! Prints catch star ratings like stable's calculator dump: file, mods, stars. `catch_stars <window height> <combo colours> <.osu...>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (h, c): (u32, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    for p in &a[3..] {
        let name = std::path::Path::new(p)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        for (m, s) in
            osm_beatmap::stars::catch_all(&osm_beatmap::decode(&std::fs::read(p).unwrap()), h, c)
        {
            println!("{name}\t{m}\t{s}")
        }
    }
}
