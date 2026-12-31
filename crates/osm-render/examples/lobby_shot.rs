// dev aid: render the multiplayer lobby headless. usage: lobby_shot <w> <h> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    draw::Canvas,
    lobby::{Filters, In, Lobby, UserInfo},
    multi::{slot, Listed, Match},
};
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
    let en = |k: &str| {
        match k {
            "Lobby_Header" => "Multiplayer Lobby",
            "Lobby_NewGame" => "New Game",
            "Lobby_QuickJoin" => "Quick Join",
            "Lobby_BackToMenu" => "Back to Menu",
            "Lobby_All" => "All",
            "Lobby_NoMatch" => "There are no matches available...",
            "General_Loading" => "Loading...",
            "Lobby_FilteredMatches" => "Showing {0} of {1} matches",
            "LobbyMatch_InProgress" => "(in progress)",
            "LobbyMatch_ChangingBeatmap" => "[changing beatmap]",
            _ => k,
        }
        .to_string()
    };
    let mut lobby = Lobby::new(
        &skin,
        &b,
        en,
        Filters {
            mode: -1,
            full: true,
            in_progress: true,
            locked: true,
            ..Default::default()
        },
    );
    let mut ms = vec![];
    for k in 0..4 {
        let mut m = Match::new(
            &format!("game number {k}"),
            (k == 1).then(|| "x".into()),
            8,
            ("Artist - Title [Insane]", "md5", 1),
            if k == 2 { 8 | 16 } else { 0 },
            1 + k,
            (k % 4) as u8,
        );
        m.id = k;
        m.user[0] = 1 + k;
        m.status[0] = slot::NOT_READY;
        m.user[1] = 10 + k;
        m.status[1] = slot::READY;
        m.status[6] = slot::LOCKED;
        m.in_progress = k == 3;
        ms.push(Listed { m, order: k as u64 });
    }
    let users = |id: i32| {
        Some(UserInfo {
            name: format!("user{id}"),
            rank: id * 1234,
            ..Default::default()
        })
    };
    lobby.relayout(0.0, &ms, &users, &|_| false, true);
    let i = In {
        mouse: (0.0, 0.0),
        buttons: 0,
        wheel: 0.0,
        edits: &[],
        escape: false,
        enter: false,
        taken: false,
        leaving: false,
    };
    let mut t = 0.0;
    while t < 2000.0 {
        lobby.update(t, &i, (w, h), &ms);
        t += 16.0
    }
    let mut cv = Canvas::new(w, h, 0x203040);
    lobby.draw(&mut cv, t, &ms, &users, 0.0);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
