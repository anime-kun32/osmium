//! usage: hitsounds <install-dir> <map.osu> <out.f32le>   (hitsound track only, from perfect play; prints what was scheduled)
use osm_assets::Resources;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[1]).unwrap()));
    let scene = osm_render::Scene::new(&bm, 0);
    let bank = osm_audio::Bank::new(std::path::Path::new(&a[1]).parent(), None, &builtin);
    let mix = osm_audio::schedule(&bm, scene.judged(), &bank);
    for h in mix.hits.iter().take(
        std::env::var("N")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    ) {
        println!(
            "t={:.0} len={} vol={:.2} pan={:.2}",
            h.t,
            h.s.l.len(),
            h.vol,
            h.pan
        )
    }
    let end = mix.hits.iter().map(|h| h.t).fold(0.0, f64::max) + 2000.0;
    println!(
        "hits {} loops {} (objects {}) last hit {:.0} ms",
        mix.hits.len(),
        mix.loops.len(),
        bm.hit_objects.len(),
        end - 2000.0
    );
    osm_audio::write_f32le(&a[2], &osm_audio::render(&mix, 0.0, end)).unwrap();
}
