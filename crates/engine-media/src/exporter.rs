use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use core_model::project::Project;
use core_model::timeline::TrackKind;

use crate::error::MediaError;
use crate::evaluator::TimelineEvaluator;
use crate::frame::{FrameRequest, PreviewQuality};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportPreset {
    H264Mp4,
    HevcMp4,
    Vp9Webm,
    ProResMov,
}

impl ExportPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::H264Mp4 => "H.264 MP4",
            Self::HevcMp4 => "H.265/HEVC MP4",
            Self::Vp9Webm => "VP9 WebM",
            Self::ProResMov => "ProRes MOV",
        }
    }
    pub fn codec(self) -> &'static str {
        match self {
            Self::H264Mp4 => "libx264",
            Self::HevcMp4 => "libx265",
            Self::Vp9Webm => "libvpx-vp9",
            Self::ProResMov => "prores_ks",
        }
    }
    pub fn audio_codec(self) -> &'static str {
        match self {
            Self::Vp9Webm => "libopus",
            _ => "aac",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            Self::Vp9Webm => "webm",
            Self::ProResMov => "mov",
            _ => "mp4",
        }
    }
    pub fn all() -> [Self; 4] {
        [Self::H264Mp4, Self::HevcMp4, Self::Vp9Webm, Self::ProResMov]
    }
}

/// Detects the logical CPU thread count reported by the OS so export thread sliders can be capped.
pub fn available_cpu_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .max(1)
}

#[derive(Debug, Clone)]
pub struct ExportSpec {
    pub output_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_bitrate: String,
    pub threads: usize,
}

impl ExportSpec {
    #[allow(clippy::too_many_arguments)]
    pub fn from_preset(
        output_path: PathBuf,
        preset: ExportPreset,
        width: u32,
        height: u32,
        fps_num: u32,
        fps_den: u32,
        audio_bitrate: &str,
        threads: usize,
    ) -> Self {
        let max_t = available_cpu_threads();
        Self {
            output_path,
            width,
            height,
            fps_num: fps_num.max(1),
            fps_den: fps_den.max(1),
            video_codec: preset.codec().into(),
            audio_codec: preset.audio_codec().into(),
            audio_bitrate: audio_bitrate.into(),
            threads: threads.clamp(1, max_t),
        }
    }
}

struct AudioClipExport {
    path: PathBuf,
    start_sec: f64,
    in_sec: f64,
    out_sec: f64,
    gain_linear: f32,
}

