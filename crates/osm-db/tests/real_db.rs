use std::{fs, path::Path};

fn install(name: &str) -> Vec<u8> {
    fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)").join(name)).unwrap()
}

/// parse_osu_db errors on any trailing byte, so success means the layout is right to the last byte.
#[test]
fn osu_db_parses_exactly() {
    let db = osm_db::parse_osu_db(&install("osu!.db")).unwrap();
    eprintln!("v{} {} maps, first: {} - {} [{}] AR{} stars {:?}", db.version, db.beatmaps.len(), db.beatmaps[0].artist, db.beatmaps[0].title, db.beatmaps[0].version, db.beatmaps[0].ar, db.beatmaps[0].star_ratings[0].first());
    assert_eq!(db.beatmaps.len(), 79);
    assert!(db.beatmaps.iter().all(|b| b.md5.len() == 32 && b.osu_file.ends_with(".osu")));
}

#[test]
fn empty_dbs() {
    assert!(osm_db::parse_collections(&install("collection.db")).unwrap().1.is_empty());
    assert!(osm_db::parse_scores(&install("scores.db")).unwrap().1.is_empty());
}
