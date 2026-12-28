//! Thumbnail extraction for Video and Image assets (Project Bin + Timeline).

use std::path::Path;
use std::process::Command;

use core_model::project::AssetKind;

pub fn extract_thumbnail_rgba(path: &Path, kind: AssetKind, w: u32, h: u32) -> Option<Vec<u8>> {
    if !path.exists() { return None; }
    let w = w.max(8);
    let h = h.max(8);
    match kind {
        AssetKind::Image => {
            let img = image::open(path).ok()?;
            Some(img.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8().into_raw())
        }
        AssetKind::Video => {
            let out = Command::new("ffmpeg")
                .args(["-v", "error", "-ss", "0.5", "-i"])
                .arg(path)
                .args(["-frames:v", "1", "-vf", &format!("scale={w}:{h}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .output()
                .ok()?;
            let expected = (w * h * 4) as usize;
            if out.status.success() && out.stdout.len() == expected { Some(out.stdout) } else { None }
        }
        _ => None,
    }
}
