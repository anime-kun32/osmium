// dev aid: render the account creation dialog headless, filled in, with errors. usage: account_shot <w> <h> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::{account::*, draw::Canvas, text_edit::Edit};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    let mut d = AccountDialog::new(&skin, &b);
    d.show(0.0);
    fn i(edits: &[Edit], tab: bool) -> In<'_> {
        In {
            mouse: (-1.0, -1.0),
            buttons: 0,
            edits,
            enter: false,
            escape: false,
            tab,
            digit: None,
        }
    }
    let peppy = [Edit::typed("peppy")];
    d.update(16.0, &i(&[], true), (w, h));
    d.update(32.0, &i(&peppy, false), (w, h));
    d.update(48.0, &i(&[], true), (w, h));
    let mut t = 64.0;
    while t < 2000.0 {
        d.update(t, &i(&[], false), (w, h));
        t += 16.0
    }
    let ev = d.take_events();
    eprintln!("{ev:?}");
    d.finish(
        1,
        true,
        "peppy",
        "",
        "",
        Reply::Done(Some(Errors {
            username: Some("This username is already taken!".into()),
            ..Default::default()
        })),
        t,
    );
    t += 600.0;
    d.update(t, &i(&[], false), (w, h));
    let mut cv = Canvas::new(w, h, 0x406080);
    d.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
