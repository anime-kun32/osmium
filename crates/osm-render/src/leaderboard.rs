//! Online leaderboards (stable's `osu-osz2-getscores.php`): the request's query and the server's reply.

/// .NET ticks at the Unix epoch
const EPOCH_TICKS: i64 = 621_355_968_000_000_000;

/// A score from an online leaderboard.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub score: osm_db::Score,
    pub user_id: i32,
    /// its place on the leaderboard (0: none sent)
    pub rank: i32,
    pub has_replay: bool,
}

/// One reply for a beatmap.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// the ranking type asked for (cfg `RankType` value)
    pub rank: String,
    /// submission status: 0 unknown, 1 not submitted, 2 pending, 4 ranked, 5 approved, 6 qualified, 7 loved; whether the reply had one
    pub status: i32,
    pub has_status: bool,
    /// the server has a newer version of the map
    pub update: bool,
    /// only playable on lazer (the "lazer only" status icon)
    pub lazer_only: bool,
    /// how many scores the map has in total (the personal best's "#n of total")
    pub total: i32,
    /// the map's beatmap and set ids (unreadable: 0), when sent
    pub ids: Option<(i32, i32)>,
    /// a featured artist's licence text, shown after the title, when sent
    pub licence: Option<String>,
    /// the online offset and display title string (`title_font`, lines joined by '\n'), when sent
    pub offset: Option<i32>,
    pub title: Option<String>,
    pub personal: Option<Entry>,
    /// best first; one per player
    pub scores: Vec<Entry>,
}

/// The cfg `RankType` value's number in the request.
pub fn rank_type_id(rank: &str) -> i32 {
    match rank {
        "Top" => 1,
        "SelectedMod" => 2,
        "Friends" => 3,
        "Country" => 4,
        _ => 0,
    }
}

/// Percent-encodes a query value.
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The request's path and query up to the credentials (the caller adds `&us=<name>&ha=<password md5>`): song select asks for scores
/// (`s=0`), version 4, the ranking type, the map's MD5, file name, the mode it plays in, its set, the selected mods, the osz2 hash
/// (none for a .osu) and `a`.
/// `a` is always 0: stable sets it when its start-up scan finds one of four hashed names in the AppData folder; the user asked for
/// that scan not to be ported, so nothing about their files is reported.
pub fn query(rank: &str, md5: &str, file_name: &str, mode: u8, set_id: i32, mods: i32) -> String {
    // (osmium's Lazer mod never goes out)
    let mods = mods & !crate::modselect::LAZER;
    format!("/web/osu-osz2-getscores.php?s=0&vv=4&v={}&c={md5}&f={}&m={mode}&i={set_id}&mods={mods}&h=&a=0", rank_type_id(rank), url_encode(file_name))
}

/// Parses a reply: a header `status|has osz2[|beatmap id|set id|total|featured artist|licence|lazer only]`, then the online offset,
/// display title and rating lines, the personal best (empty: none) and the scores (until an empty line), each
/// `id|name|score|combo|50|100|300|miss|katu|geki|perfect|mods|user id|rank|unix date|has replay`. Scores are deduplicated by player
/// (a ranked one is kept) and sorted by score, then date, then id. `Err` holds what was read before a malformed part, like stable,
/// which keeps those scores and says "Scores could not be retrieved."
pub fn parse(
    body: &str,
    rank: &str,
    mode: u8,
    md5: &str,
    unix_now: i64,
) -> Result<Board, Box<Board>> {
    let mut b = Board {
        rank: rank.into(),
        ..Default::default()
    };
    let ok = parse_into(&mut b, body, mode, md5, unix_now).is_some();
    if ok {
        Ok(b)
    } else {
        Err(Box::new(b))
    }
}

