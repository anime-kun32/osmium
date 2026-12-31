//! The screen's own brightness, for osmium's hit object brightness past 100 % (an osmium extra): during gameplay the game raises the
//! screen's brightness k times and draws everything else 1/k as bright, so it looks the same, while the hit objects and the cursor keep
//! the full light and so shine k times brighter than the rest.
//!
//! KDE Plasma's `org.kde.ScreenBrightness` (session bus, through `busctl`): the built-in display (else the first one). With HDR on that is
//! KWin's SDR white level, without it the backlight. Light ∝ value + 1 % of the maximum (`light_offset`; fitted on the user's laptop with
//! HDR: 10 % → 60 nits, 20 % → 114, 40 % → 223, i.e. 0.0544 nits per unit + 5.6), so 0 % still gives light and can be raised. Elsewhere `brightnessctl` (the first backlight device, through logind: no root), which can only raise a
//! backlight that isn't at its maximum already.
//! Windows: the built-in panel through the display driver (`\\.\LCD`, IOCTL_VIDEO_*_DISPLAY_BRIGHTNESS, 0-100; the AC and DC values both
//! set while raised, the originals put back), else the primary monitor over DDC/CI (dxva2's Get/SetMonitorBrightness; slow, ~50 ms a
//! step, so the ease takes longer there). No admin rights needed for either.
//! shortcut: one display (the built-in one, else the first / primary), not necessarily the window's.
//!
//! The game asks for a factor (`set_lift`); a thread of its own takes the screen there, and `lift` is the factor the screen shows now
//! (what the frame is dimmed by, so the screen and the picture move together). KWin animates a built-in display's brightness itself, every
//! frame at the display's refresh rate (its compositor: the gamma-2.2-encoded brightness moves at most 3 per second), so there the target is
//! set once and `lift` replays that animation for the moment it is asked (`Kwin`): both move at the screen's rate. Elsewhere (brightnessctl,
//! Windows, KDE's external displays) the thread eases it in small steps (`PER_SECOND`). The value the raise replaced goes into
//! a file first (`init`), so a game that is killed while the screen is raised gets it back at the next start.
use std::{
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        Mutex,
    },
};

const SERVICE: &str = "org.kde.ScreenBrightness";
/// how fast the brightness eases (×10 per second either way, even to the eye: 4× in 0.6 s), and the worker's step
const PER_SECOND: f32 = 10.0;
const TICK_MS: u64 = 33;

/// the factor asked for and the one reached (f32 bits)
static WANT: AtomicU32 = AtomicU32::new(0x3f80_0000);
static LIFT: AtomicU32 = AtomicU32::new(0x3f80_0000);
/// The display being raised (its D-Bus path, or `brightnessctl:<device>`), the brightness it had before and its maximum.
static RAISED: Mutex<Option<(String, i32, i32)>> = Mutex::new(None);
/// KWin's own brightness animation as last started: from / to (gamma-encoded brightness 0..1), its start, the value the raise replaced and
/// the maximum, and the value set (the target). None: not a KWin-animated display, or never set.
static KWIN: Mutex<Option<Kwin>> = Mutex::new(None);
#[derive(Clone, Copy)]
struct Kwin {
    from: f32,
    to: f32,
    t0: std::time::Instant,
    orig: i32,
    max: i32,
    target: i32,
}
/// KWin's brightness animation speed: gamma-encoded brightness per second
const KWIN_PER_SECOND: f32 = 3.0;

impl Kwin {
    /// The gamma-encoded brightness KWin shows now.
    fn g(&self) -> f32 {
        let d = KWIN_PER_SECOND * self.t0.elapsed().as_secs_f32();
        self.from + (self.to - self.from).clamp(-d, d)
    }
    /// The light factor that brightness gives over the original's (the light model).
    fn factor(&self) -> f32 {
        let o = light_offset(self.max);
        (self.g().max(0.0).powf(2.2) * self.max as f32 + o) / (self.orig as f32 + o)
    }
    fn done(&self) -> bool {
        (self.g() - self.to).abs() < 1e-6
    }
    /// Start the animation towards `v` from where it is now.
    fn retarget(&mut self, v: i32) {
        (self.from, self.to, self.t0, self.target) = (
            self.g(),
            (v as f32 / self.max as f32).powf(1.0 / 2.2),
            std::time::Instant::now(),
            v,
        );
    }
}

