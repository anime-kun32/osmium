//! The game files downloaded from osu!'s own update server when there is no osu!(stable) install to copy them from: asked first, each
//! file checked against the hash the server lists, kept in `osu!(stable)` beside the binary. Off with `LEGACY=1`. Android doesn't ask: a phone
//! never has an install.
use super::super::{discord::json_field, online_ui::osu_get};
use osm_render::crash::updater::Progress;
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc,
    },
};

/// Stable's update list: one object per file of the release stream.
const LIST: &str = "https://osu.ppy.sh/web/check-updates.php?action=check&stream=Stable40";
const QUESTION: &str = "osmium! couldn't find osu!(stable) on this PC.\nWould you like to download its files (about 62MB) from the osu! server?";
#[cfg(not(any(windows, target_os = "android")))]
const YES: &str = "Yes, download them!";

/// `name`'s https address, MD5 and size in the update list (only an address on ppy.sh counts).
fn entry(list: &str, name: &str) -> Option<(String, String, u64)> {
    let item = list
        .split('}')
        .find(|o| json_field(o, "filename").as_deref() == Some(name))?;
    let url = json_field(item, "url_full")?;
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let host = rest.split('/').next()?;
    let size = json_field(item, "filesize")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (host == "ppy.sh" || host.ends_with(".ppy.sh")).then(|| {
        (
            format!("https://{rest}"),
            json_field(item, "file_hash").unwrap_or_default(),
            size,
        )
    })
}

/// A GET's body as stable's requests ask for it, each part's size added to `done` as it arrives.
fn get(url: &str, done: &AtomicU64) -> Option<Vec<u8>> {
    let mut r = ureq::get(url).header("User-Agent", "osu!").call().ok()?;
    let mut rd = r.body_mut().with_config().limit(64 << 20).reader();
    let (mut out, mut buf) = (vec![], [0u8; 65536]);
    loop {
        let n = std::io::Read::read(&mut rd, &mut buf).ok()?;
        if n == 0 {
            return Some(out);
        }
        out.extend_from_slice(&buf[..n]);
        done.fetch_add(n as u64, Relaxed);
    }
}

/// The three game files into `dir` (built aside, then swapped in: a failed download leaves nothing behind).
fn download(dir: &Path, progress: &Progress) -> Result<(), String> {
    let status = |s: String| {
        eprintln!("osmium: {s}");
        *progress.status.lock().unwrap_or_else(|e| e.into_inner()) = s
    };
    status("Checking for updates...".into());
    let list = osu_get(LIST)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .ok_or("the file list didn't arrive")?;
    let files = osm_assets::local::FILES.map(|name| (name, entry(&list, name)));
    progress.total.store(
        files.iter().filter_map(|f| f.1.as_ref()).map(|e| e.2).sum(),
        Relaxed,
    );
    let tmp = dir.with_extension("new");
    let _ = fs::remove_dir_all(&tmp);
    let fetch = || -> Result<(), String> {
        fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for (name, e) in files {
            status(format!("Downloading {name}"));
            let (url, hash, _) = e.ok_or(format!("{name} isn't in the file list"))?;
            let body = get(&url, &progress.done).ok_or(format!("{name} didn't arrive"))?;
            if osm_render::bancho::md5_hex(&body) != hash {
                return Err(format!("{name} arrived damaged"));
            }
            fs::write(tmp.join(name), body)
                .map_err(|e| format!("{}: {e}", tmp.join(name).display()))?;
        }
        let _ = fs::remove_dir_all(dir);
        fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))
    };
    fetch().inspect_err(|_| {
        let _ = fs::remove_dir_all(&tmp);
    })
}

/// Android: the download and the `assets` folder made from it, tried again until the connection is there. Anything else that goes wrong
/// stays on the screen.
fn set_up(progress: &Progress) {
    let show = |s: &str| {
        eprintln!("osmium: {s}");
        *progress.status.lock().unwrap_or_else(|e| e.into_inner()) = s.into()
    };
    while let Err(e) = download(&osm_assets::local::downloaded(), progress) {
        show(&format!(
            "Couldn't download osu!(stable)'s files ({e}). Trying again..."
        ));
        std::thread::sleep(std::time::Duration::from_secs(5));
        progress.done.store(0, Relaxed);
    }
    show("Preparing files...");
    if let Err(e) = osm_assets::local::prepare() {
        show(&format!("Couldn't prepare osu!(stable)'s files ({e})."));
        loop {
            std::thread::park()
        }
    }
}

