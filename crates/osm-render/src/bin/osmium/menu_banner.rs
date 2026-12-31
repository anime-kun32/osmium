//! The title screen's online images (stable's menu content): the list from `<assets>/menu-content.json`, asked for when the menu
//! opens and every 5 minutes after each answer; the image shown steps to the next current one every 7.5 s (not while it's hovered).
//! Each image is cached as `Data/a/t<md5(url) hex>` and shown once loaded (`Menu::banner_in`).
use osm_assets::Image;
use osm_render::menu::Menu;
use osm_render::menu_content::{self, MenuImage};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver},
};

#[derive(Default)]
pub struct Banners {
    /// the last list (None: none yet, or the last request failed: the image stays and nothing rotates until one comes in)
    list: Option<Vec<MenuImage>>,
    req: Option<Receiver<Option<Vec<MenuImage>>>>,
    /// menu ms of the next list request / rotation
    next_req: f64,
    next_turn: Option<f64>,
    /// stable's display index: the list entry shown, −1 before one is picked
    shown: i32,
    /// an image sprite exists (loaded or not): (base scale, link)
    current: Option<(f32, String)>,
    dl: Option<Receiver<Option<Image>>>,
}

impl Banners {
    /// A new menu: no image, the list is asked for at once.
    pub fn reset(&mut self, now: f64) {
        *self = Self {
            list: self.list.take(),
            shown: self.shown,
            next_req: now,
            ..Default::default()
        }
    }

    pub fn update(&mut self, m: &mut Menu, now: f64, dir: &Path, hires: bool) {
        if self.req.is_none() && now >= self.next_req {
            let (tx, rx) = channel();
            let url = format!("{}/menu-content.json", osm_render::bancho::web("assets"));
            std::thread::spawn(move || {
                let _ = tx.send(
                    get(&url).and_then(|b| menu_content::parse(&String::from_utf8_lossy(&b))),
                );
            });
            (self.req, self.next_req) = (Some(rx), f64::INFINITY);
        }
        if let Some(r) = self.req.as_ref().and_then(|r| r.try_recv().ok()) {
            (self.req, self.next_req, self.list) = (None, now + 5.0 * 60_000.0, r);
            // a new list: a random start, shown at once
            if let Some(l) = &self.list {
                self.shown = super::rng().next_range(0, l.len() as i32) - 1;
                self.turn(m, now, dir, hires)
            }
        }
        if self.next_turn.is_some_and(|t| now >= t) {
            self.turn(m, now, dir, hires)
        }
        if let Some(r) = self.dl.as_ref().and_then(|r| r.try_recv().ok()) {
            self.dl = None;
            // (an image that doesn't load never shows)
            if let (Some(img), Some((base, link))) = (r, &self.current) {
                m.banner_in(std::sync::Arc::new(img), *base, Some(link.clone()), now)
            }
        }
    }

    /// The next current image after the shown one (in list order, wrapping); none: the shown one goes. Runs again in 7.5 s.
    fn turn(&mut self, m: &mut Menu, now: f64, dir: &Path, hires: bool) {
        self.next_turn = Some(now + 7500.0);
        if m.banner_hovered() {
            return;
        }
        let Some(list) = self.list.as_mut() else {
            return;
        };
        let (prev, n) = (self.shown, list.len() as i32);
        self.shown = -1;
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let Some(i) = (0..n)
            .map(|k| ((prev + 1 + k).rem_euclid(n.max(1))) as usize)
            .find(|&i| list[i].is_current(unix))
        else {
            m.banner_out(now);
            (self.current, self.dl) = (None, None);
            return;
        };
        self.shown = i as i32;
        if self.current.is_some() {
            if self.shown == prev {
                return;
            }
            m.banner_out(now);
        }
        // a hi-res `@2x` image draws at half scale; without hi-res sprites the 1x file is fetched instead (for good)
        let mut base = 1.0;
        if list[i].image.contains("@2x") {
            if hires {
                base = 0.5
            } else {
                list[i].image = list[i].image.replace("@2x", "")
            }
        }
        let (url, path) = (list[i].image.clone(), cache_path(dir, &list[i].image));
        self.current = Some((base, list[i].url.clone()));
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            if !path.exists() {
                if let Some(b) = get(&url) {
                    let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
                    let _ = std::fs::write(&path, b);
                }
            }
            let img = std::fs::read(&path)
                .ok()
                .and_then(|b| osm_assets::decode_any(&b));
            if img.is_none() {
                let _ = std::fs::remove_file(&path);
            }
            let _ = tx.send(img);
        });
        self.dl = Some(rx);
    }
}

#[cfg(not(target_os = "wasi"))]
fn get(url: &str) -> Option<Vec<u8>> {
    ureq::get(url)
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .ok()
}
#[cfg(target_os = "wasi")]
fn get(url: &str) -> Option<Vec<u8>> {
    osm_render::web::get_body(url, 64 << 20)
}

fn cache_path(dir: &Path, url: &str) -> PathBuf {
    dir.join(format!("t{}", osm_render::bancho::md5_hex(url.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_name() {
        assert_eq!(
            cache_path(Path::new("a"), ""),
            Path::new("a/td41d8cd98f00b204e9800998ecf8427e")
        )
    }
}
