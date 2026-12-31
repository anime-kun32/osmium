//! Multiplayer's side of the bancho protocol: a match as the server sends it (stable's `bMatch`), score frames sent during a match
//! (`bScoreFrame`), the packet ids, and the match state the lobby / match setup / versus play screens share.
use crate::bancho::{write_str, Reader};
use osm_db::ScoreFrame;

/// Slots in a match.
pub const SLOTS: usize = 16;

/// Client → server match packets.
pub mod out {
    pub const LOBBY_PART: u16 = 29;
    pub const LOBBY_JOIN: u16 = 30;
    /// a new match (`Match`)
    pub const CREATE: u16 = 31;
    /// join a match: id i32, password string
    pub const JOIN: u16 = 32;
    pub const PART: u16 = 33;
    /// move to slot (i32)
    pub const CHANGE_SLOT: u16 = 38;
    pub const READY: u16 = 39;
    /// lock / unlock a slot (i32), host only
    pub const LOCK: u16 = 40;
    /// the host's new settings (`Match`)
    pub const SETTINGS: u16 = 41;
    pub const START: u16 = 44;
    /// the latest score frame during a match
    pub const SCORE_UPDATE: u16 = 47;
    pub const COMPLETE: u16 = 49;
    /// own mods (i32)
    pub const CHANGE_MODS: u16 = 51;
    pub const LOAD_COMPLETE: u16 = 52;
    pub const NO_BEATMAP: u16 = 54;
    pub const NOT_READY: u16 = 55;
    pub const FAILED: u16 = 56;
    pub const HAS_BEATMAP: u16 = 59;
    pub const SKIP: u16 = 60;
    /// give the host to slot (i32)
    pub const TRANSFER_HOST: u16 = 70;
    pub const CHANGE_TEAM: u16 = 77;
    /// a user (i32) to invite
    pub const INVITE: u16 = 87;
    /// the new password (`Match`)
    pub const CHANGE_PASSWORD: u16 = 90;
}

/// Server → client match packets.
pub mod inc {
    pub const UPDATE: u16 = 26;
    pub const NEW: u16 = 27;
    pub const DISBAND: u16 = 28;
    pub const JOIN_SUCCESS: u16 = 36;
    pub const JOIN_FAIL: u16 = 37;
    pub const START: u16 = 46;
    pub const SCORE_UPDATE: u16 = 48;
    pub const TRANSFER_HOST: u16 = 50;
    pub const ALL_LOADED: u16 = 53;
    pub const PLAYER_FAILED: u16 = 57;
    pub const COMPLETE: u16 = 58;
    pub const SKIP: u16 = 61;
    pub const PLAYER_SKIPPED: u16 = 81;
    pub const PASSWORD: u16 = 91;
    pub const ABORT: u16 = 106;
}

/// Slot states (stable's `SlotStatus` flags).
pub mod slot {
    pub const OPEN: u8 = 1;
    pub const LOCKED: u8 = 2;
    pub const NOT_READY: u8 = 4;
    pub const READY: u8 = 8;
    pub const NO_MAP: u8 = 0x10;
    pub const PLAYING: u8 = 0x20;
    pub const COMPLETE: u8 = 0x40;
    pub const HAS_PLAYER: u8 = NOT_READY | READY | NO_MAP | PLAYING | COMPLETE;
    pub const QUIT: u8 = 0x80;
}

/// Teams (stable's `SlotTeams`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Team {
    #[default]
    Neutral,
    Blue,
    Red,
}

impl Team {
    fn from(b: u8) -> Self {
        match b {
            1 => Team::Blue,
            2 => Team::Red,
            _ => Team::Neutral,
        }
    }
}

/// How players compete (stable's `MatchTeamTypes`).
pub mod team_type {
    pub const HEAD_TO_HEAD: u8 = 0;
    pub const TAG_COOP: u8 = 1;
    pub const TEAM_VS: u8 = 2;
    pub const TAG_TEAM_VS: u8 = 3;
}
/// What wins (stable's `MatchScoringTypes`).
pub mod scoring {
    pub const SCORE: u8 = 0;
    pub const ACCURACY: u8 = 1;
    pub const COMBO: u8 = 2;
    pub const SCORE_V2: u8 = 3;
}
/// `specialModes` flag: every player picks their own mods.
pub const FREE_MOD: u8 = 1;
/// Mods a player may pick for themselves with Free Mods (stable's `Mods.FreeModAllowed`).
pub const FREE_MOD_ALLOWED: i32 = {
    use crate::modselect as m;
    m::NF
        | m::EZ
        | m::HD
        | m::HR
        | m::SD
        | m::FL
        | m::RX
        | m::AP
        | m::SO
        | m::PF
        | m::FI
        | m::KEY_MOD
};

/// A match (stable's `bMatch`). The password is `None` without one; a password the server hid comes as an empty string.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub id: i32,
    pub in_progress: bool,
    pub match_type: u8,
    pub mods: u32,
    pub name: String,
    pub password: Option<String>,
    pub beatmap_name: String,
    pub beatmap_id: i32,
    pub beatmap_md5: String,
    pub status: [u8; SLOTS],
    pub team: [Team; SLOTS],
    pub user: [i32; SLOTS],
    pub slot_mods: [u32; SLOTS],
    pub host: i32,
    pub mode: u8,
    pub scoring: u8,
    pub team_type: u8,
    pub special: u8,
    pub seed: i32,
}

impl Match {
    /// A new match as the create dialog makes it (stable's `bMatch` constructor): the first `slots` open, the rest locked; the
    /// name cut to 50 characters.
    pub fn new(
        name: &str,
        password: Option<String>,
        slots: usize,
        beatmap: (&str, &str, i32),
        mods: u32,
        host: i32,
        mode: u8,
    ) -> Self {
        let mut status = [slot::LOCKED; SLOTS];
        status[..slots.min(SLOTS)].fill(slot::OPEN);
        Self {
            id: 0,
            in_progress: false,
            match_type: 0,
            mods,
            name: name.chars().take(50).collect(),
            password,
            beatmap_name: beatmap.0.into(),
            beatmap_md5: beatmap.1.into(),
            beatmap_id: beatmap.2,
            status,
            team: [Team::Neutral; SLOTS],
            user: [-1; SLOTS],
            slot_mods: [0; SLOTS],
            host,
            mode,
            scoring: scoring::SCORE,
            team_type: team_type::HEAD_TO_HEAD,
            special: 0,
            seed: 0,
        }
    }

