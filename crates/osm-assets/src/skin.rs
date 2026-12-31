//! `skin.ini` of a user skin (`osu.Graphics.Skinning.SkinOsu` + `Skin`/`Section` parsing and its loader).
use std::{collections::HashMap, path::Path};

pub type Rgba = (u8, u8, u8, u8);

/// `SkinOsu` defaults for `[Colours]` (Combo1-4, Combo5 transparent = unused).
const DEFAULT_COLOURS: [(&str, Rgba); 13] = [
    ("Combo1", (255, 192, 0, 255)),
    ("Combo2", (0, 202, 0, 255)),
    ("Combo3", (18, 124, 255, 255)),
    ("Combo4", (242, 24, 57, 255)),
    ("Combo5", (0, 0, 0, 0)),
    ("MenuGlow", (128, 128, 160, 255)),
    ("SliderBall", (2, 170, 255, 255)),
    ("SliderBorder", (255, 255, 255, 255)),
    ("SpinnerApproachCircle", (77, 139, 217, 255)),
    ("SongSelectActiveText", (0, 0, 0, 255)),
    ("SongSelectInactiveText", (255, 255, 255, 255)),
    ("StarBreakAdditive", (255, 182, 193, 255)),
    ("InputOverlayText", (0, 0, 0, 255)),
];

#[derive(Clone, Debug)]
pub struct SkinIni {
    /// section -> key -> value (first occurrence wins)
    sections: HashMap<String, HashMap<String, String>>,
    /// `Version`: 1.0 when skin.ini has none; 2.7 ("latest") for the default skin and skins without a skin.ini
    pub version: f64,
    /// `[Mania]` sections in order: (Keys, key -> value), first occurrence wins; a section only counts from its `Keys:` line on
    /// (the lines before it are kept with it)
    pub mania: Vec<(usize, HashMap<String, String>)>,
}

impl Default for SkinIni {
    fn default() -> Self {
        Self {
            sections: HashMap::new(),
            version: 2.7,
            mania: vec![],
        }
    }
}

impl SkinIni {
    /// The skin folder's `skin.ini`; `None` (Default skin) or a folder without one gives the defaults at version 2.7.
    /// shortcut: an unreadable Version keeps 1.0 (stable throws and falls back to the Default skin).
    pub fn load(dir: Option<&Path>) -> Self {
        dir.and_then(|d| crate::read_ci(&d.join("skin.ini")))
            .map_or_else(Self::default, |b| Self::parse(&String::from_utf8_lossy(&b)))
    }

    pub fn parse(text: &str) -> Self {
        let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut cur = "General".to_string();
        let mut mania: Vec<(usize, HashMap<String, String>)> = vec![];
        // a [Mania] section's lines until its `Keys:` line
        let mut pending: Option<HashMap<String, String>> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix('[') {
                cur = rest
                    .find(']')
                    .map_or(rest.trim_start_matches('['), |i| &rest[..i])
                    .to_string();
                pending = (cur == "Mania").then(HashMap::new);
                continue;
            }
            let mut l = line.trim();
            match l.find("//") {
                Some(0) => continue,
                Some(i) => l = l[..i].trim(),
                None => {}
            }
            let mut parts = l.split(':');
            let (Some(k), Some(v)) = (parts.next(), parts.next()) else {
                continue;
            };
            let (k, v) = (k.trim().to_string(), v.trim().to_string());
            if cur == "Mania" {
                if let Some(p) = pending.as_mut() {
                    p.entry(k).or_insert(v);
                    if let Some(n) = p.get("Keys") {
                        // an unreadable or out-of-range count (0..18) becomes 0
                        let n = n
                            .parse::<i32>()
                            .ok()
                            .filter(|n| (0..=18).contains(n))
                            .unwrap_or(0) as usize;
                        mania.push((n, pending.take().unwrap()));
                    }
                } else if let Some(m) = mania.last_mut() {
                    m.1.entry(k).or_insert(v);
                }
                continue;
            }
            sections
                .entry(cur.clone())
                .or_default()
                .entry(k)
                .or_insert(v);
        }
        let mut ini = Self {
            sections,
            version: 1.0,
            mania,
        };
        if let Some(v) = ini.get("General", "Version") {
            ini.version = if v == "latest" {
                2.7
            } else {
                v.parse().unwrap_or(1.0)
            }
        }
        ini
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections
            .get(section)?
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// `[General]` comma-separated integers (e.g. `CustomComboBurstSounds`); an unreadable entry ends the list.
    pub fn int_list(&self, key: &str) -> Vec<i32> {
        self.get("General", key).map_or(vec![], |v| {
            v.split(',').map_while(|n| n.trim().parse().ok()).collect()
        })
    }

