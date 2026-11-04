// dev aid: the ranking screen, headless. usage: ranking_shot <install> <map.osu> <ms after open> <out.ppm> [w h] [miss every n-th press]
// OSM_SCROLL=<notches>: wheel down that many notches at 500 ms
// (a perfect play with every n-th key press dropped, default 7, so the counts / graph / grade are not all trivial)
use osm_assets::{Resources, SkinLookup};
use osm_render::ranking::{self, Ranking, Score};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let path = std::path::Path::new(&a[1]);
    let bm = osm_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
    let (t, w, h): (f64, usize, usize) = (a[2].parse().unwrap(), a.get(4).map_or(1280, |v| v.parse().unwrap()), a.get(5).map_or(720, |v| v.parse().unwrap()));
    let every: usize = a.get(6).map_or(7, |v| v.parse().unwrap());
    let mut presses = 0;
    let inputs: Vec<_> = osm_beatmap::judge::auto_inputs(&bm, 0).into_iter().map(|mut i| { if i.keys != 0 { presses += 1; if presses % every == 0 { i.keys = 0 } } i }).collect();
    let j = osm_beatmap::judge::judge(&bm, 0, &inputs);
    let mut s = Score::from_judged(&j, ranking::map_max_combo(&bm, 0), 0);
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    s.title = format!("{} - {} [{}]", m("Artist"), m("Title"), m("Version"));
    s.creator = m("Creator");
    s.player = "Guest".into();
    s.date = ranking::date_string(1_700_000_000);
    let bg = bm.background.as_ref().and_then(|f| std::fs::read(path.parent().unwrap().join(f)).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(std::sync::Arc::new);
    eprintln!("{} 300 {} 100 {} 50 {} miss, combo {} / perfect {}, grade {}", s.n300, s.n100, s.n50, s.miss, s.max_combo, s.perfect, s.grade());
    let loc: std::collections::HashMap<String, String> = osm_assets::loc::english(&inst.join("osu!.exe")).unwrap_or_default().into_iter().map(|(k, v)| (k, v.replace("\\n", "\n"))).collect();
    let mut rk = Ranking::new(s, &skin, &b, 0.0, false, true, bg, 0.5, ranking::DialogText { local_rank: 1, name: "", loc: &loc });
    let notches: f32 = std::env::var("OSM_SCROLL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    // frames up to `t` so the background darkness eases like on screen
    let mut now = 0.0;
    while now < t { rk.update(now, (w as f32 / 2.0, h as f32 / 2.0), 0, if (now - 500.0).abs() < 8.0 { -notches } else { 0.0 }, &[], (w, h), false); rk.draw(now, (w, h)); now += 1000.0 / 60.0 }
    let cv = rk.draw(t, (w, h));
    std::fs::write(&a[3], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
