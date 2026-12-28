use eframe::egui;
use engine_media::exporter::ExportPreset;
use crate::dispatch::UiCommand;
use crate::state::UiState;

pub fn show(ui: &mut egui::Ui, state: &mut UiState, out: &mut Vec<UiCommand>) {
    ui.heading("Export (Advanced)");
    ui.horizontal(|ui| {
        ui.label("Preset:");
        egui::ComboBox::from_id_salt("exp_preset")
            .selected_text(state.export_preset.label())
            .show_ui(ui, |ui| {
                for p in ExportPreset::all() {
                    ui.selectable_value(&mut state.export_preset, p, p.label());
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Res:");
        for (label, w, h) in [("4K", 3840, 2160), ("1080p", 1920, 1080), ("720p", 1280, 720), ("480p", 854, 480)] {
            if ui.selectable_label(state.export_width == w && state.export_height == h, label)
                .on_hover_text(format!("Set export resolution to {w}×{h}"))
                .clicked()
            {
                state.export_width = w;
                state.export_height = h;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("FPS:");
        for fps in [24u32, 25, 30, 50, 60] {
            if ui.selectable_label(state.export_fps == fps, format!("{fps}"))
                .on_hover_text(format!("Export video at {fps} frames per second"))
                .clicked()
            {
                state.export_fps = fps;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Audio:");
        for br in ["128k", "192k", "320k"] {
            if ui.selectable_label(state.export_audio_bitrate == br, br)
                .on_hover_text(format!("Set audio bitrate to {br}"))
                .clicked()
            {
                state.export_audio_bitrate = br.into();
            }
        }
    });
    ui.horizontal(|ui| {
        let max_t = state.max_cpu_threads.max(1);
        ui.label("Threads:");
        ui.add(egui::Slider::new(&mut state.export_threads, 1..=max_t))
            .on_hover_text(format!("Limit FFmpeg encoding CPU threads (this PC has {max_t} logical thread(s))"));
        ui.weak(format!("/ {max_t} max"));
    });
    ui.label("Output file:");
    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut state.export_output_path).on_hover_text("Destination file path for the rendered video");
        if ui.button("Browse...").on_hover_text("Choose where to save the exported video").clicked() {
            out.push(UiCommand::BrowseExportPath);
        }
    });
    ui.separator();
    if let Some(p) = state.export_progress {
        ui.add(egui::ProgressBar::new(p).show_percentage());
        if ui.button("Cancel Export").on_hover_text("Abort the running FFmpeg render job").clicked() {
            out.push(UiCommand::CancelExport);
        }
    } else if ui.button("Start Export").on_hover_text("Render timeline to video using FFmpeg").clicked() {
        out.push(UiCommand::StartExport);
    }
}
