//! The first-run beatmaps stable would queue this week, as "<set id>\t<file name>" lines (web/build.sh downloads them into the page).
#[path = "../src/bin/osmium/featured.rs"]
mod featured;

fn main() {
    for (id, name, _) in featured::start(std::path::Path::new("/nonexistent"), false) {
        println!("{id}\t{name}")
    }
}
