use std::path::Path;
use std::process::Command;

use core_model::id::AssetId;
use core_model::marker::ColorTag;
use core_model::project::{AssetKind, MediaAsset};

use crate::error::MediaError;

pub fn probe_media(path: &Path, fps_fallback: f64) -> Result<MediaAsset, MediaError> {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    let kind = match ext.as_str() {
        "wav" | "mp3" | "flac" | "ogg" | "aac" | "m4a" => AssetKind::Audio,
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tiff" => AssetKind::Image,
        _ => AssetKind::Video,
    };
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("clip").to_string();
    let fps = fps_fallback.max(1.0).round() as u32;

    let mut width = if kind == AssetKind::Audio { None } else { Some(1920) };
    let mut height = if kind == AssetKind::Audio { None } else { Some(1080) };
    let mut duration_frames = match kind {
        AssetKind::Image => (fps as i64) * 5,
        _ => (fps as i64) * 10,
    };
    let mut has_audio_stream = kind == AssetKind::Audio;

    if kind == AssetKind::Image {
        if let Ok(dim) = image::image_dimensions(path) {
            width = Some(dim.0);
            height = Some(dim.1);
        }
    } else {
        if let Some(dur_secs) = ffprobe_duration_secs(path) {
            duration_frames = (dur_secs * fps_fallback.max(1.0)).round().max(1.0) as i64;
        }
        if kind == AssetKind::Video {
            has_audio_stream = ffprobe_has_audio(path);
        }
    }

    Ok(MediaAsset {
        id: AssetId(0),
        name,
        path: path.to_path_buf(),
        kind,
        folder_id: None,
        tag: if kind == AssetKind::Audio { ColorTag::Green } else { ColorTag::None },
        proxy_path: None,
        duration_frames,
        width,
        height,
        fps_num: if kind == AssetKind::Audio { None } else { Some(fps) },
        fps_den: if kind == AssetKind::Audio { None } else { Some(1) },
        codec: Some(ext),
        audio_channels: if has_audio_stream { Some(2) } else { None },
        sample_rate: if has_audio_stream { Some(48_000) } else { None },
        has_audio_stream,
        color_rgba: None,
        slideshow_frame_duration: None,
        title_data: None,
    })
}

fn ffprobe_duration_secs(path: &Path) -> Option<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path)
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().ok()
}

fn ffprobe_has_audio(path: &Path) -> bool {
    let Ok(out) = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_type", "-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path)
        .output()
    else { return false; };
    out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "audio"
}
