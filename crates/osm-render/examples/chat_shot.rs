// dev aid: the chat with a few channels and messages; with a 4th arg "users" the osu!Bancho users panel too.
// usage: chat_shot <w> <h> <out.ppm> [users|profile]  (profile: user 3's profile dialog over it)
use osm_assets::Resources;
use osm_render::bancho::{ChatMessage, Incoming, Presence, Stats, Status};
use osm_render::chat::{Chat, In, Keys, Screen};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: &'static Vec<Resources> = Box::leak(Box::new(osm_assets::builtin()));
    let b: &'static [&'static Resources] =
        Box::leak(res.iter().collect::<Vec<_>>().into_boxed_slice());
    let skin = osm_assets::SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: b,
        hires: true,
    };
    let inst = osm_assets::local::find_install().unwrap();
    let mut cfg = osm_render::options::Cfg::default();
    cfg.set("Username", "tester".into());
    let loc = osm_render::options::Options::new(&inst, &skin, b)
        .strings()
        .clone();
    let mut c = Chat::new(&skin, b, loc, &cfg, &std::env::temp_dir());
    let users = a.get(3).is_some_and(|x| x == "users");
    let msg = |s: &str, t: &str, to: &str, id: i32| {
        Incoming::Message(ChatMessage {
            sender: s.into(),
            text: t.into(),
            target: to.into(),
            sender_id: id,
        })
    };
    for (n, t) in [
        ("#osu", "General discussion"),
        ("#announce", "Announcements"),
        ("#lobby", "Multiplayer"),
    ] {
        c.incoming(
            Incoming::ChannelAvailable {
                name: n.into(),
                topic: t.into(),
                users: 5,
                joined: true,
            },
            0.0,
            0.0,
        )
    }
    c.incoming(Incoming::ChannelInfoEnd, 0.0, 0.0);
    c.incoming(
        msg(
            "peppy",
            "has anyone tried [https://osu.ppy.sh/b/129891 FREEDOM DiVE]? \u{1F604}",
            "#osu",
            2,
        ),
        0.0,
        0.0,
    );
    c.incoming(msg("cookiezi", "this is a long line that should wrap around the edge of the chat area because it goes on and on and on and on and on about nothing in particular", "#osu", 3), 0.0, 0.0);
    c.incoming(
        msg(
            "BanchoBot",
            "\u{1}ACTION is listening to something\u{1}",
            "#osu",
            1,
        ),
        0.0,
        0.0,
    );
    c.incoming(msg("friend", "hey tester, see #lobby", "#osu", 4), 0.0, 0.0);
    c.incoming(msg("pm guy", "hi there", "tester", 5), 0.0, 0.0);
    c.incoming(Incoming::PresenceIds((2..14).collect()), 0.0, 0.0);
    let mut i = In {
        mouse: (w as f32 * 0.5, h as f32 * 0.9),
        buttons: 0,
        wheel: 0.0,
        edits: &[],
        keys: Keys::default(),
        size: (w, h),
        connected: true,
        logged_in: true,
        me: "tester",
        me_id: 1000,
        screen: Screen::Menu { idle: false },
        dialog: false,
        options_open: false,
        active: true,
        idle_ms: 0.0,
        mouse_taken: false,
    };
    let mut t = 0.0;
    i.keys.toggle = true;
    c.update(t, &i, &mut cfg);
    i.keys.toggle = false;
    for id in 2..14 {
        c.presence(
            Presence {
                user_id: id,
                name: format!("player {id}"),
                country: 38 + id as u8,
                rank: id * 137,
                is_osu: true,
                ..Default::default()
            },
            &cfg,
            t,
        );
        c.stats(
            Stats {
                user_id: id,
                status: Status {
                    action: (id % 3) as u8 * 2,
                    text: "Artist - Title [Insane]".into(),
                    ..Default::default()
                },
                ranked_score: 1_000_000 * id as i64,
                accuracy: 0.97,
                play_count: 100 * id,
                total_score: 5_000_000 * id as i64,
                rank: id * 137,
                pp: 1000 + id * 50,
            },
            t,
        );
    }
    if users {
        i.keys.extended = true;
        c.update(t, &i, &mut cfg);
        i.keys.extended = false
    }
    while t < 2000.0 {
        t += 16.6;
        c.update(t, &i, &mut cfg);
    }
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x406080);
    c.draw(&mut cv, t, &cfg);
    if a.get(3).is_some_and(|x| x == "profile") {
        use osm_render::dialog::*;
        let mut d = Dialogs::new(&skin, b);
        d.show(
            Dialog::new("")
                .with_panel(3)
                .opt("View Profile", [58, 110, 165], Some("v"))
                .opt("Start Chat", [147, 112, 219], Some("c"))
                .opt("Close", [169, 169, 169], None),
        );
        let mut dt = 0.0;
        while dt <= 1000.0 {
            d.update(dt, (0.0, 0.0), (false, false), &[], (w, h), false);
            dt += 16.0
        }
        d.draw(&mut cv, dt, &mut |cv, id, al| {
            c.draw_profile_panel(cv, id, t, al)
        });
    }
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
