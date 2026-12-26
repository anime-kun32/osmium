//! The game files downloaded from osu!'s own update server when there is no osu!(stable) install to copy them from: asked first, each
//! file checked against the hash the server lists, kept in `osu!(stable)` beside the binary. Off with `LEGACY=1`.
use std::{fs, path::Path};
use crate::{discord::json_field, online_ui::osu_get};

/// Stable's update list: one object per file of the release stream.
const LIST: &str = "https://osu.ppy.sh/web/check-updates.php?action=check&stream=Stable40";
const QUESTION: &str = "osmium! couldn't find osu!(stable) on this PC.\nWould you like to download its files (about 62MB) from the osu! server?";
const YES: &str = "Yes, download them!";

/// `name`'s https address and MD5 in the update list (only an address on ppy.sh counts).
fn entry(list: &str, name: &str) -> Option<(String, String)> {
    let item = list.split('}').find(|o| json_field(o, "filename").as_deref() == Some(name))?;
    let url = json_field(item, "url_full")?;
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let host = rest.split('/').next()?;
    (host == "ppy.sh" || host.ends_with(".ppy.sh")).then(|| (format!("https://{rest}"), json_field(item, "file_hash").unwrap_or_default()))
}

/// The three game files into `dir` (built aside, then swapped in: a failed download leaves nothing behind).
fn download(dir: &Path) -> Result<(), String> {
    let list = osu_get(LIST).map(|b| String::from_utf8_lossy(&b).into_owned()).ok_or("the file list didn't arrive")?;
    let tmp = dir.with_extension("new");
    let _ = fs::remove_dir_all(&tmp);
    let fetch = || -> Result<(), String> {
        fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        for name in osm_assets::local::FILES {
            eprintln!("osmium: Downloading {name}...");
            let (url, hash) = entry(&list, name).ok_or(format!("{name} isn't in the file list"))?;
            let body = osu_get(&url).ok_or(format!("{name} didn't arrive"))?;
            if osm_render::bancho::md5_hex(&body) != hash { return Err(format!("{name} arrived damaged")) }
            fs::write(tmp.join(name), body).map_err(|e| format!("{}: {e}", tmp.join(name).display()))?;
        }
        let _ = fs::remove_dir_all(dir);
        fs::rename(&tmp, dir).map_err(|e| format!("{}: {e}", dir.display()))
    };
    fetch().inspect_err(|_| { let _ = fs::remove_dir_all(&tmp); })
}

/// The question in the system's own message window; None when there is none to show it.
#[cfg(windows)]
fn ask_window() -> Option<bool> {
    #[link(name = "user32")]
    extern "system" { fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32; }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // MB_YESNO | MB_ICONQUESTION; IDYES
    Some(unsafe { MessageBoxW(std::ptr::null_mut(), wide(QUESTION).as_ptr(), wide("osmium!").as_ptr(), 0x4 | 0x20) } == 6)
}

#[cfg(target_os = "macos")]
fn ask_window() -> Option<bool> {
    let script = format!("display dialog \"{}\" with title \"osmium!\" buttons {{\"Cancel\", \"{YES}\"}} default button 2", QUESTION.replace('\n', "\\n"));
    std::process::Command::new("osascript").args(["-e", &script]).output().ok().map(|o| o.status.success())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn ask_window() -> Option<bool> {
    use std::process::{Command, Stdio};
    let kdialog = ["--title", "osmium!", "--yes-label", YES, "--no-label", "Cancel", "--yesno", QUESTION];
    let zenity = ["--question", "--title", "osmium!", "--ok-label", YES, "--cancel-label", "Cancel", "--text", QUESTION];
    let tools = if crate::platform::portal_is_kde() { [("kdialog", &kdialog[..]), ("zenity", &zenity[..])] } else { [("zenity", &zenity[..]), ("kdialog", &kdialog[..])] };
    tools.iter().find_map(|(cmd, args)| Command::new(cmd).args(*args).stderr(Stdio::null()).status().ok()).map(|s| s.success())
}

/// Without a message window, the question on the terminal the game was started from (no terminal: not asked, so nothing is downloaded).
fn ask_terminal() -> bool {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() { return false }
    eprint!("{QUESTION} [y/N] ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).is_ok() && line.trim().eq_ignore_ascii_case("y")
}

/// With no install and no `assets` folder yet: ask, then download the game files for `osm_assets::local::prepare` to use. Declined, the
/// launch goes on to its "no install found" error.
// shortcut: nothing is shown while the 62 MB arrive (only the terminal's lines), show a progress window if the wait gets complaints
pub fn offer() {
    if !osm_assets::local::missing() || !ask_window().unwrap_or_else(ask_terminal) { return }
    if let Err(e) = download(&osm_assets::local::downloaded()) {
        crate::fatal(&format!("Couldn't download osu!(stable)'s files ({e}).\nPlease check your connection and try again!"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn entry_reads_the_list_and_refuses_other_hosts() {
        let list = r#"[{"filename":"bass.dll","file_hash":"aa","url_full":"http:\/\/m1.ppy.sh\/r\/bass.dll\/f_aa"},{"filename":"osu!.exe","file_hash":"bb","url_full":"http:\/\/m3.ppy.sh\/r\/osu!.exe\/f_bb"},{"filename":"osu!ui.dll","file_hash":"cc","url_full":"http:\/\/evilppy.sh\/x"}]"#;
        assert_eq!(super::entry(list, "osu!.exe"), Some(("https://m3.ppy.sh/r/osu!.exe/f_bb".into(), "bb".into())));
        assert_eq!(super::entry(list, "osu!ui.dll"), None);
        assert_eq!(super::entry(list, "osu!gameplay.dll"), None);
    }
}