/// The question in the system's own message window; None when there is none to show it.
#[cfg(windows)]
fn ask_window() -> Option<bool> {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: *mut std::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            kind: u32,
        ) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // MB_YESNO | MB_ICONQUESTION; IDYES
    Some(
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                wide(QUESTION).as_ptr(),
                wide("osmium!").as_ptr(),
                0x4 | 0x20,
            )
        } == 6,
    )
}

#[cfg(target_os = "macos")]
fn ask_window() -> Option<bool> {
    let script = format!("display dialog \"{}\" with title \"osmium!\" buttons {{\"Cancel\", \"{YES}\"}} default button 2", QUESTION.replace('\n', "\\n"));
    std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .ok()
        .map(|o| o.status.success())
}

/// (`set_up` never asks)
#[cfg(target_os = "android")]
fn ask_window() -> Option<bool> {
    Some(true)
}

#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
fn ask_window() -> Option<bool> {
    use std::process::{Command, Stdio};
    let kdialog = [
        "--title",
        "osmium!",
        "--yes-label",
        YES,
        "--no-label",
        "Cancel",
        "--yesno",
        QUESTION,
    ];
    let zenity = [
        "--question",
        "--title",
        "osmium!",
        "--ok-label",
        YES,
        "--cancel-label",
        "Cancel",
        "--text",
        QUESTION,
    ];
    let tools = if super::super::platform::portal_is_kde() {
        [("kdialog", &kdialog[..]), ("zenity", &zenity[..])]
    } else {
        [("zenity", &zenity[..]), ("kdialog", &kdialog[..])]
    };
    tools
        .iter()
        .find_map(|(cmd, args)| {
            Command::new(cmd)
                .args(*args)
                .stderr(Stdio::null())
                .status()
                .ok()
        })
        .map(|s| s.success())
}

/// Without a message window, the question on the terminal the game was started from (no terminal: not asked, so nothing is downloaded).
fn ask_terminal() -> bool {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{QUESTION} [y/N] ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
}

/// With no install and no `assets` folder yet: ask, then download the game files for `osm_assets::local::prepare` to use, stable's
/// updater window showing the progress (closing it ends the launch; without a window only the terminal's lines show). Declined, the
/// launch goes on to its "no install found" error. True when the files were downloaded: the window used this process's one event
/// loop, so the game must be started again.
pub fn offer() -> bool {
    if !osm_assets::local::missing() || !ask_window().unwrap_or_else(ask_terminal) {
        return false;
    }
    let progress = Arc::new(Progress::default());
    let job = {
        let p = progress.clone();
        std::thread::spawn(move || {
            if cfg!(target_os = "android") {
                set_up(&p);
                return Ok(());
            }
            download(&osm_assets::local::downloaded(), &p)
        })
    };
    match osm_render::crash::updater::show(&progress, || job.is_finished()) {
        Ok(true) => {}
        Ok(false) => std::process::exit(0),
        Err(e) => eprintln!("osmium: no window for the download's progress ({e})"),
    }
    if let Err(e) = job.join().unwrap_or(Err("it crashed".into())) {
        super::super::fatal(&format!("Couldn't download osu!(stable)'s files ({e}).\nPlease check your connection and try again!"))
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn entry_reads_the_list_and_refuses_other_hosts() {
        let list = r#"[{"filename":"bass.dll","file_hash":"aa","url_full":"http:\/\/m1.ppy.sh\/r\/bass.dll\/f_aa"},{"filename":"osu!.exe","file_hash":"bb","filesize":"12","url_full":"http:\/\/m3.ppy.sh\/r\/osu!.exe\/f_bb"},{"filename":"osu!ui.dll","file_hash":"cc","url_full":"http:\/\/evilppy.sh\/x"}]"#;
        assert_eq!(
            super::entry(list, "osu!.exe"),
            Some(("https://m3.ppy.sh/r/osu!.exe/f_bb".into(), "bb".into(), 12))
        );
        assert_eq!(super::entry(list, "osu!ui.dll"), None);
        assert_eq!(super::entry(list, "osu!gameplay.dll"), None);
    }
}
