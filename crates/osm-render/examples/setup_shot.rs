// dev aid: render multiplayer match setup headless. usage: setup_shot <w> <h> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    draw::Canvas,
    lobby::{In, UserInfo},
    match_setup::MatchSetup,
    multi::{slot, Match},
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
            "MatchSetup_Header" => "Match Setup",
            "MatchSetup_YouAreTheHost" => "You are the host!",
            "MatchSetup_YouAreAPlayer" => "You are a player.",
            "MatchSetup_Ready" => "Ready!",
            "MatchSetup_LeaveMatch" => "Leave Match",
            "MatchSetup_GameName" => "Game Name",
            "MatchSetup_ChangePassword" => "Change Password...",
            "MatchSetup_Beatmap" => "Beatmap",
            "MatchSetup_ChangeBeatmap" => "Change...",
            "MatchSetup_Mods" => "Mods",
            "MatchSetup_FreeMods" => "Free Mods",
            "MatchSetup_CurrentPlayers" => "Current Players",
            "MatchSetup_SlotOpen" => "Open",
            "MatchSetup_Locked" => "Locked",
            "MatchSetup_NoMap" => "[no map]",
            "MatchSetup_Playing" => "[playing]",
            "MatchSetup_StartGame" => "Start Game!",
            "MatchSetup_ForceStartGame" => "Force Start Game!",
            "MatchSetup_NotReady" => "Not Ready",
            "MatchSetup_TeamMode" => "Team Mode:",
            "MatchSetup_WinCondition" => "Win Condition:",
            _ => k,
        }
        .to_string()
    };
    let mut ms = MatchSetup::new(&skin, &b, en);
    let mut m = Match::new(
        "someone's game",
        None,
        8,
        ("Artist - Title [Insane]", "md5", 1),
        0,
        1,
        0,
    );
    m.mods = 8 | 16;
    m.user[0] = 1;
    m.status[0] = slot::NOT_READY;
    m.user[1] = 2;
    m.status[1] = slot::READY;
    m.user[2] = 3;
    m.status[2] = slot::NO_MAP;
    m.status[5] = slot::LOCKED;
    let users = |id: i32| {
        Some(UserInfo {
            name: ["peppy", "someone", "another"][(id as usize - 1).min(2)].into(),
            rank: id * 1234,
            ..Default::default()
        })
    };
    let _ = ms.refresh(0.0, &m, 1, true);
    // OSM_MISSING=1: the map isn't here
    let d = osm_render::select::Diff {
        title: "Title".into(),
        artist: "Artist".into(),
        creator: "Creator".into(),
        version: "Insane".into(),
        stars: Some(5.3),
        grade: 4,
        played: true,
        ..Default::default()
    };
    ms.song(
        0.0,
        if std::env::var_os("OSM_MISSING").is_some() {
            osm_render::match_setup::SongPanel::Missing {
                name: "Artist - Title [Insane]",
                known: false,
                has_id: true,
            }
        } else {
            osm_render::match_setup::SongPanel::Found(&d)
        },
        0,
        false,
    );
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
        ms.update(t, &i, (w, h), &m, 1);
        t += 16.0
    }
    let mut cv = Canvas::new(w, h, 0x203040);
    ms.draw(&mut cv, t, &m, 1, &users);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