    pub fn read(r: &mut Reader) -> Option<Self> {
        let id = r.u16()? as i32;
        let (in_progress, match_type, mods) = (r.u8()? != 0, r.u8()?, r.u32()?);
        let name: String = r.str()?.chars().take(50).collect();
        let password = r.opt_str()?;
        let (beatmap_name, beatmap_id, beatmap_md5) = (r.str()?, r.i32()?, r.str()?);
        let mut m = Self {
            id,
            in_progress,
            match_type,
            mods,
            name,
            password,
            beatmap_name,
            beatmap_id,
            beatmap_md5,
            status: [0; SLOTS],
            team: [Team::Neutral; SLOTS],
            user: [-1; SLOTS],
            slot_mods: [0; SLOTS],
            host: 0,
            mode: 0,
            scoring: 0,
            team_type: 0,
            special: 0,
            seed: 0,
        };
        for s in &mut m.status {
            *s = r.u8()?
        }
        for t in &mut m.team {
            *t = Team::from(r.u8()?)
        }
        for i in 0..SLOTS {
            if m.status[i] & slot::HAS_PLAYER != 0 {
                m.user[i] = r.i32()?
            }
        }
        (m.host, m.mode, m.scoring, m.team_type, m.special) =
            (r.i32()?, r.u8()?.min(3), r.u8()?, r.u8()?, r.u8()?);
        if m.special & FREE_MOD != 0 {
            for s in &mut m.slot_mods {
                *s = r.u32()?
            }
        }
        m.seed = r.i32()?;
        Some(m)
    }

    pub fn write(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(&(self.id as i16).to_le_bytes());
        v.push(self.in_progress as u8);
        v.push(self.match_type);
        v.extend_from_slice(&self.mods.to_le_bytes());
        write_str(v, &self.name);
        match &self.password {
            Some(p) => write_str(v, p),
            None => v.push(0),
        }
        write_str(v, &self.beatmap_name);
        v.extend_from_slice(&self.beatmap_id.to_le_bytes());
        write_str(v, &self.beatmap_md5);
        v.extend_from_slice(&self.status);
        v.extend(self.team.iter().map(|&t| t as u8));
        for i in 0..SLOTS {
            if self.status[i] & slot::HAS_PLAYER != 0 {
                v.extend_from_slice(&self.user[i].to_le_bytes())
            }
        }
        v.extend_from_slice(&self.host.to_le_bytes());
        v.extend_from_slice(&[self.mode, self.scoring, self.team_type, self.special]);
        if self.special & FREE_MOD != 0 {
            for m in self.slot_mods {
                v.extend_from_slice(&m.to_le_bytes())
            }
        }
        v.extend_from_slice(&self.seed.to_le_bytes());
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut v = vec![];
        self.write(&mut v);
        v
    }

    pub fn password_required(&self) -> bool {
        self.password.is_some()
    }
    fn count(&self, f: impl Fn(u8) -> bool) -> usize {
        self.status.iter().filter(|&&s| f(s)).count()
    }
    pub fn used(&self) -> usize {
        self.count(|s| s & slot::HAS_PLAYER != 0)
    }
    pub fn playing(&self) -> usize {
        self.count(|s| s & slot::PLAYING != 0)
    }
    /// slots not locked
    pub fn open(&self) -> usize {
        self.count(|s| s != slot::LOCKED)
    }
    pub fn free(&self) -> usize {
        self.count(|s| s == slot::OPEN)
    }
    pub fn ready(&self) -> usize {
        self.count(|s| s == slot::READY)
    }
    pub fn team_mode(&self) -> bool {
        matches!(self.team_type, team_type::TEAM_VS | team_type::TAG_TEAM_VS)
    }
    /// Not a team mode, or players (with the map) on two different teams.
    pub fn valid_teams(&self) -> bool {
        if !self.team_mode() {
            return true;
        }
        let mut first = None;
        for i in 0..SLOTS {
            if self.status[i] & slot::HAS_PLAYER != 0 && self.status[i] & slot::NO_MAP == 0 {
                match first {
                    None => first = Some(self.team[i]),
                    Some(t) if t != self.team[i] => return true,
                    _ => {}
                }
            }
        }
        false
    }
    /// any of slots 9..16 isn't locked
    pub fn above_eight(&self) -> bool {
        self.status[8..].iter().any(|&s| s != slot::LOCKED)
    }
    /// The slot holding this user.
    pub fn slot_of(&self, user: i32) -> Option<usize> {
        self.user.iter().position(|&u| u == user)
    }
}

/// A score frame as bancho sends it (`bScoreFrame`, the ghost file's frame layout with the slot id in the id byte).
pub fn read_score_frame(r: &mut Reader) -> Option<(u8, ScoreFrame)> {
    let time = r.i32()?;
    let id = r.u8()?;
    let mut c = [0u16; 6];
    for v in &mut c {
        *v = r.u16()?
    }
    let (score, max_combo, combo, perfect, hp) =
        (r.i32()?, r.u16()?, r.u16()?, r.u8()? != 0, r.u8()?);
    let tag = r.u8()?;
    let v2 = if r.u8()? != 0 {
        Some((r.f64()?, r.f64()?))
    } else {
        None
    };
    Some((
        id,
        ScoreFrame {
            time,
            n300: c[0],
            n100: c[1],
            n50: c[2],
            geki: c[3],
            katu: c[4],
            miss: c[5],
            score,
            max_combo,
            combo,
            perfect,
            hp: if hp == 254 { 0 } else { hp },
            pass: hp != 254,
            v2,
            tag,
        },
    ))
}

pub fn write_score_frame(id: u8, f: &ScoreFrame) -> Vec<u8> {
    let mut v = osm_db::write_ghosts(0, std::slice::from_ref(f))[8..].to_vec();
    v[4] = id;
    v
}

/// A decoded match packet from the server.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// a match was made or changed (`NEW` / `UPDATE`)
    Match(Match),
    Disband(i32),
    JoinSuccess(Match),
    JoinFail,
    Start(Match),
    Score(u8, ScoreFrame),
    TransferHost,
    AllLoaded,
    PlayerFailed(i32),
    PlayerSkipped(i32),
    Complete,
    Skip,
    /// the match's password (None: a null string)
    Password(Option<String>),
    Abort,
    /// (not a packet) a player left during the play: their slot
    PlayerLeft(u8),
}

