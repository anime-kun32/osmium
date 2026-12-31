//! Screenshots (the Screenshot binding, F12): `Screenshots/screenshotNNN.<format>` in the data folder, numbered from cfg
//! `ScreenshotId` + 1, skipping numbers whose .jpg or .png already exists; cfg `ScreenshotFormat` Jpg (default) / Png / Bmp.
//! Stable writes JPEG for Jpg and PNG data for everything else (so a .bmp file holds a PNG), from the frame as 24-bit RGB.
use std::path::{Path, PathBuf};

/// The next free file: (path, its number).
pub fn next_path(dir: &Path, last_id: i32, format: &str) -> (PathBuf, i32) {
    let mut n = last_id;
    loop {
        n += 1;
        let base = dir.join(format!("screenshot{n:03}"));
        if !base.with_extension("jpg").exists() && !base.with_extension("png").exists() {
            return (base.with_extension(format.to_lowercase()), n);
        }
    }
}

/// Encode RGB rows (top first) as JPEG (GDI+'s default quality 75) or PNG.
pub fn encode(rgb: &[u8], w: usize, h: usize, jpeg: bool) -> Option<Vec<u8>> {
    let mut out = vec![];
    if jpeg {
        jpeg_encoder::Encoder::new(&mut out, 75)
            .encode(
                rgb,
                u16::try_from(w).ok()?,
                u16::try_from(h).ok()?,
                jpeg_encoder::ColorType::Rgb,
            )
            .ok()?;
    } else {
        let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().ok()?.write_image_data(rgb).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_skip_taken_files_and_formats_encode() {
        let dir = std::env::temp_dir().join(format!("osm-shots-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("screenshot004.png"), b"").unwrap();
        assert_eq!(
            next_path(&dir, 3, "Jpg"),
            (dir.join("screenshot005.jpg"), 5)
        );
        assert_eq!(
            next_path(&dir, 0, "Bmp"),
            (dir.join("screenshot001.bmp"), 1)
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let rgb = vec![200u8; 4 * 3 * 3];
        let j = encode(&rgb, 4, 3, true).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        let p = encode(&rgb, 4, 3, false).unwrap();
        assert_eq!(osm_assets::decode_png(&p).map(|i| (i.w, i.h)), Some((4, 3)));
    }
}
