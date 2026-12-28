//! Phase 6: Audio loudness (LUFS via `ebur128`), silence detection, and STT hooks.

use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Default)]
pub struct AudioAnalysisReport {
    pub integrated_lufs: Option<f32>,
    pub silence_regions: Vec<(f32, f32)>,
    pub summary: String,
}

pub fn analyze_audio_file(path: &Path) -> AudioAnalysisReport {
    if !path.exists() {
        return AudioAnalysisReport { summary: "Audio file not found.".into(), ..Default::default() };
    }
    let out = Command::new("ffmpeg")
        .args(["-i"])
        .arg(path)
        .args(["-af", "silencedetect=n=-35dB:d=0.5,ebur128=peak=true", "-f", "null", "-"])
        .output();
    let Ok(out) = out else {
        return AudioAnalysisReport { summary: "FFmpeg not available for audio analysis.".into(), ..Default::default() };
    };
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut integrated = None;
    let mut silences = Vec::new();
    let mut cur_start: Option<f32> = None;
    for line in stderr.lines() {
        if let Some(idx) = line.find("I:") {
            let tail = line[idx + 2..].trim();
            if let Some(val_str) = tail.split_whitespace().next() {
                if let Ok(v) = val_str.parse::<f32>() {
                    if v < 0.0 && v > -80.0 { integrated = Some(v); }
                }
            }
        }
        if let Some(idx) = line.find("silence_start:") {
            if let Ok(v) = line[idx + 14..].trim().split_whitespace().next().unwrap_or("").parse::<f32>() {
                cur_start = Some(v);
            }
        }
        if let Some(idx) = line.find("silence_end:") {
            if let Ok(end_v) = line[idx + 12..].trim().split_whitespace().next().unwrap_or("").parse::<f32>() {
                if let Some(st) = cur_start.take() {
                    silences.push((st, end_v));
                }
            }
        }
    }
    let summary = format!(
        "LUFS: {} | Silent segments: {}",
        integrated.map(|v| format!("{v:.1} LUFS")).unwrap_or_else(|| "N/A".into()),
        silences.len()
    );
    AudioAnalysisReport { integrated_lufs: integrated, silence_regions: silences, summary }
}
