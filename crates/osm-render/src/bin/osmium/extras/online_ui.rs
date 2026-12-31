//! osmium's own lookups of a watched replay's player (a child module of `online_ui.rs`): their avatar, flags and statistics for
//! osu!(lazer) skin layouts and the video export's intro card.
use super::*;

/// A watched replay's player's avatar, country flag and team flag for a lazer layout's items (osmium's own), and the profile they came
/// from: by user id and country when known (the signed-in player), else looked up by name on the bancho server's API
/// (`bancho::parse_player_info`); the avatar from `a.<server>/<id>`, the flag from lazer's flag textures. The lookup tries bancho.py's
/// API, the Ripple-style one (Akatsuki), then the profile page (iridium!), then osu.ppy.sh (also the only source without a bancho
/// server, where a known id is osu.ppy.sh's). Teams are osu.ppy.sh's, so the team flag (`want_team`) only shows for a profile found there.
/// `ppy_first`: a replay that didn't come from the bancho server (an imported .osr) asks osu.ppy.sh first, the server after.
/// Blocks on the network: run it on a thread. The avatar is cached in `<data>/Data/a/` like stable's (`cached_avatar`).
pub(crate) fn player_images(
    inst: &Path,
    name: &str,
    known: Option<(i32, Option<String>)>,
    ppy_first: bool,
    want_team: bool,
) -> (Option<Source>, [Option<Arc<osm_assets::Image>>; 3]) {
    use osm_render::bancho;
    if name.trim().is_empty() {
        return (None, [None, None, None]);
    }
    let enc = url_name(name);
    let on_server = |server: &str| {
        [
            format!(
                "{}/v1/get_player_info?scope=info&name={enc}",
                bancho::web("api")
            ),
            format!("https://{server}/api/v1/users?name={enc}"),
        ]
        .iter()
        .find_map(|u| {
            osu_get(u).and_then(|b| bancho::parse_player_info(&String::from_utf8_lossy(&b)))
        })
        .or_else(|| {
            osu_get(&format!("{}/users/@{enc}", bancho::web("osu")))
                .and_then(|b| bancho::parse_profile_page(&String::from_utf8_lossy(&b)))
        })
    };
    let ppy = || ppy_profile(&format!("@{enc}"), 0).map(|(id, c, _)| (PPY, (id, c)));
    let server = || match bancho::server() {
        Some(server) => known
            .clone()
            .or_else(|| on_server(server))
            .map(|k| (server, k)),
        None => known.clone().map(|k| (PPY, k)),
    };
    let found = if ppy_first {
        ppy().or_else(server)
    } else {
        server().or_else(ppy)
    };
    let Some((host, (id, country))) = found else {
        return (None, [None, None, None]);
    };
    let image = |url: &str| {
        osu_get(url)
            .and_then(|b| osm_assets::decode_any(&b))
            .map(Arc::new)
    };
    let flag = |c: &str| {
        image(&format!("https://raw.githubusercontent.com/ppy/osu-resources/master/osu.Game.Resources/Textures/Flags/{c}.png"))
    };
    let team = (want_team && host == PPY).then(|| team_flag(id)).flatten();
    (
        Some((host, id)),
        [
            cached_avatar(inst, host, id),
            country.and_then(|c| flag(&c)).or_else(|| flag("__")),
            team,
        ],
    )
}

/// The team flag of osu.ppy.sh user `id` for a lazer layout's `PlayerTeamFlag` (osmium's own), from their profile page's team. None
/// without a team. Blocks on the network.
pub(super) fn team_flag(id: i32) -> Option<Arc<osm_assets::Image>> {
    let html = http_get(&format!("https://osu.ppy.sh/users/{id}"))?;
    let url = osm_render::bancho::parse_ppy_team_flag(&String::from_utf8_lossy(&html))?;
    http_get(&url)
        .and_then(|b| osm_assets::decode_any(&b))
        .map(Arc::new)
}

/// A watched replay's player's avatar and statistics in `mode` for the render's intro card (osmium's own), by `id` when known, else by
/// name: bancho.py's API, the Ripple-style one (Akatsuki), then the profile page (iridium!), then osu.ppy.sh (also the only source
/// without a bancho server, where a known id is osu.ppy.sh's); `ppy_first` as `player_images`'. `source`: the profile the HUD's images
/// came from, so the card shows that same player (only it is asked). Blocks on the network.
pub(crate) fn player_profile(
    inst: &Path,
    name: &str,
    id: Option<i32>,
    mode: u8,
    ppy_first: bool,
    source: Option<Source>,
) -> (
    Option<Arc<osm_assets::Image>>,
    Option<osm_render::bancho::Stats>,
) {
    use osm_render::bancho;
    if name.trim().is_empty() {
        return (None, None);
    }
    let enc = url_name(name);
    let id = source.map_or(id, |s| Some(s.1));
    let page = id.map_or(format!("@{enc}"), |id| id.to_string());
    let on_server = |server: &str| {
        let by = id.map_or(format!("name={enc}"), |id| format!("id={id}"));
        [
            format!("{}/v1/get_player_info?scope=all&{by}", bancho::web("api")),
            format!("https://{server}/api/v1/users/full?{by}"),
        ]
        .iter()
        .find_map(|u| {
            osu_get(u)
                .and_then(|b| bancho::parse_player_stats(&String::from_utf8_lossy(&b), mode))
                .map(|(id, _, s)| (id, s))
        })
        .or_else(|| {
            osu_get(&format!("{}/users/{page}?mode={mode}", bancho::web("osu"))).and_then(|b| {
                let html = String::from_utf8_lossy(&b);
                Some((
                    bancho::parse_profile_page(&html)?.0,
                    bancho::parse_profile_stats(&html),
                ))
            })
        })
    };
    // (an id known for the server isn't osu.ppy.sh's: that lookup goes by name)
    let ppy = |who: &str| ppy_profile(who, mode).map(|(i, _, s)| (PPY, i, s));
    let server = |server| on_server(server).map(|(i, s)| (server, id.unwrap_or(i), s));
    let found = match bancho::server() {
        // (a known profile: only it, no fallback to another source's same-named user)
        _ if source.is_some_and(|s| s.0 == PPY) => ppy(&page),
        Some(s) if source.is_some() => server(s),
        Some(s) if ppy_first => ppy(&format!("@{enc}")).or_else(|| server(s)),
        Some(s) => server(s).or_else(|| ppy(&format!("@{enc}"))),
        None => ppy(&page),
    };
    match found {
        Some((host, id, stats)) => (cached_avatar(inst, host, id), stats),
        None => (None, None),
    }
}