fn parse_into(b: &mut Board, body: &str, mode: u8, md5: &str, unix_now: i64) -> Option<()> {
    let lines: Vec<&str> = body.split('\n').collect();
    let head: Vec<&str> = lines[0].split('|').collect();
    head.get(1)?;
    b.status = match head[0] {
        "-1" => 1,
        "0" => 2,
        "1" => 0,
        "3" => 5,
        "4" => 6,
        "5" => 7,
        _ => 4,
    };
    (b.update, b.has_status) = (head[0] == "1", true);
    if head.len() > 2 {
        b.ids = Some((
            head[2].parse().unwrap_or(0),
            head.get(3)?.parse().unwrap_or(0),
        ));
        b.total = head.get(4)?.parse().unwrap_or(0);
        b.licence = head.get(6).map(|l| l.to_string());
        b.lazer_only = head.get(7).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    }
    if lines.len() > 1 && !lines[1].is_empty() {
        // the online offset, display title and rating (stable never shows the rating, but a malformed one fails the reply)
        b.offset = Some(lines[1].trim().parse::<i32>().ok()?);
        b.title = Some(lines.get(2)?.replace('|', "\n"));
        lines.get(3)?.trim().parse::<f32>().ok()?;
    }
    if lines.len() > 4 {
        if !lines[4].is_empty() {
            b.personal = Some(entry(lines[4], mode, md5, unix_now)?)
        }
        for l in lines[5..].iter().take_while(|l| !l.is_empty()) {
            let e = entry(l, mode, md5, unix_now)?;
            if let Some(i) = b
                .scores
                .iter()
                .position(|s| s.score.player == e.score.player)
            {
                if b.scores[i].rank > 0 {
                    continue;
                }
                b.scores.remove(i);
            }
            b.scores.push(e);
        }
        b.scores.sort_by(|a, c| {
            c.score
                .score
                .cmp(&a.score.score)
                .then(a.score.timestamp_ticks.cmp(&c.score.timestamp_ticks))
                .then(a.score.online_id.cmp(&c.score.online_id))
        });
    }
    Some(())
}

fn entry(line: &str, mode: u8, md5: &str, unix_now: i64) -> Option<Entry> {
    let f: Vec<&str> = line.split('|').collect();
    let n = |i: usize| {
        f.get(i)
            .and_then(|v| v.trim().parse::<u16>().ok())
            .map(|v| v as i16)
    };
    // dates before 1990-05-31 (and unreadable ones) are now
    let date = f
        .get(14)?
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|&d| d >= 644_112_000)
        .unwrap_or(unix_now);
    let score = osm_db::Score {
        mode,
        beatmap_md5: md5.into(),
        online_id: f.first()?.trim().parse().ok()?,
        player: f.get(1)?.to_string(),
        score: f.get(2)?.trim().parse().ok()?,
        max_combo: n(3)?,
        n50: n(4)?,
        n100: n(5)?,
        n300: n(6)?,
        miss: n(7)?,
        katu: n(8)?,
        geki: n(9)?,
        perfect: *f.get(10)? == "1",
        mods: f.get(11)?.trim().parse().ok()?,
        timestamp_ticks: date * 10_000_000 + EPOCH_TICKS,
        ..Default::default()
    };
    let user_id = f.get(12)?.trim().parse().ok()?;
    let rank = match *f.get(13)? {
        "" => 0,
        r => r.trim().parse().ok()?,
    };
    Some(Entry {
        score,
        user_id,
        rank,
        has_replay: *f.get(15)? == "1",
    })
}

/// An online leaderboard request: its token, map (MD5, mode) and .osu file, ranking type, query, when it goes out (session ms) and
/// whether it has.
#[derive(Clone, Debug)]
pub struct Pending {
    pub token: u64,
    pub map: (String, u8),
    pub path: std::path::PathBuf,
    pub rank: String,
    pub query: String,
    pub at: f64,
    pub sent: bool,
}

/// The session's online leaderboards (stable keeps them on the beatmaps): every map's last reply by (MD5, mode), the requests waiting
/// for their delay or reply (times on the game clock), and the leaderboard avatars by user id (None: asked for).
#[derive(Default)]
pub struct Session {
    pub boards: std::collections::HashMap<(String, u8), Board>,
    pending: Vec<Pending>,
    token: u64,
    pub avatars: std::collections::HashMap<i32, Option<std::sync::Arc<osm_assets::Image>>>,
}

impl Session {
    /// A request for `map` is waiting or out.
    pub fn retrieving(&self, map: &(String, u8)) -> bool {
        self.pending.iter().any(|p| &p.map == map)
    }

    /// Asks for `map`'s leaderboard at `at`: its board is emptied (kept as `rank`'s) and a waiting or running request for it is dropped.
    pub fn request(
        &mut self,
        map: (String, u8),
        path: std::path::PathBuf,
        rank: &str,
        query: String,
        at: f64,
    ) {
        self.pending.retain(|p| p.map != map);
        self.token += 1;
        self.boards.insert(
            map.clone(),
            Board {
                rank: rank.into(),
                ..Default::default()
            },
        );
        self.pending.push(Pending {
            token: self.token,
            map,
            path,
            rank: rank.into(),
            query,
            at,
            sent: false,
        });
    }

    /// The request to send now (token, query): one whose delay is over, unless a newer one was made since (then it's dropped).
    pub fn due(&mut self, now: f64) -> Option<(u64, String)> {
        let latest = self.token;
        self.pending
            .retain(|p| p.sent || now < p.at || p.token == latest);
        let p = self.pending.iter_mut().find(|p| !p.sent && now >= p.at)?;
        p.sent = true;
        Some((p.token, p.query.clone()))
    }

