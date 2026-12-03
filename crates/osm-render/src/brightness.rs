//! The screen's own brightness, for osmium's hit object brightness past 100 % (an osmium extra): during gameplay the game raises the
//! screen's brightness k times and draws everything else 1/k as bright, so it looks the same, while the hit objects and the cursor keep
//! the full light and so shine k times brighter than the rest.
//!
//! KDE Plasma's `org.kde.ScreenBrightness` (session bus, through `busctl`): the built-in display (else the first one). With HDR on that is
//! KWin's SDR white level, without it the backlight. Light ∝ value + 1 % of the maximum (`light_offset`; fitted on the user's laptop with
//! HDR: 10 % → 60 nits, 20 % → 114, 40 % → 223, i.e. 0.0544 nits per unit + 5.6), so 0 % still gives light and can be raised. Elsewhere `brightnessctl` (the first backlight device, through logind: no root), which can only raise a
//! backlight that isn't at its maximum already.
//! shortcut: one display (not necessarily the window's).
//!
//! The game asks for a factor (`set_lift`); a thread of its own eases the screen there (`PER_SECOND`) in small steps, and `lift` is the
//! factor reached so far (what the frame is dimmed by, so the screen and the picture move together). The value the raise replaced goes into
//! a file first (`init`), so a game that is killed while the screen is raised gets it back at the next start.
use std::{path::PathBuf, process::Command, sync::{atomic::{AtomicU32, Ordering::Relaxed}, Mutex}};

const SERVICE: &str = "org.kde.ScreenBrightness";
/// how fast the brightness eases (×10 per second either way, even to the eye: 4× in 0.6 s), and the worker's step
const PER_SECOND: f32 = 10.0;
const TICK_MS: u64 = 33;

/// the factor asked for and the one reached (f32 bits)
static WANT: AtomicU32 = AtomicU32::new(0x3f80_0000);
static LIFT: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// The display being raised (its D-Bus path, or `brightnessctl:<device>`), the brightness it had before and its maximum.
static RAISED: Mutex<Option<(String, i32, i32)>> = Mutex::new(None);
/// Where the replaced brightness is kept while raised.
static SAVE: Mutex<Option<PathBuf>> = Mutex::new(None);
static WORKER: std::sync::Once = std::sync::Once::new();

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

/// The display, its brightness now and its maximum (KDE first, else brightnessctl).
fn find() -> Option<(String, i32, i32)> {
    display().and_then(|p| Some((get_int(&p, "Brightness")?, get_int(&p, "MaxBrightness")?, p))).map(|(c, m, p)| (p, c, m))
        .or_else(|| brightnessctl().map(|(d, c, m)| (format!("brightnessctl:{d}"), c, m)))
}

/// Start: where to keep the replaced brightness (the data folder), and a brightness left raised by a killed game put back.
pub fn init(save: PathBuf) {
    if let Some((path, v)) = std::fs::read_to_string(&save).ok().and_then(|s| { let (p, v) = s.trim().split_once(' ')?; Some((p.to_string(), v.parse().ok()?)) }) {
        set(&path, v);
    }
    let _ = std::fs::remove_file(&save);
    *SAVE.lock().unwrap() = Some(save);
}

/// The light factor from the screen's brightness now (before any raise) to `p` (0..1) of its maximum brightness, by the light model:
/// what makes something look as it would at that setting of the screen's own slider. None without a screen to control. Blocks for a few
/// `busctl` calls when nothing is raised.
pub fn factor_to(p: f32) -> Option<f32> {
    let (orig, max) = match RAISED.lock().unwrap().as_ref() { Some((_, o, m)) => (*o, *m), None => { let (_, c, m) = find()?; (c, m) } };
    Some(factor(orig, max, p))
}
fn factor(orig: i32, max: i32, p: f32) -> f32 {
    let o = light_offset(max);
    (p.clamp(0.0, 1.0) * max as f32 + o) / (orig as f32 + o)
}

/// Ask for the screen `k` times brighter than before (1: as it was); reached gradually, see `lift`.
pub fn set_lift(k: f32) {
    WANT.store(k.max(1.0).to_bits(), Relaxed);
    if k > 1.0 { WORKER.call_once(|| { std::thread::Builder::new().name("brightness".into()).spawn(worker).ok(); }) }
}

/// The factor the screen is raised by now (1: not raised).
pub fn lift() -> f32 { f32::from_bits(LIFT.load(Relaxed)) }

/// The light at brightness 0, in brightness units: 1 % of the maximum (light ∝ value + this).
fn light_offset(max: i32) -> f32 { max as f32 / 100.0 }

