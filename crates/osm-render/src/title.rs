//! Song title at the start of play. The text is NOT built from the metadata: it is the
//! beatmap's online "title font" string (osu!.db field after the online offset, filled from the score server's reply, line 3
//! with '|' → '\n'). osu! sets `[bold:0,size:20]Artist|Title` on submission (forum t/14513), so the artist is small and
//! the title uses the defaults. Each '\n' line may start with `[k:v,…]`: size (default
//! 40), bold (default on), colour r.g.b, wait (default 500), time, hold. Per line: a pText (depth 0.87) and an additive copy at twice the size
//! (0.86), both Centre in field 10 (centre of 640×480), shadowed, audio clock. Text fades 0 → 1 over [s, s+500], back over [e, e+500]; the
//! copy 0 → 0.1. Both drift linearly over [s, e+500]: text ±50, copy ±(its width·0.625/2), right on even lines, left on odd ones.
//! The layer is drawn right after the storyboard background with the background manager's darkness, so it dims
//! with the background and sits under the hit objects. Not shown in taiko (false), on "osu! tutorial" or in editor test play.
use crate::dialog::shadowed;
use crate::draw::Cmd;
use crate::select::text_image;
use osm_assets::{Image, Resources};
use std::sync::Arc;

/// The title-font string osu! sets on submission (stable shows nothing when it is empty, e.g. offline).
pub fn server_default(artist: &str, title: &str) -> String {
    format!("[bold:0,size:20]{artist}\n{title}")
}

#[derive(Debug, PartialEq)]
struct Spec {
    text: String,
    size: f32,
    bold: bool,
    rgb: [f32; 3],
    start: i32,
    end: i32,
    y: f32,
}

fn parse(s: &str) -> Vec<Spec> {
    let lines: Vec<&str> = s.split('\n').collect();
    let (mut y, mut num, mut num2) = (-90.0f32, 200i32, 3800 + lines.len() as i32 * 800);
    let mut out = vec![];
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (mut size, mut bold, mut rgb, mut wait, mut text) =
            (40.0f32, true, [255.0; 3], 500, line.to_string());
        if let Some(close) = line.strip_prefix('[').and_then(|r| r.find(']')) {
            let mut known = 0;
            // stable stops at the first failing int / byte parse (the try block) but keeps what it read
            let _ = (|| -> Option<()> {
                for kv in line[1..close + 1].split(',') {
                    let kv: Vec<&str> = kv.split(':').collect();
                    if kv.len() != 2 {
                        continue;
                    }
                    match kv[0] {
                        "size" => {
                            size = kv[1].parse().unwrap_or(0.0);
                            known += 1
                        } // float.TryParse leaves 0 on failure
                        "bold" => {
                            bold = kv[1] == "1";
                            known += 1
                        }
                        "colour" => {
                            let c: Vec<&str> = kv[1].split('.').collect();
                            if c.len() == 3 {
                                rgb = [
                                    c[0].parse::<u8>().ok()? as f32,
                                    c[1].parse::<u8>().ok()? as f32,
                                    c[2].parse::<u8>().ok()? as f32,
                                ]
                            }
                            known += 1
                        }
                        "wait" => {
                            wait = kv[1].parse().ok()?;
                            known += 1
                        }
                        "time" => {
                            num = kv[1].parse().ok()?;
                            num2 = num + 4000 + s.split('\n').count() as i32 * 800;
                            known += 1
                        }
                        "hold" => {
                            num2 = num + kv[1].parse::<i32>().ok()?;
                            known += 1
                        }
                        _ => {}
                    }
                }
                Some(())
            })();
            if known > 0 {
                text = line[close + 2..].to_string()
            }
        }
        num += wait;
        num2 += wait;
        out.push(Spec {
            text,
            size,
            bold,
            rgb,
            start: num,
            end: num2,
            y,
        });
        num += 200;
        y += 60.0 * (size / 40.0);
    }
    for o in &mut out {
        o.y -= 50.0 + y / 2.0
    }
    out
}

struct Line {
    img: Arc<Image>,
    ghost: Arc<Image>,
    spec: Spec,
    ghost_drift: f32,
}

