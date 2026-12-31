// sb_shot <install (unused: assets are built in)> <map.osu> <w> <h> <out-prefix> <t_ms>... : gameplay frames (perfect play) with the background, storyboard and video,
// stepped from the song start at 60 fps so loops / triggers / the dim are in their real state; writes <out-prefix>-<t>.ppm.
use osm_assets::{Resources, SkinLookup};
use std::sync::Arc;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &builtin,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let p = std::path::Path::new(&a[2]);
    let dir = p.parent().unwrap();
    let src = String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned();
    let bm = osm_beatmap::parse(&src);
    let (w, h): (usize, usize) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    let osb = osm_render::storyboard::find_ci(
        dir,
        &osm_beatmap::storyboard::osb_name(&m("Artist"), &m("Title"), &m("Creator"), ""),
    )
    .and_then(|p| std::fs::read_to_string(p).ok());
    let sb = osm_beatmap::storyboard::parse(&src, osb.as_deref());
    println!(
        "{} sprites, {} videos, widescreen {}, replaces bg {}",
        sb.sprites.len(),
        sb.videos.len(),
        sb.widescreen,
        sb.replaces_bg
    );
    let scene = osm_render::Scene::new(&bm, 0);
    let img = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(dir.join(f)).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new);
    let dim = std::env::var("OSM_DIM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(80.0);
    let mut bg = osm_render::playbg::PlayBg::new(img, &scene, bm.breaks.clone(), dim, false);
    let t0 = std::time::Instant::now();
    bg.sb = Some(osm_render::storyboard::Board::new(
        sb.clone(),
        &bm,
        dir,
        None,
        skin.find("masking-border"),
        true,
    ));
    println!("textures loaded in {:?}", t0.elapsed());
    let mut times: Vec<i32> = a[6..].iter().map(|s| s.parse().unwrap()).collect();
    times.sort();
    let start = osm_render::skip::song_start(&bm, 1200, sb.earliest);
    let mut tt = start;
    for &t in &times {
        bg.sb.as_mut().unwrap().video_on = false;
        while tt < t {
            // the game hands over the events judged so far
            let ev = &scene.judged().events;
            bg.sb
                .as_mut()
                .unwrap()
                .step(tt as f64, &bm, &ev[..ev.partition_point(|e| e.t <= tt)]);
            bg.set_passing(scene.passing_at(tt), tt);
            bg.draw(
                &mut osm_render::draw::Canvas::new(w, h, 0),
                tt,
                tt as f64,
                &[],
                None,
            );
            tt += 16;
        }
        let b = bg.sb.as_mut().unwrap();
        b.video_on = true;
        // wait for the decoder's first frame at t
        for _ in 0..200 {
            if b.video(t, w as f32, h as f32, 0.0, 1).0.is_some()
                || b.video.as_ref().is_none_or(|v| v.alpha(t) == 0.0)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10))
        }
        let mut cv = scene.draw_skinned_failing(t, w, h, &sprites, 0.0);
        bg.draw(&mut cv, t, t as f64, &[], None);
        let out = format!("{}-{t}.ppm", a[5]);
        std::fs::write(&out, osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
        println!("{out}: {} cmds", cv.cmds.len());
        tt = t;
    }
}