pub fn decode(id: u16, payload: &[u8]) -> Option<Incoming> {
    let mut r = Reader::new(payload);
    Some(match id {
        inc::UPDATE | inc::NEW => Incoming::Match(Match::read(&mut r)?),
        inc::DISBAND => Incoming::Disband(r.i32()?),
        inc::JOIN_SUCCESS => Incoming::JoinSuccess(Match::read(&mut r)?),
        inc::JOIN_FAIL => Incoming::JoinFail,
        inc::START => Incoming::Start(Match::read(&mut r)?),
        inc::SCORE_UPDATE => {
            let (s, f) = read_score_frame(&mut r)?;
            Incoming::Score(s, f)
        }
        inc::TRANSFER_HOST => Incoming::TransferHost,
        inc::ALL_LOADED => Incoming::AllLoaded,
        inc::PLAYER_FAILED => Incoming::PlayerFailed(r.i32()?),
        inc::PLAYER_SKIPPED => Incoming::PlayerSkipped(r.i32()?),
        inc::COMPLETE => Incoming::Complete,
        inc::SKIP => Incoming::Skip,
        inc::PASSWORD => Incoming::Password(r.opt_str()?),
        inc::ABORT => Incoming::Abort,
        _ => return None,
    })
}

/// `bMatchJoin`: the match id, then the password.
pub fn join(id: i32, password: &str) -> Vec<u8> {
    let mut v = id.to_le_bytes().to_vec();
    write_str(&mut v, password);
    v
}

/// Where the user is in multiplayer (stable's `LobbyStatus`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    None,
    Lobby,
    Joining,
    Creating,
    Setup,
    Playing,
}

/// A text for the game: a localisation key, or literal text (stable's hard-coded English).
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Key(&'static str),
    Lit(String),
}

/// What the session asks of the game.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Send(u16, Vec<u8>),
    Sound(&'static str),
    /// stable's `ShowMessageMassive`: the centre message (ms)
    Massive(Text, f64),
    /// the centre message goes (`ClearMessageMassive`)
    ClearMassive,
    /// a notification (colour; None: the default red), ms
    Notify(Text, Option<[u8; 3]>, f64),
    /// a user joined / left the match (stable names them: "{name} joined the game.")
    Joined(i32),
    Left(i32),
    /// the match settings changed: the own mods are the match's (+ the free mods of the own slot)
    SyncMods,
    /// the selected mods go back to none (leaving a match)
    ClearMods,
    /// the password dialog for this match
    AskPassword(Match),
    /// change screens
    ToSetup,
    ToLobby,
    ToMenu,
    StartPlay,
}

/// A match play's own state (stable's versus Player): load / skip / fail / finish handshakes with the server, the score frames sent.
#[derive(Debug, Default)]
pub struct Versus {
    /// the bar emptied (and hasn't refilled to 190 yet): frames say "not passing"
    pub failed: bool,
    /// asked to skip; skips the server granted that were used
    skip_requested: bool,
    skips_used: u32,
    /// Esc once: the next one leaves
    confirm: bool,
    /// passed, waiting for the others (`MultiPass`)
    pub pass: bool,
    complete_sent: bool,
    started: bool,
    /// team VS: the own team has all failed (the play then fails for real: stable's `ContinuousPlay` off)
    pub team_out: bool,
    /// the latest score frame not sent yet, and when one last went (game ms)
    pending: Option<ScoreFrame>,
    last_send: f64,
}

/// What Esc does in a match play (stable's versus `exit`).
#[derive(Debug, PartialEq)]
pub enum Exit {
    Stay,
    ToSetup,
    ToLobby,
}

impl Versus {
    /// The play starts (stable's `OnLoadStart`): waiting for the others unless they all loaded already.
    pub fn new(s: &Session) -> (Self, Vec<Effect>) {
        let fx = if s.all_loaded {
            vec![]
        } else {
            vec![Effect::Massive(
                Text::Key("PlayerVs_WaitingForPlayers"),
                300000.0,
            )]
        };
        (Self::default(), fx)
    }

    /// The map loaded (`OnLoadComplete`).
    pub fn loaded(&self) -> Vec<Effect> {
        vec![Effect::Send(out::LOAD_COMPLETE, vec![])]
    }

    /// Every update: the play may start once all players loaded (the wait message goes then); a pending score frame goes out at most
    /// every 400 ms. Returns whether the play may run.
    pub fn update(&mut self, s: &Session, now: f64, fx: &mut Vec<Effect>) -> bool {
        if !s.all_loaded {
            return false;
        }
        if !std::mem::replace(&mut self.started, true) {
            fx.push(Effect::ClearMassive)
        }
        self.send_score(now, false, fx);
        true
    }

    /// The score changed (`OnScoreChanged`): the frame (passing unless failed) waits for `update`.
    pub fn score(&mut self, mut f: ScoreFrame, now: f64, fx: &mut Vec<Effect>) {
        f.pass = !self.failed;
        if self.failed {
            f.hp = 254
        }
        self.pending = Some(f);
        self.send_score(now, false, fx);
    }

    fn send_score(&mut self, now: f64, force: bool, fx: &mut Vec<Effect>) {
        if self.pending.is_none() || (now - self.last_send < 400.0 && !force) {
            return;
        }
        let f = self.pending.take().unwrap();
        self.last_send = now;
        fx.push(Effect::Send(out::SCORE_UPDATE, write_score_frame(0, &f)));
    }

    /// The bar emptied with no Easy lives left (continuous play, not No Fail): the first time the player is told and the server
    /// hears of it. `hp` (0..200) refilling to 190 recovers (`Recover`).
    pub fn hp(&mut self, emptied: bool, hp: f64, fx: &mut Vec<Effect>) {
        if self.failed && hp >= 190.0 {
            self.failed = false
        }
        if emptied && !self.failed {
            self.failed = true;
            fx.push(Effect::Massive(
                Text::Key("PlayerVs_FailedButKeepGoing"),
                3000.0,
            ));
            fx.push(Effect::Send(out::FAILED, vec![]));
        }
    }

    /// The skip key / button (`DoSkip`): with a skip granted by the server it happens; otherwise the first press (before the skip
    /// boundary, while playing) asks for one. True: skip now.
    pub fn skip(&mut self, s: &Session, can_ask: bool, fx: &mut Vec<Effect>) -> bool {
        if s.skips > self.skips_used {
            self.skips_used = s.skips;
            self.skip_requested = false;
            fx.push(Effect::ClearMassive);
            return true;
        }
        if !self.skip_requested && can_ask {
            self.skip_requested = true;
            fx.push(Effect::Massive(Text::Key("PlayerVs_SkipRequest"), 2000.0));
            fx.push(Effect::Send(out::SKIP, vec![]));
        }
        false
    }

    /// Team VS, a player failed and with them their whole team (`MultiRulesetTeamVs.HandlePlayerFailed`). The own team (`ours`): unless
    /// No Fail, FAILED and the completion go out and the play is to fail for real (`OnFailableHp`), returns Some(false). The other team:
    /// the completion goes out and the play ends to the results, Some(true).
    pub fn whole_team_failed(
        &mut self,
        ours: bool,
        no_fail: bool,
        now: f64,
        fx: &mut Vec<Effect>,
    ) -> Option<bool> {
        if !ours {
            fx.push(Effect::Send(out::COMPLETE, vec![]));
            return Some(true);
        }
        if no_fail || std::mem::replace(&mut self.team_out, true) {
            return None;
        }
        fx.push(Effect::Send(out::FAILED, vec![]));
        self.complete(now, fx);
        Some(false)
    }