    /// `[General]` bool: "true"/"false" (any case) or an integer.
    pub fn bool(&self, key: &str, def: bool) -> bool {
        self.get("General", key)
            .and_then(|v| {
                v.to_ascii_lowercase()
                    .parse()
                    .ok()
                    .or_else(|| v.parse::<i32>().ok().map(|n| n != 0))
            })
            .unwrap_or(def)
    }

    /// `[Fonts]` prefix (`HitCirclePrefix` "default", `ScorePrefix` / `ComboPrefix` "score").
    pub fn font(&self, key: &str) -> String {
        self.get("Fonts", key)
            .unwrap_or(if key == "HitCirclePrefix" {
                "default"
            } else {
                "score"
            })
            .replace('\\', "/")
    }

    /// `[Fonts]` overlap (`HitCircleOverlap` −2, `ScoreOverlap` / `ComboOverlap` 0).
    pub fn overlap(&self, key: &str) -> i32 {
        self.get("Fonts", key)
            .and_then(|v| v.parse().ok())
            .unwrap_or(if key == "HitCircleOverlap" { -2 } else { 0 })
    }

    /// A colour from the skin's colours: `None` when unset or transparent. skin.ini colours are read with
    /// `AllowTransparentColours = false`, so their alpha is always 255; the Combo defaults are dropped when the skin sets Combo1.
    pub fn colour(&self, key: &str) -> Option<(u8, u8, u8)> {
        let own = self
            .sections
            .get("Colours")
            .and_then(|c| c.get(key))
            .and_then(|v| parse_colour(v));
        let skin_combos = self
            .sections
            .get("Colours")
            .is_some_and(|c| c.get("Combo1").and_then(|v| parse_colour(v)).is_some());
        let def = || {
            DEFAULT_COLOURS
                .iter()
                .find(|d| d.0 == key && !(skin_combos && key.starts_with("Combo")))
                .map(|d| d.1)
        };
        own.map(|(r, g, b)| (r, g, b, 255))
            .or_else(def)
            .filter(|c| c.3 > 0)
            .map(|c| (c.0, c.1, c.2))
    }

    /// Combo1..8 that are set (as in the Beatmap class).
    pub fn combo_colours(&self) -> Vec<(u8, u8, u8)> {
        (1..=8)
            .filter_map(|i| self.colour(&format!("Combo{i}")))
            .collect()
    }

    /// New-style skin check for this skin (the install check aside): Version > 1.
    pub fn new_style(&self) -> bool {
        self.version > 1.0
    }

    /// The first `[Mania]` section for `keys` keys.
    pub fn mania(&self, keys: usize) -> Option<&HashMap<String, String>> {
        self.mania.iter().find(|m| m.0 == keys).map(|m| &m.1)
    }
}

/// One skin.ini line as stable keeps it (`Line`): a comment (`//` first), or "Key: Value" (the value is the text between the first and the
/// second ':') with an inline comment kept; written back as "Key: Value" + the comment.
struct IniLine {
    key: String,
    value: Option<String>,
    comment: String,
    is_comment: bool,
}

impl IniLine {
    fn parse(line: &str) -> Self {
        let mut l = line.trim().to_string();
        let mut comment = String::new();
        let mut is_comment = false;
        match l.find("//") {
            Some(0) => is_comment = true,
            Some(mut i) => {
                while i > 0 && l.as_bytes()[i - 1] == b' ' {
                    i -= 1
                }
                comment = l[i..].to_string();
                l = l[..i].trim().to_string()
            }
            None => {}
        }
        let parts: Vec<&str> = l.trim().split(':').collect();
        if !is_comment && parts.len() > 1 {
            return Self {
                key: parts[0].trim().to_string(),
                value: Some(parts[1].trim().to_string()),
                comment,
                is_comment,
            };
        }
        Self {
            key: l,
            value: None,
            comment,
            is_comment,
        }
    }
    fn text(&self) -> String {
        match &self.value {
            None => format!("{}{}", self.key, self.comment),
            Some(v) => format!("{}: {v}", self.key).trim().to_string() + &self.comment,
        }
    }
}

