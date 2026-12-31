//! English UI strings (`OsuString` key -> text): the string "en" of `osu.Properties.Resources`, parsed as
//! `Key=Value` lines. It sits in an embedded assembly in osu!.exe that changes with every
//! build, so the game's own code reads it (`tools/locdump`) into the `assets` folder, see `local`.
use std::path::Path;

/// English strings in table order (= `OsuString` enum order), from the user's osu!.exe.
pub fn english() -> Vec<(String, String)> {
    String::from_utf8_lossy(&crate::local::read("en.txt"))
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_string(), v.trim_end_matches('\r').to_string()))
        .collect()
}

/// `Localisation/<lang>.txt` of the install (stable keeps downloaded language files there).
pub fn file(inst: &Path, lang: &str) -> std::path::PathBuf {
    inst.join("Localisation").join(format!("{lang}.txt"))
}

/// The table for `lang`: the English table with the `Key=Value` lines of `Localisation/<lang>.txt` laid over it
/// (keys that aren't `OsuString` names are skipped, as `Enum.Parse` throws for them). None if that file is missing or unreadable.
pub fn localised(
    english: &[(String, String)],
    inst: &Path,
    lang: &str,
) -> Option<Vec<(String, String)>> {
    if lang == "en" {
        return Some(english.to_vec());
    }
    let text = String::from_utf8(std::fs::read(file(inst, lang)).ok()?).ok()?;
    let over: std::collections::HashMap<&str, &str> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .collect();
    Some(
        english
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    over.get(k.as_str())
                        .map_or_else(|| v.clone(), |o| o.trim_end_matches('\r').to_string()),
                )
            })
            .collect(),
    )
}

/// Download `Localisation/<lang>.txt` from stable's release server (`https://m1.ppy.sh/release/Localisation/<lang>.txt?<date>`,
/// saved as `.txt.new`, then moved over the `.txt`). Blocking; true when the file is in place.
/// shortcut: shells out to curl (no HTTP crate in the workspace), switch to a crate if curl turns out to be missing on targets.
pub fn download(inst: &Path, lang: &str) -> bool {
    let dst = file(inst, lang);
    let tmp = dst.with_extension("txt.new");
    if std::fs::create_dir_all(dst.parent().unwrap()).is_err() {
        return false;
    }
    let ok = crate::command("curl")
        .args(["-fsSL", "--max-time", "30", "-o"])
        .arg(&tmp)
        .arg(format!("https://m1.ppy.sh/release/Localisation/{lang}.txt"))
        .status()
        .is_ok_and(|s| s.success());
    ok && std::fs::rename(&tmp, &dst).is_ok() || {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}

/// The language for an empty / "unknown" `Language` setting: stable takes the UI culture name, its first two letters except for ms / vi / zh
/// (the full name). Here the culture comes from `LANG` (`pt_PT.UTF-8` → `pt-PT` → `pt`).
pub fn system_language() -> String {
    let v = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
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
        let en = vec![
            ("Options_Options".to_string(), "Options".to_string()),
            ("Options_HeaderBlurb".into(), "b".into()),
            ("General_Cancel".into(), "Cancel".into()),
        ];
        let ru = super::localised(&en, &d, "ru").unwrap();
        assert_eq!(
            ru,
            [
                ("Options_Options".into(), "Опции".into()),
                ("Options_HeaderBlurb".into(), "Настройка osu!".into()),
                ("General_Cancel".into(), "Cancel".into())
            ]
        );
        assert!(super::localised(&en, &d, "ja").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn embedded_english() {
        let en: std::collections::HashMap<_, _> = super::english().into_iter().collect();
        assert_eq!(en["Options_Options"], "Options");
        assert_eq!(en["Options_HeaderBlurb"], "Change the way osu! behaves");
        assert!(en.len() > 1200);
    }
}
