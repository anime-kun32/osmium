// title_shot <install> <map.osu> <t_ms> <out.ppm>
use osu_assets::{Resources, SkinLookup};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let inst = std::path::Path::new(&a[1]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let builtin: Vec<&Resources> = res.iter().collect();
    let sprites = osu_render::skinned::Sprites::load(&SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &builtin, hires: true }).unwrap();
    let p = std::path::Path::new(&a[2]);
    let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(p).unwrap()));
    let scene = osu_render::Scene::new(&bm, 0);
    let img = bm.background.as_ref().and_then(|f| std::fs::read(p.parent().unwrap().join(f)).ok()).and_then(|b| osu_assets::decode_png(&b).or_else(|| osu_assets::decode_jpeg(&b))).map(std::sync::Arc::new);
    let mut bg = osu_render::playbg::PlayBg::new(img, &scene, bm.breaks.clone(), 80.0, false);
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    bg.title = Some(osu_render::title::SongTitle::new(&osu_render::title::server_default(&m("Artist"), &m("Title")), &builtin, 720.0));
    let t: i32 = a[3].parse().unwrap();
    let mut cv = scene.draw_skinned_failing(t, 1280, 720, &sprites, 0.0);
    for tt in (0..=t).step_by(16) { let mut c = osu_render::draw::Canvas::new(1, 1, 0); bg.draw(&mut c, tt, tt as f64, &[]) }
    bg.draw(&mut cv, t, t as f64, &[]);
    std::fs::write(&a[4], osu_render::to_ppm(&cv.raster(), 1280, 720)).unwrap();
}
