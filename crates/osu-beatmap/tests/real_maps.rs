use std::{fs, path::Path};

fn walk(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, out) } else if p.extension().is_some_and(|x| x == "osu") { out.push(p) }
    }
}

/// Every shipped map must yield metadata, timing and hitobjects (skipped if the install is absent).
#[test]
fn parses_installed_maps() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    for f in &files {
        let text = String::from_utf8_lossy(&fs::read(f).unwrap()).into_owned();
        let bm = osu_beatmap::parse(&text);
        assert!(bm.metadata.contains_key("Title"), "{f:?}");
        assert!(!bm.timing_points.is_empty(), "{f:?}");
        assert!(!bm.hit_objects.is_empty(), "{f:?}");
    }
    eprintln!("parsed {} maps", files.len());
}

/// Every real slider's generated path must be as long as its declared pixel length.
#[test]
fn slider_paths_match_declared_length() {
    use osu_beatmap::{curve::slider_path, Kind};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let (mut n, mut bad) = (0, 0);
    for f in &files {
        let bm = osu_beatmap::parse(&String::from_utf8_lossy(&fs::read(f).unwrap()));
        for o in &bm.hit_objects {
            if let Kind::Slider { curve_type, points, length, .. } = &o.kind {
                let p = slider_path(*curve_type, (o.x, o.y), points, *length, bm.format_version);
                let l: f64 = p.windows(2).map(|w| (((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)) as f64).sqrt()).sum();
                n += 1;
                if *length > 0.0 && (l - length).abs() > 0.5 { bad += 1; eprintln!("{f:?} t={} {curve_type} want {length} got {l}", o.time); }
            }
        }
    }
    eprintln!("{n} sliders, {bad} off");
    assert!(n > 0 && bad == 0);
}
