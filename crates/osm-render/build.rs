//! Build info for the options' version block: compiler, target, profile, build time (UTC; `SOURCE_DATE_EPOCH` for reproducible builds)
//! and the git commit, as `OSMIUM_BUILD` (lines separated by '|': a cargo directive ends at a newline).
use std::process::Command;

fn main() {
    let out = |c: &mut Command| {
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let rustc = out(Command::new(std::env::var("RUSTC").unwrap_or("rustc".into())).arg("-V"))
        .unwrap_or("rustc (unknown version)".into());
    let target = std::env::var("TARGET").unwrap_or_default();
    let profile = std::env::var("PROFILE").unwrap_or_default();
    let secs = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        });
    let (y, m, d) = civil(secs / 86400);
    let date = format!(
        "{y}-{m:02}-{d:02} {:02}:{:02} UTC",
        secs % 86400 / 3600,
        secs % 3600 / 60
    );
    let commit = out(Command::new("git").args(["rev-parse", "--short", "HEAD"])).map(|h| {
        if out(Command::new("git").args(["status", "--porcelain", "--untracked-files=no"]))
            .is_some_and(|s| !s.is_empty())
        {
            h + "-dirty"
        } else {
            h
        }
    });
    let built = match commit {
        Some(c) => format!("built {date}, commit {c}"),
        None => format!("built {date}"),
    };
    println!("cargo:rustc-env=OSMIUM_BUILD={rustc}|{profile}, {target}|{built}");
    // the time and commit follow source and commit changes (cargo's default, any file of the package, stops once one is named)
    for p in [
        "src",
        "build.rs",
        "../../.git/HEAD",
        "../../.git/refs/heads",
        "../../.git/index",
    ] {
        println!("cargo:rerun-if-changed={p}")
    }
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
}

/// (year, month, day) of a day count since 1970-01-01 (Howard Hinnant's days-to-civil)
fn civil(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        (doy - (153 * mp + 2) / 5 + 1) as u32,
        if mp < 10 { mp + 3 } else { mp - 9 } as u32,
    );
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}
