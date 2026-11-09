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

/// Patching with every entry kept as it was gives the file back; a change lands on the entry's own bytes.
#[test]
fn osu_db_patch_roundtrip() {
    let b = install("osu!.db");
    let db = osm_db::parse_osu_db(&b).unwrap();
    assert_eq!(osm_db::patch_osu_db(&b, &db, |e| Some(osm_db::EntryPatch { unplayed: e.unplayed, mania_scroll_speed: e.mania_scroll_speed, grades: e.grades }), 0), b);
    let first = db.beatmaps[0].md5.clone();
    let out = osm_db::patch_osu_db(&b, &db, |e| (e.md5 != first).then_some(osm_db::EntryPatch { unplayed: false, mania_scroll_speed: 20, grades: [3, 9, 9, 0] }), 1);
    let db2 = osm_db::parse_osu_db(&out).unwrap();
    assert_eq!((db2.beatmaps.len(), db2.folder_count), (78, db.folder_count - 1));
    assert!(db2.beatmaps.iter().all(|e| !e.unplayed && e.mania_scroll_speed == 20 && e.grades == [3, 9, 9, 0]));
}
