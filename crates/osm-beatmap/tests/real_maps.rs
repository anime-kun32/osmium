use std::{fs, path::Path};

fn walk(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in fs::read_dir(p).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out)
        } else if p.extension().is_some_and(|x| x == "osu") {
            out.push(p)
        }
    }
}

/// Every shipped map must yield metadata, timing and hitobjects (skipped if the install is absent).
#[test]
fn parses_installed_maps() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    for f in &files {
        let text = osm_beatmap::decode(&fs::read(f).unwrap());
        let bm = osm_beatmap::parse(&text);
        assert!(bm.metadata.contains_key("Title"), "{f:?}");
        assert!(!bm.timing_points.is_empty(), "{f:?}");
        assert!(!bm.hit_objects.is_empty(), "{f:?}");
    }
    eprintln!("parsed {} maps", files.len());
}

/// Every real slider's generated path must be as long as its declared pixel length.
#[test]
fn slider_paths_match_declared_length() {
    use osm_beatmap::{curve::slider_path, Kind};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let (mut n, mut bad) = (0, 0);
    for f in &files {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&fs::read(f).unwrap()));
        for o in &bm.hit_objects {
            if let Kind::Slider {
                curve_type,
                points,
                length,
                ..
            } = &o.kind
            {
                let p = slider_path(*curve_type, (o.x, o.y), points, *length, bm.format_version);
                let l: f64 = p
                    .windows(2)
                    .map(|w| {
                        (((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)) as f64).sqrt()
                    })
                    .sum();
                n += 1;
                if *length > 0.0 && (l - length).abs() > 0.5 {
                    bad += 1;
                    eprintln!("{f:?} t={} {curve_type} want {length} got {l}", o.time);
                }
            }
        }
    }
    eprintln!("{n} sliders, {bad} off");
    assert!(n > 0 && bad == 0);
}

/// Every real slider must have a sane end time, ordered score points inside its span (the lenient end can precede the last tick on very short sliders, as in stable), and positions on its path ends.
#[test]
fn slider_timing_sane_on_real_maps() {
    use osm_beatmap::{slider::SliderInfo, Kind};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let mut n = 0;
    for f in &files {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&fs::read(f).unwrap()));
        for (i, o) in bm.hit_objects.iter().enumerate() {
            if !matches!(o.kind, Kind::Slider { .. }) {
                continue;
            }
            let s = SliderInfo::new(&bm, i).unwrap();
            assert!(s.end_time > o.time, "{f:?} @{}", o.time);
            assert!(
                s.score_points[..s.score_points.len() - 1]
                    .windows(2)
                    .all(|w| w[0] <= w[1])
                    && s.score_points
                        .iter()
                        .all(|&t| t > o.time && t <= s.end_time),
                "{f:?} @{}: {:?}",
                o.time,
                s.score_points
            );
            assert_eq!(s.position_at(o.time), s.path[0]);
            n += 1;
        }
    }
    eprintln!("checked {n} sliders");
}

/// Stacking runs on every real map without panics and stays bounded (lane-style maps like Insert Coin [Hard] legitimately reach ~100).
#[test]
fn stacking_on_real_maps() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let (mut stacked, mut total) = (0, 0);
    for f in &files {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&fs::read(f).unwrap()));
        let h = osm_beatmap::stacking::stack_heights(&bm, 0);
        assert_eq!(h.len(), bm.hit_objects.len());
        assert!(h.iter().all(|&s| s.abs() <= 150), "{f:?}");
        stacked += h.iter().filter(|&&s| s != 0).count();
        total += h.len();
    }
    eprintln!("{stacked}/{total} objects stacked");
}