    /// The play failed for real (team VS's `OnFail`): the completion goes out (again) and the play ends to the results.
    pub fn failed_out(&self, fx: &mut Vec<Effect>) {
        fx.push(Effect::Send(out::COMPLETE, vec![]))
    }

    /// A skip the server granted since the last update (stable's queued skip runs on the next update).
    pub fn granted(&self, s: &Session) -> bool {
        s.skips > self.skips_used
    }

    /// `SendMapComplete`: the last score frame, then (once) the completion.
    pub fn complete(&mut self, now: f64, fx: &mut Vec<Effect>) {
        self.send_score(now, true, fx);
        if !std::mem::replace(&mut self.complete_sent, true) {
            fx.push(Effect::Send(out::COMPLETE, vec![]))
        }
    }

    /// Esc (`TogglePause` → `exit`): with fewer than two players left in the match the play ends to match setup; otherwise the
    /// second press (or any before the map loaded) leaves the match; the first one says so.
    pub fn esc(&mut self, s: &mut Session, loaded: bool, now: f64, fx: &mut Vec<Effect>) -> Exit {
        let left = s.current.as_ref().map_or(0, |m| {
            m.status
                .iter()
                .filter(|&&st| st & (slot::READY | slot::PLAYING | slot::COMPLETE) != 0)
                .count()
        });
        let exit = if left < 2 {
            self.complete(now, fx);
            Exit::ToSetup
        } else if self.confirm || !loaded {
            s.leave_game(true, fx);
            Exit::ToLobby
        } else {
            fx.push(Effect::Notify(
                Text::Key("PlayerVs_MultiplayerExit"),
                None,
                0.0,
            ));
            self.confirm = true;
            Exit::Stay
        };
        if exit != Exit::Stay {
            fx.push(Effect::ClearMassive)
        }
        exit
    }

    /// The play passed (`GotoRanking`): once every player finished, true (to the results); before that, the completion goes out and
    /// the player waits.
    pub fn passed(&mut self, s: &Session, now: f64, fx: &mut Vec<Effect>) -> bool {
        if s.all_completed {
            return true;
        }
        if !std::mem::replace(&mut self.pass, true) {
            self.complete(now, fx);
            fx.push(Effect::Massive(
                Text::Key("PlayerVs_WaitingForFinish"),
                300000.0,
            ));
        }
        false
    }
}

/// One match in the lobby list, in the order it first arrived (stable's `displayOrder`).
#[derive(Clone, Debug)]
pub struct Listed {
    pub m: Match,
    pub order: u64,
}

/// Multiplayer's shared state (stable's `Lobby` / `MatchSetup` / `PlayerVs` statics).
#[derive(Default)]
pub struct Session {
    pub status: Status,
    /// the lobby's match list (kept sorted by arrival)
    pub matches: Vec<Listed>,
    /// the match the user is in (or joining / creating); its password as typed
    pub current: Option<Match>,
    pub is_host: bool,
    /// the lobby list changed (stable's `LobbyUpdatePending`)
    pub lobby_dirty: bool,
    /// match setup: the match changed / its map / its host (`UpdatePending`, `SongChangePending`, `HostChangePending`)
    pub setup_dirty: bool,
    pub song_dirty: bool,
    pub host_dirty: bool,
    /// the user has the match's map (match setup decides)
    pub has_song: bool,
    /// the lobby screen is the current one
    pub in_lobby_screen: bool,
    /// the lobby was joined (`Lobby.Joined`)
    joined: bool,
    pending_password: Option<String>,
    /// matches Quick Join picked lately (skipped next time)
    quick_ignored: Vec<i32>,
    order: u64,
    /// match play: every player loaded / finished, skips the server granted, and the packets for the play screen
    pub all_loaded: bool,
    pub all_completed: bool,
    pub skips: u32,
    pub play_events: Vec<Incoming>,
    /// the match ruleset's random seed (stable's `Player.Seed`)
    pub seed: i32,
    /// the own objects' colour in a tag match (match setup's combo colour; None: the usual combo colours); kept for the session
    pub tag_colour: Option<[u8; 3]>,
}

impl Session {
    /// A packet from the server.
    pub fn incoming(&mut self, p: Incoming, playing: bool, me: i32) -> Vec<Effect> {
        let mut fx = vec![];
        let playing = playing && self.status == Status::Playing;
        match p {
            Incoming::Match(m) => self.incoming_match(m, me, &mut fx),
            Incoming::Disband(id) => {
                if self.current.as_ref().is_some_and(|c| c.id == id) {
                    self.leave_game(true, &mut fx)
                }
                self.matches.retain(|l| l.m.id != id);
                self.lobby_dirty = true;
            }
            Incoming::JoinSuccess(m) => {
                let m = self.keep_password(m);
                self.current = Some(m);
                self.join_success(&mut fx)
            }
            Incoming::JoinFail => {
                self.current = None;
                fx.push(Effect::Massive(Text::Key("Lobby_Join_Fail"), 2000.0));
                fx.push(Effect::Sound("match-leave"));
                self.status = if self.in_lobby_screen {
                    Status::Lobby
                } else {
                    Status::None
                };
            }
            Incoming::Start(m) => {
                let m = self.keep_password(m);
                self.start(m, &mut fx)
            }
            Incoming::TransferHost => {
                (self.is_host, self.setup_dirty, self.host_dirty) = (true, true, true);
                fx.push(Effect::Notify(
                    Text::Key("MatchSetup_BecameHost"),
                    Some([154, 205, 50]),
                    6000.0,
                ));
                fx.push(Effect::Sound("match-confirm"));
            }
            Incoming::Password(pw) => {
                if let Some(c) = &mut self.current {
                    c.password = pw
                }
            }
            Incoming::AllLoaded => {
                if playing {
                    self.all_loaded = true
                }
            }
            Incoming::Complete => {
                if playing {
                    self.all_completed = true;
                    self.play_events.push(Incoming::Complete)
                }
            }
            Incoming::Skip => {
                if playing {
                    self.skips += 1;
                    self.play_events.push(Incoming::Skip)
                }
            }
            p @ (Incoming::Score(..)
            | Incoming::PlayerFailed(_)
            | Incoming::PlayerSkipped(_)
            | Incoming::Abort
            | Incoming::PlayerLeft(_)) => {
                if playing {
                    self.play_events.push(p)
                }
            }
        }
        fx
    }

