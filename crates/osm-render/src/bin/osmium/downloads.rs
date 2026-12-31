//! osu!direct downloads (stable's active download list): `direct::download_url` (the mirror, else the bancho server) into Downloads/,
//! then moved into Songs/ where the watcher imports it. At most two run at a time, started in list order; a finished one leaves the list.
//! Progress = received / max(expected size, Content-Length). Cancelling stops the transfer and finishes it as failed (silently).
use osm_render::downloads::{Item, Status};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
};

/// How a download ended (for the notifications / sound): `None` = silently (network error, cancel, an unknown error page).
pub enum Done {
    Ok,
    NotAvailable(u32),
    Failed,
    NotWriteable,
}

#[derive(Default)]
struct Shared {
    progress: Mutex<Option<f64>>,
    cancel: AtomicBool,
    done: Mutex<Option<Option<Done>>>,
}

struct Download {
    id: u64,
    set_id: u32,
    filename: String,
    title: String,
    no_video: bool,
    size: u64,
    status: Status,
    shared: Arc<Shared>,
}

#[derive(Default)]
pub struct Downloads {
    list: Vec<Download>,
    next: u64,
}

impl Downloads {
    /// `StartDownload`: queued unless that set is already in the list (false: stable's "already being downloaded" message).
    pub fn add(
        &mut self,
        set_id: u32,
        filename: &str,
        title: &str,
        no_video: bool,
        size: u64,
    ) -> bool {
        if self.list.iter().any(|d| d.set_id == set_id) {
            return false;
        }
        self.next += 1;
        // Path.GetInvalidFileNameChars (Windows set) become '_'
        let filename = filename
            .chars()
            .map(|c| {
                if c < ' ' || "\"<>|:*?\\/".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        self.list.push(Download {
            id: self.next,
            set_id,
            filename,
            title: title.into(),
            no_video,
            size,
            status: Status::Waiting,
            shared: Default::default(),
        });
        true
    }

    /// Queued or running.
    pub fn active(&self) -> bool {
        !self.list.is_empty()
    }
    /// the listed download of a set
    pub fn id_of(&self, set_id: u32) -> Option<u64> {
        self.list.iter().find(|d| d.set_id == set_id).map(|d| d.id)
    }
    /// (set, progress 0..1) of the running ones, for the result rows
    pub fn progress(&self, set_id: u32) -> Option<f64> {
        self.list
            .iter()
            .find(|d| d.set_id == set_id)
            .map(|d| d.shared.progress.lock().unwrap().unwrap_or(0.0))
    }

    pub fn abort(&mut self, id: u64) {
        if let Some(d) = self.list.iter().find(|d| d.id == id) {
            d.shared.cancel.store(true, Relaxed);
            if d.status == Status::Waiting {
                *d.shared.done.lock().unwrap() = Some(None)
            }
        }
    }

    /// Once per frame: finished downloads become `Done` (listed until the next call); waiting ones start while fewer than two run.
    /// Returns (started (set, title), finished (set, title, how)).
    #[allow(clippy::type_complexity)]
    /// `login`: (username, password MD5), sent only to the bancho server.
    pub fn update(
        &mut self,
        inst: &Path,
        login: &(String, String),
    ) -> (Vec<(u32, String)>, Vec<(u32, String, Option<Done>)>) {
        self.update_with(inst, |inst, set, name, nv, size, shared| {
            let url = osm_render::direct::download_url(set, nv, &login.0, &login.1);
            std::thread::spawn(move || {
                let r = url.and_then(|u| fetch(&u, &inst, set, &name, size, &shared));
                *shared.done.lock().unwrap() = Some(r)
            });
        })
    }

    #[allow(clippy::type_complexity)]
    fn update_with(
        &mut self,
        inst: &Path,
        mut start: impl FnMut(PathBuf, u32, String, bool, u64, Arc<Shared>),
    ) -> (Vec<(u32, String)>, Vec<(u32, String, Option<Done>)>) {
        let (mut out, mut started) = (vec![], vec![]);
        // last poll's finished ones were shown to the panel with their final progress: now they leave
        self.list.retain(|d| d.status != Status::Done);
        for d in &mut self.list {
            if let Some(r) = d.shared.done.lock().unwrap().take() {
                d.status = Status::Done;
                out.push((d.set_id, d.title.clone(), r))
            } else if d.status == Status::Starting && d.shared.progress.lock().unwrap().is_some() {
                d.status = Status::Downloading
            }
        }
        let running = self
            .list
            .iter()
            .filter(|d| !matches!(d.status, Status::Waiting | Status::Done))
            .count();
        for d in self
            .list
            .iter_mut()
            .filter(|d| d.status == Status::Waiting)
            .take(2usize.saturating_sub(running))
        {
            d.status = Status::Starting;
            start(
                inst.to_path_buf(),
                d.set_id,
                d.filename.clone(),
                d.no_video,
                d.size,
                d.shared.clone(),
            );
            started.push((d.set_id, d.title.clone()));
        }
        (started, out)
    }

    /// The panel's view of the list
    pub fn items(&self) -> Vec<Item> {
        self.list
            .iter()
            .map(|d| Item {
                id: d.id,
                title: d.title.clone(),
                status: d.status,
                progress: *d.shared.progress.lock().unwrap(),
            })
            .collect()
    }
}

fn fetch(url: &str, inst: &Path, set_id: u32, name: &str, size: u64, sh: &Shared) -> Option<Done> {
    let dl = inst.join("Downloads").join(name);
    fs::create_dir_all(inst.join("Downloads")).ok()?;
    if dl.exists() && fs::remove_file(&dl).is_err() {
        return None;
    }
    // Some(false): the host has no such set
    let got = (|| {
        // mirrors ask for the client's own User-Agent; the bancho server gets stable's
        #[cfg(not(target_os = "wasi"))]
        let ua = if osm_render::direct::mirror().is_some() {
            osm_render::direct::USER_AGENT
        } else {
            "osu!"
        };
        #[cfg(not(target_os = "wasi"))]
        let mut r = match ureq::get(url).header("User-Agent", ua).call() {
            Ok(r) => r,
            // every mirror confirmed the set doesn't exist: stable's DOWNLOAD_NOT_AVAILABLE
            Err(ureq::Error::StatusCode(404)) => return Some(false),
            Err(_) => return None,
        };
        #[cfg(not(target_os = "wasi"))]
        let (total, mut body) = (
            r.headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(0),
            r.body_mut().with_config().reader(),
        );
        #[cfg(target_os = "wasi")]
        let body = osm_render::web::get(url)?;
        #[cfg(target_os = "wasi")]
        if body.status == 404 {
            return Some(false);
        }
        #[cfg(target_os = "wasi")]
        let mut body = Some(body).filter(|r| (200..300).contains(&r.status))?;
        #[cfg(target_os = "wasi")]
        let total = body.len.unwrap_or(0);
        let mut f = fs::File::create(&dl).ok()?;
        let (mut buf, mut got) = (vec![0u8; 64 << 10], 0u64);
        loop {
            if sh.cancel.load(Relaxed) {
                return None;
            }
            let n = body.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut f, &buf[..n]).ok()?;
            got += n as u64;
            let of = size.max(total);
            *sh.progress.lock().unwrap() = Some(if of == 0 { 0.0 } else { got as f64 / of as f64 });
        }
        Some(true)
    })();
    if got != Some(true) {
        let _ = fs::remove_file(&dl);
        return got.map(|_| Done::NotAvailable(set_id));
    }
    let songs = osm_assets::songs_dir(&inst);
    let dest = songs.join(name);
    if dest.exists() && fs::remove_file(&dest).is_err() {
        let _ = fs::remove_file(&dl);
        return Some(Done::NotWriteable);
    }
    let len = fs::metadata(&dl).ok()?.len();
    if len <= 100 {
        let text = fs::read_to_string(&dl).unwrap_or_default();
        let _ = fs::remove_file(&dl);
        if let Some(e) = text.strip_prefix("ERROR:") {
            return (e.trim() == "DOWNLOAD_NOT_AVAILABLE").then_some(Done::NotAvailable(set_id));
        }
        return Some(Done::Failed);
    }
    // stable's 248-char path cap (it trims the name it shows, the file keeps its own name)
    let full = fs::canonicalize(&songs)
        .unwrap_or(songs)
        .to_string_lossy()
        .chars()
        .count() as i64;
    let over = full + name.chars().count() as i64 - 248;
    if over > 0 && over >= name.chars().count() as i64 - 5 {
        let _ = fs::remove_file(&dl);
        return Some(Done::Failed);
    }
    fs::rename(&dl, &dest).ok().map(|_| Done::Ok)
}

#[test]
fn queue_runs_two_in_order_and_skips_duplicates() {
    let mut d = Downloads::default();
    for s in 1..=3 {
        assert!(d.add(s, &format!("{s} a - b.osz"), "x", false, 0))
    }
    assert!(!d.add(2, "2 again.osz", "x", false, 0));
    let mut started = vec![];
    d.update_with(Path::new("."), |_, s, _, _, _, _| started.push(s));
    assert_eq!(started, [1, 2]);
    let _ = d.id_of(1);
    // the first finishes: it leaves the list and the third starts
    *d.list[0].shared.done.lock().unwrap() = Some(None);
    *d.list[0].shared.progress.lock().unwrap() = Some(1.0);
    let (_, done) = d.update_with(Path::new("."), |_, s, _, _, _, _| started.push(s));
    assert_eq!((done.len(), started), (1, vec![1, 2, 3]));
    // listed once more as Done with its final progress, then gone
    assert!(d
        .items()
        .iter()
        .any(|i| i.id == 1 && i.status == Status::Done && i.progress == Some(1.0)));
    d.update_with(Path::new("."), |_, _, _, _, _, _| ());
    assert_eq!(d.list.iter().map(|x| x.set_id).collect::<Vec<_>>(), [2, 3]);
}

/// Downloads a real set (no video) from hinai into a temporary install's Songs/.
#[test]
#[ignore]
fn fetch_live() {
    let inst = std::env::temp_dir().join(format!("osm-dl-{}", std::process::id()));
    let _ = fs::create_dir_all(osm_assets::songs_dir(&inst));
    let got = fetch(
        "https://mirror.hinamizawa.ai/api/v1/hinai/d/1011011n",
        &inst,
        1011011,
        "1011011.osz",
        0,
        &Shared::default(),
    );
    let ok = matches!(got, Some(Done::Ok))
        && fs::metadata(inst.join("Songs/1011011.osz")).is_ok_and(|m| m.len() > 100);
    let _ = fs::remove_dir_all(&inst);
    assert!(ok);
}
