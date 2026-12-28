//! Title clips (with user-installed font selection) and SRT subtitle support (Experimental).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TitleClipData {
    pub text: String,
    pub font_size: f32,
    pub pos_x: f32,
    pub pos_y: f32,
    pub color_rgba: [u8; 4],
    pub bg_rgba: [u8; 4],
    #[serde(default)]
    pub font_name: String,
    #[serde(default)]
    pub font_path: Option<String>,
}

impl Default for TitleClipData {
    fn default() -> Self {
        Self {
            text: "Title Text".into(),
            font_size: 48.0,
            pos_x: 0.5,
            pos_y: 0.5,
            color_rgba: [255, 255, 255, 255],
            bg_rgba: [0, 0, 0, 110],
            font_name: "System Default".into(),
            font_path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleEntry {
    pub start_frame: i64,
    pub end_frame: i64,
    pub text: String,
}

impl SubtitleEntry {
    pub fn is_active_at(&self, frame: i64) -> bool {
        frame >= self.start_frame && frame < self.end_frame
    }
}

fn format_srt_time(frame: i64, fps: f64) -> String {
    let total_ms = ((frame.max(0) as f64 / fps.max(1.0)) * 1000.0).round() as u64;
    let ms = total_ms % 1000;
    let total_s = total_ms / 1000;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h:02}:{m:02}:{s:02},{ms:03}")
}

fn parse_srt_time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let mut parts = s.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

pub fn format_srt(entries: &[SubtitleEntry], fps: f64) -> String {
    let mut out = String::new();
    for (i, e) in entries.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            format_srt_time(e.start_frame, fps),
            format_srt_time(e.end_frame.max(e.start_frame + 1), fps),
            e.text.trim()
        ));
    }
    out
}

pub fn parse_srt(raw: &str, fps: f64) -> Vec<SubtitleEntry> {
    let mut entries = Vec::new();
    let fps = fps.max(1.0);
    for block in raw.replace("\r\n", "\n").split("\n\n") {
        let lines: Vec<&str> = block.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        if lines.len() < 2 {
            continue;
        }
        let time_idx = if lines[0].contains("-->") { 0 } else if lines.len() >= 2 && lines[1].contains("-->") { 1 } else { continue };
        let mut arrow = lines[time_idx].split("-->");
        let (Some(a), Some(b)) = (arrow.next(), arrow.next()) else { continue; };
        let (Some(t0), Some(t1)) = (parse_srt_time(a), parse_srt_time(b)) else { continue; };
        let text = lines[time_idx + 1..].join("\n");
        let sf = (t0 * fps).round().max(0.0) as i64;
        let ef = (t1 * fps).round().max((sf + 1) as f64) as i64;
        entries.push(SubtitleEntry { start_frame: sf, end_frame: ef, text });
    }
    entries.sort_by_key(|e| e.start_frame);
    entries
}