    /// Request `token`'s reply (None: it failed): kept as its map's board. Returns the request and whether the reply read fully; None
    /// for a request that was dropped or failed.
    pub fn reply(
        &mut self,
        token: u64,
        body: Option<&str>,
        unix_now: i64,
    ) -> Option<(Pending, bool)> {
        let i = self
            .pending
            .iter()
            .position(|p| p.token == token && p.sent)?;
        let p = self.pending.remove(i);
        let (board, ok) = match parse(body?, &p.rank, p.map.1, &p.map.0, unix_now) {
            Ok(b) => (b, true),
            Err(b) => (*b, false),
        };
        self.boards.insert(p.map.clone(), board);
        Some((p, ok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_reply() {
        let body = "2|false|123|45|1000|0||false\n0\n[bold:0,size:20]A|B\n9.1\n\
            7|me|500|10|0|1|9|0|0|1|0|8|3|12|1700000000|1\n\
            1|bob|900|20|0|0|10|0|0|2|1|0|5|1|1700000000|0\n\
            2|amy|900|20|0|0|10|0|0|2|1|0|6|2|1600000000|1\n\
            3|bob|100|1|0|0|1|0|0|0|0|0|5||1|0\n\n";
        let b = parse(body, "Top", 0, "m", 0).unwrap();
        assert_eq!(
            (b.status, b.update, b.total, b.lazer_only, b.ids),
            (4, false, 1000, false, Some((123, 45)))
        );
        assert_eq!(
            (b.offset, b.title.as_deref()),
            (Some(0), Some("[bold:0,size:20]A\nB"))
        );
        let p = b.personal.unwrap();
        assert_eq!(
            (
                p.score.player.as_str(),
                p.rank,
                p.user_id,
                p.score.n300,
                p.score.mods,
                p.has_replay
            ),
            ("me", 12, 3, 9, 8, true)
        );
        assert_eq!(
            p.score.timestamp_ticks,
            1_700_000_000 * 10_000_000 + EPOCH_TICKS
        );
        // bob's unranked duplicate is dropped; equal scores: the older first
        assert_eq!(
            b.scores
                .iter()
                .map(|s| s.score.player.as_str())
                .collect::<Vec<_>>(),
            ["amy", "bob"]
        );
        assert_eq!(
            query("Friends", "m", "a b.osu", 3, 7, 64),
            "/web/osu-osz2-getscores.php?s=0&vv=4&v=3&c=m&f=a%20b.osu&m=3&i=7&mods=64&h=&a=0"
        );
    }

    /// Requests go out after their delay; a newer one drops a waiting one; a reply is kept as its map's board, a dropped one ignored.
    #[test]
    fn session_requests() {
        let mut s = Session::default();
        let a = ("a".to_string(), 0);
        s.request(a.clone(), "a.osu".into(), "Top", "qa".into(), 400.0);
        assert_eq!(s.due(399.0), None);
        s.request(("b".into(), 0), "b.osu".into(), "Top", "qb".into(), 500.0);
        // a's turn came, but b was asked for since: dropped
        assert_eq!(s.due(450.0), None);
        assert!(!s.retrieving(&a));
        let (t, q) = s.due(500.0).unwrap();
        assert_eq!(q, "qb");
        assert!(s.reply(t + 1, Some("2|false"), 0).is_none());
        let (p, ok) = s.reply(t, Some("2|false"), 0).unwrap();
        assert_eq!(
            (p.path.to_str(), ok, s.boards[&("b".to_string(), 0)].status),
            (Some("b.osu"), true, 4)
        );
    }

    #[test]
    fn statuses_and_bad_replies() {
        let st = |h: &str| parse(h, "Top", 0, "", 0).unwrap();
        assert_eq!(
            (
                st("-1|false").status,
                st("0|false").status,
                st("1|false").status,
                st("1|false").update,
                st("5|false").status
            ),
            (1, 2, 0, true, 7)
        );
        assert!(
            parse("2|false|1|2|3|0||True", "Top", 0, "", 0)
                .unwrap()
                .lazer_only
        );
        // no has-osz2 field, a short header, a bad offset, a bad score: errors (scores read before a bad one are kept)
        for bad in ["", "2", "2|false|1", "2|false\nx\n\n0\n"] {
            assert!(parse(bad, "Top", 0, "", 0).is_err(), "{bad:?}")
        }
        let e = parse(
            "2|false\n\n\n\n\n1|a|5|1|0|0|1|0|0|0|0|0|1||1|0\nbad\n",
            "Top",
            0,
            "",
            0,
        )
        .unwrap_err();
        assert_eq!(e.scores.len(), 1);
    }
}
