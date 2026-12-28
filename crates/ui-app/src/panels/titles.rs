//! Title Editor (with Preview Window trigger, Text/BG Alpha, all installed fonts)
//! & SRT Subtitles panel [Experimental] with Whisper/FFmpeg PATH status helper.

use core_model::project::Project;
use eframe::egui::{self, Color32, FontId, Pos2, Vec2};
use crate::dispatch::UiCommand;
use crate::state::UiState;

fn cmd_exists_on_path(bin: &str) -> bool {
    let trimmed = bin.trim();
    if trimmed.is_empty() { return false; }
    let p = std::path::Path::new(trimmed);
    if p.exists() { return true; }
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let exe_suffix = if cfg!(windows) && !trimmed.to_ascii_lowercase().ends_with(".exe") { ".exe" } else { "" };
        for dir in path_var.split(sep) {
            let cand = std::path::Path::new(dir).join(format!("{trimmed}{exe_suffix}"));
            if cand.exists() { return true; }
            let cand_raw = std::path::Path::new(dir).join(trimmed);
            if cand_raw.exists() { return true; }
        }
    }
    false
}

pub fn show(ui: &mut egui::Ui, project: &mut Project, state: &mut UiState, out: &mut Vec<UiCommand>) {
    ui.heading("Titles & Subtitles");
    ui.group(|ui| {
        ui.strong("Title Clip Editor");
        let (prev_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(180.0), 86.0), egui::Sense::hover());
        let p = ui.painter_at(prev_rect);
        p.rect_filled(prev_rect, 3.0, Color32::from_rgb(16, 18, 24));
        let td = &state.draft_title;
        if td.bg_rgba[3] > 0 {
            let cy = prev_rect.top() + td.pos_y.clamp(0.1, 0.9) * prev_rect.height();
            let band = egui::Rect::from_min_max(
                Pos2::new(prev_rect.left() + prev_rect.width() * 0.1, (cy - 14.0).max(prev_rect.top())),
                Pos2::new(prev_rect.right() - prev_rect.width() * 0.1, (cy + 14.0).min(prev_rect.bottom())),
            );
            p.rect_filled(band, 2.0, Color32::from_rgba_unmultiplied(td.bg_rgba[0], td.bg_rgba[1], td.bg_rgba[2], td.bg_rgba[3]));
        }
        let pos = Pos2::new(prev_rect.left() + td.pos_x.clamp(0.05, 0.95) * prev_rect.width(), prev_rect.top() + td.pos_y.clamp(0.05, 0.95) * prev_rect.height());
        p.text(pos, egui::Align2::CENTER_CENTER, &td.text, FontId::proportional((td.font_size * 0.34).clamp(10.0, 28.0)), Color32::from_rgba_unmultiplied(td.color_rgba[0], td.color_rgba[1], td.color_rgba[2], td.color_rgba[3]));
        ui.weak(format!("Font: {}", td.font_name));
        ui.horizontal(|ui| {
            if ui.button("Open Preview Window...").on_hover_text("Open the full interactive Title Preview & Font Picker window").clicked() {
                out.push(UiCommand::OpenTitleEditor(None));
            }
            if ui.button("+ Quick Insert").on_hover_text("Create this title clip and insert it at the playhead").clicked() {
                out.push(UiCommand::AddTitleClip {
                    name: format!("Title: {}", state.draft_title.text.chars().take(14).collect::<String>()),
                    data: state.draft_title.clone(),
                    duration: 125,
                });
            }
        });
    });

    ui.separator();
    ui.group(|ui| {
        ui.horizontal(|ui| {
            ui.strong("Subtitles (SRT)");
            ui.colored_label(Color32::from_rgb(245, 190, 65), "[Experimental]");
        });
        let whisper_ok = cmd_exists_on_path(&state.whisper_path);
        let ffmpeg_ok = cmd_exists_on_path("ffmpeg");
        ui.horizontal(|ui| {
            ui.weak(if ffmpeg_ok { "FFmpeg: OK" } else { "FFmpeg: MISSING" });
            ui.separator();
            ui.weak(if whisper_ok { "Whisper: OK" } else { "Whisper: NOT ON PATH" });
        });
        ui.horizontal(|ui| {
            ui.label("Whisper path:");
            ui.text_edit_singleline(&mut state.whisper_path).on_hover_text("Path or executable name for whisper / whisper-cli");
        });
        if !whisper_ok {
            ui.weak("Tip (PowerShell): pip install openai-whisper   or add whisper-cli.exe folder to PATH.");
        }
        ui.horizontal(|ui| {
            if ui.button("Import SRT").on_hover_text("Load subtitles from an .srt file").clicked() { out.push(UiCommand::ImportSrtDialog); }
            if ui.button("Export SRT").on_hover_text("Save current subtitles as an .srt file").clicked() { out.push(UiCommand::ExportSrtDialog); }
            if ui.button("Auto STT").on_hover_text("Run Speech-to-Text subtitle generation (experimental)").clicked() { out.push(UiCommand::RunSpeechToText); }
        });
        ui.text_edit_singleline(&mut state.draft_sub_text).on_hover_text("Subtitle text to insert at the playhead");
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut state.draft_sub_len).range(1..=6000).suffix("f"));
            if ui.button("+ Add at Playhead").on_hover_text("Insert this subtitle line starting at the current playhead frame").clicked() {
                out.push(UiCommand::AddSubtitleAtPlayhead { text: state.draft_sub_text.clone(), duration_frames: state.draft_sub_len });
            }
        });
        let mut del_idx = None;
        egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
            for (i, sub) in project.subtitles.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.weak(format!("{}â€“{}f", sub.start_frame, sub.end_frame));
                    ui.text_edit_singleline(&mut sub.text);
                    if ui.small_button("X").on_hover_text("Remove this subtitle").clicked() { del_idx = Some(i); }
                });
            }
        });
        if let Some(i) = del_idx { out.push(UiCommand::DeleteSubtitle(i)); }
    });
}
