//! The bancho connection (stable's `BanchoClient`): a thread that signs in over HTTPS, then posts the queued packets and polls for
//! the server's, at stable's request intervals. The game thread sends it commands and gets events back (`Online::poll`).
//! Only a custom server is ever contacted (`bancho::endpoints`); without one the thread doesn't start.
use osm_assets::Image;
use osm_audio::AtomicU64;
use osm_render::bancho::{self, Presence, Stats, Status};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::Ordering::Relaxed,
        mpsc::{Receiver, Sender},
        Arc,
    },
    time::{Duration, Instant},
};

// the browser build never connects: nothing reads these there
#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub enum Cmd {
    /// sign in (stable's `PerformLogin`): username, password MD5, cfg DisplayCityLocation, cfg BlockNonFriendPM
    Login {
        user: String,
        pass_md5: String,
        city: bool,
        block_pms: bool,
    },
    /// sign out (`DisconnectImmediately`)
    Logout,
    /// what the user is doing now; sent when the action changes, or always with `force`
    Status { status: Status, force: bool },
    /// the user panel asks for its own stats (`User.PullStats`)
    RequestStats,
    /// the game is closing: say goodbye
    Exit,
    /// a packet for the server (chat, friends, user lists), sent once signed in
    Packet(u16, Vec<u8>),
    /// presences to ask for (stable's presence cache misses): sent with the next poll
    Presence(Vec<i32>),
    /// every online user's presence (at most every 5 minutes)
    PresenceAll,
    /// a user's avatar (`a.<server>/<id>`), answered with `Event::Avatar`
    Avatar(i32),
    /// a country's flag (lazer's flag textures, by ISO code), answered with `Event::Flag`
    Flag(String),
    /// a finished play to submit (signed in only), answered with `Event::Submitted`
    Submit(Box<osm_render::submit::Submission>),
    /// a score submission was refused with "error: reset" (true) / "error: verify" (false): as the sign-in's answers
    SubmitAccount(bool),
}

/// A text for the game thread: a localisation key, or literal text.
#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub enum Text {
    Key(&'static str),
    Lit(String),
}

#[cfg_attr(target_os = "wasi", allow(dead_code))]
pub enum Event {
    /// the bancho status overlay's text (it shows when the text changes)
    StatusText(Text),
    /// the overlay hides (signed in, or signed out)
    StatusHidden,
    /// the connection is failing: the `menu-connection` icon pulses
    Failing(bool),
    Notify {
        text: Text,
        colour: [u8; 3],
        ms: f64,
        url: Option<String>,
    },
    /// signed in as this user id
    LoggedIn(i32),
    /// the user's permission flags (4: supporter)
    Privileges(i32),
    /// the server refused the sign-in: the password is forgotten
    LoginRefused,
    /// the connection is gone (the user is signed out until it is back)
    Disconnected,
    Presence(Presence),
    Stats(Stats),
    /// the user's avatar, downloaded
    Avatar(i32, Image),
    /// a country's flag, downloaded
    Flag(String, Image),
    /// a chat packet, to show after this many ms (stable spreads the messages of one poll over the next interval)
    Chat(bancho::Incoming, f64),
    /// a connection attempt starts (the chat says so)
    Connecting,
    /// a submitted play's map (MD5, mode), the server's answer (None: it never got through), whether stable would call it complete
    /// (no error answer or failed request on the way), whether the play passed, and the last answer's text
    Submitted(
        (String, u8),
        Option<osm_render::submit::Reply>,
        bool,
        bool,
        Option<String>,
    ),
    /// a submission try failed: the next is in this many minutes (only said for waits of 10 minutes or more)
    SubmitRetry(u64),
    /// a multiplayer packet
    Multi(osm_render::multi::Incoming),
}

pub struct Online {
    tx: Option<Sender<Cmd>>,
    rx: Option<Receiver<Event>>,
    t0: Instant,
    activity: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// the chat is open (the poll interval stays shorter)
    chat_open: Arc<std::sync::atomic::AtomicBool>,
    /// a Player is open (the poll interval stays at 1 s)
    in_play: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Online {
    fn default() -> Self {
        Self {
            tx: None,
            rx: None,
            t0: Instant::now(),
            activity: Default::default(),
            thread: None,
            chat_open: Default::default(),
            in_play: Default::default(),
        }
    }
}

impl Online {
    /// Starts the connection thread when a custom server is set. `id_dir`: where the install id is kept.
    pub fn start(id_dir: &Path) -> Self {
        let endpoints = bancho::endpoints();
        if endpoints.is_empty() || cfg!(target_os = "wasi") {
            return Self::default();
        }
        #[cfg(not(target_os = "wasi"))]
        {
            let (ctx, crx) = std::sync::mpsc::channel();
            let (etx, erx) = std::sync::mpsc::channel();
            let (t0, activity) = (Instant::now(), Arc::new(AtomicU64::new(0)));
            let (hash, ids) = (client_hash(id_dir), unique_ids(id_dir));
            let (act, chat_open) = (
                activity.clone(),
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
            );
            let (open, in_play) = (
                chat_open.clone(),
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
            );
            let play = in_play.clone();
            let thread = std::thread::spawn(move || {
                let mut c = Client::new(endpoints, hash, etx, act, t0);
                (c.chat_open, c.in_play, c.unique_ids) = (open, play, ids);
                c.run(crx)
            });
            Self {
                tx: Some(ctx),
                rx: Some(erx),
                t0,
                activity,
                thread: Some(thread),
                chat_open,
                in_play,
            }
        }
        #[cfg(target_os = "wasi")]
        {
            let _ = id_dir;
            Self::default()
        }
    }
    pub fn enabled(&self) -> bool {
        self.tx.is_some()
    }
    /// Another server picked: the old connection signs out on its own (not waited for) and one starts for the new server, if any.
    pub fn restart(&mut self, id_dir: &Path) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Cmd::Exit);
        }
        *self = Self::start(id_dir);
    }
    pub fn send(&self, c: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(c);
        }
    }
    pub fn poll(&self) -> Vec<Event> {
        self.rx.as_ref().map_or(vec![], |r| r.try_iter().collect())
    }
    /// Mouse or keyboard input this frame (stable's `BanchoClient.Activity`: idle time stretches the poll interval, 150 s = AFK).
    pub fn activity(&self) {
        self.activity
            .store(self.t0.elapsed().as_millis() as u64, Relaxed)
    }
    /// Milliseconds since the last input (`activity`).
    pub fn idle_ms(&self) -> f64 {
        self.t0.elapsed().as_millis() as f64 - self.activity.load(Relaxed) as f64
    }
    /// The chat's visibility (stable polls at most every 1.5 s, longer when idle, while it is open).
    pub fn set_chat_open(&self, open: bool) {
        self.chat_open.store(open, Relaxed)
    }
    pub fn set_in_play(&self, on: bool) {
        self.in_play.store(on, Relaxed)
    }
    /// Sign out on the way out (stable's `BanchoClient.Exit`), waiting up to 2 s for it.
    pub fn exit(&mut self) {
        let Some(tx) = self.tx.take() else { return };
        let _ = tx.send(Cmd::Exit);
        if let Some(t) = self.thread.take() {
            let until = Instant::now() + Duration::from_secs(2);
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10))
            }
        }
    }
}

