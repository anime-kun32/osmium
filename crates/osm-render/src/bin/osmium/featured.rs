//! First-run beatmaps: on the first menu load, with no beatmaps and fewer than 6
//! entries in Songs/, stable queues two fixed sets and a weekly pick from four lists as osu!direct downloads
//! `<host>/d/{id}?u=&h=&vv=2` into Downloads/, then moved into Songs/ where the watcher imports them.
//! The queue runs at most two at a time, in order.
// shortcut: no download progress panels and no cancel dialog, add them with osu!direct; no login, so u/h are empty.
use std::{collections::VecDeque, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicUsize, Ordering::Relaxed}, mpsc::{channel, Receiver, Sender}, Arc, Mutex}};

pub enum Done { Ok, NotAvailable, Failed, NotWriteable }

/// The running downloads: one `Done` per finished download (none for a silent failure); `left`: queued + running (stable's queue count)
pub struct Featured { pub rx: Receiver<Done>, left: Arc<AtomicUsize> }

impl Featured {
    pub fn active(&self) -> bool { self.left.load(Relaxed) > 0 }
}

/// Starts the downloads when stable would.
pub fn start(inst: &Path, have_maps: bool) -> Option<Featured> {
    let entries = fs::read_dir(inst.join("Songs")).map_or(0, |d| d.count());
    if have_maps || entries >= 6 { return None }
    let seed = week_seed();
    let mut q: VecDeque<&'static str> = VecDeque::new();
    for (l, n) in [(&FIXED[..], usize::MAX), (&LIST_A[..], 8), (&LIST_B[..], 3), (&LIST_C[..], 3), (&LIST_D[..], 3)] { q.extend(pick(l, n, seed)) }
    let left = Arc::new(AtomicUsize::new(q.len()));
    let (q, (tx, rx)) = (Arc::new(Mutex::new(q)), channel());
    for _ in 0..2 {
        let (q, tx, inst, left): (_, Sender<Done>, PathBuf, _) = (q.clone(), tx.clone(), inst.to_path_buf(), left.clone());
        std::thread::spawn(move || while let Some(item) = q.lock().ok().and_then(|mut q| q.pop_front()) {
            let d = fetch(&inst, item);
            left.fetch_sub(1, Relaxed);
            if let Some(d) = d { if tx.send(d).is_err() { return } }
        });
    }
    Some(Featured { rx, left })
}

