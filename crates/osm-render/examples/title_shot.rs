// title_shot <install (unused: assets are built in)> <map.osu> <t_ms> <out.ppm>
use osm_assets::{Resources, SkinLookup};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let sprites = osm_render::skinned::Sprites::load(&SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &builtin,
        hires: true,
    })
    .unwrap();
    let p = std::path::Path::new(&a[2]);
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(p).unwrap()));
    let scene = osm_render::Scene::new(&bm, 0);
    let img = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(p.parent().unwrap().join(f)).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(std::sync::Arc::new);
    let mut bg = osm_render::playbg::PlayBg::new(img, &scene, bm.breaks.clone(), 80.0, false);
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    bg.title = Some(osm_render::title::SongTitle::new(
        &osm_render::title::server_default(&m("Artist"), &m("Title")),
        &builtin,
        720.0,
    ));
    let t: i32 = a[3].parse().unwrap();
    let mut cv = scene.draw_skinned_failing(t, 1280, 720, &sprites, 0.0);
    for tt in (0..=t).step_by(16) {
        let mut c = osm_render::draw::Canvas::new(1, 1, 0);
        bg.draw(&mut c, tt, tt as f64, &[], None)
    }
    bg.draw(&mut cv, t, t as f64, &[], None);
    std::fs::write(&a[4], osm_render::to_ppm(&cv.raster(), 1280, 720)).unwrap();
}