/// Whether KWin animates this display's brightness itself (a built-in display; external ones only with HDR on, not detected: stepped).
fn kwin_animates(path: &str) -> bool {
    path.starts_with("/org/kde/")
        && busctl(&[
            "get-property",
            SERVICE,
            path,
            "org.kde.ScreenBrightness.Display",
            "IsInternal",
        ])
        .as_deref()
            == Some("b true")
}
/// Where the replaced brightness is kept while raised.
static SAVE: Mutex<Option<PathBuf>> = Mutex::new(None);
static WORKER: std::sync::Once = std::sync::Once::new();

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new("busctl")
        .arg("--user")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg_attr(windows, allow(dead_code))]
fn get_int(path: &str, prop: &str) -> Option<i32> {
    busctl(&[
        "get-property",
        SERVICE,
        path,
        "org.kde.ScreenBrightness.Display",
        prop,
    ])?
    .strip_prefix("i ")?
    .trim()
    .parse()
    .ok()
}

/// Set without the brightness pop-up (KDE's flag 1: SuppressIndicator).
fn set(path: &str, v: i32) -> bool {
    #[cfg(windows)]
    if path.starts_with("win:") {
        return win::set(path, v);
    }
    if let Some(dev) = path.strip_prefix("brightnessctl:") {
        return Command::new("brightnessctl")
            .args(["-q", "-d", dev, "set", &v.to_string()])
            .status()
            .is_ok_and(|s| s.success());
    }
    busctl(&[
        "call",
        SERVICE,
        path,
        "org.kde.ScreenBrightness.Display",
        "SetBrightness",
        "iu",
        &v.to_string(),
        "1",
    ])
    .is_some()
}

/// `brightnessctl -m`'s first backlight: (device, current, max) from "intel_backlight,backlight,496,100%,496".
#[cfg_attr(windows, allow(dead_code))]
fn brightnessctl() -> Option<(String, i32, i32)> {
    let out = Command::new("brightnessctl")
        .args(["-m", "-c", "backlight"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    parse_brightnessctl(&String::from_utf8_lossy(&out.stdout))
}
#[cfg_attr(windows, allow(dead_code))]
fn parse_brightnessctl(s: &str) -> Option<(String, i32, i32)> {
    let f: Vec<&str> = s.lines().next()?.split(',').collect();
    Some((
        f.first()?.to_string(),
        f.get(2)?.parse().ok()?,
        f.get(4)?.trim().parse().ok()?,
    ))
}

/// The display to raise: the built-in one, else the first.
#[cfg_attr(windows, allow(dead_code))]
fn display() -> Option<String> {
    let names = busctl(&[
        "get-property",
        SERVICE,
        "/org/kde/ScreenBrightness",
        SERVICE,
        "DisplaysDBusNames",
    ])?;
    let paths: Vec<String> = names
        .split('"')
        .skip(1)
        .step_by(2)
        .map(|n| format!("/org/kde/ScreenBrightness/{n}"))
        .collect();
    paths
        .iter()
        .find(|p| {
            busctl(&[
                "get-property",
                SERVICE,
                p,
                "org.kde.ScreenBrightness.Display",
                "IsInternal",
            ])
            .as_deref()
                == Some("b true")
        })
        .or(paths.first())
        .cloned()
}

/// The display, its brightness now and its maximum (KDE first, else brightnessctl; Windows: the panel, else DDC/CI).
#[cfg(windows)]
fn find() -> Option<(String, i32, i32)> {
    win::find()
}
#[cfg(not(windows))]
fn find() -> Option<(String, i32, i32)> {
    display()
        .and_then(|p| Some((get_int(&p, "Brightness")?, get_int(&p, "MaxBrightness")?, p)))
        .map(|(c, m, p)| (p, c, m))
        .or_else(|| brightnessctl().map(|(d, c, m)| (format!("brightnessctl:{d}"), c, m)))
}

/// Whether there is a screen whose brightness can be controlled (asked once; blocks for a few `busctl` calls the first time).
pub fn supported() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| find().is_some())
}

