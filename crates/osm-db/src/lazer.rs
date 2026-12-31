//! osu!(lazer)'s library, read-only: its data folder, the beatmap sets and skins in its Realm database (`client.realm`) and where
//! their files are (`files/<h[0]>/<h[0..2]>/<sha256>`, stored by content hash, the names only in the database). Nothing here writes to
//! the lazer folder; the database is read into memory whole.
use crate::realm::{Realm, Row, Table, R};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// One beatmap set: online id (−1 none), lazer's online status, metadata of its first difficulty, difficulties (name, ruleset online
/// id: 0 osu!, 1 taiko, 2 catch, 3 mania, −1 another ruleset), files (name, content hash), audio file name, preview point (ms, −1 none).
#[derive(Clone, Debug, PartialEq)]
pub struct LazerSet {
    pub online_id: i64,
    pub status: i64,
    pub artist: String,
    pub title: String,
    pub creator: String,
    pub diffs: Vec<(String, i64)>,
    pub files: Vec<(String, String)>,
    pub audio: String,
    pub preview: i64,
}

/// The data folder: the usual places per OS (Linux also the Flatpak's), followed through `storage.ini`'s `FullPath` (a moved
/// library); the first that has a `client.realm`.
pub fn find_data_dir() -> Option<PathBuf> {
    let var = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    let mut c = vec![];
    if cfg!(windows) {
        c.extend(var("APPDATA").map(|d| d.join("osu")))
    } else if cfg!(target_os = "macos") {
        c.extend(
            home.as_ref()
                .map(|h| h.join("Library/Application Support/osu")),
        )
    } else if let Some(h) = &home {
        c.push(
            var("XDG_DATA_HOME")
                .unwrap_or(h.join(".local/share"))
                .join("osu"),
        );
        c.push(h.join(".var/app/sh.ppy.osu/data/osu"));
    }
    c.into_iter().find_map(|d| {
        let moved = std::fs::read_to_string(d.join("storage.ini"))
            .ok()
            .and_then(|s| {
                s.lines().find_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    (k.trim() == "FullPath" && !v.trim().is_empty())
                        .then(|| PathBuf::from(v.trim()))
                })
            });
        [moved, Some(d)]
            .into_iter()
            .flatten()
            .find(|d| d.join("client.realm").is_file())
    })
}

/// Where a file with this content hash is kept.
pub fn file_path(data_dir: &Path, hash: &str) -> Option<PathBuf> {
    if hash.len() < 2 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(
        data_dir
            .join("files")
            .join(&hash[..1])
            .join(&hash[..2])
            .join(hash),
    )
}

/// Every difficulty lazer has, by the .osu file's MD5: (ruleset online id, star rating, online beatmap id (-1: none)). The rating is
/// only in the difficulty's own ruleset and without mods (lazer keeps no others); None when lazer hasn't rated it yet (negative).
pub fn read_difficulties(bytes: Vec<u8>) -> R<HashMap<String, (i64, Option<f64>, i64)>> {
    let realm = Realm::open(bytes)?;
    let (maps, rulesets) = (realm.table("class_Beatmap")?, realm.table("class_Ruleset")?);
    let ruleset_rows = rulesets.by_key()?;
    let mut out = HashMap::new();
    for m in maps.rows()? {
        let Some(md5) = maps.string(m, "MD5Hash")?.filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(r) = maps
            .link(m, "Ruleset")?
            .and_then(|r| ruleset_rows.get(&r).copied())
        else {
            continue;
        };
        let Some(mode) = rulesets.int(r, "OnlineID")? else {
            continue;
        };
        let stars = maps.double(m, "StarRating")?.filter(|s| *s >= 0.0);
        out.insert(md5, (mode, stars, maps.int(m, "OnlineID")?.unwrap_or(-1)));
    }
    Ok(out)
}

type Rows = HashMap<i64, Row>;

/// The files (name, content hash) of the set or skin `row` of `owner`.
fn named_files(
    owner: &Table,
    row: Row,
    (usages, usage_rows): (&Table, &Rows),
    (files, file_rows): (&Table, &Rows),
) -> R<Vec<(String, String)>> {
    let mut names = vec![];
    for k in owner.links(row, "Files")? {
        let Some(&u) = usage_rows.get(&k) else {
            continue;
        };
        let Some(f) = usages
            .link(u, "File")?
            .and_then(|k| file_rows.get(&k).copied())
        else {
            continue;
        };
        names.push((
            usages.string(u, "Filename")?.unwrap_or_default(),
            files.string(f, "Hash")?.unwrap_or_default(),
        ));
    }
    Ok(names)
}