/// A skin.ini change to save: in the first `[Mania]` section for `keys` keys, `key` set to `value`; `default` is what an absent key
/// means, `same` tells whether an existing value reads as the new one (stable compares the parsed values).
pub struct ManiaChange<'a> {
    pub keys: usize,
    pub key: &'a str,
    pub value: String,
    pub default: &'a str,
    pub same: &'a dyn Fn(&str) -> bool,
}

/// `text` (a skin.ini, or none) as stable's skin saving writes it back (`SkinManager.SaveSkin` → `Skin.Save` with the sections' kept lines):
/// every line trimmed and rewritten as "Key: Value" (inline comments kept, comment lines as they are), the other sections first in the
/// order they appear, then [CatchTheBeat], then one [Mania] per key count in file order (lines before a section's `Keys:` stay with it, a
/// [Mania] without `Keys:` is dropped). `ensure`: key counts that get a section ("Keys: n" first) when they have none; `changes`: a key the
/// section has gets the new value when it reads differently, an absent one is added at the section's end unless the value is the default.
/// shortcut: stable also writes back every value its skin classes clamp or correct on reading (e.g. HitPosition outside 240..480); only
/// the changed keys are written here
pub fn save_ini(text: Option<&str>, ensure: &[usize], changes: &[ManiaChange]) -> String {
    let mut sections: Vec<(String, Vec<IniLine>)> = vec![];
    let mut fruits: Vec<IniLine> = vec![];
    let mut mania: Vec<(usize, Vec<IniLine>)> = vec![];
    let mut cur = "General".to_string();
    let mut pending: Option<Vec<IniLine>> = None;
    for raw in text.unwrap_or("").lines() {
        if let Some(rest) = raw.strip_prefix('[') {
            cur = rest
                .find(']')
                .map_or(rest.trim_start_matches('['), |i| &rest[..i])
                .to_string();
            pending = (cur == "Mania").then(Vec::new);
            continue;
        }
        let line = IniLine::parse(raw);
        if cur == "Mania" {
            match pending.as_mut() {
                Some(p) => {
                    let keys = (!line.is_comment && line.key == "Keys")
                        .then(|| line.value.clone())
                        .flatten();
                    p.push(line);
                    if let Some(n) = keys {
                        let n = n
                            .trim()
                            .parse::<i32>()
                            .ok()
                            .filter(|n| (0..=18).contains(n))
                            .unwrap_or(0) as usize;
                        mania.push((n, pending.take().unwrap()));
                    }
                }
                None => {
                    if let Some(m) = mania.last_mut() {
                        m.1.push(line)
                    }
                }
            }
        } else if cur == "CatchTheBeat" {
            fruits.push(line)
        } else {
            match sections.iter_mut().find(|s| s.0 == cur) {
                Some(s) => s.1.push(line),
                None => sections.push((cur.clone(), vec![line])),
            }
        }
    }
    for &n in ensure {
        if !mania.iter().any(|m| m.0 == n) {
            mania.push((
                n,
                vec![IniLine {
                    key: "Keys".into(),
                    value: Some(n.to_string()),
                    comment: String::new(),
                    is_comment: false,
                }],
            ))
        }
    }
    for c in changes {
        let Some(m) = mania.iter_mut().find(|m| m.0 == c.keys) else {
            continue;
        };
        match m
            .1
            .iter_mut()
            .find(|l| !l.is_comment && l.key == c.key && l.value.is_some())
        {
            Some(l) if (c.same)(l.value.as_deref().unwrap_or("")) => {}
            Some(l) => l.value = Some(c.value.clone()),
            None if c.value != c.default => m.1.push(IniLine {
                key: c.key.into(),
                value: Some(c.value.clone()),
                comment: String::new(),
                is_comment: false,
            }),
            None => {}
        }
    }
    let mut out = String::new();
    let mut emit = |name: &str, lines: &[IniLine]| {
        if lines.is_empty() {
            return;
        }
        out += &format!("[{name}]\r\n");
        for l in lines {
            out += &l.text();
            out += "\r\n"
        }
    };
    for (name, lines) in &sections {
        emit(name, lines)
    }
    emit("CatchTheBeat", &fruits);
    for (_, lines) in &mania {
        emit("Mania", lines)
    }
    out
}

