//! osmium's skin import (Options > Special > Skin, "Import skins..."): every skin of the osu!(stable) install or of osu!(lazer) that
//! Skins/ doesn't have yet is copied there (`osm_render::direct::import_skins`; theirs are only read), on a thread of its own.
use super::super::{direct_screen::import_installs, CopyMsg, Ctx, Options};
use osm_render::direct::Source;

impl Ctx<'_> {
    /// The button's dialog: a button per game found. (`o`: the Options panel, borrowed by the caller)
    pub(crate) fn skin_import_dialog(&self, o: &Options, now: f64, h: f32) {
        use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
        if self.skins_importing.get() {
            return self.notice.borrow_mut().show(
                "Skins are already being imported!",
                1000.0,
                now,
                h,
            );
        }
        let (stable, lazer) = import_installs(self.inst);
        if stable.is_none() && lazer.is_none() {
            return self.notes.borrow_mut().show_default(
                "Couldn't find osu!(stable) or osu!(lazer) on this PC.",
                now,
                h,
            );
        }
        let mut d = Dialog::new(
            "Select where to import skins from.\nSkins you already have will be skipped.",
        );
        for (found, src, id) in [
            (stable.is_some(), Source::Stable, "skins:stable"),
            (lazer.is_some(), Source::Lazer, "skins:lazer"),
        ] {
            if found {
                d = d.opt(src.label(), YELLOW_GREEN, Some(id))
            }
        }
        self.dialogs
            .borrow_mut()
            .show(d.opt(o.l("General_Cancel"), GRAY, None));
    }

    /// A dialog pick ("skins:..."): the import starts; `poll_downloads` takes its result.
    pub(crate) fn skin_import_picked(&self, pick: &str, now: f64, h: f32) {
        let (stable, lazer) = import_installs(self.inst);
        let (src, data) = if pick == "skins:stable" {
            (Source::Stable, stable)
        } else {
            (Source::Lazer, lazer)
        };
        let Some(data) = data else { return };
        self.skins_importing.set(true);
        self.notice.borrow_mut().show(
            &format!("Importing skins from {}...", src.label()),
            1500.0,
            now,
            h,
        );
        let (inst, tx) = (self.inst.to_path_buf(), self.import_chan.0.clone());
        std::thread::spawn(move || {
            let r = osm_render::direct::import_skins(src, &data, &inst);
            let _ = tx.send(CopyMsg::Skins(src, r));
        });
    }

    /// The import is over: the new skins are in the skin lists, a notification says how it went.
    pub(crate) fn skins_imported(
        &self,
        src: Source,
        r: Result<(Vec<String>, usize), String>,
        now: f64,
        h: f32,
    ) {
        self.skins_importing.set(false);
        match r {
            Ok((ok, 0)) if ok.is_empty() => self.notes.borrow_mut().show_default(
                &format!("There are no new skins to import from {}.", src.label()),
                now,
                h,
            ),
            Ok((ok, failed)) => {
                if !ok.is_empty() {
                    self.opts.borrow_mut().refresh_skins()
                }
                self.import_done("skin", &ok, failed, now, h)
            }
            Err(e) => {
                eprintln!("importing skins from {}: {e}", src.label());
                self.notes.borrow_mut().show_default(
                    &format!("Couldn't read the skins of {}.", src.label()),
                    now,
                    h,
                )
            }
        }
    }
}