/// Auto in osu!mania (every installed map, native or converted, a few key counts): every note 320, ScoreV1 1,000,000 × the mod multiplier, no fail.
#[test]
fn mania_auto_is_perfect() {
    use osm_beatmap::{
        judge::{ManiaOpts, Opts, Session},
        mania::{
            judge::{auto_inputs, H320},
            SpecialStyle,
        },
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let mut bad = vec![];
    for f in &files {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&fs::read(f).unwrap()));
        for mods in [0x800, 0x800 | 0x8000, 0x800 | 0x200000 | 0x40] {
            let mo = ManiaOpts {
                relative_speed: 10.0,
                hit_position: 402,
                split: false,
                special: SpecialStyle::None,
                seed: 7,
            };
            let mut s = Session::new(
                &bm,
                mods,
                Opts {
                    mania: Some(mo),
                    ..Opts::default()
                },
            );
            s.replay = true;
            for i in auto_inputs(s.mania_notes(), 0) {
                s.push(i)
            }
            s.advance_to(s.t_end);
            let j = s.snapshot(&bm, false);
            let finals = j
                .events
                .iter()
                .filter(|e| e.part == osm_beatmap::judge::Part::Circle);
            if finals.clone().any(|e| e.code != H320)
                || finals.count() != s.mania_notes().len()
                || j.mania.as_ref().unwrap().final_score
                    != Some((1e6 * osm_beatmap::mania::mod_multiplier(&bm, mods)).round() as i32)
                || j.fail.is_some()
            {
                bad.push(format!(
                    "{:?} mods {mods:#x}: {:?} {:?}",
                    f.file_name().unwrap(),
                    j.events
                        .iter()
                        .filter(|e| e.part == osm_beatmap::judge::Part::Circle && e.code != H320)
                        .take(3)
                        .map(|e| (e.t, e.obj, e.code))
                        .collect::<Vec<_>>(),
                    j.mania.as_ref().unwrap().final_score
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Auto in osu!catch (every installed osu! and catch map, a few mod sets): every object caught, no fail; ScoreV2 gives 1,000,000 plus the bananas.
#[test]
fn catch_auto_is_perfect() {
    use osm_beatmap::{
        catch,
        judge::{CatchOpts, Opts, Session},
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let mut files = vec![];
    walk(&root, &mut files);
    let mut bad = vec![];
    for f in &files {
        let raw = osm_beatmap::decode(&fs::read(f).unwrap());
        for mods in [0x800, 0x800 | 0x10, 0x800 | 0x40 | 2, 0x800 | 0x2000_0000] {
            let bm = osm_beatmap::parse_mods(&raw, mods & 0x10 != 0);
            if matches!(bm.general.get("Mode").map(|m| m.trim()), Some("1" | "3")) {
                continue;
            }
            let mut s = Session::new(
                &bm,
                mods,
                Opts {
                    catch: Some(CatchOpts { combo_colours: 4 }),
                    ..Opts::default()
                },
            );
            (s.replay, s.generated) = (true, true);
            let w = catch::catcher_width(&bm, mods, 480);
            for i in catch::judge::auto_inputs(s.catch_objects(), mods, w, 0) {
                s.push(i)
            }
            s.advance_to(s.t_end);
            let j = s.snapshot(&bm, false);
            let last = j.events.last();
            let n = s.catch_objects().len();
            let caught = j
                .catch
                .as_ref()
                .unwrap()
                .catches
                .iter()
                .filter(|c| c.caught)
                .count();
            let v2_ok = mods & 0x2000_0000 == 0
                || j.catch.as_ref().unwrap().final_score
                    == Some(
                        1_000_000
                            + 200
                                * j.events
                                    .iter()
                                    .filter(|e| e.code == catch::judge::BANANA)
                                    .count() as i32,
                    );
            if caught != n
                || last.is_some_and(|e| e.miss + e.katu > 0)
                || j.fail.is_some()
                || !v2_ok
            {
                let missed: Vec<_> = j
                    .catch
                    .as_ref()
                    .unwrap()
                    .catches
                    .iter()
                    .filter(|c| !c.caught)
                    .take(3)
                    .map(|c| {
                        (
                            c.t,
                            c.obj,
                            s.catch_objects()[c.obj].kind,
                            s.catch_objects()[c.obj].x,
                            c.catcher_x,
                        )
                    })
                    .collect();
                bad.push(format!(
                    "{:?} mods {mods:#x}: {caught}/{n} {missed:?} {:?}",
                    f.file_name().unwrap(),
                    j.catch.as_ref().unwrap().final_score
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{} bad:\n{}", bad.len(), bad.join("\n"));
}