/// Start: where to keep the replaced brightness (the data folder), and a brightness left raised by a killed game put back.
pub fn init(save: PathBuf) {
    if let Some((path, v)) = std::fs::read_to_string(&save).ok().and_then(|s| {
        let (p, v) = s.trim().split_once(' ')?;
        Some((p.to_string(), v.parse().ok()?))
    }) {
        set(&path, v);
    }
    let _ = std::fs::remove_file(&save);
    *SAVE.lock().unwrap() = Some(save);
}

/// The light factor from the screen's brightness now (before any raise) to `p` (0..1) of its maximum brightness, by the light model:
/// what makes something look as it would at that setting of the screen's own slider. None without a screen to control. Blocks for a few
/// `busctl` calls when nothing is raised.
pub fn factor_to(p: f32) -> Option<f32> {
    let (orig, max) = match RAISED.lock().unwrap().as_ref() {
        Some((_, o, m)) => (*o, *m),
        None => {
            let (_, c, m) = find()?;
            (c, m)
        }
    };
    Some(factor(orig, max, p))
}
fn factor(orig: i32, max: i32, p: f32) -> f32 {
    let o = light_offset(max);
    (p.clamp(0.0, 1.0) * max as f32 + o) / (orig as f32 + o)
}

/// Ask for the screen `k` times brighter than before (1: as it was); reached gradually, see `lift`.
pub fn set_lift(k: f32) {
    WANT.store(k.max(1.0).to_bits(), Relaxed);
    if k > 1.0 {
        WORKER.call_once(|| {
            std::thread::Builder::new()
                .name("brightness".into())
                .spawn(worker)
                .ok();
        })
    }
}

/// The factor the screen is raised by now (1: not raised); for a KWin-animated display, where its animation is at this moment.
pub fn lift() -> f32 {
    if let Some(k) = *KWIN.lock().unwrap() {
        return if k.done() && k.target == k.orig {
            1.0
        } else {
            k.factor()
        };
    }
    f32::from_bits(LIFT.load(Relaxed))
}

/// The light at brightness 0, in brightness units: 1 % of the maximum (light ∝ value + this).
fn light_offset(max: i32) -> f32 {
    max as f32 / 100.0
}

/// The brightness value giving `k` times the light of `orig`, and the factor that value really gives (rounded, capped at `max`).
fn value_for(orig: i32, max: i32, k: f32) -> (i32, f32) {
    let o = light_offset(max);
    let v = (((orig as f32 + o) * k - o).round() as i32).clamp(0, max);
    (v, (v as f32 + o) / (orig as f32 + o))
}

/// The next factor on the way from `cur` to `want`: at most `PER_SECOND`^(tick / 1 s) times per step.
fn step(cur: f32, want: f32) -> f32 {
    let s = PER_SECOND.powf(TICK_MS as f32 / 1000.0);
    if want > cur {
        (cur * s).min(want)
    } else {
        (cur / s).max(want)
    }
}