    /// A password the server doesn't send back stays as typed (stable's `transferExistingMatchPassword`).
    fn keep_password(&self, mut m: Match) -> Match {
        m.password = self
            .current
            .as_ref()
            .and_then(|c| c.password.clone())
            .or_else(|| self.pending_password.clone());
        m
    }

    fn incoming_match(&mut self, m: Match, me: i32, fx: &mut Vec<Effect>) {
        if self
            .current
            .as_ref()
            .is_some_and(|c| c.id == m.id || (c.id < 0 && m.host == c.host))
        {
            self.setup_incoming(m.clone(), me, fx)
        }
        match self.matches.iter_mut().find(|l| l.m.id == m.id) {
            Some(l) => l.m = m,
            None => {
                self.order += 1;
                self.matches.push(Listed {
                    m,
                    order: self.order,
                })
            }
        }
        self.lobby_dirty = true;
    }

    /// stable's `MatchSetup.IncomingMatch`: who joined / left (by slot changes), the seed, then the new state.
    fn setup_incoming(&mut self, mut new: Match, me: i32, fx: &mut Vec<Effect>) {
        let Some(old) = &self.current else { return };
        if new.in_progress && self.status == Status::Playing {
            // (no notification here: the board marks them "[Quit]")
            for i in 0..SLOTS {
                if old.user[i] >= 0 && new.user[i] < 0 {
                    self.play_events.push(Incoming::PlayerLeft(i as u8))
                }
            }
        } else {
            for i in 0..SLOTS {
                if new.user[i] == old.user[i] {
                    continue;
                }
                if new.user[i] == -1 {
                    if !new.user.contains(&old.user[i]) {
                        fx.push(Effect::Left(old.user[i]));
                        fx.push(Effect::Sound("match-leave"))
                    }
                } else if !old.user.contains(&new.user[i]) && new.user[i] != me {
                    fx.push(Effect::Joined(new.user[i]));
                    fx.push(Effect::Sound("match-join"));
                }
            }
        }
        if new.beatmap_md5 != old.beatmap_md5 {
            self.song_dirty = true
        }
        if !self.is_host {
            self.seed = new.seed
        }
        new.password = old.password.clone();
        self.current = Some(new);
        self.setup_dirty = true;
    }

    fn join_success(&mut self, fx: &mut Vec<Effect>) {
        fx.push(Effect::Sound("match-join"));
        match self.status {
            Status::Creating => (self.is_host, self.status) = (true, Status::Setup),
            Status::Joining => (self.is_host, self.status) = (false, Status::Setup),
            _ => {}
        }
        fx.push(Effect::ToSetup);
    }

    fn start(&mut self, m: Match, fx: &mut Vec<Effect>) {
        self.current = Some(m);
        if !self.has_song {
            return self.leave_game(true, fx);
        }
        fx.push(Effect::SyncMods);
        fx.push(Effect::Sound("menuhit"));
        fx.push(Effect::Sound("match-start"));
        self.status = Status::Playing;
        (self.all_loaded, self.all_completed, self.skips) = (false, false, 0);
        self.play_events.clear();
        fx.push(Effect::StartPlay);
    }

    /// stable's `Lobby.JoinLobby`: the match list from the server, and the #lobby channel.
    pub fn join_lobby(&mut self) -> Vec<Effect> {
        if std::mem::replace(&mut self.joined, true) {
            return vec![];
        }
        self.matches.clear();
        self.status = Status::Lobby;
        self.lobby_dirty = true;
        vec![Effect::Send(out::LOBBY_JOIN, vec![])]
    }

    /// stable's `Lobby.LeaveLobby` (without the mode change). True: still in the lobby proper (the #lobby channel goes).
    pub fn leave_lobby(&mut self) -> (Vec<Effect>, bool) {
        if !std::mem::replace(&mut self.joined, false) {
            return (vec![], false);
        }
        self.matches.clear();
        let in_lobby = self.status == Status::Lobby;
        if in_lobby {
            self.status = Status::None
        }
        (vec![Effect::Send(out::LOBBY_PART, vec![])], in_lobby)
    }

    /// stable's `Lobby.JoinMatch(bMatch, password)`. A full match is said to be, then joined anyway (stable's own flow).
    pub fn join_match(&mut self, info: &Match, password: Option<String>) -> Vec<Effect> {
        let mut fx = vec![];
        if self.status == Status::Joining {
            return fx;
        }
        if info.open() <= info.used() || self.status != Status::Lobby {
            fx.push(Effect::Notify(Text::Key("Lobby_MatchFull"), None, 0.0));
            fx.push(Effect::Sound("match-leave"));
        } else if info.password_required() && password.as_deref().is_none_or(str::is_empty) {
            fx.push(Effect::AskPassword(info.clone()));
            return fx;
        }
        // stable copies the match without its id (0 until the server's answer, so its updates don't reach match setup yet) and
        // its password as `password + ""`: an empty one, never none
        let mut m = info.clone();
        m.id = 0;
        m.password = Some(
            password
                .clone()
                .or_else(|| info.password.clone())
                .unwrap_or_default(),
        );
        let pw = m.password.clone().unwrap_or_default();
        self.current = Some(m);
        self.pending_password = password;
        fx.push(Effect::Massive(Text::Key("Lobby_Join"), 1500.0));
        fx.push(Effect::Send(out::JOIN, join(info.id, &pw)));
        self.status = Status::Joining;
        fx
    }

    /// stable's `Lobby.JoinMatch(id, password)` (an invite link, Discord): the server is asked for the match by id.
    pub fn join_id(&mut self, id: i32, password: &str) -> Vec<Effect> {
        if self.status == Status::Joining {
            return vec![];
        }
        self.pending_password = Some(password.to_string());
        self.status = Status::Joining;
        vec![
            Effect::Massive(Text::Key("Lobby_Join"), 1500.0),
            Effect::Send(out::JOIN, join(id, password)),
        ]
    }

    /// The create dialog's Start Game: the new match goes to the server (id −1) and becomes the current one. A game without a
    /// password still sends an empty one, as stable's does (`null + ""`); a private history adds "//private".
    pub fn create(&mut self, mut m: Match, public_history: bool) -> Vec<Effect> {
        if self.status == Status::Creating {
            return vec![];
        }
        m.id = -1;
        m.password =
            Some(m.password.unwrap_or_default() + if public_history { "" } else { "//private" });
        m.seed = self.seed;
        self.status = Status::Creating;
        let b = m.bytes();
        self.current = Some(m);
        vec![
            Effect::Massive(Text::Lit("Creating game...".into()), 1600.0),
            Effect::Send(out::CREATE, b),
        ]
    }