/// The skins of a `client.realm` in stable's format: (name, files (name, content hash)). Left out: skins marked for deletion, lazer's
/// own (protected) and edits of its Argon / Triangles ones, which only lazer can draw.
#[allow(clippy::type_complexity)]
pub fn read_skins(bytes: Vec<u8>) -> R<Vec<(String, Vec<(String, String)>)>> {
    let realm = Realm::open(bytes)?;
    let (skins, usages, files) = (
        realm.table("class_Skin")?,
        realm.table("class_RealmNamedFileUsage")?,
        realm.table("class_File")?,
    );
    let (usage_rows, file_rows) = (usages.by_key()?, files.by_key()?);
    let mut out = vec![];
    for r in skins.rows()? {
        let legacy = skins
            .string(r, "InstantiationInfo")?
            .is_some_and(|t| t.contains("LegacySkin"));
        if !legacy
            || skins.int(r, "DeletePending")? == Some(1)
            || skins.int(r, "Protected")? == Some(1)
        {
            continue;
        }
        out.push((
            skins.string(r, "Name")?.unwrap_or_default(),
            named_files(&skins, r, (&usages, &usage_rows), (&files, &file_rows))?,
        ));
    }
    Ok(out)
}

/// The sets of a `client.realm` (read into `bytes`); sets marked for deletion and lazer's own bundled ones (protected) are left out.
pub fn read_sets(bytes: Vec<u8>) -> R<Vec<LazerSet>> {
    let realm = Realm::open(bytes)?;
    let (sets, maps, meta, users, usages, files, rulesets) = (
        realm.table("class_BeatmapSet")?,
        realm.table("class_Beatmap")?,
        realm.table("class_BeatmapMetadata")?,
        realm.table("class_RealmUser")?,
        realm.table("class_RealmNamedFileUsage")?,
        realm.table("class_File")?,
        realm.table("class_Ruleset")?,
    );
    let (map_rows, meta_rows, user_rows, usage_rows, file_rows, ruleset_rows) = (
        maps.by_key()?,
        meta.by_key()?,
        users.by_key()?,
        usages.by_key()?,
        files.by_key()?,
        rulesets.by_key()?,
    );
    let s = |t: &Table, r, c| t.string(r, c).map(Option::unwrap_or_default);
    let mut out = vec![];
    for set in sets.rows()? {
        if sets.int(set, "DeletePending")? == Some(1) || sets.int(set, "Protected")? == Some(1) {
            continue;
        }
        let mut diffs = vec![];
        let mut first_meta = None;
        for k in sets.links(set, "Beatmaps")? {
            let Some(&m) = map_rows.get(&k) else { continue };
            let ruleset = maps
                .link(m, "Ruleset")?
                .and_then(|r| ruleset_rows.get(&r).copied());
            let mode = match ruleset {
                Some(r) => rulesets.int(r, "OnlineID")?.unwrap_or(-1),
                None => -1,
            };
            diffs.push((s(&maps, m, "DifficultyName")?, mode));
            if first_meta.is_none() {
                first_meta = maps
                    .link(m, "Metadata")?
                    .and_then(|k| meta_rows.get(&k).copied())
            }
        }
        let names = named_files(&sets, set, (&usages, &usage_rows), (&files, &file_rows))?;
        let (mut artist, mut title, mut creator, mut audio, mut preview) = (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            -1,
        );
        if let Some(m) = first_meta {
            (artist, title, audio, preview) = (
                s(&meta, m, "Artist")?,
                s(&meta, m, "Title")?,
                s(&meta, m, "AudioFile")?,
                meta.int(m, "PreviewTime")?.unwrap_or(-1),
            );
            if let Some(u) = meta
                .link(m, "Author")?
                .and_then(|k| user_rows.get(&k).copied())
            {
                creator = s(&users, u, "Username")?
            }
        }
        out.push(LazerSet {
            online_id: sets.int(set, "OnlineID")?.unwrap_or(-1),
            status: sets.int(set, "Status")?.unwrap_or(-3),
            artist,
            title,
            creator,
            diffs,
            files: names,
            audio,
            preview,
        });
    }
    Ok(out)
}