fn worker() {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(TICK_MS));
        let (want, cur) = (f32::from_bits(WANT.load(Relaxed)), lift());
        let kwin = *KWIN.lock().unwrap();
        // (a KWin display: only a new target matters, its animation runs on its own)
        if kwin.is_none() && (want - cur).abs() < 1e-3 {
            continue;
        }
        let mut raised = RAISED.lock().unwrap();
        // (again under the lock: a `restore` may have run since, and must not be raised over)
        let want = f32::from_bits(WANT.load(Relaxed));
        if raised.is_none() {
            if want <= 1.0 {
                if kwin.is_none() {
                    LIFT.store(1f32.to_bits(), Relaxed)
                }
                continue;
            }
            let Some((path, now, max)) = find().filter(|f| f.1 >= 0 && f.2 > f.1) else {
                WANT.store(1f32.to_bits(), Relaxed);
                continue;
            };
            if let Some(f) = SAVE.lock().unwrap().as_ref() {
                let _ = std::fs::write(f, format!("{path} {now}"));
            }
            // KWin animates it: the animation from where it is (a fall still running) or from the brightness now
            if kwin_animates(&path) {
                let g = kwin
                    .filter(|k| !k.done())
                    .map_or((now as f32 / max as f32).powf(1.0 / 2.2), |k| k.g());
                *KWIN.lock().unwrap() = Some(Kwin {
                    from: g,
                    to: g,
                    t0: std::time::Instant::now(),
                    orig: now,
                    max,
                    target: now,
                });
            } else {
                *KWIN.lock().unwrap() = None
            }
            *raised = Some((path, now, max));
        }
        let (path, orig, max) = raised.clone().unwrap();
        let mut kw = KWIN.lock().unwrap();
        if let Some(k) = kw.as_mut() {
            // the target once; KWin animates there and `lift` follows its animation
            let v = if want <= 1.0 {
                orig
            } else {
                value_for(orig, max, want).0
            };
            if v != k.target && set(&path, v) {
                k.retarget(v)
            }
            if v == orig && k.done() {
                *raised = None;
                if let Some(f) = SAVE.lock().unwrap().as_ref() {
                    let _ = std::fs::remove_file(f);
                }
            }
            continue;
        }
        drop(kw);
        let top = value_for(orig, max, f32::MAX).1;
        let (v, reached) = value_for(orig, max, step(cur, want.min(top)));
        if !set(&path, v) {
            continue;
        }
        LIFT.store(reached.to_bits(), Relaxed);
        // back where it started: nothing to restore any more
        if v == orig && want <= 1.0 {
            *raised = None;
            LIFT.store(1f32.to_bits(), Relaxed);
            if let Some(f) = SAVE.lock().unwrap().as_ref() {
                let _ = std::fs::remove_file(f);
            }
        }
    }
}

/// Put the brightness back at once (focus lost, quitting, a crash). Safe from a panic hook.
/// (KWin still animates a built-in display back, ~0.2 s; `lift` follows that, so the picture matches the screen.)
pub fn restore() {
    WANT.store(1f32.to_bits(), Relaxed);
    let Some((path, v, _)) = RAISED.lock().map(|mut r| r.take()).unwrap_or(None) else {
        return;
    };
    set(&path, v);
    if let Ok(mut k) = KWIN.lock() {
        if let Some(k) = k.as_mut() {
            k.retarget(v)
        }
    }
    LIFT.store(1f32.to_bits(), Relaxed);
    if let Some(f) = SAVE.lock().ok().and_then(|s| s.clone()) {
        let _ = std::fs::remove_file(f);
    }
}

