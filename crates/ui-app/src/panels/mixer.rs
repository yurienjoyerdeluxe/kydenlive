//! Vertical Audio Mixer matching Kdenlive's layout (`A1 | A2 ... Master` vertical faders + LUFS button).

use core_model::project::Project;
use core_model::timeline::TrackKind;
use eframe::egui;
use crate::dispatch::UiCommand;
use crate::state::UiState;

pub fn show(ui: &mut egui::Ui, project: &mut Project, state: &UiState, out: &mut Vec<UiCommand>) {
    ui.horizontal(|ui| {
        ui.strong("Audio Mixer");
        if ui.small_button("Analyze LUFS/Silence").on_hover_text("Run FFmpeg EBU R128 loudness & silence detection on selected Bin asset").clicked() {
            out.push(UiCommand::AnalyzeSelectedAudio);
        }
    });
    ui.weak(&state.analysis_report);
    ui.separator();

    let master_muted = project.mixer.master_muted;
    let audio_ids: Vec<_> = project
        .track_order
        .iter()
        .copied()
        .filter(|id| project.tracks.get(id).map(|t| t.kind == TrackKind::Audio).unwrap_or(false))
        .collect();

    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.horizontal(|ui| {
            for tid in audio_ids {
                let name = project.tracks.get(&tid).map(|t| t.name.clone()).unwrap_or_default();
                let lvl = state.live_track_levels.get(&tid).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let strip = project.mixer.strip_mut(tid);
                ui.vertical(|ui| {
                    ui.set_width(58.0);
                    ui.strong(&name);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut strip.muted, "M").on_hover_text("Mute this audio track");
                        ui.checkbox(&mut strip.solo, "S").on_hover_text("Solo this audio track");
                    });
                    ui.add(egui::Slider::new(&mut strip.gain_db, -48.0..=12.0).vertical().show_value(false));
                    ui.monospace(format!("{:+.0}dB", strip.gain_db));
                    ui.add(egui::ProgressBar::new(lvl).desired_width(50.0));
                    let _ = master_muted;
                });
                ui.separator();
            }

            // Master strip
            let m_lvl = state.live_master_level.clamp(0.0, 1.0);
            ui.vertical(|ui| {
                ui.set_width(64.0);
                ui.strong("Master");
                ui.checkbox(&mut project.mixer.master_muted, "Mute");
                ui.add(egui::Slider::new(&mut project.mixer.master_gain_db, -48.0..=12.0).vertical().show_value(false));
                ui.monospace(format!("{:+.0}dB", project.mixer.master_gain_db));
                ui.add(egui::ProgressBar::new(m_lvl).desired_width(54.0));
            });
        });
    });
}
