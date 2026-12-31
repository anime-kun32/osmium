//! Makes (or refreshes) the `assets` folder from the osu! install (`OSU_PATH`, else the usual places) and prints its path; web/build.sh
//! copies it into the browser build.
fn main() {
    match osm_assets::local::prepare() {
        Ok(dir) => println!("{}", dir.display()),
        Err(e) => {
            eprintln!("osmium: {e}");
            std::process::exit(1)
        }
    }
}