/// Windows' brightness controls (plain FFI, no crates): the laptop panel's driver IOCTLs and DDC/CI for monitors.
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    const INVALID: Handle = -1isize as Handle;
    // CTL_CODE(FILE_DEVICE_VIDEO 0x23, function, METHOD_BUFFERED, FILE_ANY_ACCESS)
    const IOCTL_QUERY: u32 = 0x23 << 16 | 0x126 << 2;
    const IOCTL_SET: u32 = 0x23 << 16 | 0x127 << 2;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayBrightness {
        policy: u8,
        ac: u8,
        dc: u8,
    }
    #[repr(C)]
    struct PowerStatus {
        ac_line: u8,
        battery_flag: u8,
        battery_percent: u8,
        saver: u8,
        life: u32,
        full_life: u32,
    }
    #[repr(C)]
    struct PhysicalMonitor {
        handle: Handle,
        description: [u16; 128],
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sec: *mut c_void,
            disposition: u32,
            flags: u32,
            template: Handle,
        ) -> Handle;
        fn DeviceIoControl(
            h: Handle,
            code: u32,
            inb: *mut c_void,
            ins: u32,
            outb: *mut c_void,
            outs: u32,
            ret: *mut u32,
            ov: *mut c_void,
        ) -> i32;
        fn CloseHandle(h: Handle) -> i32;
        fn GetSystemPowerStatus(s: *mut PowerStatus) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn MonitorFromPoint(p: Point, flags: u32) -> Handle;
    }
    #[link(name = "dxva2")]
    extern "system" {
        fn GetNumberOfPhysicalMonitorsFromHMONITOR(m: Handle, n: *mut u32) -> i32;
        fn GetPhysicalMonitorsFromHMONITOR(m: Handle, n: u32, out: *mut PhysicalMonitor) -> i32;
        fn DestroyPhysicalMonitors(n: u32, a: *mut PhysicalMonitor) -> i32;
        fn GetMonitorBrightness(h: Handle, min: *mut u32, cur: *mut u32, max: *mut u32) -> i32;
        fn SetMonitorBrightness(h: Handle, v: u32) -> i32;
    }

    /// The built-in panel's brightness (both power sources), through the display driver.
    fn lcd(set: Option<DisplayBrightness>) -> Option<DisplayBrightness> {
        let name: Vec<u16> = "\\\\.\\LCD".encode_utf16().chain([0]).collect();
        // GENERIC_READ | GENERIC_WRITE, share read | write, OPEN_EXISTING
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                0x8000_0000 | 0x4000_0000,
                3,
                std::ptr::null_mut(),
                3,
                0,
                std::ptr::null_mut(),
            )
        };
        if h.is_null() || h == INVALID {
            return None;
        }
        let mut b = set.unwrap_or_default();
        let mut ret = 0u32;
        let n = std::mem::size_of::<DisplayBrightness>() as u32;
        let p = &mut b as *mut DisplayBrightness as *mut c_void;
        let ok = unsafe {
            match set {
                Some(_) => DeviceIoControl(
                    h,
                    IOCTL_SET,
                    p,
                    n,
                    std::ptr::null_mut(),
                    0,
                    &mut ret,
                    std::ptr::null_mut(),
                ),
                None => DeviceIoControl(
                    h,
                    IOCTL_QUERY,
                    std::ptr::null_mut(),
                    0,
                    p,
                    n,
                    &mut ret,
                    std::ptr::null_mut(),
                ),
            }
        };
        unsafe { CloseHandle(h) };
        (ok != 0).then_some(b)
    }

    /// On mains power (else the DC value is the one showing).
    fn on_ac() -> bool {
        let mut s = PowerStatus {
            ac_line: 1,
            battery_flag: 0,
            battery_percent: 0,
            saver: 0,
            life: 0,
            full_life: 0,
        };
        (unsafe { GetSystemPowerStatus(&mut s) }) == 0 || s.ac_line != 0
    }

    /// `f` on the primary monitor's first physical monitor (DDC/CI).
    fn ddc<T>(f: impl FnOnce(Handle) -> Option<T>) -> Option<T> {
        // MONITOR_DEFAULTTOPRIMARY
        let m = unsafe { MonitorFromPoint(Point { x: 0, y: 0 }, 1) };
        let mut n = 0u32;
        if m.is_null()
            || unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n) } == 0
            || n == 0
        {
            return None;
        }
        let mut mons: Vec<PhysicalMonitor> = (0..n)
            .map(|_| PhysicalMonitor {
                handle: std::ptr::null_mut(),
                description: [0; 128],
            })
            .collect();
        if unsafe { GetPhysicalMonitorsFromHMONITOR(m, n, mons.as_mut_ptr()) } == 0 {
            return None;
        }
        let r = f(mons[0].handle);
        unsafe { DestroyPhysicalMonitors(n, mons.as_mut_ptr()) };
        r
    }

    /// The panel ("win:lcd:<ac>:<dc>:<ac on>", the originals kept to put them back exactly), else DDC/CI ("win:ddc"): (path, now, max).
    pub(super) fn find() -> Option<(String, i32, i32)> {
        if let Some(b) = lcd(None) {
            let ac = on_ac();
            return Some((
                format!("win:lcd:{}:{}:{}", b.ac, b.dc, ac as u8),
                if ac { b.ac } else { b.dc } as i32,
                100,
            ));
        }
        ddc(|h| {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            (unsafe { GetMonitorBrightness(h, &mut min, &mut cur, &mut max) } != 0 && max > min)
                .then(|| ("win:ddc".to_string(), cur as i32, max as i32))
        })
    }

    pub(super) fn set(path: &str, v: i32) -> bool {
        if let Some(rest) = path.strip_prefix("win:lcd:") {
            let f: Vec<u8> = rest.split(':').filter_map(|x| x.parse().ok()).collect();
            let [ac, dc, on_ac] = f[..] else { return false };
            // back at the original: both values as they were; else both the same (whichever power source is in use)
            let orig = if on_ac != 0 { ac } else { dc };
            let v = v.clamp(0, 100) as u8;
            // DISPLAYPOLICY_BOTH
            let b = if v == orig {
                DisplayBrightness { policy: 3, ac, dc }
            } else {
                DisplayBrightness {
                    policy: 3,
                    ac: v,
                    dc: v,
                }
            };
            return lcd(Some(b)).is_some();
        }
        path == "win:ddc"
            && ddc(|h| (unsafe { SetMonitorBrightness(h, v.max(0) as u32) } != 0).then_some(()))
                .is_some()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_the_display_list() {
        let names = r#"as 2 "display0" "display1""#;
        let paths: Vec<String> = names
            .split('"')
            .skip(1)
            .step_by(2)
            .map(|n| format!("/org/kde/ScreenBrightness/{n}"))
            .collect();
        assert_eq!(
            paths,
            [
                "/org/kde/ScreenBrightness/display0",
                "/org/kde/ScreenBrightness/display1"
            ]
        );
        assert_eq!(
            super::parse_brightnessctl("intel_backlight,backlight,248,50%,496\n"),
            Some(("intel_backlight".into(), 248, 496))
        );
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
        assert_eq!(
            super::value_for(1000, 10000, super::factor(1000, 10000, 0.8)).0,
            8000
        );
        assert!(super::factor(5000, 10000, 0.1) < 1.0);
    }

    /// The KWin replay: 3 per second in gamma-encoded brightness, then the factor of the target.
    #[test]
    fn follows_kwins_animation() {
        let mut k = super::Kwin {
            from: 0.1f32.powf(1.0 / 2.2),
            to: 0.1f32.powf(1.0 / 2.2),
            t0: std::time::Instant::now(),
            orig: 1000,
            max: 10000,
            target: 1000,
        };
        assert!((k.factor() - 1.0).abs() < 1e-4);
        k.retarget(8000);
        assert!(k.factor() < 1.2, "starts where it was");
        k.t0 -= std::time::Duration::from_millis(1000);
        assert!(
            k.done()
                && (k.factor() - super::value_for(1000, 10000, 8100.0 / 1100.0).1).abs() < 1e-3,
            "{}",
            k.factor()
        );
    }

    /// A 4× change takes about 0.6 s either way, never overshooting.
    #[test]
    fn ramps_up_and_down_in_time() {
        let n =
            (4f32.ln() / super::PER_SECOND.ln() * 1000.0 / super::TICK_MS as f32).ceil() as usize;
        assert!((17..=20).contains(&n), "{n} steps");
        let (mut up, mut down) = (1.0f32, 4.0f32);
        for _ in 0..n {
            up = super::step(up, 4.0);
            down = super::step(down, 1.0)
        }
        assert!(
            (up - 4.0).abs() < 1e-3 && (down - 1.0).abs() < 1e-3,
            "{up} {down}"
        );
        assert!(super::step(1.0, 4.0) < 1.3, "a small first step");
    }
}