/// `FastRandom(UtcNow.Year * 1000 + DayOfYear / 7)` per list, `OrderBy(NextDouble).Take(n)`
fn pick(list: &[&'static str], n: usize, seed: i32) -> impl Iterator<Item = &'static str> {
    let mut r = FastRandom::new(seed);
    let mut keyed: Vec<(f64, &'static str)> = list.iter().map(|s| (r.next_double(), *s)).collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keyed.into_iter().take(n).map(|k| k.1)
}

fn week_seed() -> i32 {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400) as i64;
    let (y, doy) = year_day(days);
    (y * 1000 + doy / 7) as i32
}

/// (year, 1-based day of year) of a day count since 1970-01-01
fn year_day(mut days: i64) -> (i64, i64) {
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let mut y = 1970;
    while days >= if leap(y) { 366 } else { 365 } { days -= if leap(y) { 366 } else { 365 }; y += 1 }
    (y, days + 1)
}

/// One download, as the completion handler: a network error fails silently; a tiny file is an error page.
fn fetch(inst: &Path, item: &str) -> Option<Done> {
    let id: u32 = item.split(' ').next()?.parse().ok()?;
    // Path.GetInvalidFileNameChars (Windows set) become '_'
    let name: String = item.chars().map(|c| if c < ' ' || "\"<>|:*?\\/".contains(c) { '_' } else { c }).collect();
    let dl = inst.join("Downloads").join(&name);
    fs::create_dir_all(inst.join("Downloads")).ok()?;
    if dl.exists() && fs::remove_file(&dl).is_err() { return None }
    let got = (|| {
        let mut r = ureq::get(&format!("https://osu.ppy.sh/d/{id}?u=&h=&vv=2")).call().ok()?;
        std::io::copy(&mut r.body_mut().with_config().reader(), &mut fs::File::create(&dl).ok()?).ok()
    })();
    let songs = inst.join("Songs");
    let dest = songs.join(&name);
    if dest.exists() && fs::remove_file(&dest).is_err() { let _ = fs::remove_file(&dl); return Some(Done::NotWriteable) }
    let len = fs::metadata(&dl).ok().filter(|_| got.is_some())?.len();
    if len <= 100 {
        let text = fs::read_to_string(&dl).unwrap_or_default();
        let _ = fs::remove_file(&dl);
        if let Some(e) = text.strip_prefix("ERROR:") { return (e.trim() == "DOWNLOAD_NOT_AVAILABLE").then_some(Done::NotAvailable) }
        return Some(Done::Failed)
    }
    // stable's 248-char path cap (it trims the name it shows, the file keeps its own name)
    let full = fs::canonicalize(&songs).unwrap_or(songs).to_string_lossy().chars().count() as i64;
    let over = full + name.chars().count() as i64 - 248;
    if over > 0 && over >= name.chars().count() as i64 - 5 { let _ = fs::remove_file(&dl); return Some(Done::Failed) }
    fs::rename(&dl, &dest).ok().map(|_| Done::Ok)
}

/// `osu_common.Helpers.FastRandom` (xorshift128), NextDouble only
struct FastRandom { x: u32, y: u32, z: u32, w: u32 }

impl FastRandom {
    fn new(seed: i32) -> Self { FastRandom { x: seed as u32, y: 842502087, z: 3579807591, w: 273326509 } }
    fn next_double(&mut self) -> f64 {
        let t = self.x ^ (self.x << 11);
        (self.x, self.y, self.z) = (self.y, self.z, self.w);
        self.w = self.w ^ (self.w >> 19) ^ (t ^ (t >> 8));
        4.656612873077393E-10 * (self.w & 0x7FFF_FFFF) as f64
    }
}

#[test]
fn seed_and_rng() {
    assert_eq!(year_day(0), (1970, 1));
    assert_eq!(year_day(20762), (2026, 309)); // 2026-11-05
    assert_eq!(year_day(19783), (2024, 61)); // 2024-03-01, leap year
    let mut r = FastRandom::new(2026044);
    let w = 273326509u32 ^ (273326509 >> 19) ^ { let t = 2026044u32 ^ (2026044 << 11); t ^ (t >> 8) };
    assert_eq!(r.next_double(), 4.656612873077393E-10 * (w & 0x7FFF_FFFF) as f64);
}

#[test]
#[ignore = "network: downloads one map from osu.ppy.sh"]
fn download_one() {
    let d = std::env::temp_dir().join(format!("osm-featured-{}", std::process::id()));
    fs::create_dir_all(d.join("Songs")).unwrap();
    assert!(matches!(fetch(&d, FIXED[0]), Some(Done::Ok)));
    assert!(fs::metadata(d.join("Songs").join(FIXED[0])).unwrap().len() > 100);
    let _ = fs::remove_dir_all(&d);
}

const FIXED: [&str; 2] = ["1011011 nekodex - new beginnings.osz", "1388906 Raphlesia & BilliumMoto - My Love.osz"];
const LIST_A: [&str; 109] = [
    "682286 Yuyoyuppe - Emerald Galaxy.osz",
    "682287 baker - For a Dead Girl+.osz",
    "682289 Hige Driver - I Wanna Feel Your Love (feat. shully).osz",
    "682290 Hige Driver - Miracle Sugite Yabai (feat. shully).osz",
    "682416 Hige Driver - Palette.osz",
    "682595 baker - Kimi ga Kimi ga -vocanico remix-.osz",
    "716211 yuki. - Spring Signal.osz",
    "716213 dark cat - BUBBLE TEA (feat. juu & cinders).osz",
    "716215 LukHash - CLONED.osz",
    "716219 IAHN - Snowdrop.osz",
    "716249 *namirin - Senaka Awase no Kuukyo (with Kakichoco).osz",
    "716390 sakuraburst - SHA.osz",
    "716441 Fractal Dreamers - Paradigm Shift.osz",
    "729808 Thaehan - Leprechaun.osz",
    "751771 Cranky - Hanaarashi.osz",
    "751772 Cranky - Ran.osz",
    "751773 Cranky - Feline, the White....osz",
    "751774 Function Phantom - Variable.osz",
    "751779 Rin - Daishibyo set 14 ~ Sado no Futatsuiwa.osz",
    "751782 Fractal Dreamers - Fata Morgana.osz",
    "751785 Cranky - Chandelier - King.osz",
    "751846 Fractal Dreamers - Celestial Horizon.osz",
    "751866 Rin - Moriya set 08 ReEdit ~ Youkai no Yama.osz",
    "751894 Fractal Dreamers - Blue Haven.osz",
    "751896 Cranky - Rave 2 Rave.osz",
    "751932 Cranky - La fuite des jours.osz",
    "751972 Cranky - CHASER.osz",
    "779173 Thaehan - Superpower.osz",
    "780932 VINXIS - A Centralized View.osz",
    "785572 S3RL - I'll See You Again (feat. Chi Chi).osz",
    "785650 yuki. feat. setsunan - Hello! World.osz",
    "785677 Dictate - Militant.osz",
    "785731 S3RL - Catchit (Radio Edit).osz",
    "785774 LukHash - GLITCH.osz",
    "786498 Trial & Error - Tokoyami no keiyaku KEGARETA-SHOUJO feat. GUMI.osz",
    "789374 Pulse - LP.osz",
    "789528 James Portland - Sky.osz",
    "789529 Lexurus - Gravity.osz",
    "789544 Andromedik - Invasion.osz",
    "789905 Gourski x Himmes - Silence.osz",
    "791667 cYsmix - Babaroque (Short Ver.).osz",
    "791798 cYsmix - Behind the Walls.osz",
    "791845 cYsmix - Little Knight.osz",
    "792241 cYsmix - Eden.osz",
    "792396 cYsmix - The Ballad of a Mindless Girl.osz",
    "795432 Phonetic - Journey.osz",
    "831322 DJ'TEKINA//SOMETHING - Hidamari no Uta.osz",
    "847764 Cranky - Crocus.osz",
    "847776 Culprate & Joe Ford - Gaucho.osz",
    "847812 J. Pachelbel - Canon (Cranky Remix).osz",
    "847900 Cranky - Time Alter.osz",
    "847930 LukHash - 8BIT FAIRY TALE.osz",
    "848003 Culprate - Aurora.osz",
    "848068 nanobii - popsicle beach.osz",
    "848090 Trial & Error - DAI*TAN SENSATION feat. Nanahira, Mii, Aitsuki Nakuru (Short Ver.).osz",
    "848259 Culprate & Skorpion - Jester.osz",
    "848976 Dictate - Treason.osz",
    "851543 Culprate - Florn.osz",
    "864748 Thaehan - Angry Birds Epic (Remix).osz",
    "873667 OISHII - ONIGIRI FREEWAY.osz",
    "876227 Culprate, Keota & Sophie Meiers - Mechanic Heartbeat.osz",
    "880487 cYsmix - Peer Gynt.osz",
    "883088 Wisp X - Somewhere I'd Rather Be.osz",
    "891333 HyuN - White Aura.osz",
    "891334 HyuN - Wild Card.osz",
    "891337 HyuN feat. LyuU - Cross Over.osz",
    "891338 HyuN & Ritoru - Apocalypse in Love.osz",
    "891339 HyuN feat. Ato - Asu wa Ame ga Yamukara.osz",
    "891345 HyuN - Infinity Heaven.osz",
    "891348 HyuN - Guitian.osz",
    "891356 HyuN - Legend of Genesis.osz",
    "891366 HyuN - Illusion of Inflict.osz",
    "891417 HyuN feat. Yu-A - My life is for you.osz",
    "891441 HyuN - You'Re aRleAdY dEAd.osz",
    "891632 HyuN feat. YURI - Disorder.osz",
    "891712 HyuN - Tokyo's Starlight.osz",
    "901091 *namirin - Ciel etoile.osz",
    "916990 *namirin - Koishiteiku Planet.osz",
    "929284 tieff - Sense of Nostalgia.osz",
    "933940 Ben Briggs - Yes (Maybe).osz",
    "934415 Ben Briggs - Fearless Living.osz",
    "934627 Ben Briggs - New Game Plus.osz",
    "934666 Ben Briggs - Wave Island.osz",
    "936126 siromaru + cranky - conflict.osz",
    "940377 onumi - ARROGANCE.osz",
    "940597 tieff - Take Your Swimsuit.osz",
    "941085 tieff - Our Story.osz",
    "949297 tieff - Sunflower.osz",
    "952380 Ben Briggs - Why Are We Yelling.osz",
    "954272 *namirin - Kanzen Shouri*Esper Girl.osz",
    "955866 KIRA & Heartbreaker - B.B.F (feat. Hatsune Miku & Kagamine Rin).osz",
    "961320 Kuba Oms - All In All.osz",
    "964553 The Flashbulb - You Take the World's Weight Away.osz",
    "965651 Fractal Dreamers - Ad Astra.osz",
    "966225 The Flashbulb - Passage D.osz",
    "966324 DJ'TEKINA//SOMETHING - Hidamari no Uta.osz",
    "972810 James Landino & Kabuki - Birdsong.osz",
    "972932 James Landino - Hide And Seek.osz",
    "977276 The Flashbulb - Mellann.osz",
    "981616 *namirin - Mizutamari Tobikoete (with Nanahira).osz",
    "985788 Loki - Wizard's Tower.osz",
    "996628 OISHII - ONIGIRI FREEWAY.osz",
    "996898 HyuN - White Aura.osz",
    "1003554 yuki. - Nadeshiko Sensation.osz",
    "1014936 Thaehan - Bwa !.osz",
    "1019827 UNDEAD CORPORATION - Sad Dream.osz",
    "1020213 Creo - Idolize.osz",
    "1021450 Thaehan - Chiptune & Baroque.osz",
    "1388993 Kuba Oms - My Love (Redside Remix) (feat. Hatsune Miku).osz",
];
const LIST_B: [&str; 47] = [
    "707824 Fractal Dreamers - Fortuna Redux.osz",
    "789553 Cranky - Ran.osz",
    "827822 Function Phantom - Neuronecia.osz",
    "847323 Nakanojojo - Bittersweet (feat. Kuishinboakachan a.k.a Kiato).osz",
    "847433 Trial & Error - Tokoyami no keiyaku KEGARETA-SHOUJO feat. GUMI.osz",
    "847576 dark cat - hot chocolate.osz",
    "847957 Wisp X - Final Moments.osz",
    "876282 VINXIS - Greetings.osz",
    "876648 Thaehan - Angry Birds Epic (Remix).osz",
    "877069 IAHN - Transform (Original Mix).osz",
    "877496 Thaehan - Leprechaun.osz",
    "877935 Thaehan - Overpowered.osz",
    "878344 yuki. - Be Your Light.osz",
    "918446 VINXIS - Facade.osz",
    "918903 LukHash - Ghosts.osz",
    "919251 *namirin - Hitokoto no Kyori.osz",
    "919704 S3RL - I Will Pick You Up (feat. Tamika).osz",
    "921535 SOOOO - Raven Haven.osz",
    "927206 *namirin - Kanzen Shouri*Esper Girl.osz",
    "927544 Camellia feat. Nanahira - Kansoku Eisei.osz",
    "930806 Nakanojojo - Pararara (feat. Amekoya).osz",
    "931741 Camellia - Quaoar.osz",
    "935699 Rin - Mythic set ~ Heart-Stirring Urban Legends.osz",
    "935732 Thaehan - Yuujou.osz",
    "941145 Function Phantom - Euclid.osz",
    "942334 Dictate - Cauldron.osz",
    "946540 nanobii - astral blast.osz",
    "948844 Rin - Kishinjou set 01 ~ Mist Lake.osz",
    "949122 Wisp X - Petal.osz",
    "951618 Rin - Kishinjou set 02 ~ Mermaid from the Uncharted Land.osz",
    "957412 Rin - Lunatic set 16 ~ The Space Shrine Maiden Returns Home.osz",
    "961335 Thaehan - Insert Coin.osz",
    "965178 The Flashbulb - DIDJ PVC.osz",
    "966087 The Flashbulb - Creep.osz",
    "966277 The Flashbulb - Amen Iraq.osz",
    "966407 LukHash - ROOM 12.osz",
    "966451 The Flashbulb - Six Acid Strings.osz",
    "972301 BilliumMoto - four veiled stars.osz",
    "973173 nanobii - popsicle beach.osz",
    "973954 BilliumMoto - Rocky Buinne (Short Ver.).osz",
    "975435 BilliumMoto - life flashes before weeb eyes.osz",
    "978759 L. V. Beethoven - Moonlight Sonata (Cranky Remix).osz",
    "982559 BilliumMoto - HDHR.osz",
    "984361 The Flashbulb - Ninedump.osz",
    "1023681 Inferi - The Ruin of Mankind.osz",
    "1034358 ALEPH - The Evil Spirit.osz",
    "1037567 ALEPH - Scintillations.osz",
];
const LIST_C: [&str; 21] = [
    "554256 Helblinde - When Time Sleeps.osz",
    "693123 yuki. - Nadeshiko Sensation.osz",
    "767009 OISHII - PIZZA PLAZA.osz",
    "767346 Thaehan - Bwa !.osz",
    "815162 VINXIS - Greetings.osz",
    "840964 cYsmix - Breeze.osz",
    "932657 Wisp X - Eventide.osz",
    "933700 onumi - CONFUSION PART ONE.osz",
    "933984 onumi - PERSONALITY.osz",
    "934785 onumi - FAKE.osz",
    "936545 onumi - REGRET PART ONE.osz",
    "943803 Fractal Dreamers - Everything for a Dream.osz",
    "943876 S3RL - I Will Pick You Up (feat. Tamika).osz",
    "955808 Trial & Error - Tokoyami no keiyaku KEGARETA-SHOUJO feat. GUMI (Short Ver.).osz",
    "957808 Fractal Dreamers - Module_410.osz",
    "957842 antiPLUR - One Life Left to Live.osz",
    "966240 Creo - Challenger.osz",
    "972302 VINXIS - A Centralized View.osz",
    "972887 HyuN - Illusion of Inflict.osz",
    "1008600 LukHash - WHEN AN ANGEL DIES.osz",
    "1032103 LukHash - H8 U.osz",
];
const LIST_D: [&str; 10] = [
    "943516 antiPLUR - Clockwork Spooks.osz",
    "946394 VINXIS - Three Times The Original Charm.osz",
    "966408 antiPLUR - One Life Left to Live.osz",
    "971561 antiPLUR - Runengon.osz",
    "983864 James Landino - Shiba Island.osz",
    "989512 BilliumMoto - 1xMISS.osz",
    "994104 James Landino - Reaction feat. Slyleaf.osz",
    "1003217 nekodex - circles!.osz",
    "1009907 James Landino & Kabuki - Birdsong.osz",
    "1015169 Thaehan - Insert Coin.osz",
];
