use std::collections::BTreeMap;

use core_model::id::AssetId;
use core_model::project::{AssetKind, Project};
use core_model::timeline::TrackKind;
use eframe::egui::{self, Color32, FontId, Pos2, TextureHandle, Vec2};
use crate::dispatch::UiCommand;
use crate::state::{MonitorQuality, UiState};

pub fn show(
    ui: &mut egui::Ui,
    project: &Project,
    state: &mut UiState,
    texture: Option<&TextureHandle>,
    asset_thumbs: &BTreeMap<AssetId, TextureHandle>,
    cached_frames: usize,
    out: &mut Vec<UiCommand>,
) {
    let fps = project.profile.fps().max(1.0).round() as i64;
    let f = state.playhead.max(0);
    let tc = format!("{:02}:{:02}:{:02}:{:02}", f / (fps * 3600), (f / (fps * 60)) % 60, (f / fps) % 60, f % fps);
    let avail_h = (ui.available_height() - 46.0).max(200.0);

    ui.columns(if state.show_clip_monitor { 2 } else { 1 }, |cols| {
        let proj_col = if state.show_clip_monitor {
            let ui = &mut cols[0];
            ui.vertical(|ui| {
                let size = Vec2::new((ui.available_width() - 8.0).max(180.0), avail_h);
                if let Some(aid) = state.selected_asset {
                    if let Some(tex) = asset_thumbs.get(&aid) {
                        ui.image((tex.id(), size));
                    } else {
                        let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let bg = project.assets.get(&aid).and_then(|a| a.color_rgba).map(|c| Color32::from_rgb(c[0], c[1], c[2])).unwrap_or(Color32::from_rgb(98, 98, 98));
                        ui.painter().rect_filled(r, 2.0, bg);
                        if let Some(a) = project.assets.get(&aid) {
                            if let Some(td) = &a.title_data {
                                let pos = Pos2::new(r.left() + td.pos_x.clamp(0.05, 0.95) * r.width(), r.top() + td.pos_y.clamp(0.05, 0.95) * r.height());
                                let col = Color32::from_rgba_unmultiplied(td.color_rgba[0], td.color_rgba[1], td.color_rgba[2], td.color_rgba[3]);
                                ui.painter().text(pos, egui::Align2::CENTER_CENTER, &td.text, FontId::proportional((td.font_size * 0.45).clamp(12.0, 48.0)), col);
                            } else {
                                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, format!("{} ({}f)", a.name, a.duration_frames), FontId::proportional(13.0), Color32::WHITE);
                            }
                        }
                    }
                } else {
                    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_filled(r, 2.0, Color32::from_rgb(98, 98, 98));
                }
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("clip_mon_quality")
                        .width(64.0)
                        .selected_text(state.clip_monitor_quality.label())
                        .show_ui(ui, |ui| {
                            for q in MonitorQuality::all() {
                                if ui.selectable_value(&mut state.clip_monitor_quality, q, q.label()).clicked() {
                                    out.push(UiCommand::InvalidatePreview);
                                }
                            }
                        });
                    ui.strong("Clip Monitor").on_hover_text("Displays the currently selected Project Bin asset");
                });
            });
            &mut cols[1]
        } else {
            &mut cols[0]
        };

        proj_col.vertical(|ui| {
            let size = Vec2::new((ui.available_width() - 8.0).max(220.0), avail_h);
            let img_rect = if let Some(tex) = texture {
                ui.image((tex.id(), size)).rect
            } else {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, Color32::BLACK);
                rect
            };

            let _ = (AssetKind::Title, TrackKind::Video);
            let painter = ui.painter_at(img_rect);
            if let Some(sub) = project.subtitles.iter().find(|s| s.is_active_at(f)) {
                let pos = Pos2::new(img_rect.center().x, img_rect.bottom() - 22.0);
                painter.text(pos + Vec2::new(1.0, 1.0), egui::Align2::CENTER_CENTER, &sub.text, FontId::proportional(15.0), Color32::BLACK);
                painter.text(pos, egui::Align2::CENTER_CENTER, &sub.text, FontId::proportional(15.0), Color32::WHITE);
            }

            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("proj_mon_quality")
                    .width(64.0)
                    .selected_text(state.project_monitor_quality.label())
                    .show_ui(ui, |ui| {
                        for q in MonitorQuality::all() {
                            if ui.selectable_value(&mut state.project_monitor_quality, q, q.label()).clicked() {
                                out.push(UiCommand::InvalidatePreview);
                            }
                        }
                    });
                if ui.button("⏮").on_hover_text("Jump to start of timeline (00:00:00:00)").clicked() {
                    out.push(UiCommand::Seek(0));
                }
                if ui.button("◀").on_hover_text("Step back 1 frame (Left Arrow)").clicked() {
                    out.push(UiCommand::StepFrame(-1));
                }
                let play_label = if state.playing { "⏸ Pause" } else { "▶ Play" };
                let play_btn = egui::Button::new(egui::RichText::new(play_label).strong().color(Color32::WHITE))
                    .fill(if state.playing { Color32::from_rgb(190, 95, 45) } else { Color32::from_rgb(42, 130, 210) });
                if ui.add(play_btn).on_hover_text("Play or pause the timeline (Spacebar)").clicked() {
                    out.push(UiCommand::TogglePlay);
                }
                if ui.button("▶").on_hover_text("Step forward 1 frame (Right Arrow)").clicked() {
                    out.push(UiCommand::StepFrame(1));
                }
                ui.colored_label(Color32::from_rgb(76, 178, 255), &tc).on_hover_text("Current timeline playhead timecode (HH:MM:SS:FF)");
                ui.add(egui::ProgressBar::new(state.live_master_level.clamp(0.0, 1.0)).desired_width(90.0))
                    .on_hover_text("Live master audio level meter");
                if ui.checkbox(&mut state.use_proxies, "Proxy").on_hover_text("Use low-resolution proxy clips for faster preview playback").changed() {
                    out.push(UiCommand::InvalidatePreview);
                }
                if ui.small_button("STT").on_hover_text("Run Speech-to-Text subtitle generation (requires whisper CLI)").clicked() {
                    out.push(UiCommand::RunSpeechToText);
                }
                ui.weak(format!("{cached_frames}f")).on_hover_text("Number of decoded frames currently in preview cache");
            });
        });
    });
}