/// The connection itself (no sockets in the browser build: there nothing signs in).
#[cfg(not(target_os = "wasi"))]
mod net {
    use super::*;
    use osm_render::bancho::{action, out, Incoming};
    use std::sync::mpsc::RecvTimeoutError;

    /// stable's client hash: MD5 of osu!.exe, the network adapters, their MD5, MD5 of MD5 of the install id, MD5 of MD5 of the disk's
    /// serial, each followed by ':'.
    pub(super) fn client_hash(id_dir: &Path) -> String {
        let exe = osm_assets::local::game_files()
            .ok()
            .and_then(|d| std::fs::read(d.join("osu!.exe")).ok())
            .map_or(String::new(), |b| bancho::md5_hex(&b));
        // osu! on Linux and macOS runs under Wine, which it reports instead of the adapters
        #[cfg(not(windows))]
        let adapters = "runningunderwine".to_string();
        #[cfg(windows)]
        let adapters = windows_adapters();
        let md5 = |s: &str| bancho::md5_hex(s.as_bytes());
        format!(
            "{exe}:{adapters}:{}:{}:{}:",
            md5(&adapters),
            md5(&md5(&install_id(id_dir))),
            md5(&md5(DISK))
        )
    }

    /// The disk's serial: Wine's under Wine; shortcut: none on Windows (stable's fallback when WMI fails: empty), read Win32_DiskDrive
    /// if a server needs it
    #[cfg(not(windows))]
    const DISK: &str = "WINEHDISK";
    #[cfg(windows)]
    const DISK: &str = "";

    /// What a score submission says about the machine: MD5 of the install id and of the disk's serial (the sign-in's hash hashes them again).
    pub(super) fn unique_ids(id_dir: &Path) -> String {
        format!(
            "{}|{}",
            bancho::md5_hex(install_id(id_dir).as_bytes()),
            bancho::md5_hex(DISK.as_bytes())
        )
    }

    fn random_u64(k: u64) -> u64 {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(k);
        h.finish()
    }

