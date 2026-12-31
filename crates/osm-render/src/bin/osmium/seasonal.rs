//! Seasonal menu backgrounds: the URL list from `/web/osu-getseasonal.php`, each image
//! cached as `Data/bg/online_background_<md5(url) hex>.jpg` and shown in turn.
use osm_assets::Image;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver},
};

#[derive(Default)]
pub struct Seasonal {
    list: Option<Vec<String>>,
    /// Index into `list`, None = not picked yet
    idx: Option<usize>,
    /// The list request failed, seasonal backgrounds are off for the session
    failed: bool,
    list_req: Option<Receiver<Option<Vec<String>>>>,
    /// The image download in flight (decoded image, None = unusable file)
    dl: Option<Receiver<Option<Image>>>,
}

pub enum Event {
    None,
    ListIn,
    Loaded(Option<Image>),
}

/// The cfg's `SeasonalBackgrounds` read like stable's lenient enum setting: a number is the enum value (0 Sometimes, 1 Never,
/// 2 Always, anything else neither), else a name in any case, else the default Sometimes. True for Sometimes / Always.
pub fn shows(mode: &str) -> bool {
    let m = mode.trim();
    match m.parse::<i32>() {
        Ok(n) => n == 0 || n == 2,
        Err(_) => !m.eq_ignore_ascii_case("never"),
    }
}

impl Seasonal {
    /// stable's `ShowSeasonal`: "Sometimes" and "Always" behave the same in the client (the server picks what to serve); off once the
    /// list request failed this session
    pub fn enabled(&self, mode: &str) -> bool {
        !self.failed && shows(mode)
    }

    /// The list is in; otherwise starts the request unless one runs.
    pub fn ready(&mut self) -> bool {
        if self.list.is_none() && self.list_req.is_none() {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(
                    get(&format!(
                        "{}/web/osu-getseasonal.php",
                        osm_render::bancho::web("osu")
                    ))
                    .and_then(|b| parse_list(&String::from_utf8_lossy(&b))),
                );
            });
            self.list_req = Some(rx);
        }
        self.list.is_some()
    }

    /// Steps to the next image (unless `hold`: the current background is an online one that has not started fading in) and
    /// returns `(handled, image to show now)`. A cached file is decoded here; a missing one is downloaded (`poll` hands it over).
    pub fn show(&mut self, dir: &Path, hold: bool) -> (bool, Option<Image>) {
        let Some(list) = self.list.as_ref().filter(|l| !l.is_empty()) else {
            return (false, None);
        };
        if self.dl.is_none() && !hold {
            self.idx = Some(match self.idx {
                None => super::rng().next_range(0, list.len() as i32) as usize,
                Some(i) => (i + 1) % list.len(),
            });
        }
        let url = list[self.idx.unwrap_or(0).min(list.len() - 1)].clone();
        if self.dl.is_some() {
            return (true, None);
        }
        let path = cache_path(dir, &url);
        if path.exists() {
            let img = load(&path);
            return (img.is_some(), img);
        }
        let _ = std::fs::create_dir_all(dir);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            if let Some(b) = get(&url) {
                let _ = std::fs::write(&path, b);
            }
            let _ = tx.send(load(&path));
        });
        self.dl = Some(rx);
        (true, None)
    }

    pub fn poll(&mut self) -> Event {
        if let Some(r) = self.list_req.as_ref().and_then(|r| r.try_recv().ok()) {
            self.list_req = None;
            match r {
                Some(l) => self.list = Some(l),
                None => self.failed = true,
            }
            return Event::ListIn;
        }
        if let Some(r) = self.dl.as_ref().and_then(|r| r.try_recv().ok()) {
            self.dl = None;
            return Event::Loaded(r);
        }
        Event::None
    }
}

#[cfg(not(target_os = "wasi"))]
fn get(url: &str) -> Option<Vec<u8>> {
    ureq::get(url)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .ok()
}
#[cfg(target_os = "wasi")]
fn get(url: &str) -> Option<Vec<u8>> {
    osm_render::web::get_body(url, 64 << 20)
}

/// `qepybCg…`: decode, deleting a file that is not an image
fn load(path: &Path) -> Option<Image> {
    let img = std::fs::read(path)
        .ok()
        .and_then(|b| osm_assets::decode_any(&b));
    if img.is_none() {
        let _ = std::fs::remove_file(path);
    }
    img
}

fn cache_path(dir: &Path, url: &str) -> PathBuf {
    let hex: String = osm_assets::osz2::md5(url.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    dir.join(format!("online_background_{hex}.jpg"))
}

/// The response is a JSON array of strings (`["https:\/\/assets.ppy.sh\/…jpg", …]`).
fn parse_list(s: &str) -> Option<Vec<String>> {
    let s = s.trim().strip_prefix('[')?.strip_suffix(']')?;
    let (mut out, mut cur, mut chars) = (vec![], None::<String>, s.chars());
    while let Some(c) = chars.next() {
        match (&mut cur, c) {
            (None, '"') => cur = Some(String::new()),
            (None, c) if c == ',' || c.is_whitespace() => {}
            (None, _) => return None,
            (Some(_), '"') => out.push(cur.take()?),
            (Some(v), '\\') => match chars.next()? {
                'u' => v.push(char::from_u32(
                    u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok()?,
                )?),
                'n' => v.push('\n'),
                't' => v.push('\t'),
                'r' => v.push('\r'),
                'b' => v.push('\u{8}'),
                'f' => v.push('\u{c}'),
                e => v.push(e),
            },
            (Some(v), c) => v.push(c),
        }
    }
    cur.is_none().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_and_cache_name() {
        assert_eq!(
            parse_list(r#"["https:\/\/a.ppy.sh\/x.jpg", "b\u0041"]"#).unwrap(),
            ["https://a.ppy.sh/x.jpg", "bA"]
        );
        assert_eq!(parse_list("[]").unwrap(), Vec::<String>::new());
        assert!(parse_list("<html>").is_none());
        // md5("") = d41d8cd9…
        assert_eq!(
            cache_path(Path::new("bg"), ""),
            Path::new("bg/online_background_d41d8cd98f00b204e9800998ecf8427e.jpg")
        );
        // stable's lenient enum read: numbers, any case, unknown names = Sometimes
        assert!(
            shows("Sometimes")
                && shows("ALWAYS")
                && shows("2")
                && shows("0")
                && shows("bogus")
                && shows("")
        );
        assert!(!shows("Never") && !shows("never") && !shows("1") && !shows("5"));
    }

    /// network: `cargo test -p osm-render --features window --bin osmium -- --ignored seasonal_live`
    #[test]
    #[ignore]
    fn seasonal_live() {
        let dir = std::env::temp_dir().join(format!("osm-seasonal-{}", std::process::id()));
        let mut s = Seasonal::default();
        let wait = |s: &mut Seasonal| loop {
            match s.poll() {
                Event::None => std::thread::sleep(std::time::Duration::from_millis(20)),
                e => break e,
            }
        };
        assert!(!s.ready());
        assert!(
            matches!(wait(&mut s), Event::ListIn) && s.ready(),
            "list request failed"
        );
        assert!(matches!(s.show(&dir, false), (true, None)));
        let Event::Loaded(Some(img)) = wait(&mut s) else {
            panic!("download failed")
        };
        eprintln!(
            "{} urls, image {}x{}",
            s.list.as_ref().unwrap().len(),
            img.w,
            img.h
        );
        // cached now: shown at once on the same index
        assert!(matches!(s.show(&dir, true), (true, Some(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
