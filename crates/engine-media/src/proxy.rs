use std::path::{Path, PathBuf};
use std::process::Command;

use core_model::project::{AssetKind, MediaAsset};

use crate::error::MediaError;

pub fn proxy_output_path(cache_dir: &Path, asset: &MediaAsset) -> PathBuf {
    let stem = asset.path.file_stem().and_then(|s| s.to_str()).unwrap_or("proxy");
    match asset.kind {
        AssetKind::Image => cache_dir.join(format!("{stem}_proxy_{}.jpg", asset.id.0)),
        _ => cache_dir.join(format!("{stem}_proxy_{}.mp4", asset.id.0)),
    }
}

/// Generates a lightweight low-res intra-frame proxy (`scale=-2:180`, `-g 1` for instant seeking)
/// for Video assets, or a downscaled JPEG proxy for Image assets.
pub fn generate_video_proxy(src: &Path, dst: &Path, kind: AssetKind) -> Result<PathBuf, MediaError> {
    if !src.exists() {
        return Err(MediaError::Ffmpeg(format!("Source file not found: {}", src.display())));
    }
    if let Some(parent) = dst.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match kind {
        AssetKind::Video => {
            let out = Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-i"])
                .arg(src)
                .args([
                    "-threads", "0",
                    "-vf", "scale=-2:240:flags=fast_bilinear",
                    "-c:v", "libx264",
                    "-pix_fmt", "yuv420p",
                    "-preset", "ultrafast",
                    "-tune", "zerolatency",
                    "-bf", "0",
                    "-crf", "34",
                    "-g", "1",
                    "-movflags", "+faststart",
                    "-ac", "2",
                    "-ar", "48000",
                    "-c:a", "aac",
                    "-b:a", "64k",
                ])
                .arg(dst)
                .output()
                .map_err(|e| MediaError::Ffmpeg(format!("Could not launch ffmpeg for proxy ({e}).")))?;
            if !out.status.success() {
                return Err(MediaError::Ffmpeg(String::from_utf8_lossy(&out.stderr).trim().to_string()));
            }
            Ok(dst.to_path_buf())
        }
        AssetKind::Image => {
            let img = image::open(src).map_err(|e| MediaError::Ffmpeg(format!("Image proxy failed: {e}")))?;
            let small = img.resize(320, 180, image::imageops::FilterType::Nearest);
            small.save(dst).map_err(|e| MediaError::Ffmpeg(format!("Failed saving image proxy: {e}")))?;
            Ok(dst.to_path_buf())
        }
        _ => Err(MediaError::Ffmpeg("Proxies are supported for video and image assets only.".into())),
    }
}