/// `r,g,b[,a]` with `Convert.ToInt32` then a byte cast (wraps).
fn parse_colour(v: &str) -> Option<(u8, u8, u8)> {
    let p: Vec<i32> = v
        .split(',')
        .map(|s| s.trim().parse().ok())
        .collect::<Option<_>>()?;
    matches!(p.len(), 3 | 4).then(|| (p[0] as u8, p[1] as u8, p[2] as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_keeps_lines_and_changes_mania_values() {
        let ini = "[General]\nName:Test // mine\n\n[Mania]\nKeys: 4\nSpecialStyle: 0\n[Mania]\nKeys: 7\n[Colours]\nCombo1: 1,2,3\n";
        let same = |v: &str| v == "1" || v.eq_ignore_ascii_case("left");
        let out = save_ini(
            Some(ini),
            &[4, 6],
            &[
                ManiaChange {
                    keys: 4,
                    key: "SpecialStyle",
                    value: "Left".into(),
                    default: "None",
                    same: &same,
                },
                ManiaChange {
                    keys: 7,
                    key: "UpsideDown",
                    value: "1".into(),
                    default: "0",
                    same: &|v| v == "1",
                },
                ManiaChange {
                    keys: 6,
                    key: "JudgementLine",
                    value: "1".into(),
                    default: "1",
                    same: &|v| v == "1",
                },
            ],
        );
        assert_eq!(out, "[General]\r\nName: Test // mine\r\n\r\n[Colours]\r\nCombo1: 1,2,3\r\n[Mania]\r\nKeys: 4\r\nSpecialStyle: Left\r\n[Mania]\r\nKeys: 7\r\nUpsideDown: 1\r\n[Mania]\r\nKeys: 6\r\n");
    }

    #[test]
    fn parse_skin_ini() {
        let ini = SkinIni::parse("[General]\nName: Test // comment\nVersion: 2.5\nCursorRotate: 0\nCursorExpand: false\nCursorRotate: 1\n// x: y\n\
            [Colours]\nCombo1 : 10,20,30\nCombo2: 1,2,3,0\nSliderBorder: 300,0,0\nSliderTrackOverride: 5,5,5\n[Fonts]\nHitCirclePrefix: fonts\\hit\nScoreOverlap: 3\n");
        assert_eq!(ini.version, 2.5);
        assert_eq!(ini.get("General", "Name"), Some("Test"));
        assert!(
            !ini.bool("CursorRotate", true)
                && !ini.bool("CursorExpand", true)
                && ini.bool("CursorCentre", true)
        );
        assert_eq!(ini.combo_colours(), vec![(10, 20, 30), (1, 2, 3)]);
        assert_eq!(ini.colour("SliderBorder"), Some((44, 0, 0)));
        assert_eq!(ini.colour("SliderTrackOverride"), Some((5, 5, 5)));
        assert_eq!(ini.colour("SliderBall"), Some((2, 170, 255)));
        assert_eq!(
            (ini.font("HitCirclePrefix"), ini.font("ComboPrefix")),
            ("fonts/hit".into(), "score".into())
        );
        assert_eq!(
            (ini.overlap("ScoreOverlap"), ini.overlap("HitCircleOverlap")),
            (3, -2)
        );
        // no Version -> 1.0; no Combo1 -> default combos with the skin's overrides
        let old = SkinIni::parse("[Colours]\nCombo3: 1,1,1");
        assert!(!old.new_style());
        assert_eq!(
            old.combo_colours(),
            vec![(255, 192, 0), (0, 202, 0), (1, 1, 1), (242, 24, 57)]
        );
        assert!(SkinIni::default().new_style());
        // `Skin.ini` (any case) with indented keys, as skin generators write it
        let d = std::env::temp_dir().join("osm_skin_ini_case_test");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("Skin.ini"),
            "[General]\r\n    Version: 1.0\r\n    CursorExpand: 0\r\n",
        )
        .unwrap();
        let l = SkinIni::load(Some(&d));
        assert!(!l.new_style() && !l.bool("CursorExpand", true));
        std::fs::remove_dir_all(d).unwrap();
        assert_eq!(SkinIni::default().combo_colours().len(), 4);
        // [Mania] sections per key count, from their Keys line on (with the lines before it)
        let m = SkinIni::parse("[Mania]\nColumnStart: 100\nKeys: 4\nHitPosition: 400\nHitPosition: 300\n[Mania]\nKeys: 7\nColumnWidth: 40,40\n[General]\nName: x\n[Mania]\nKeys: 99\n");
        assert_eq!(
            (
                m.mania(4).unwrap()["ColumnStart"].as_str(),
                m.mania(4).unwrap()["HitPosition"].as_str()
            ),
            ("100", "400")
        );
        assert_eq!(m.mania(7).unwrap()["ColumnWidth"], "40,40");
        assert!(
            m.mania(0).is_some() && m.mania(5).is_none() && m.get("General", "Name") == Some("x")
        );
    }
}