/// Escapes a filesystem path for FFmpeg's filtergraph (`fontfile=` / `textfile=`).
fn escape_filter_path(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

/// Finds a guaranteed-readable TrueType font so FFmpeg `drawtext` never crashes on Windows
/// builds without Fontconfig (which previously caused `os error 109: The pipe has been ended`).
fn detect_system_font() -> Option<PathBuf> {
    let candidates = [
        // Windows
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
        r"C:\Windows\Fonts\verdana.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
        // Linux
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        // macOS
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ];
    candidates.iter().map(PathBuf::from).find(|p| p.exists())
}

fn build_text_video_filter(project: &Project) -> (Option<String>, Vec<PathBuf>) {
    let fps = project.profile.fps().max(1.0);
    let font_opt = detect_system_font();
    let Some(font_path) = font_opt else {
        return (None, Vec::new());
    };
    let font_esc = escape_filter_path(&font_path);
    let tmp_dir = std::env::temp_dir().join("kdenlive-rs-export-text");
    let _ = std::fs::create_dir_all(&tmp_dir);

    let mut parts = Vec::new();
    let mut temp_files = Vec::new();
    let mut idx = 0usize;

    // NOTE: Title clips are already rasterized directly into the RGBA frames by `fontdue`
    // (so effects, fonts, alpha, and positioning match the Project Monitor 1:1).
    // Only SRT subtitles are burned in with FFmpeg `drawtext` here to avoid duplicate text!
    for sub in &project.subtitles {
        if sub.text.trim().is_empty() { continue; }
        let t0 = (sub.start_frame.max(0) as f64) / fps;
        let t1 = (sub.end_frame.max(sub.start_frame + 1) as f64) / fps;
        let tf = tmp_dir.join(format!("sub_{}_{}.txt", std::process::id(), idx));
        idx += 1;
        if std::fs::write(&tf, &sub.text).is_ok() {
            let tf_esc = escape_filter_path(&tf);
            temp_files.push(tf);
            parts.push(format!(
                "drawtext=fontfile='{font_esc}':textfile='{tf_esc}':reload=0:fontsize=28:fontcolor=white:borderw=2:bordercolor=black:x=(w-text_w)/2:y=h-56:enable='between(t\\,{t0:.3}\\,{t1:.3})'"
            ));
        }
    }

    if parts.is_empty() { (None, temp_files) } else { (Some(parts.join(",")), temp_files) }
}

fn collect_audio_clips(project: &Project) -> Vec<AudioClipExport> {
    if project.mixer.master_muted { return Vec::new(); }
    let any_solo = project.mixer.tracks.values().any(|s| s.solo);
    let fps = project.profile.fps().max(1.0);
    let master_lin = 10.0_f32.powf(project.mixer.master_gain_db / 20.0);
    let mut out = Vec::new();
    for tid in &project.track_order {
        let Some(track) = project.tracks.get(tid) else { continue; };
        if track.kind != TrackKind::Audio || track.muted { continue; }
        let strip = project.mixer.tracks.get(tid);
        if strip.map(|s| s.muted).unwrap_or(false) { continue; }
        if any_solo && !strip.map(|s| s.solo).unwrap_or(false) { continue; }
        let track_lin = strip.map(|s| 10.0_f32.powf(s.gain_db / 20.0)).unwrap_or(1.0) * master_lin;
        for cid in &track.clips {
            let Some(clip) = project.clips.get(cid) else { continue; };
            let Some(asset) = project.assets.get(&clip.asset_id) else { continue; };
            if !asset.has_audio_stream { continue; }
            let path = project.resolve_asset_path(asset);
            if !path.exists() { continue; }
            out.push(AudioClipExport {
                path,
                start_sec: (clip.position.max(0) as f64) / fps,
                in_sec: (clip.in_point.max(0) as f64) / fps,
                out_sec: (clip.out_point.max(clip.in_point + 1) as f64) / fps,
                gain_linear: track_lin.clamp(0.0, 4.0),
            });
        }
    }
    out
}

pub fn run_export(project: Project, spec: &ExportSpec, cancel: &Arc<AtomicBool>, mut on_progress: impl FnMut(f32)) -> Result<PathBuf, MediaError> {
    let proj_fps = project.profile.fps().max(1.0);
    let out_fps = (spec.fps_num.max(1) as f64) / (spec.fps_den.max(1) as f64);
    let proj_duration_secs = (project.duration_frames().max(1) as f64) / proj_fps;
    let total_out_frames = (proj_duration_secs * out_fps).ceil().max(1.0) as i64;

    let w = (spec.width.max(16) / 2) * 2;
    let h = (spec.height.max(16) / 2) * 2;
    let fps_str = format!("{}/{}", spec.fps_num.max(1), spec.fps_den.max(1));
    let audio_clips = collect_audio_clips(&project);
    let (text_vf, temp_files) = build_text_video_filter(&project);

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps_str, "-i", "-"]);
    for ac in &audio_clips { cmd.arg("-i").arg(&ac.path); }

    let mut fc_parts = Vec::new();
    let v_map = if let Some(vf) = text_vf { fc_parts.push(format!("[0:v]{vf}[vout]")); "[vout]" } else { "0:v" };
    let a_map = if !audio_clips.is_empty() {
        let mut labels = Vec::new();
        for (i, ac) in audio_clips.iter().enumerate() {
            let in_idx = i + 1;
            let delay_ms = (ac.start_sec * 1000.0).round() as u64;
            let lbl = format!("a{i}");
            fc_parts.push(format!("[{in_idx}:a]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS,volume={:.3},adelay={delay_ms}|{delay_ms}[{lbl}]", ac.in_sec, ac.out_sec, ac.gain_linear));
            labels.push(format!("[{lbl}]"));
        }
        if audio_clips.len() == 1 { Some(labels[0].clone()) }
        else { fc_parts.push(format!("{}amix=inputs={}:duration=longest:normalize=0[aout]", labels.join(""), audio_clips.len())); Some("[aout]".into()) }
    } else { None };

    if !fc_parts.is_empty() { cmd.args(["-filter_complex", &fc_parts.join(";")]); }
    cmd.args(["-map", v_map]);
    if let Some(am) = a_map {
        cmd.args(["-map", &am, "-c:a", &spec.audio_codec, "-b:a", &spec.audio_bitrate, "-shortest"]);
    }
    let thread_str = spec.threads.clamp(1, available_cpu_threads()).to_string();
    cmd.args(["-c:v", &spec.video_codec, "-threads", &thread_str, "-pix_fmt", "yuv420p"])
        .arg(&spec.output_path)
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        for f in &temp_files { let _ = std::fs::remove_file(f); }
        MediaError::Ffmpeg(format!("Could not launch ffmpeg ({e})."))
    })?;
    let mut stdin = child.stdin.take().ok_or_else(|| MediaError::Ffmpeg("Failed to open ffmpeg stdin".into()))?;
    let mut evaluator = TimelineEvaluator::new(8);
    let mut write_err = None;

    for out_f in 0..total_out_frames {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            for f in &temp_files { let _ = std::fs::remove_file(f); }
            return Err(MediaError::Ffmpeg("export canceled".into()));
        }
        let tl_frame = ((out_f as f64 / out_fps) * proj_fps).round() as i64;
        let frame = evaluator.evaluate(&project, &FrameRequest {
            timeline_frame: tl_frame,
            target_width: w,
            target_height: h,
            quality: PreviewQuality::Full,
            request_id: out_f as u64,
            invalidate: false,
            hw_accel: false,
        });
        if let Err(e) = stdin.write_all(&frame.rgba) {
            write_err = Some(e.to_string());
            break;
        }
        on_progress((out_f + 1) as f32 / total_out_frames as f32);
    }

    drop(stdin);
    let output = child.wait_with_output().map_err(|e| MediaError::Ffmpeg(e.to_string()))?;
    for f in &temp_files { let _ = std::fs::remove_file(f); }

    if let Some(we) = write_err {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if !stderr.is_empty() {
            return Err(MediaError::Ffmpeg(format!("ffmpeg exited early: {stderr}")));
        }
        return Err(MediaError::Ffmpeg(format!("pipe write failed: {we}")));
    }
    if !output.status.success() {
        return Err(MediaError::Ffmpeg(String::from_utf8_lossy(&output.stderr).trim().to_string()));
    }
    Ok(spec.output_path.clone())
}