    /// Match setup's settings packet (the host's changes): the match as it is now.
    fn send_settings(&self) -> Vec<Effect> {
        self.current
            .as_ref()
            .map_or(vec![], |m| vec![Effect::Send(out::SETTINGS, m.bytes())])
    }

    /// The Ready / Start / Not Ready button (`OnReady`); `tag_unsupported`: the map is a taiko / mania one in a tag mode.
    pub fn ready_click(&self, me: i32, tag_unsupported: bool) -> Vec<Effect> {
        let Some(m) = &self.current else {
            return vec![];
        };
        if tag_unsupported && matches!(m.team_type, team_type::TAG_COOP | team_type::TAG_TEAM_VS) {
            return vec![Effect::Massive(Text::Key("MatchSetup_NoTaikoCoop"), 3000.0)];
        }
        let Some(k) = m.slot_of(me) else {
            return vec![];
        };
        if m.status[k] == slot::NOT_READY {
            vec![Effect::Send(out::READY, vec![])]
        } else if self.is_host && m.ready() > 1 && m.valid_teams() {
            vec![Effect::Send(out::START, vec![])]
        } else if m.status[k] == slot::READY {
            vec![Effect::Send(out::NOT_READY, vec![])]
        } else {
            vec![]
        }
    }

    /// A slot was clicked (`clickSlot`): an open one is moved to; another player's opens the host's actions (`Some(slot)`) for the
    /// host. Locked slots do nothing.
    pub fn slot_click(&self, i: usize, me: i32) -> (Vec<Effect>, Option<usize>) {
        let Some(m) = &self.current else {
            return (vec![], None);
        };
        match m.status[i] {
            slot::LOCKED => (vec![], None),
            slot::OPEN => (
                if m.slot_of(me) != Some(i) {
                    vec![Effect::Send(
                        out::CHANGE_SLOT,
                        (i as i32).to_le_bytes().to_vec(),
                    )]
                } else {
                    vec![]
                },
                None,
            ),
            _ => (vec![], (self.is_host && m.user[i] != me).then_some(i)),
        }
    }

    /// The host locks / unlocks a slot (a player's: kicks them).
    pub fn lock_slot(&self, i: usize) -> Vec<Effect> {
        vec![Effect::Send(out::LOCK, (i as i32).to_le_bytes().to_vec())]
    }
    pub fn transfer_host(&self, i: usize) -> Vec<Effect> {
        vec![Effect::Send(
            out::TRANSFER_HOST,
            (i as i32).to_le_bytes().to_vec(),
        )]
    }
    pub fn change_team(&self) -> Vec<Effect> {
        vec![Effect::Send(out::CHANGE_TEAM, vec![])]
    }

    /// The game name was committed (an empty one keeps the old).
    pub fn set_name(&mut self, name: &str) -> Vec<Effect> {
        let Some(m) = &mut self.current else {
            return vec![];
        };
        if !name.is_empty() {
            m.name = name.to_string()
        }
        self.send_settings()
    }

    /// Team Mode (`gameTeamTypeDropdown_OnSelect`): tag modes play osu! (tag co-op scores by score).
    pub fn set_team_type(&mut self, t: u8) -> Vec<Effect> {
        let Some(m) = &mut self.current else {
            return vec![];
        };
        m.team_type = t;
        if matches!(t, team_type::TAG_COOP | team_type::TAG_TEAM_VS) {
            m.mode = 0;
            if t == team_type::TAG_COOP {
                m.scoring = scoring::SCORE
            }
        }
        self.send_settings()
    }

    pub fn set_scoring(&mut self, s: u8) -> Vec<Effect> {
        let Some(m) = &mut self.current else {
            return vec![];
        };
        m.scoring = s;
        self.send_settings()
    }

    /// Free Mods (`freeMods.OnCheckChanged`), unless the player is ready (`allowChangeMod`). Off: everyone's own mods go.
    pub fn set_free_mods(&mut self, on: bool, me: i32) -> Vec<Effect> {
        if let Some(fx) = self.cant_change_mods(me) {
            return fx;
        }
        let Some(m) = &mut self.current else {
            return vec![];
        };
        if on {
            m.special |= FREE_MOD
        } else {
            m.slot_mods = [0; SLOTS];
            m.special &= !FREE_MOD
        }
        self.send_settings()
    }

    /// `allowChangeMod`: a ready player can't (red notification, 1500 ms). Some: refused.
    pub fn cant_change_mods(&self, me: i32) -> Option<Vec<Effect>> {
        let m = self.current.as_ref()?;
        let Some(k) = m.slot_of(me) else {
            return Some(vec![]);
        };
        (m.status[k] == slot::READY).then(|| {
            vec![Effect::Notify(
                Text::Key("MatchSetup_CantChangeMod"),
                Some([255, 0, 0]),
                1500.0,
            )]
        })
    }

    /// The own mods changed in the mod select (`mods_Closed`): the server splits them into the match's and the slot's.
    pub fn mods_changed(&self, mods: i32) -> Vec<Effect> {
        vec![Effect::Send(out::CHANGE_MODS, mods.to_le_bytes().to_vec())]
    }

    /// `ChangeBeatmap`: the host picks a map (`changing`: the map is being changed, the match shows none until it's picked) or the
    /// current one differs from the match's (`map`: display title, MD5, beatmap id, play mode); a new map rolls a new seed (`now`).
    pub fn change_beatmap(
        &mut self,
        changing: bool,
        map: Option<(&str, &str, i32, u8)>,
        now: i32,
    ) -> Vec<Effect> {
        let host = self.is_host;
        let Some(m) = &mut self.current else {
            return vec![];
        };
        let mut reseed = false;
        if changing {
            (m.beatmap_name, m.beatmap_md5, m.beatmap_id) = (String::new(), String::new(), -1);
        } else if let Some((title, md5, id, mode)) = map.filter(|c| c.1 != m.beatmap_md5) {
            self.song_dirty = true;
            (m.beatmap_name, m.beatmap_md5, m.beatmap_id, m.mode) =
                (title.to_string(), md5.to_string(), id, mode);
            reseed = true;
        }
        // Random (a mod osmium doesn't have) would reseed on every send too
        if reseed && host {
            self.seed = now;
            m.seed = now
        }
        self.send_settings()
    }

    /// `UpdateSong`'s part for the server: whether the map is here (`HasBeatmap` once found again after `NoBeatmap`).
    pub fn song_found(&mut self, found: bool, me: i32) -> Vec<Effect> {
        self.has_song = found;
        let Some(m) = &self.current else {
            return vec![];
        };
        if !found {
            return vec![Effect::Send(out::NO_BEATMAP, vec![])];
        }
        if m.slot_of(me).is_some_and(|k| m.status[k] == slot::NO_MAP) {
            vec![Effect::Send(out::HAS_BEATMAP, vec![])]
        } else {
            vec![]
        }
    }

