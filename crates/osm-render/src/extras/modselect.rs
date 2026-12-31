//! osmium's own in the mod selection (a child module of `modselect.rs`): the speed slider under Double Time / Nightcore / Half Time,
//! and the add-on mods' icons.
use super::*;

/// The speed slider's ranges: Double Time / Nightcore, Half Time (lazer's)
pub(super) const SPEED_RANGE: [(f64, f64); 2] = [(1.01, 2.0), (0.5, 0.99)];
/// the speed slider's line length (virtual units)
pub(super) const SPEED_W: f32 = 200.0;

/// Which speed the slider sets for `mods`: 0 Double Time (Nightcore too), 1 Half Time.
pub(super) fn speed_kind(mods: i32) -> Option<usize> {
    if mods & DT != 0 {
        Some(0)
    } else if mods & HT != 0 {
        Some(1)
    } else {
        None
    }
}

/// An add-on mod's icon, `like` a skin mod icon (same pixel size and scale): its own image fitted in, else a rounded badge in a
/// colour of its acronym with the acronym on it. Made once per mod and size.
pub(crate) fn addon_icon(m: &crate::extras::addons::ModDecl, like: &Sp) -> Sp {
    static CACHE: std::sync::Mutex<Option<HashMap<(String, u32, u32), Arc<Image>>>> =
        std::sync::Mutex::new(None);
    let (w, h) = (like.img.w, like.img.h);
    let key = (m.key.clone(), w, h);
    if let Some(i) = CACHE.lock().unwrap().get_or_insert_default().get(&key) {
        return Sp {
            img: i.clone(),
            scale: like.scale,
        };
    }
    let img = Arc::new(match &m.icon {
        Some(i) => fit(i, w, h),
        None => badge(&m.acronym, w, h),
    });
    CACHE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(key, img.clone());
    Sp {
        img,
        scale: like.scale,
    }
}

impl ModSelect {
    /// The speed slider's label text for `mods`.
    pub(super) fn speed_label(mods: i32, v: f64) -> String {
        format!(
            "{} speed: {v:.2}x",
            if mods & NC != 0 {
                "Nightcore"
            } else if mods & DT != 0 {
                "Double Time"
            } else {
                "Half Time"
            }
        )
    }

    /// The speed slider's line: (x, centre y, length) in virtual units, label and line centred together under the options.
    pub(super) fn speed_bar(&mut self, y0: f32, vw: f32, h: usize, label: &str) -> (f32, f32, f32) {
        if let Some(b) = Self::nxui_speed_bar(y0, vw) {
            return b;
        }
        let lw = self
            .img(label, 12.0, h, None)
            .map_or(0.0, |t| t.w as f32 / (h as f32 / 480.0));
        // (with add-on rows: kept on screen, still under the options)
        let y = if self.addon.is_empty() {
            y0 + 305.0
        } else {
            (y0 + 305.0 + self.addon_shift())
                .min(454.0)
                .max(y0 + 284.0 + self.addon_shift())
        };
        (
            crate::half_width_scaled(vw) - (lw + 5.0 + SPEED_W) / 2.0 + lw + 5.0,
            y,
            SPEED_W,
        )
    }

    /// The speed slider's value position (0..1) for `mods`.
    pub(super) fn speed_frac(&self, mods: i32) -> Option<f32> {
        let (k, rates) = (speed_kind(mods)?, self.rates?);
        let (lo, hi) = SPEED_RANGE[k];
        Some((([rates.0, rates.1][k] - lo) / (hi - lo)).clamp(0.0, 1.0) as f32)
    }

    /// The speed slider (shown with `rates` and DT / NC / HT on): a press on the line starts a drag that sets the rate from the mouse x,
    /// Left / Right step it by 0.01. True when it took the press.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn speed_input(
        &mut self,
        now: f64,
        i: &In,
        m: (f32, f32),
        y0: f32,
        vw: f32,
        h: usize,
        press: i32,
        mods: i32,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let (Some(k), Some(rates)) = (speed_kind(mods), self.rates) else {
            self.speed_drag = false;
            return false;
        };
        let old = [rates.0, rates.1][k];
        let (x, y, w) = self.speed_bar(y0, vw, h, &Self::speed_label(mods, old));
        let (lo, hi) = SPEED_RANGE[k];
        let nub_h = self
            .nub
            .as_ref()
            .map_or(10.0, |n| n.img.h as f32 * 0.625 / n.scale as f32);
        let on = m.0 >= x - nub_h / 2.0
            && m.0 <= x + w + nub_h / 2.0
            && (m.1 - y).abs() <= nub_h / 2.0 + 2.0;
        let took = press & 1 != 0 && on;
        if took {
            self.speed_drag = true
        }
        if i.buttons & 1 == 0 {
            self.speed_drag = false
        }
        let mut new = old;
        if self.speed_drag {
            new = lo + ((m.0 - x) / w).clamp(0.0, 1.0) as f64 * (hi - lo)
        }
        match i.key {
            Some("Left") => new -= 0.01,
            Some("Right") => new += 0.01,
            _ => {}
        }
        let new = (new.clamp(lo, hi) * 100.0).round() / 100.0;
        if new != old {
            self.speed_nub = (((old - lo) / (hi - lo)) as f32, now);
            let r = self.rates.as_mut().unwrap();
            if k == 0 {
                r.0 = new
            } else {
                r.1 = new
            }
            sounds.push("sliderbar");
        }
        took
    }
}