pub struct SongTitle {
    lines: Vec<Line>,
    /// window height the text was rasterised at
    h0: f32,
}

impl SongTitle {
    /// `text` = the title-font string; text rasterised for a window `h` px tall.
    pub fn new(text: &str, res: &[&Resources], h: f32) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let (light, regular, bold) = (font("Aller_Lt"), font("Aller"), font("Aller_Bd"));
        let r0 = h / 480.0;
        // pSpriteText: size·H/768 pt at 96 dpi; Aller Light drops to Aller below 20 pt; bold = Aller Bold
        let img = |s: &Spec, size: f32| {
            let pt = size * h / 768.0;
            let f = if s.bold {
                &bold
            } else if pt < 20.0 {
                &regular
            } else {
                &light
            };
            f.as_ref()
                .and_then(|f| text_image(f, &s.text, pt * 4.0 / 3.0))
                .map(|i| Arc::new(shadowed(&i, pt)))
        };
        let lines = parse(text)
            .into_iter()
            .filter_map(|spec| {
                let (img, ghost) = (img(&spec, spec.size)?, img(&spec, spec.size * 2.0)?);
                let ghost_drift = (ghost.w as f32 - 2.0) / r0 * 0.625 / 2.0;
                Some(Line {
                    img,
                    ghost,
                    spec,
                    ghost_drift,
                })
            })
            .collect();
        Self { lines, h0: h }
    }

    /// Commands at song time `t` in a `w`×`h` window, colours scaled by `1 − dark` (the background manager's darkness).
    pub fn cmds(&self, t: i32, w: f32, h: f32, dark: f32) -> Vec<Cmd> {
        let (r, k) = (h / 480.0, h / self.h0);
        let mut out = vec![];
        // the copies (depth 0.86) go under every line's text (0.87)
        for ghost in [true, false] {
            for (i, l) in self.lines.iter().enumerate() {
                let s = &l.spec;
                let fade = if t < s.end {
                    (t - s.start) as f32 / 500.0
                } else {
                    1.0 - (t - s.end) as f32 / 500.0
                }
                .clamp(0.0, 1.0);
                let alpha = fade * if ghost { 0.1 } else { 1.0 };
                if alpha <= 0.0 {
                    continue;
                }
                let d =
                    if ghost { l.ghost_drift } else { 50.0 } * if i % 2 == 0 { 1.0 } else { -1.0 };
                let p =
                    ((t - s.start) as f32 / (s.end + 500 - s.start).max(1) as f32).clamp(0.0, 1.0);
                let img = if ghost { &l.ghost } else { &l.img };
                out.push(Cmd::Sprite {
                    img: img.clone(),
                    cx: w / 2.0 + (-d + 2.0 * d * p) * r,
                    cy: h / 2.0 + s.y * r,
                    w: img.w as f32 * k,
                    h: img.h as f32 * k,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: s.rgb.map(|c| c / 255.0 * (1.0 - dark)),
                    alpha,
                    additive: ghost,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_string_layout_and_timing() {
        let v = parse(&server_default("PUP", "DVP"));
        // the directive is the artist line's only: the title uses the defaults (40, bold); y −90 / −60, then shifted up by 50 + 0/2
        assert_eq!(
            v.iter()
                .map(|s| (s.text.as_str(), s.size, s.bold, s.y))
                .collect::<Vec<_>>(),
            [("PUP", 20.0, false, -140.0), ("DVP", 40.0, true, -110.0)]
        );
        assert_eq!(
            v.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(),
            [(700, 5900), (1400, 6400)]
        );
    }

    #[test]
    fn directives() {
        let v = parse("plain\n[colour:255.0.0,time:3000,hold:1000]red\n[nope]kept");
        assert_eq!(
            (v[0].text.as_str(), v[0].size, v[0].bold),
            ("plain", 40.0, true)
        );
        assert_eq!(
            (v[1].text.as_str(), v[1].rgb, v[1].start, v[1].end),
            ("red", [255.0, 0.0, 0.0], 3500, 4500)
        );
        assert_eq!(v[2].text, "[nope]kept");
    }
}