    /// The host's Change Password dialog closed with a new password (`//private` kept out of what it shows).
    pub fn set_password(&mut self, pw: &str) -> Vec<Effect> {
        let Some(m) = &mut self.current else {
            return vec![];
        };
        m.password = Some(pw.to_string());
        vec![Effect::Send(out::CHANGE_PASSWORD, m.bytes())]
    }

    /// stable's `MatchSetup.LeaveGame`.
    pub fn leave_game(&mut self, to_lobby: bool, fx: &mut Vec<Effect>) {
        if self.status == Status::Lobby {
            return;
        }
        self.status = Status::Lobby;
        fx.push(Effect::Send(out::PART, vec![]));
        fx.push(Effect::ClearMods);
        if to_lobby {
            fx.push(Effect::Sound("menuback"));
            fx.push(Effect::ToLobby)
        }
    }

    /// Quick Join: the open, unlocked, not running match (in the lobby's mode filter, −1 all) that scores best (`score`), skipping
    /// the last few picks; None: nothing to join.
    pub fn quick_join(&mut self, mode: i32, score: impl Fn(&Match) -> f32) -> Option<Match> {
        let mut list: Vec<(f32, &Match)> = self
            .matches
            .iter()
            .map(|l| &l.m)
            .filter(|m| {
                !m.password_required()
                    && !m.in_progress
                    && m.free() > 0
                    && (mode == -1 || m.mode as i32 == mode)
            })
            .map(|m| (score(m), m))
            .collect();
        if list.is_empty() {
            return None;
        }
        // (List.Sort is unstable; equal scores keep the list's order here)
        list.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let pick = match list
            .iter()
            .find(|(_, m)| !self.quick_ignored.contains(&m.id))
        {
            Some(&(_, m)) => {
                if self.quick_ignored.len() > 8 {
                    self.quick_ignored.remove(0);
                }
                m.clone()
            }
            None => {
                self.quick_ignored.clear();
                list[0].1.clone()
            }
        };
        self.quick_ignored.push(pick.id);
        Some(pick)
    }

    /// The disconnect (stable's `BanchoClient` drop): out of any match and the lobby.
    pub fn disconnected(&mut self) {
        self.status = Status::None;
        self.current = None;
        self.joined = false;
        self.matches.clear()
    }
}