/// The brightness value giving `k` times the light of `orig`, and the factor that value really gives (rounded, capped at `max`).
fn value_for(orig: i32, max: i32, k: f32) -> (i32, f32) {
    let o = light_offset(max);
    let v = (((orig as f32 + o) * k - o).round() as i32).clamp(0, max);
    (v, (v as f32 + o) / (orig as f32 + o))
}

/// The next factor on the way from `cur` to `want`: at most `PER_SECOND`^(tick / 1 s) times per step.
fn step(cur: f32, want: f32) -> f32 {
    let s = PER_SECOND.powf(TICK_MS as f32 / 1000.0);
    if want > cur { (cur * s).min(want) } else { (cur / s).max(want) }
}

fn worker() {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(TICK_MS));
        let (want, cur) = (f32::from_bits(WANT.load(Relaxed)), lift());
        if (want - cur).abs() < 1e-3 { continue }
        let mut raised = RAISED.lock().unwrap();
        // (again under the lock: a `restore` may have run since, and must not be raised over)
        let want = f32::from_bits(WANT.load(Relaxed));
        if raised.is_none() {
            if want <= 1.0 { LIFT.store(1f32.to_bits(), Relaxed); continue }
            let Some((path, now, max)) = find().filter(|f| f.1 >= 0 && f.2 > f.1) else { WANT.store(1f32.to_bits(), Relaxed); continue };
            if let Some(f) = SAVE.lock().unwrap().as_ref() { let _ = std::fs::write(f, format!("{path} {now}")); }
            *raised = Some((path, now, max));
        }
        let (path, orig, max) = raised.clone().unwrap();
        let top = value_for(orig, max, f32::MAX).1;
        let (v, reached) = value_for(orig, max, step(cur, want.min(top)));
        if !set(&path, v) { continue }
        LIFT.store(reached.to_bits(), Relaxed);
        // back where it started: nothing to restore any more
        if v == orig && want <= 1.0 {
            *raised = None;
            LIFT.store(1f32.to_bits(), Relaxed);
            if let Some(f) = SAVE.lock().unwrap().as_ref() { let _ = std::fs::remove_file(f); }
        }
    }
}

/// Put the brightness back at once (focus lost, quitting, a crash). Safe from a panic hook.
pub fn restore() {
    WANT.store(1f32.to_bits(), Relaxed);
    let Some((path, v, _)) = RAISED.lock().map(|mut r| r.take()).unwrap_or(None) else { return };
    set(&path, v);
    LIFT.store(1f32.to_bits(), Relaxed);
    if let Some(f) = SAVE.lock().ok().and_then(|s| s.clone()) { let _ = std::fs::remove_file(f); }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_the_display_list() {
        let names = r#"as 2 "display0" "display1""#;
        let paths: Vec<String> = names.split('"').skip(1).step_by(2).map(|n| format!("/org/kde/ScreenBrightness/{n}")).collect();
        assert_eq!(paths, ["/org/kde/ScreenBrightness/display0", "/org/kde/ScreenBrightness/display1"]);
        assert_eq!(super::parse_brightnessctl("intel_backlight,backlight,248,50%,496\n"), Some(("intel_backlight".into(), 248, 496)));
    }

    /// The light model matches the laptop's measurements, and 0 % can be raised.
    #[test]
    fn values_follow_the_light() {
        // 1000 → 60 nits, 2000 → 114: doubling the light from 1000 needs a bit more than 2000
        let (v, k) = super::value_for(1000, 10000, 114.0 / 60.0);
        assert!((v - 2000).abs() <= 25 && (k - 1.9).abs() < 0.01, "{v} {k}");
        // from 0 %: 3× is 200 units, and the reached factor says so
        assert_eq!(super::value_for(0, 10000, 3.0), (200, 3.0));
        // capped at the maximum
        assert_eq!(super::value_for(5000, 10000, 4.0).0, 10000);
        // the setting's percentage lands on that value of the screen's own slider: 10 % → 80 %, and below it a dimming factor
        assert_eq!(super::value_for(1000, 10000, super::factor(1000, 10000, 0.8)).0, 8000);
        assert!(super::factor(5000, 10000, 0.1) < 1.0);
    }

    /// A 4× change takes about 0.6 s either way, never overshooting.
    #[test]
    fn ramps_up_and_down_in_time() {
        let n = (4f32.ln() / super::PER_SECOND.ln() * 1000.0 / super::TICK_MS as f32).ceil() as usize;
        assert!((17..=20).contains(&n), "{n} steps");
        let (mut up, mut down) = (1.0f32, 4.0f32);
        for _ in 0..n { up = super::step(up, 4.0); down = super::step(down, 1.0) }
        assert!((up - 4.0).abs() < 1e-3 && (down - 1.0).abs() < 1e-3, "{up} {down}");
        assert!(super::step(1.0, 4.0) < 1.3, "a small first step");
    }
}
