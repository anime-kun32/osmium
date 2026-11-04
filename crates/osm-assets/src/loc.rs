//! English UI strings (`OsuString` key -> text), read from the user's own `osu!.exe` at runtime.
//! They are the string "en" of `osu.Properties.Resources`, parsed as `Key=Value` lines.
//! That resource sits in an assembly embedded as an encrypted manifest resource
//! whose key changes with every build, so instead of porting that the game's own code reads it: the .NET helper
//! `tools/osmium-locdump` loads osu!.exe, runs its module constructor and prints the table. The result is cached per exe build.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// English strings from `osu!.exe` in table order (= `OsuString` enum order), or None when no .NET runtime / helper could produce them.
/// Cached as `Localisation/osmium-en-<md5 of the exe>.txt` (stable ignores it). The port's branding replaces "osu!" with "osmium!".
pub fn english(exe: &Path) -> Option<Vec<(String, String)>> {
    let pe = std::fs::read(exe).ok()?;
    let hex: String = crate::osz2::md5(&pe).iter().map(|b| format!("{b:02x}")).collect();
    let dir = exe.parent()?.join("Localisation");
    let cache = dir.join(format!("osmium-en-{hex}.txt"));
    if !cache.exists() {
        std::fs::create_dir_all(&dir).ok()?;
        let tmp = cache.with_extension("txt.new");
        if !helper_commands(exe, &tmp).into_iter().any(|c| run(c, Duration::from_secs(60))) { let _ = std::fs::remove_file(&tmp); return None }
        std::fs::rename(&tmp, &cache).ok()?;
        // caches of older builds
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("osmium-en-") && e.path() != cache { let _ = std::fs::remove_file(e.path()); }
        }
    }
    let text = String::from_utf8(std::fs::read(&cache).ok()?).ok()?;
    Some(text.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| !k.is_empty()).map(|(k, v)| (k.to_string(), v.trim_end_matches('\r').replace("osu!", "osmium!"))).collect())
}

/// Ways to run the helper, in order: the .NET Framework build directly on Windows (osu!stable needs .NET Framework anyway), else
/// `dotnet` with the net8.0 build (any runtime >= 8), else `mono` with the .NET Framework build. The helper is looked up next to the
/// osmium binary, then in the repo's build output.
/// shortcut: no Wine runner (needs wine-mono, untested), add one if Linux players turn out to have neither dotnet nor mono.
fn helper_commands(exe: &Path, out: &Path) -> Vec<Command> {
    let dirs = [std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)), Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/osmium-locdump/bin/Release"))];
    let find = |sub: &str, file: &str| dirs.iter().flatten().flat_map(|d| [d.join(file), d.join(sub).join(file)]).find(|p| p.exists());
    let (dll, fx) = (find("net8.0", "osmium-locdump.dll"), find("net48", "osmium-locdump.exe"));
    let mut cmds = vec![];
    let with = |mut c: Command| { c.arg(exe).arg(out); c };
    if cfg!(windows) { if let Some(f) = &fx { cmds.push(with(Command::new(f))) } }
    if let Some(d) = &dll { let mut c = Command::new("dotnet"); c.arg(d); cmds.push(with(c)) }
    if !cfg!(windows) { if let Some(f) = &fx { let mut c = Command::new("mono"); c.arg(f); cmds.push(with(c)) } }
    cmds
}

/// Run `c` (quietly) and wait up to `limit`; true when it exited successfully.
fn run(mut c: Command, limit: Duration) -> bool {
    let Ok(mut child) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let t = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if t.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => { let _ = child.kill(); let _ = child.wait(); return false }
        }
    }
}

/// `Localisation/<lang>.txt` of the install (stable keeps downloaded language files there).
pub fn file(inst: &Path, lang: &str) -> std::path::PathBuf { inst.join("Localisation").join(format!("{lang}.txt")) }

/// The table for `lang`: the English table with the `Key=Value` lines of `Localisation/<lang>.txt` laid over it
/// (keys that aren't `OsuString` names are skipped, as `Enum.Parse` throws for them). None if that file is missing or unreadable.
pub fn localised(english: &[(String, String)], inst: &Path, lang: &str) -> Option<Vec<(String, String)>> {
    if lang == "en" { return Some(english.to_vec()) }
    let text = String::from_utf8(std::fs::read(file(inst, lang)).ok()?).ok()?;
    let over: std::collections::HashMap<&str, &str> = text.trim_start_matches('\u{feff}').lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| !k.is_empty()).collect();
    Some(english.iter().map(|(k, v)| (k.clone(), over.get(k.as_str()).map_or_else(|| v.clone(), |o| o.trim_end_matches('\r').replace("osu!", "osmium!")))).collect())
}

/// Download `Localisation/<lang>.txt` from stable's release server (`https://m1.ppy.sh/release/Localisation/<lang>.txt?<date>`,
/// saved as `.txt.new`, then moved over the `.txt`). Blocking; true when the file is in place.
/// shortcut: shells out to curl (no HTTP crate in the workspace), switch to a crate if curl turns out to be missing on targets.
pub fn download(inst: &Path, lang: &str) -> bool {
    let dst = file(inst, lang);
    let tmp = dst.with_extension("txt.new");
    if std::fs::create_dir_all(dst.parent().unwrap()).is_err() { return false }
    let ok = std::process::Command::new("curl").args(["-fsSL", "--max-time", "30", "-o"]).arg(&tmp)
        .arg(format!("https://m1.ppy.sh/release/Localisation/{lang}.txt")).status().is_ok_and(|s| s.success());
    ok && std::fs::rename(&tmp, &dst).is_ok() || { let _ = std::fs::remove_file(&tmp); false }
}

/// The language for an empty / "unknown" `Language` setting: stable takes the UI culture name, its first two letters except for ms / vi / zh
/// (the full name). Here the culture comes from `LANG` (`pt_PT.UTF-8` → `pt-PT` → `pt`).
pub fn system_language() -> String {
    let v = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let name = v.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    match name.get(..2) {
        Some("ms" | "vi" | "zh") => name,
        Some(p) if name != "POSIX" => p.into(),
        _ => "en".into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn language_file_overlays_english() {
        let d = std::env::temp_dir().join("osm_loc_overlay");
        std::fs::create_dir_all(d.join("Localisation")).unwrap();
        std::fs::write(d.join("Localisation/ru.txt"), "\u{feff}Options_Options=Опции\r\nNotAKey=x\r\n=y\r\nOptions_HeaderBlurb=Настройка osu!\r\n").unwrap();
        let en = vec![("Options_Options".to_string(), "Options".to_string()), ("Options_HeaderBlurb".into(), "b".into()), ("General_Cancel".into(), "Cancel".into())];
        let ru = super::localised(&en, &d, "ru").unwrap();
        assert_eq!(ru, [("Options_Options".into(), "Опции".into()), ("Options_HeaderBlurb".into(), "Настройка osmium!".into()), ("General_Cancel".into(), "Cancel".into())]);
        assert!(super::localised(&en, &d, "ja").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn real_install() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/osu!.exe");
        if !p.exists() { return }
        let en: std::collections::HashMap<_, _> = super::english(&p).expect("en table").into_iter().collect();
        assert_eq!(en["Options_Options"], "Options");
        assert_eq!(en["Options_HeaderBlurb"], "Change the way osmium! behaves");
        assert!(en.len() > 1200);
    }
}
