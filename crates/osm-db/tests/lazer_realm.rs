//! `fixtures/lazer-like.realm`: made by `fixtures/lazer-like-gen` with the Realm .NET SDK (lazer's class / field names, synthetic data):
//! 300 sets of 2 difficulties, set s: online id 1000 + s (set 7: none), title "Title s" (set 9: null, 10: 100 't', 11: 5000 'T'),
//! creator "mapper s", preview s·10, difficulties "Diff 0/1" on rulesets (s + d) % 4, files audio.mp3 / "map s.osu" / sb/bg.jpg;
//! set 3 is marked deleted, set 4 protected (both left out); star ratings s + d/2 (set 5's second difficulty -1, not rated), MD5s "md5-s-d", beatmap online ids 5000 + 2s + d (set 7: -1).
#[test]
fn reads_lazer_like_realm() {
    let sets = osm_db::lazer::read_sets(
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/lazer-like.realm"
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(sets.len(), 298);
    let by = |s: i64| {
        sets.iter()
            .find(|x| x.creator == format!("mapper{s}"))
            .unwrap()
    };
    assert!(!sets
        .iter()
        .any(|x| x.creator == "mapper3" || x.creator == "mapper4"));
    let s = by(299);
    assert_eq!(
        (
            s.online_id,
            s.status,
            s.artist.as_str(),
            s.title.as_str(),
            s.preview,
            s.audio.as_str()
        ),
        (1299, 3, "Artist 299", "Title 299", 2990, "audio.mp3")
    );
    assert_eq!(
        s.diffs,
        [("Diff 0".to_string(), 3), ("Diff 1".to_string(), 0)]
    );
    assert_eq!(
        s.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        ["audio.mp3", "map 299.osu", "sb/bg.jpg"]
    );
    assert!(s
        .files
        .iter()
        .all(|f| f.1.len() == 64 && f.1.bytes().all(|b| b.is_ascii_hexdigit())));
    assert_eq!(by(7).online_id, -1);
    // null, medium and big strings
    assert_eq!(
        (
            by(9).title.as_str(),
            by(10).title.clone(),
            by(11).title.len()
        ),
        ("", "t".repeat(100), 5000)
    );
    // every set's own files, none shared
    let mut hashes: Vec<&str> = sets
        .iter()
        .flat_map(|s| s.files.iter().map(|f| f.1.as_str()))
        .collect();
    let n = hashes.len();
    hashes.sort();
    hashes.dedup();
    assert_eq!((n, hashes.len()), (298 * 3, 298 * 3));
    let p = osm_db::lazer::file_path(std::path::Path::new("/d"), "abcdef").unwrap();
    assert_eq!(p, std::path::Path::new("/d/files/a/ab/abcdef"));
    assert!(osm_db::lazer::file_path(std::path::Path::new("/d"), "../x").is_none());
}

#[test]
fn reads_lazer_difficulties() {
    let r = osm_db::lazer::read_difficulties(
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/lazer-like.realm"
        ))
        .unwrap(),
    )
    .unwrap();
    // every difficulty (deleted / protected sets' too: the table is by file, looked up only for files in the library)
    assert_eq!(r.len(), 600);
    assert_eq!(
        (r["md5-299-0"], r["md5-299-1"]),
        ((3, Some(299.0), 5598), (0, Some(299.5), 5599))
    );
    assert_eq!(r["md5-7-0"].2, -1);
    // not rated yet
    assert_eq!(r["md5-5-1"].1, None);
}

#[test]
fn reads_lazer_skins() {
    let skins = osm_db::lazer::read_skins(
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/lazer-like.realm"
        ))
        .unwrap(),
    )
    .unwrap();
    // the deleted, protected and Argon ones are left out
    let mut names: Vec<&str> = skins.iter().map(|s| s.0.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Skin 0", "Skin 1"]);
    for (_, files) in &skins {
        assert_eq!(
            files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
            ["skin.ini", "fonts/score-0.png"]
        );
        assert!(files.iter().all(|f| f.1.len() == 64));
    }
}

#[test]
fn refuses_what_it_cannot_read() {
    let mut b = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/lazer-like.realm"
    ))
    .unwrap();
    assert!(osm_db::realm::Realm::open(b[..100].to_vec()).is_err());
    b[20] = 23;
    assert!(osm_db::realm::Realm::open(b)
        .err()
        .unwrap()
        .contains("format 23"));
}
