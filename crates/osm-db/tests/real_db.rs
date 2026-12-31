use std::{fs, path::Path};

fn install(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../osu!(stable)")
            .join(name),
    )
    .unwrap()
}

/// parse_osu_db errors on any trailing byte, so success means the layout is right to the last byte.
#[test]
fn osu_db_parses_exactly() {
    let db = osm_db::parse_osu_db(&install("osu!.db")).unwrap();
    eprintln!(
        "v{} {} maps, first: {} - {} [{}] AR{} stars {:?}",
        db.version,
        db.beatmaps.len(),
        db.beatmaps[0].artist,
        db.beatmaps[0].title,
        db.beatmaps[0].version,
        db.beatmaps[0].ar,
        db.beatmaps[0].star_ratings[0].first()
    );
    assert_eq!(db.beatmaps.len(), 79);
    assert!(db
        .beatmaps
        .iter()
        .all(|b| b.md5.len() == 32 && b.osu_file.ends_with(".osu")));
}

#[test]
fn empty_dbs() {
    assert!(osm_db::parse_collections(&install("collection.db"))
        .unwrap()
        .1
        .is_empty());
    assert!(osm_db::parse_scores(&install("scores.db"))
        .unwrap()
        .1
        .is_empty());
}

fn keep(e: &osm_db::BeatmapEntry) -> osm_db::EntryPatch {
    osm_db::EntryPatch {
        unplayed: e.unplayed,
        last_played: e.last_played,
        visual: [
            e.ignore_sound,
            e.ignore_skin,
            e.disable_storyboard,
            e.disable_video,
            e.visual_override,
        ],
        mania_scroll_speed: e.mania_scroll_speed,
        grades: e.grades,
        star_ratings: e.star_ratings.clone(),
        online: None,
    }
}

/// Patching with every entry kept as it was gives the file back; a change lands on the entry's own bytes.
#[test]
fn osu_db_patch_roundtrip() {
    use osm_db::Entry;
    let b = install("osu!.db");
    let db = osm_db::parse_osu_db(&b).unwrap();
    assert_eq!(db.version, osm_db::VERSION);
    let all: Vec<Entry> = db
        .beatmaps
        .iter()
        .map(|e| Entry::Kept(e, keep(e)))
        .collect();
    assert_eq!(osm_db::patch_osu_db(&b, &db, &all, db.folder_count), b);
    let first = db.beatmaps[0].md5.clone();
    let stars = [vec![(0, 4.5), (64, 6.25)], vec![], vec![], vec![(0, 2.0)]];
    let rest: Vec<Entry> = db
        .beatmaps
        .iter()
        .filter(|e| e.md5 != first)
        .map(|e| {
            Entry::Kept(
                e,
                osm_db::EntryPatch {
                    unplayed: false,
                    last_played: 7,
                    visual: [
                        e.ignore_sound,
                        e.ignore_skin,
                        e.disable_storyboard,
                        e.disable_video,
                        e.visual_override,
                    ],
                    mania_scroll_speed: 20,
                    grades: [3, 9, 9, 0],
                    star_ratings: stars.clone(),
                    online: None,
                },
            )
        })
        .collect();
    let out = osm_db::patch_osu_db(&b, &db, &rest, db.folder_count - 1);
    let db2 = osm_db::parse_osu_db(&out).unwrap();
    assert_eq!(
        (db2.beatmaps.len(), db2.folder_count),
        (78, db.folder_count - 1)
    );
    assert!(db2.beatmaps.iter().all(|e| !e.unplayed
        && e.last_played == 7
        && e.mania_scroll_speed == 20
        && e.grades == [3, 9, 9, 0]
        && e.star_ratings == stars));
    // a database from before the current osu! / taiko / catch calculators: those ratings load negated (to be calculated again)
    let mut old = out.clone();
    old[..4].copy_from_slice(&20260101i32.to_le_bytes());
    let e = &osm_db::parse_osu_db(&old).unwrap().beatmaps[0];
    assert_eq!(
        (e.star_ratings[0].clone(), e.star_ratings[3].clone()),
        (vec![(0, -4.5), (64, -6.25)], vec![(0, 2.0)])
    );
    // the rest of each entry is untouched
    assert!(db2
        .beatmaps
        .iter()
        .zip(&db.beatmaps[1..])
        .all(|(a, b)| a.md5 == b.md5
            && a.folder == b.folder
            && a.timing_points.len() == b.timing_points.len()));
}

/// A map the file doesn't have is written whole and reads back; with no file a new database is made.
#[test]
fn osu_db_new_entries() {
    use osm_db::Entry;
    let b = install("osu!.db");
    let db = osm_db::parse_osu_db(&b).unwrap();
    let mut e = db.beatmaps[5].clone();
    (e.md5, e.osu_file, e.star_ratings) = (
        "0123456789abcdef0123456789abcdef".into(),
        "new.osu".into(),
        [vec![(0, 3.5)], vec![], vec![], vec![]],
    );
    let mut list: Vec<Entry> = db
        .beatmaps
        .iter()
        .map(|e| Entry::Kept(e, keep(e)))
        .collect();
    list.insert(3, Entry::New(Box::new(e.clone())));
    let db2 = osm_db::parse_osu_db(&osm_db::patch_osu_db(&b, &db, &list, db.folder_count)).unwrap();
    assert_eq!(db2.beatmaps.len(), 80);
    let n = &db2.beatmaps[3];
    assert_eq!(
        (
            n.osu_file.as_str(),
            n.folder.as_str(),
            &n.star_ratings,
            n.timing_points.len(),
            n.grades
        ),
        (
            "new.osu",
            e.folder.as_str(),
            &e.star_ratings,
            e.timing_points.len(),
            e.grades
        )
    );
    assert_eq!(db2.beatmaps[4].md5, db.beatmaps[3].md5);
    let fresh = osm_db::OsuDb {
        account_unlocked: true,
        player: "me".into(),
        ..Default::default()
    };
    let db3 = osm_db::parse_osu_db(&osm_db::patch_osu_db(
        &[],
        &fresh,
        &[Entry::New(Box::new(e.clone()))],
        7,
    ))
    .unwrap();
    assert_eq!(
        (
            db3.version,
            db3.folder_count,
            db3.player.as_str(),
            db3.beatmaps.len(),
            db3.beatmaps[0].star_ratings[0][0]
        ),
        (osm_db::VERSION, 7, "me", 1, (0, 3.5))
    );
}