    /// Each adapter's MAC (uppercase hex, no separators) followed by '.', as .NET prints them.
    #[cfg(windows)]
    fn windows_adapters() -> String {
        let out = osm_assets::command("getmac")
            .args(["/fo", "csv", "/nh"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        out.lines()
            .filter_map(|l| l.split(',').next())
            .map(|m| format!("{}.", m.trim_matches('"').replace('-', "")))
            .collect()
    }

    /// The install's id (stable: the uninstaller's GUID), made once and kept in `dir/install-id`.
    fn install_id(dir: &Path) -> String {
        let path = dir.join("install-id");
        if let Some(id) = std::fs::read_to_string(&path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() == 36)
        {
            return id;
        }
        let (a, b) = (random_u64(1), random_u64(2));
        let id = format!(
            "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xfff,
            (b >> 48) & 0x3fff | 0x8000,
            b & 0xffff_ffff_ffff
        );
        let _ = std::fs::write(&path, &id);
        id
    }

    /// The local time zone's UTC offset in whole hours (.NET's `GetUtcOffset(...).Hours`, truncated).
    fn utc_offset_hours() -> i32 {
        // the Wii U's clock is the console's local time, with no time zone
        #[cfg(target_os = "cafe")]
        return 0;
        #[cfg(not(target_os = "cafe"))]
        let t = unsafe { libc::time(std::ptr::null_mut()) };
        #[cfg(not(target_os = "cafe"))]
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        #[cfg(unix)]
        {
            unsafe { libc::localtime_r(&t, &mut tm) };
            (tm.tm_gmtoff / 3600) as i32
        }
        #[cfg(windows)]
        {
            // local minus UTC from the broken-down times (a day apart at most)
            let mut g: libc::tm = unsafe { std::mem::zeroed() };
            unsafe {
                libc::localtime_s(&mut tm, &t);
                libc::gmtime_s(&mut g, &t)
            };
            let day = ((tm.tm_year, tm.tm_yday).cmp(&(g.tm_year, g.tm_yday)) as i32) * 86400;
            (day + (tm.tm_hour - g.tm_hour) * 3600 + (tm.tm_min - g.tm_min) * 60) / 3600
        }
    }

    /// Request failure: the HTTP status when there was one.
    struct Failure(Option<u16>);

    impl From<ureq::Error> for Failure {
        fn from(e: ureq::Error) -> Self {
            Failure(if let ureq::Error::StatusCode(c) = e {
                Some(c)
            } else {
                None
            })
        }
    }

    pub(super) struct Client {
        endpoints: Vec<String>,
        active: usize,
        hash: String,
        build: String,
        events: Sender<Event>,
        activity: Arc<AtomicU64>,
        t0: Instant,
        /// signed in with: username, password MD5, city, block PMs (stable's `GameBase.HasLogin`)
        creds: Option<(String, String, bool, bool)>,
        token: Option<String>,
        /// connected (token in hand), signed in (login reply received), the channel list arrived
        connected: bool,
        authenticated: bool,
        initialized: bool,
        pending_disconnect: bool,
        /// the bancho_connect check passed / the account needs verifying
        ready: bool,
        pending_verification: bool,
        instant_reconnect: bool,
        queue: Vec<Vec<u8>>,
        /// ms on `t0`: last successful send; reconnect when nothing went through for `ping_timeout`
        last_send: f64,
        ping_timeout: f64,
        error_retry: f64,
        fail_count: u32,
        first_fail: bool,
        consecutive_pings: u32,
        fast_read: bool,
        failing: bool,
        restarting: bool,
        protocol: i32,
        /// the action last sent, and what the game says the user is doing
        sent: Option<u8>,
        status: Status,
        agent: ureq::Agent,
        /// the chat is open; presences to ask for, asked for and not back yet; the last full presence request (ms)
        pub(super) chat_open: Arc<std::sync::atomic::AtomicBool>,
        pub(super) in_play: Arc<std::sync::atomic::AtomicBool>,
        pending: Vec<i32>,
        asked: Vec<i32>,
        last_all: f64,
        /// the last request queued was a ping; the poll interval last used; when the last chat message shows (ms)
        last_was_ping: bool,
        interval: f64,
        chat_shown: f64,
        /// the user's permission flags (4: supporter); the machine's ids for score submission
        privileges: i32,
        pub(super) unique_ids: String,
    }

    impl Client {
        pub(super) fn new(
            endpoints: Vec<String>,
            hash: String,
            events: Sender<Event>,
            activity: Arc<AtomicU64>,
            t0: Instant,
        ) -> Self {
            let agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(20)))
                .build()
                .new_agent();
            Self {
                endpoints,
                active: 0,
                hash,
                build: format!("b{}", osm_assets::local::game_version()),
                events,
                activity,
                t0,
                creds: None,
                token: None,
                connected: false,
                authenticated: false,
                initialized: false,
                pending_disconnect: false,
                ready: false,
                pending_verification: false,
                instant_reconnect: false,
                queue: vec![],
                last_send: 0.0,
                ping_timeout: 300000.0,
                error_retry: 3000.0,
                fail_count: 0,
                first_fail: true,
                consecutive_pings: 0,
                fast_read: false,
                failing: false,
                restarting: false,
                protocol: 0,
                sent: None,
                status: Status::default(),
                agent,
                chat_open: Default::default(),
                in_play: Default::default(),
                pending: vec![],
                asked: vec![],
                last_all: f64::NEG_INFINITY,
                last_was_ping: false,
                interval: 1000.0,
                chat_shown: 0.0,
                privileges: 0,
                unique_ids: String::new(),
            }
        }

        fn now(&self) -> f64 {
            self.t0.elapsed().as_secs_f64() * 1000.0
        }
        fn idle(&self) -> f64 {
            self.now() - self.activity.load(Relaxed) as f64
        }
        fn emit(&self, e: Event) {
            let _ = self.events.send(e);
        }
        fn status_text(&self, t: Text) {
            self.emit(Event::StatusText(t))
        }
        fn endpoint(&self) -> &str {
            &self.endpoints[self.active % self.endpoints.len()]
        }
        fn user(&self) -> &str {
            self.creds.as_ref().map_or("", |c| c.0.as_str())
        }
        fn hash_pw(&self) -> &str {
            self.creds.as_ref().map_or("", |c| c.1.as_str())
        }
        fn set_failing(&mut self, on: bool) {
            if self.failing != on {
                self.failing = on;
                self.emit(Event::Failing(on))
            }
        }
        fn queue(&mut self, id: u16, payload: &[u8]) {
            self.last_was_ping = id == out::PONG;
            self.queue.push(bancho::packet(id, payload))
        }

        /// stable's presence cache: ask for the pending presences (all of them past 256); true if something was asked for.
        fn run_pending(&mut self) -> bool {
            if self.pending.is_empty() {
                return false;
            }
            let p = std::mem::take(&mut self.pending);
            if p.len() > 256 {
                self.query_all();
            } else {
                self.queue(out::PRESENCE_REQUEST, &bancho::int_list(&p))
            }
            true
        }

        /// Every online user's presence, at most once per 5 minutes.
        fn query_all(&mut self) -> bool {
            if self.now() - self.last_all < 300000.0 {
                return false;
            }
            self.last_all = self.now();
            let t = self.now() as i32;
            self.queue(out::PRESENCE_REQUEST_ALL, &t.to_le_bytes());
            true
        }

        /// stable's `run`: (re)connect when due, then send / receive every 20 ms. Returns on `Cmd::Exit` or when the game is gone.
        pub(super) fn run(mut self, cmds: Receiver<Cmd>) {
            loop {
                let wait = if self.creds.is_none() {
                    1000
                } else if self.connected {
                    20
                } else {
                    50
                };
                match cmds.recv_timeout(Duration::from_millis(wait)) {
                    Ok(c) => {
                        if !self.command(c) {
                            return;
                        }
                        while let Ok(c) = cmds.try_recv() {
                            if !self.command(c) {
                                return;
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return self.goodbye(),
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if self.creds.is_none() {
                    if self.connected {
                        self.disconnect_soon(true)
                    }
                } else if self.pending_verification
                    || self.instant_reconnect
                    || self.now() - self.last_send > self.ping_timeout
                {
                    if self.connected {
                        let r = self.error_retry;
                        self.fail(Text::Key("BanchoClient_ConnectionTimedOut"), r)
                    }
                    self.connect();
                }
                if !self.connected {
                    continue;
                }
                if self.pending_disconnect {
                    self.disconnect();
                    continue;
                }
                self.check_afk();
                if let Err(Failure(code)) = self.send(false) {
                    self.set_failing(true);
                    match code {
                        Some(403) => {
                            let r = self.error_retry;
                            self.fail(Text::Key("BanchoClient_ConnectionTimedOut"), r)
                        }
                        // network trouble: keep trying until the ping timeout gives up on the connection
                        _ => std::thread::sleep(Duration::from_millis(500)),
                    }
                }
            }
        }

        /// False: the thread ends.
        fn command(&mut self, c: Cmd) -> bool {
            match c {
                Cmd::Login {
                    user,
                    pass_md5,
                    city,
                    block_pms,
                } => {
                    self.creds = Some((user, pass_md5, city, block_pms));
                    self.ping_timeout = 0.0
                }
                Cmd::Logout => {
                    self.creds = None;
                    self.disconnect_soon(true);
                    self.disconnect()
                }
                Cmd::Status { status, force } => {
                    self.status = status;
                    self.update_status(force)
                }
                Cmd::RequestStats => {
                    if self.authenticated {
                        self.queue(out::REQUEST_STATUS_UPDATE, &[])
                    }
                }
                Cmd::Exit => {
                    self.goodbye();
                    return false;
                }
                Cmd::Packet(id, p) => {
                    if self.connected {
                        self.queue(id, &p)
                    }
                }
                Cmd::Presence(ids) => {
                    for id in ids {
                        if id > 0 && !self.asked.contains(&id) {
                            self.asked.push(id);
                            self.pending.push(id)
                        }
                    }
                }
                Cmd::PresenceAll => {
                    if self.connected {
                        self.query_all();
                    }
                }
                Cmd::Avatar(id) => self.fetch_avatar(id),
                Cmd::Flag(code) => self.fetch_flag(code),
                Cmd::Submit(s) => self.submit(*s),
                Cmd::SubmitAccount(true) => self.password_reset(),
                Cmd::SubmitAccount(false) => self.require_verification(),
            }
            true
        }

        fn goodbye(&mut self) {
            if !self.connected {
                return;
            }
            self.queue(out::EXIT, &0i32.to_le_bytes());
            let _ = self.send(true);
        }

        /// stable's `UpdateStatus`: sent when the action differs from the last one sent (or forced); AFK overrides it.
        fn update_status(&mut self, force: bool) {
            let mut st = self.status.clone();
            if self.idle() > 150000.0 {
                st = Status {
                    action: action::AFK,
                    ..Status::default()
                }
            }
            if !self.authenticated || (self.sent == Some(st.action) && !force) {
                return;
            }
            self.sent = Some(st.action);
            let mut p = vec![];
            st.write(&mut p);
            self.queue(out::CHANGE_ACTION, &p);
        }

        /// stable's `CheckAfk`: 150 s without input = AFK, input again = the game's status.
        fn check_afk(&mut self) {
            let afk = self.idle() > 150000.0;
            if afk != (self.sent == Some(action::AFK)) {
                self.update_status(false)
            }
        }

        fn connect(&mut self) {
            self.instant_reconnect = false;
            self.set_failing(false);
            if self.creds.is_none() {
                return;
            }
            // the account check first (`bancho_connect.php`): it may ask to verify the account, or name a closer server
            if !self.ready || self.pending_verification {
                self.status_text(Text::Key(if self.pending_verification {
                    "BanchoClient_PendingVerification"
                } else {
                    "BanchoClient_FindingClosestServer"
                }));
                let retry = self.pending_verification;
                if !self.check_verification(retry) {
                    self.last_send = self.now();
                    self.ping_timeout = 5000.0;
                    return;
                }
                self.last_send = self.now();
            }
            self.status_text(Text::Key(if self.authenticated {
                "BanchoClient_ConnectionLost"
            } else {
                "BanchoClient_ConnectingToBancho"
            }));
            self.ping_timeout = 300000.0;
            self.disconnect();
            self.emit(Event::Connecting);
            let (user, pass, city, block) = self.creds.clone().unwrap();
            let body = bancho::login_body(
                &user,
                &pass,
                &self.build,
                utc_offset_hours(),
                city,
                &self.hash,
                block,
            );
            // stable's web request: gives up after 16384 ms without progress (not in total), and a failure before any of the
            // answer arrived is tried twice more straight away (not for 403/404/405)
            let idle = Some(Duration::from_millis(16384));
            let mut retries = 2;
            let res = loop {
                let mut got = 0usize;
                let r = (|| -> Result<(Option<String>, Vec<u8>), Failure> {
                    let mut r = self
                        .agent
                        .post(self.endpoint())
                        .header("User-Agent", "osu!")
                        .header("osu-version", &self.build)
                        .config()
                        .timeout_global(None)
                        .timeout_resolve(idle)
                        .timeout_connect(idle)
                        .timeout_per_read(idle)
                        .timeout_per_write(idle)
                        .build()
                        .send(&body[..])?;
                    let token = r
                        .headers()
                        .get("cho-token")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let (mut out, mut buf) = (vec![], [0u8; 8192]);
                    let mut rd = r.body_mut().with_config().limit(16 << 20).reader();
                    loop {
                        let n =
                            std::io::Read::read(&mut rd, &mut buf).map_err(|_| Failure(None))?;
                        if n == 0 {
                            break Ok((token, out));
                        }
                        got += n;
                        out.extend_from_slice(&buf[..n]);
                    }
                })();
                match r {
                    Err(Failure(c))
                        if got == 0 && !matches!(c, Some(403 | 404 | 405)) && retries > 0 =>
                    {
                        retries -= 1
                    }
                    // no token = a finished answer without a login, not retried
                    r => break r.and_then(|(t, b)| Ok((t.ok_or(Failure(None))?, b))),
                }
            };
            match res {
                Ok((token, body)) => {
                    (
                        self.token,
                        self.connected,
                        self.error_retry,
                        self.first_fail,
                        self.restarting,
                    ) = (Some(token), true, 3000.0, true, false);
                    self.status_text(Text::Key("BanchoClient_LoggingIn"));
                    self.last_send = self.now();
                    self.receive(&body);
                }
                Err(Failure(code)) => {
                    let busy = code == Some(420);
                    if !busy {
                        // stable reports the failed endpoint to the website
                        let url = format!(
                            "{}/web/bancho_connect.php?v={}&u={}&h={}&fail={}",
                            bancho::web("osu"),
                            self.build,
                            enc(&user),
                            pass,
                            enc(self.endpoint())
                        );
                        let agent = self.agent.clone();
                        std::thread::spawn(move || {
                            let _ = agent.get(&url).header("User-Agent", "osu!").call();
                        });
                    }
                    if self.restarting && self.fail_count <= 10 {
                        return self.fail(Text::Key("BanchoClient_BanchoRestart"), 30000.0);
                    }
                    if self.fail_count > 3 {
                        self.ready = false
                    }
                    if self.fail_count.is_multiple_of(2) {
                        self.active += 1
                    }
                    let text = if busy {
                        Text::Lit("Server is busy, please wait...".into())
                    } else {
                        Text::Key(if self.fail_count > 1 {
                            "BanchoClient_ConnectionFailedWillKeepRetrying"
                        } else {
                            "BanchoClient_ConnectionFailedRetryingIn30s"
                        })
                    };
                    self.fail(text, 30000.0);
                }
            }
        }

        /// stable's `checkVerification`: false while the account waits for verification.
        fn check_verification(&mut self, retry: bool) -> bool {
            // shortcut: the installed .NET versions aren't read (stable lists them from the registry); a running stable has 4.x
            let url = format!(
                "{}/web/bancho_connect.php?v={}&u={}&h={}&fx=dotnet4|dotnet45&ch={}&retry={}",
                bancho::web("osu"),
                self.build,
                enc(self.user()),
                self.hash_pw(),
                enc(&self.hash),
                if retry { 1 } else { 0 }
            );
            let res = self
                .agent
                .get(&url)
                .header("User-Agent", "osu!")
                .config()
                .timeout_global(Some(Duration::from_secs(5)))
                .build()
                .call()
                .ok()
                .and_then(|mut r| r.body_mut().read_to_string().ok());
            if let Some(s) = res {
                if !s.is_empty() && !s.contains('<') {
                    if s.starts_with("error") && s.replace("error:", "").trim() == "verify" {
                        self.require_verification();
                        return false;
                    }
                    if s.starts_with("https://") && !self.endpoints.contains(&s) {
                        self.endpoints.insert(0, s);
                        self.active = 0
                    }
                }
            }
            (self.pending_verification, self.ready) = (false, true);
            true
        }

        fn require_verification(&mut self) {
            let url = format!(
                "{}/client-verifications/create?ch={}",
                bancho::web("osu"),
                enc(&self.hash)
            );
            self.emit(Event::Notify {
                text: Text::Key("BanchoClient_Verification"),
                colour: RED,
                ms: 180000.0,
                url: Some(url),
            });
            (self.ready, self.pending_verification) = (false, true);
            self.disconnect_soon(true);
            self.status_text(Text::Key("BanchoClient_PendingVerification"));
        }

        /// stable's `FailConnection`: show why, and try again in `ms` ± 25 %.
        fn fail(&mut self, text: Text, ms: f64) {
            if std::mem::take(&mut self.first_fail) {
                self.fail_count = 0
            }
            self.status_text(text);
            self.fail_count += 1;
            self.last_send = self.now();
            self.ping_timeout =
                ms + (osm_beatmap::random::shared().next_single(-0.25, 0.25) as f64 * ms).round();
            self.disconnect_soon(false);
        }

        /// stable's `Disconnect`: say goodbye with the next send; the connection drops after it.
        fn disconnect_soon(&mut self, reset_timeout: bool) {
            if !self.connected || self.pending_disconnect {
                return;
            }
            self.set_failing(false);
            self.status_text(Text::Key("BanchoClient_Disconnected"));
            self.queue(out::EXIT, &0i32.to_le_bytes());
            if reset_timeout {
                self.ping_timeout = 300000.0
            }
            self.pending_disconnect = true;
        }

        /// stable's `disconnect`: flush what is queued, drop the connection and the signed-in state.
        fn disconnect(&mut self) {
            let was = self.connected;
            self.set_failing(false);
            if was && !self.queue.is_empty() {
                let _ = self.send(false);
                if self.authenticated {
                    self.queue.clear()
                }
            }
            (
                self.pending_disconnect,
                self.connected,
                self.initialized,
                self.token,
                self.authenticated,
                self.protocol,
                self.sent,
            ) = (false, false, false, None, false, 0, None);
            (self.pending, self.asked) = (vec![], vec![]);
            if was {
                self.emit(Event::Disconnected)
            }
            if self.creds.is_none() {
                self.emit(Event::StatusHidden)
            }
        }

        /// stable's `send`: the queue (or a ping once the interval passed) in one POST; the answer is read at once.
        fn send(&mut self, force: bool) -> Result<(), Failure> {
            if !force && !self.authenticated {
                return Ok(());
            }
            // 1 s, longer the longer the user is idle and the more empty pings in a row, at most 36 s; 0 after a big answer
            // (at most 1.5 s, longer when idle, while the chat is open)
            let idle = (self.idle() / 10000.0).floor();
            // (with a Player open at most 500: the 1 s floor, as stable's)
            let most = if self.in_play.load(Relaxed) {
                500.0
            } else if self.chat_open.load(Relaxed) {
                1500.0 * (1.0 + idle)
            } else {
                36000.0
            };
            let mut interval =
                1000.0 * (1.0 + idle) * 2f64.powi(self.consecutive_pings.min(6) as i32);
            interval = interval.clamp(1000.0, most.max(1000.0));
            if self.fast_read {
                interval = 0.0
            }
            self.interval = interval;
            if self.queue.is_empty() {
                if self.now() - self.last_send < interval {
                    return Ok(());
                }
                if !self.run_pending() {
                    self.queue(out::PONG, &[])
                }
                self.consecutive_pings += 1;
            } else {
                self.run_pending();
                self.consecutive_pings = 0;
            }
            // at most ~6 KB per request, the rest waits for the next
            let mut body = vec![];
            let mut n = 0;
            while n < self.queue.len() && body.len() < 6144 {
                body.extend_from_slice(&self.queue[n]);
                n += 1
            }
            self.fast_read = false;
            let token = self.token.clone().unwrap_or_default();
            let res = (|| -> Result<Vec<u8>, Failure> {
                let mut r = self
                    .agent
                    .post(self.endpoint())
                    .header("User-Agent", "osu!")
                    .header("osu-token", &token)
                    .config()
                    .timeout_global(Some(Duration::from_millis(8192)))
                    .build()
                    .send(&body[..])?;
                Ok(r.body_mut().with_config().limit(16 << 20).read_to_vec()?)
            })()?;
            self.queue.drain(..n);
            self.last_send = self.now();
            self.set_failing(false);
            self.fast_read = res.len() > 4096;
            self.receive(&res);
            Ok(())
        }

        fn receive(&mut self, body: &[u8]) {
            // messages of an answer to a ping spread over the next interval (up to half of what is left of it each)
            let after_ping = self.last_was_ping;
            let mut delay = (self.chat_shown - self.now()).max(0.0);
            for (id, payload) in bancho::split(body) {
                if id == bancho::inc::MESSAGE {
                    if after_ping && delay < self.interval {
                        delay += osm_beatmap::random::shared()
                            .next_range(0, ((self.interval - delay) / 2.0) as i32)
                            as f64
                    }
                    self.chat_shown = self.now() + delay;
                    if let Some(p) = bancho::decode(id, payload, self.protocol) {
                        self.emit(Event::Chat(p, delay))
                    }
                    continue;
                }
                if let Some(m) = osm_render::multi::decode(id, payload) {
                    self.emit(Event::Multi(m));
                    continue;
                }
                let Some(p) = bancho::decode(id, payload, self.protocol) else {
                    continue;
                };
                self.handle(p);
                if !self.connected {
                    break;
                }
            }
        }

        fn handle(&mut self, p: Incoming) {
            let notify = |s: &Self, key: &'static str, ms: f64| {
                s.emit(Event::Notify {
                    text: Text::Key(key),
                    colour: RED,
                    ms,
                    url: None,
                })
            };
            match p {
                Incoming::LoginReply(id) => match id {
                    -1 => {
                        notify(self, "BanchoClient_AuthenticationFailed", 10000.0);
                        self.refuse();
                    }
                    -2 => {
                        notify(self, "BanchoClient_OldVersion", 8400.0);
                        self.creds = None;
                        self.disconnect_soon(true);
                    }
                    -3 | -4 => {
                        self.emit(Event::Notify { text: Text::Lit("You are banned.  If you think this is an error please contact the server's staff.".into()), colour: RED, ms: 60000.0, url: None });
                        notify(self, "BanchoClient_NoMoreAccounts", 60000.0);
                        self.refuse();
                    }
                    -5 => {
                        notify(self, "BanchoClient_ErrorOccurred", 4400.0);
                        self.fail(
                            Text::Key("BanchoClient_ConnectionFailedRetryingIn30s"),
                            30000.0,
                        );
                    }
                    -6 => {
                        notify(self, "BanchoClient_NeedSupporter", 60000.0);
                        self.creds = None;
                        self.disconnect_soon(true);
                    }
                    -7 => self.password_reset(),
                    -8 => self.require_verification(),
                    _ => {
                        self.authenticated = true;
                        // stable starts from Idle: the status goes out only if the user is doing something else
                        self.sent = Some(action::IDLE);
                        self.update_status(false);
                        self.status_text(Text::Key("BanchoClient_ReceivingData"));
                        self.emit(Event::LoggedIn(id));
                        self.fetch_avatar(id);
                        self.fetch_friends();
                    }
                },
                Incoming::Ping => self.queue(out::PONG, &[]),
                Incoming::Announce(s) => self.emit(Event::Notify {
                    text: Text::Lit(s.replace("\\n", "\n")),
                    colour: [255, 165, 0],
                    ms: 30000.0,
                    url: None,
                }),
                Incoming::Stats(s) => self.emit(Event::Stats(s)),
                Incoming::Presence(p) => {
                    self.asked.retain(|&i| i != p.user_id);
                    self.emit(Event::Presence(p))
                }
                Incoming::ProtocolVersion(v) => self.protocol = v,
                Incoming::Restart(ms) => {
                    self.restarting = true;
                    self.fail(Text::Key("BanchoClient_BanchoRestart"), ms as f64)
                }
                Incoming::ChannelInfoEnd => {
                    if !std::mem::replace(&mut self.initialized, true) {
                        self.status_text(Text::Lit(format!(
                            "Connected to {}",
                            bancho::server().unwrap_or_default()
                        )));
                        self.emit(Event::StatusHidden);
                        self.emit(Event::Chat(Incoming::ChannelInfoEnd, 0.0));
                    }
                }
                Incoming::SwitchServer(idle) => {
                    if self.idle() >= idle as f64 {
                        self.active += 1;
                        self.reconnect()
                    }
                }
                Incoming::Privileges(p) => {
                    self.privileges = p;
                    self.emit(Event::Privileges(p))
                }
                Incoming::Restricted | Incoming::Other(_) => {}
                p => self.emit(Event::Chat(p, 0.0)),
            }
        }

        /// stable's `HandlePasswordReset`: say so (the click opens the reset page), forget the password, disconnect.
        fn password_reset(&mut self) {
            let url = format!(
                "{}/p/forgot?forgot={}&reason=weak",
                bancho::web("osu"),
                self.user().replace(' ', "%20")
            );
            self.emit(Event::Notify {
                text: Text::Key("BanchoClient_PasswordReset"),
                colour: RED,
                ms: 30000.0,
                url: Some(url),
            });
            self.refuse();
        }

        /// The sign-in was refused: the password is forgotten (stable sets `ConfigManager.Password = null`).
        fn refuse(&mut self) {
            self.creds = None;
            self.emit(Event::LoginRefused);
            self.disconnect_soon(true);
        }

        fn reconnect(&mut self) {
            self.instant_reconnect = true;
            self.status_text(Text::Key("BanchoClient_Reconnecting"));
            self.disconnect_soon(true);
        }

        /// The friends list (`web/osu-getfriends.php`: one id per line), for the chat.
        fn fetch_friends(&self) {
            let url = format!(
                "{}/web/osu-getfriends.php?u={}&h={}",
                bancho::web("osu"),
                enc(self.user()),
                self.hash_pw()
            );
            let (agent, events) = (self.agent.clone(), self.events.clone());
            std::thread::spawn(move || {
                let Some(body) = agent
                    .get(&url)
                    .header("User-Agent", "osu!")
                    .call()
                    .ok()
                    .and_then(|mut r| r.body_mut().read_to_string().ok())
                else {
                    return;
                };
                let ids = body
                    .split('\n')
                    .filter_map(|l| l.trim().parse().ok())
                    .collect();
                let _ = events.send(Event::Chat(Incoming::Friends(ids), 0.0));
            });
        }

        /// Submits a play on its own thread (stable's `Score.submit`): tried up to 10 times for a pass, twice otherwise, waiting 7.5 s,
        /// then twice as long each time, while the answer is neither the charts nor an error (or the request failed).
        fn submit(&self, sub: osm_render::submit::Submission) {
            use osm_render::submit::{self, Reply};
            let Some((user, pass, ..)) = self.creds.clone() else {
                return;
            };
            let (agent, events, hash, ids, supporter) = (
                self.agent.clone(),
                self.events.clone(),
                self.hash.clone(),
                self.unique_ids.clone(),
                self.privileges & 4 != 0,
            );
            // the sign-in sends "b<date>.<n>"; submissions only the date
            let version = self
                .build
                .trim_start_matches('b')
                .split('.')
                .next()
                .unwrap_or_default()
                .to_string();
            let url = format!("{}/web/osu-submit-modular-selector.php", bancho::web("osu"));
            std::thread::spawn(move || {
                let from = submit::Sender {
                    user: &user,
                    pass_md5: &pass,
                    supporter,
                    version: &version,
                    client_hash: &hash,
                    unique_ids: &ids,
                };
                let iv: [u8; 32] =
                    std::array::from_fn(|i| (random_u64(i as u64 / 8) >> (i % 8 * 8)) as u8);
                let body = submit::form(&sub, &from, &iv);
                // stable stops quietly after an error answer or a failed request (even if a later try goes through)
                let (mut reply, mut errored, mut last) = (None, false, None);
                for wait in submit::retry_waits(sub.score.passed) {
                    // shortcut: stable's anticheat adds the "Token" header (stable won't submit without one); this sends a random one
                    let res = agent
                        .post(&url)
                        .header("User-Agent", "osu!")
                        .header("Token", &format!("{:016x}", random_u64(10)))
                        .header(
                            "Content-Type",
                            &format!("multipart/form-data; boundary={}", submit::BOUNDARY),
                        )
                        .send(&body[..]);
                    match res.map(|mut r| r.body_mut().read_to_string().unwrap_or_default()) {
                        Ok(b) => {
                            last = Some(b.clone());
                            match submit::parse_reply(&b) {
                                Reply::Retry => {}
                                // a known error word ends it quietly; an unknown one counts as complete
                                r => {
                                    errored |= matches!(&r, Reply::Refused(w) if submit::error_action(w).is_some());
                                    reply = Some(r);
                                    break;
                                }
                            }
                        }
                        Err(_) => errored = true,
                    }
                    if wait >= 600000 {
                        let _ = events.send(Event::SubmitRetry(wait / 60000));
                    }
                    std::thread::sleep(Duration::from_millis(wait));
                }
                let _ = events.send(Event::Submitted(
                    (sub.score.map_md5.clone(), sub.score.mode),
                    reply,
                    !errored,
                    sub.score.passed,
                    last,
                ));
            });
        }

        /// The avatar from `a.<server>/<id>` (stable's user panel sprite), handed over decoded.
        fn fetch_avatar(&self, id: i32) {
            let (agent, events, url) = (
                self.agent.clone(),
                self.events.clone(),
                format!("{}/{id}", bancho::web("a")),
            );
            std::thread::spawn(move || {
                let img = agent
                    .get(&url)
                    .call()
                    .ok()
                    .and_then(|mut r| r.body_mut().with_config().limit(8 << 20).read_to_vec().ok())
                    .and_then(|b| osm_assets::decode_any(&b));
                if let Some(img) = img {
                    let _ = events.send(Event::Avatar(id, img));
                }
            });
        }

        /// Lazer's flag texture for an ISO country code (its unknown flag "__" when it has none), handed over decoded.
        fn fetch_flag(&self, code: String) {
            let (agent, events) = (self.agent.clone(), self.events.clone());
            std::thread::spawn(move || {
                let get = |c: &str| {
                    agent.get(&format!("https://raw.githubusercontent.com/ppy/osu-resources/master/osu.Game.Resources/Textures/Flags/{c}.png")).call().ok()
                    .and_then(|mut r| r.body_mut().with_config().limit(1 << 20).read_to_vec().ok()).and_then(|b| osm_assets::decode_any(&b))
                };
                if let Some(img) = get(&code).or_else(|| get("__")) {
                    let _ = events.send(Event::Flag(code, img));
                }
            });
        }
    }

    const RED: [u8; 3] = [255, 0, 0];

    /// Percent-encodes a query value.
    fn enc(s: &str) -> String {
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

    #[cfg(test)]
    mod tests {
        use super::*;
        use osm_render::bancho::inc;
        use std::io::{Read, Write};
        use std::sync::mpsc::channel;

        /// A one-request-at-a-time HTTP server answering with `reply(request body) -> (headers, body)`.
        fn serve(reply: impl Fn(&[u8]) -> (String, Vec<u8>) + Send + 'static) -> String {
            serve_or_drop(move |r| Some(reply(r)))
        }

        /// `serve`, but `None` hangs up without an answer.
        fn serve_or_drop(
            reply: impl Fn(&[u8]) -> Option<(String, Vec<u8>)> + Send + 'static,
        ) -> String {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = format!("http://{}", l.local_addr().unwrap());
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let Ok(mut s) = s else { continue };
                    let mut buf = vec![];
                    let mut tmp = [0u8; 4096];
                    // headers, then Content-Length bytes of body
                    let body_at = loop {
                        let n = s.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break None;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(i + 4);
                        }
                    };
                    let Some(at) = body_at else { continue };
                    let head = String::from_utf8_lossy(&buf[..at]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while buf.len() < at + len {
                        let n = s.read(&mut tmp).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n])
                    }
                    let Some((headers, body)) = reply(&buf[at..]) else {
                        continue;
                    };
                    let _ = write!(s, "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(&body);
                }
            });
            addr
        }

        #[test]
        fn signs_in_and_reads_the_user() {
            let url = serve(|req| {
                // the sign-in body is text; a poll is packets
                if req.starts_with(b"tester\n") {
                    assert!(String::from_utf8_lossy(req)
                        .starts_with("tester\n5f4dcc3b5aa765d61d8327deb882cf99\nb"));
                    let mut p = vec![];
                    bancho::write_str(&mut p, "tester");
                    p.extend([24, 1, 0]);
                    p.extend([0u8; 8]);
                    p.extend(7i32.to_le_bytes());
                    let body = [
                        bancho::packet(inc::PROTOCOL_VERSION, &19i32.to_le_bytes()),
                        bancho::packet(inc::LOGIN_REPLY, &1000i32.to_le_bytes()),
                        bancho::packet(
                            inc::USER_PRESENCE,
                            &[1000i32.to_le_bytes().to_vec(), p].concat(),
                        ),
                        bancho::packet(inc::CHANNEL_INFO_END, &[]),
                    ]
                    .concat();
                    ("cho-token: abc\r\n".into(), body)
                } else {
                    (String::new(), vec![])
                }
            });
            let (etx, erx) = channel();
            let mut c = Client::new(
                vec![url],
                "h".into(),
                etx,
                Default::default(),
                Instant::now(),
            );
            c.ready = true;
            c.command(Cmd::Login {
                user: "tester".into(),
                pass_md5: "5f4dcc3b5aa765d61d8327deb882cf99".into(),
                city: false,
                block_pms: false,
            });
            c.connect();
            assert!(c.connected && c.authenticated && c.initialized);
            assert_eq!(c.protocol, 19);
            let ev: Vec<Event> = erx.try_iter().collect();
            assert!(ev.iter().any(|e| matches!(e, Event::LoggedIn(1000))));
            assert!(ev
                .iter()
                .any(|e| matches!(e, Event::Presence(p) if p.name == "tester" && p.rank == 7)));
            // the ping goes out once the interval passed
            c.last_send = -5000.0;
            assert!(c.send(false).is_ok() && c.queue.is_empty() && c.consecutive_pings == 1);
        }

        /// Chat packets come out as chat events; messages answering a ping are spread over the poll interval; queued packets go out.
        #[test]
        fn chat_packets_flow() {
            let url = serve(|req| {
                if req.starts_with(b"tester\n") {
                    return (
                        "cho-token: abc\r\n".into(),
                        [
                            bancho::packet(inc::PROTOCOL_VERSION, &19i32.to_le_bytes()),
                            bancho::packet(inc::LOGIN_REPLY, &1000i32.to_le_bytes()),
                        ]
                        .concat(),
                    );
                }
                let mut m = vec![];
                bancho::ChatMessage {
                    sender: "peppy".into(),
                    text: "hi".into(),
                    target: "#osu".into(),
                    sender_id: 2,
                }
                .write(&mut m);
                // a join request is answered with the join
                if req.windows(5).any(|w| w == b"#test") {
                    return (
                        String::new(),
                        bancho::packet(inc::CHANNEL_JOINED, &bancho::string("#test")),
                    );
                }
                (
                    String::new(),
                    [
                        bancho::packet(inc::MESSAGE, &m),
                        bancho::packet(inc::MESSAGE, &m),
                    ]
                    .concat(),
                )
            });
            let (etx, erx) = channel();
            let mut c = Client::new(
                vec![url],
                "h".into(),
                etx,
                Default::default(),
                Instant::now(),
            );
            c.ready = true;
            c.command(Cmd::Login {
                user: "tester".into(),
                pass_md5: "x".into(),
                city: false,
                block_pms: false,
            });
            c.connect();
            c.last_send = -50000.0;
            assert!(c.send(false).is_ok());
            let delays: Vec<f64> = erx
                .try_iter()
                .filter_map(|e| {
                    if let Event::Chat(Incoming::Message(_), d) = e {
                        Some(d)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(delays.len(), 2);
            assert!(
                delays[1] >= delays[0] && delays[1] <= c.interval,
                "{delays:?}"
            );
            c.command(Cmd::Packet(out::CHANNEL_JOIN, bancho::string("#test")));
            assert!(c.send(false).is_ok());
            assert!(erx
                .try_iter()
                .any(|e| matches!(e, Event::Chat(Incoming::ChannelJoined(n), _) if n == "#test")));
            // presences asked for go out in place of the next ping
            c.command(Cmd::Presence(vec![5, 6]));
            c.last_send = -50000.0;
            assert!(c.send(false).is_ok() && c.pending.is_empty() && c.asked == vec![5, 6]);
        }

        /// Like stable, a sign-in that got no answer at all is tried twice more before it counts as failed.
        #[test]
        fn sign_in_retries_twice() {
            // the failure report goes to the web server: keep it off the network
            bancho::set_server(Some("osmium.invalid".into()));
            for (drops, ok) in [(2, true), (3, false)] {
                let n = std::sync::atomic::AtomicU32::new(0);
                let url = serve_or_drop(move |_| {
                    (n.fetch_add(1, Relaxed) >= drops).then(|| {
                        (
                            "cho-token: x\r\n".into(),
                            bancho::packet(inc::LOGIN_REPLY, &1000i32.to_le_bytes()),
                        )
                    })
                });
                let (etx, _erx) = channel();
                let mut c = Client::new(
                    vec![url],
                    "h".into(),
                    etx,
                    Default::default(),
                    Instant::now(),
                );
                c.ready = true;
                c.command(Cmd::Login {
                    user: "a".into(),
                    pass_md5: "b".into(),
                    city: false,
                    block_pms: false,
                });
                c.connect();
                assert_eq!(c.connected, ok, "{drops} dropped");
            }
        }

        #[test]
        fn a_wrong_password_signs_out() {
            let url = serve(|_| {
                (
                    "cho-token: x\r\n".into(),
                    bancho::packet(inc::LOGIN_REPLY, &(-1i32).to_le_bytes()),
                )
            });
            let (etx, erx) = channel();
            let mut c = Client::new(
                vec![url],
                "h".into(),
                etx,
                Default::default(),
                Instant::now(),
            );
            c.ready = true;
            c.command(Cmd::Login {
                user: "a".into(),
                pass_md5: "b".into(),
                city: false,
                block_pms: false,
            });
            c.connect();
            assert!(c.creds.is_none() && !c.authenticated && c.pending_disconnect);
            assert!(erx.try_iter().any(|e| matches!(e, Event::LoginRefused)));
        }
    }
}
#[cfg(not(target_os = "wasi"))]
use net::*;

/// Where the install id lives: osmium's own data folder.
pub fn id_dir(fallback: &Path) -> PathBuf {
    super::default_dir().unwrap_or_else(|_| fallback.to_path_buf())
}
