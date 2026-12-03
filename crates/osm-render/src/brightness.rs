//! The screen's own brightness, for osmium's hit object brightness past 100 % (an osmium extra): during gameplay the game raises the
//! screen's brightness k times and draws everything 1/k as bright, so it looks the same, except the hit objects' solid white parts,
//! which keep the full light and so shine k times brighter than the rest.
//!
//! KDE Plasma's `org.kde.ScreenBrightness` (session bus, through `busctl`): the built-in display (else the first one). With HDR on that is
//! KWin's SDR white level, without it the backlight; both close to linear in the value (measured on the user's laptop with HDR: 10 % → 60
//! nits, 20 % → 114, 40 % → 223). Elsewhere `brightnessctl` (the first backlight device, through logind: no root), which can only raise a
//! backlight that isn't at its maximum already.
//! shortcut: one display (not necessarily the window's).
//!
//! The value it replaced goes into a file first (`init`), so a game that is killed while the screen is raised gets it back at the next start.
use std::{path::PathBuf, process::Command, sync::Mutex};

const SERVICE: &str = "org.kde.ScreenBrightness";

/// The raised display (its D-Bus path, or `brightnessctl:<device>`), the brightness it had before and the factor reached.
static RAISED: Mutex<Option<(String, i32, f32)>> = Mutex::new(None);
/// Where the replaced brightness is kept while raised.
static SAVE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new("busctl").arg("--user").args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn get_int(path: &str, prop: &str) -> Option<i32> {
    busctl(&["get-property", SERVICE, path, "org.kde.ScreenBrightness.Display", prop])?.strip_prefix("i ")?.trim().parse().ok()
}

/// Set without the brightness pop-up (KDE's flag 1: SuppressIndicator).
fn set(path: &str, v: i32) -> bool {
    if let Some(dev) = path.strip_prefix("brightnessctl:") {
        return Command::new("brightnessctl").args(["-q", "-d", dev, "set", &v.to_string()]).status().is_ok_and(|s| s.success());
    }
    busctl(&["call", SERVICE, path, "org.kde.ScreenBrightness.Display", "SetBrightness", "iu", &v.to_string(), "1"]).is_some()
}

/// `brightnessctl -m`'s first backlight: (device, current, max) from "intel_backlight,backlight,496,100%,496".
fn brightnessctl() -> Option<(String, i32, i32)> {
    let out = Command::new("brightnessctl").args(["-m", "-c", "backlight"]).output().ok().filter(|o| o.status.success())?;
    parse_brightnessctl(&String::from_utf8_lossy(&out.stdout))
}
fn parse_brightnessctl(s: &str) -> Option<(String, i32, i32)> {
    let f: Vec<&str> = s.lines().next()?.split(',').collect();
    Some((f.first()?.to_string(), f.get(2)?.parse().ok()?, f.get(4)?.trim().parse().ok()?))
}

/// The display to raise: the built-in one, else the first.
fn display() -> Option<String> {
    let names = busctl(&["get-property", SERVICE, "/org/kde/ScreenBrightness", SERVICE, "DisplaysDBusNames"])?;
    let paths: Vec<String> = names.split('"').skip(1).step_by(2).map(|n| format!("/org/kde/ScreenBrightness/{n}")).collect();
    paths.iter().find(|p| busctl(&["get-property", SERVICE, p, "org.kde.ScreenBrightness.Display", "IsInternal"]).as_deref() == Some("b true")).or(paths.first()).cloned()
}

/// Start: where to keep the replaced brightness (the data folder), and a brightness left raised by a killed game put back.
pub fn init(save: PathBuf) {
    if let Some((path, v)) = std::fs::read_to_string(&save).ok().and_then(|s| { let (p, v) = s.trim().split_once(' ')?; Some((p.to_string(), v.parse().ok()?)) }) {
        set(&path, v);
    }
    let _ = std::fs::remove_file(&save);
    *SAVE.lock().unwrap() = Some(save);
}

/// Raise the screen's brightness about `k` times (as far as its maximum allows); the factor reached (1: nothing raised). Blocks for a
/// few `busctl` calls (~10 ms each).
pub fn raise(k: f32) -> f32 {
    if k <= 1.0 { return 1.0 }
    // (already raised, e.g. a replay watched straight from the play's ranking: the same factor)
    if let Some((.., f)) = RAISED.lock().unwrap().as_ref() { return *f }
    let found = display().and_then(|p| Some((get_int(&p, "Brightness")?, get_int(&p, "MaxBrightness")?, p)))
        .or_else(|| brightnessctl().map(|(d, c, m)| (c, m, format!("brightnessctl:{d}"))));
    let Some((cur, max, path)) = found else { return 1.0 };
    if cur <= 0 { return 1.0 }
    let new = ((cur as f32 * k).round() as i32).min(max);
    if new <= cur { return 1.0 }
    if let Some(f) = SAVE.lock().unwrap().as_ref() { let _ = std::fs::write(f, format!("{path} {cur}")); }
    if !set(&path, new) { return 1.0 }
    let f = new as f32 / cur as f32;
    *RAISED.lock().unwrap() = Some((path, cur, f));
    f
}

/// Put the brightness back (no-op when nothing is raised). Safe from a panic hook.
pub fn restore() {
    let Some((path, v, _)) = RAISED.lock().map(|mut r| r.take()).unwrap_or(None) else { return };
    set(&path, v);
    if let Some(f) = SAVE.lock().ok().and_then(|s| s.clone()) { let _ = std::fs::remove_file(f); }
}

#[cfg(test)]
mod tests {
    /// `display` reads `busctl`'s array output: names between quotes.
    #[test]
    fn parses_the_display_list() {
        let names = r#"as 2 "display0" "display1""#;
        let paths: Vec<String> = names.split('"').skip(1).step_by(2).map(|n| format!("/org/kde/ScreenBrightness/{n}")).collect();
        assert_eq!(paths, ["/org/kde/ScreenBrightness/display0", "/org/kde/ScreenBrightness/display1"]);
        assert_eq!(super::parse_brightnessctl("intel_backlight,backlight,248,50%,496\n"), Some(("intel_backlight".into(), 248, 496)));
    }
}
