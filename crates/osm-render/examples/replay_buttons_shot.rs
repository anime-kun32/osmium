// dev aid: the replay buttons headless. usage: replay_buttons_shot <w> <h> <out.ppm> (OSM_MOUSE=x,y hovers; OSM_COMMENTS=1 opens the
// comment box (supporter, online replay) with two comments on screen)
use osm_assets::{Resources, SkinLookup};
use osm_render::replay_overlay::{parse_comments, CommentSetup, In, ReplayOverlay};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let comments = std::env::var_os("OSM_COMMENTS").is_some();
    let mut o = ReplayOverlay::new(&skin, &b, Some("osu!"), "xi - FREEDOM DiVE [Asteroid]", true, Some(CommentSetup { online: true, supporter: true, show: true }), 0.0);
    o.push_down(0.0);
    let mouse = std::env::var("OSM_MOUSE").ok().and_then(|m| { let (x, y) = m.split_once(',')?; Some((x.parse().ok()?, y.parse().ok()?)) });
    let input = |mouse, buttons| In { mouse, buttons, edits: &[], song: 2000, paused: false, size: (w, h), cinema: false };
    if comments {
        // a click on Discussion (y 85 + 20 + 55 virtual, 40 from the right)
        let r = h as f32 / 480.0;
        let at = Some((w as f32 - 40.0 * r, 160.0 * r));
        o.update(5000.0, &input(at, 1));
        o.update(5016.0, &input(at, 0));
        o.comments_arrived(&parse_comments("1000\tsong\t\tthis song is great\n1500\treplay\tplayer\tnice play!\n"), h as f32);
    }
    o.update(5000.0, &input(mouse, 0));
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x404040);
    o.draw(&mut cv, 5200.0, 2000, 1.0, false, None);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() { out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]) }
    std::fs::write(&a[2], out).unwrap();
}