/// Quick Join's score of a match (stable's `QuickJoinMatchComparer`): each player by rank closeness to yours (friends +0.1, same
/// country +0.05, negatives ×0.01), summed with falling weights 1, 1/2, 1/3..., plus how well the map's stars fit your pp (0.3 when
/// you don't have the map). `user(id)` = (rank, friend, country); `me` = (rank, country, recommended stars); `stars` = the map's
/// (stars for the match's mode and mods, < 0 not computed; the old "eyup" stars) when you have it.
pub fn quick_join_score(
    m: &Match,
    user: impl Fn(i32) -> Option<(i32, bool, u8)>,
    me: (i32, u8, f64),
    stars: Option<(f64, f64)>,
) -> f32 {
    let mut parts: Vec<f32> = m
        .user
        .iter()
        .filter(|&&id| id > 0)
        .filter_map(|&id| user(id))
        .map(|(rank, friend, country)| {
            let them = if rank != 0 { rank } else { 1000000 };
            let mine = if me.0 != 0 { me.0 } else { 1000000 };
            let d = mine - them;
            let span = if d > 0 {
                mine as f32 * 0.5
            } else {
                mine as f32 * 2.0
            };
            let mut k = (span - d.abs() as f32) / span;
            if friend {
                k += 0.1
            }
            if country == me.1 {
                k += 0.05
            }
            if k < 0.0 {
                k *= 0.01
            }
            k
        })
        .collect();
    parts.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let players: f32 = parts
        .iter()
        .enumerate()
        .map(|(i, v)| v / (i + 1) as f32)
        .sum();
    let map = match stars {
        Some((s, eyup)) => {
            let fit = (1.0 - ((if s < 0.0 { eyup } else { s }) - me.2).abs()).max(0.0) as f32;
            if s < 0.0 {
                (0.3 + fit) * 0.5
            } else {
                fit
            }
        }
        None => 0.3,
    };
    players + map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_round_trips() {
        let mut m = Match::new(
            "my game",
            Some("pw".into()),
            8,
            ("A - B [C]", "0123456789abcdef0123456789abcdef", 75),
            8,
            3,
            0,
        );
        m.status[0] = slot::NOT_READY;
        m.user[0] = 3;
        m.special = FREE_MOD;
        m.slot_mods[0] = 64;
        m.team[1] = Team::Red;
        let b = m.bytes();
        assert_eq!(Match::read(&mut Reader::new(&b)), Some(m.clone()));
        // a password-less match writes null, read back as none
        m.password = None;
        assert_eq!(
            Match::read(&mut Reader::new(&m.bytes())).unwrap().password,
            None
        );
        assert_eq!((m.used(), m.open(), m.free()), (1, 8, 7));
    }

    #[test]
    fn score_frames_round_trip() {
        let f = ScoreFrame {
            time: 1234,
            n300: 5,
            miss: 1,
            score: 9000,
            max_combo: 4,
            combo: 2,
            hp: 200,
            pass: true,
            ..Default::default()
        };
        let b = write_score_frame(3, &f);
        assert_eq!(read_score_frame(&mut Reader::new(&b)), Some((3, f.clone())));
        let failed = ScoreFrame {
            pass: false,
            hp: 0,
            ..f
        };
        assert_eq!(
            read_score_frame(&mut Reader::new(&write_score_frame(0, &failed)))
                .unwrap()
                .1,
            failed
        );
    }

    fn listed(id: i32, users: &[i32]) -> Match {
        let mut m = Match::new(
            "g",
            None,
            8,
            ("m", "abc", 1),
            0,
            users.first().copied().unwrap_or(1),
            0,
        );
        m.id = id;
        for (i, &u) in users.iter().enumerate() {
            m.status[i] = slot::NOT_READY;
            m.user[i] = u
        }
        m
    }

    #[test]
    fn joining_by_id_keeps_the_password() {
        let mut s = Session::default();
        let fx = s.join_id(9, "pw");
        assert!(fx.contains(&Effect::Send(out::JOIN, join(9, "pw"))));
        assert!(s.join_id(9, "pw").is_empty());
        assert!(s
            .incoming(Incoming::JoinSuccess(listed(9, &[3, 1])), false, 1)
            .contains(&Effect::ToSetup));
        assert_eq!(
            (
                s.status,
                s.current.as_ref().and_then(|m| m.password.clone())
            ),
            (Status::Setup, Some("pw".into()))
        );
    }

    #[test]
    fn joining_and_leaving_like_stable() {
        let mut s = Session::default();
        s.in_lobby_screen = true;
        assert_eq!(s.join_lobby(), vec![Effect::Send(out::LOBBY_JOIN, vec![])]);
        s.incoming(Incoming::Match(listed(5, &[10])), false, 1);
        s.incoming(Incoming::Match(listed(6, &[11])), false, 1);
        // an update keeps the arrival order
        s.incoming(Incoming::Match(listed(5, &[10, 12])), false, 1);
        assert_eq!(
            s.matches
                .iter()
                .map(|l| (l.m.id, l.order))
                .collect::<Vec<_>>(),
            vec![(5, 1), (6, 2)]
        );
        let m = s.matches[0].m.clone();
        let fx = s.join_match(&m, None);
        assert!(fx.contains(&Effect::Send(out::JOIN, join(5, ""))));
        assert_eq!(s.status, Status::Joining);
        // the joining match has no id yet (its updates wait for the answer) and an empty password, never none
        assert_eq!(
            s.current.as_ref().map(|c| (c.id, c.password.clone())),
            Some((0, Some(String::new())))
        );
        assert!(s
            .incoming(Incoming::Match(listed(5, &[10, 12, 14])), false, 1)
            .is_empty());
        s.incoming(Incoming::Match(listed(5, &[10, 12])), false, 1);
        let mut joined = listed(5, &[10, 12, 1]);
        joined.password = None;
        assert!(s
            .incoming(Incoming::JoinSuccess(joined), false, 1)
            .contains(&Effect::ToSetup));
        assert_eq!((s.status, s.is_host), (Status::Setup, false));
        // the password carried over from the joining match
        assert_eq!(
            s.current.as_ref().and_then(|c| c.password.clone()),
            Some(String::new())
        );
        // someone joins into a taken slot (only an emptied slot is announced as a leave), then leaves
        let fx = s.incoming(Incoming::Match(listed(5, &[10, 13, 1])), false, 1);
        assert!(fx.contains(&Effect::Joined(13)) && !fx.contains(&Effect::Left(12)));
        let mut gone = listed(5, &[10, 13, 1]);
        (gone.user[1], gone.status[1]) = (-1, slot::OPEN);
        assert!(s
            .incoming(Incoming::Match(gone), false, 1)
            .contains(&Effect::Left(13)));
        // the match is disbanded: back to the lobby
        let fx = s.incoming(Incoming::Disband(5), false, 1);
        assert!(fx.contains(&Effect::Send(out::PART, vec![])) && fx.contains(&Effect::ToLobby));
        assert_eq!(s.matches.len(), 1);
    }

    #[test]
    fn a_locked_match_asks_for_its_password_and_quick_join_skips_it() {
        let mut s = Session::default();
        s.join_lobby();
        let mut locked = listed(1, &[10]);
        locked.password = Some(String::new());
        s.incoming(Incoming::Match(locked.clone()), false, 1);
        assert_eq!(
            s.join_match(&locked, None),
            vec![Effect::AskPassword(locked.clone())]
        );
        assert!(s.quick_join(-1, |_| 1.0).is_none());
        s.incoming(Incoming::Match(listed(2, &[10])), false, 1);
        s.incoming(Incoming::Match(listed(3, &[10])), false, 1);
        // the best, then the next best (the first was picked lately)
        assert_eq!(s.quick_join(-1, |m| m.id as f32).unwrap().id, 3);
        assert_eq!(s.quick_join(-1, |m| m.id as f32).unwrap().id, 2);
    }

    #[test]
    fn versus_waits_skips_fails_and_finishes_like_stable() {
        let mut s = Session {
            status: Status::Playing,
            ..Default::default()
        };
        let mut m = Match::new("g", None, 8, ("t", "md5", 1), 0, 1, 0);
        m.status[1] = slot::PLAYING;
        m.user[1] = 2;
        m.status[0] = slot::PLAYING;
        s.current = Some(m);
        let (mut v, fx) = Versus::new(&s);
        assert_eq!(
            fx,
            vec![Effect::Massive(
                Text::Key("PlayerVs_WaitingForPlayers"),
                300000.0
            )]
        );
        let mut fx = vec![];
        assert!(!v.update(&s, 0.0, &mut fx));
        s.all_loaded = true;
        assert!(v.update(&s, 0.0, &mut fx));
        assert_eq!(fx, vec![Effect::ClearMassive]);
        // score frames: at most one per 400 ms, the latest one
        fx.clear();
        v.score(
            ScoreFrame {
                score: 1,
                ..Default::default()
            },
            1000.0,
            &mut fx,
        );
        v.score(
            ScoreFrame {
                score: 2,
                ..Default::default()
            },
            1100.0,
            &mut fx,
        );
        assert_eq!(fx.len(), 1);
        v.update(&s, 1400.0, &mut fx);
        assert_eq!(fx.len(), 2);
        // skip: asked once, done when granted
        fx.clear();
        assert!(!v.skip(&s, true, &mut fx) && !v.skip(&s, true, &mut fx));
        assert_eq!(
            fx.iter()
                .filter(|e| matches!(e, Effect::Send(out::SKIP, _)))
                .count(),
            1
        );
        s.skips = 1;
        assert!(v.granted(&s) && v.skip(&s, true, &mut fx) && !v.granted(&s));
        // failing goes on; 190 HP recovers
        fx.clear();
        v.hp(true, 0.0, &mut fx);
        v.hp(true, 0.0, &mut fx);
        assert_eq!(
            fx.iter()
                .filter(|e| matches!(e, Effect::Send(out::FAILED, _)))
                .count(),
            1
        );
        v.hp(false, 195.0, &mut fx);
        assert!(!v.failed);
        // Esc: told first, then leaves
        fx.clear();
        assert_eq!(v.esc(&mut s, true, 0.0, &mut fx), Exit::Stay);
        assert_eq!(v.esc(&mut s, true, 0.0, &mut fx), Exit::ToLobby);
        assert!(fx.contains(&Effect::Send(out::PART, vec![])));
        // passing: completion once, waiting until all completed
        fx.clear();
        assert!(!v.passed(&s, 0.0, &mut fx) && !v.passed(&s, 0.0, &mut fx));
        assert_eq!(
            fx.iter()
                .filter(|e| matches!(e, Effect::Send(out::COMPLETE, _)))
                .count(),
            1
        );
        s.all_completed = true;
        assert!(v.passed(&s, 0.0, &mut fx));
    }
}
