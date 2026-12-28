use std::collections::BTreeMap;

use core_model::id::AssetId;
use core_model::marker::ColorTag;
use core_model::project::{AssetKind, Project};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};
use crate::dispatch::UiCommand;
use crate::state::UiState;

pub fn show(
    ui: &mut egui::Ui,
    project: &Project,
    state: &mut UiState,
    asset_thumbs: &BTreeMap<AssetId, TextureHandle>,
    out: &mut Vec<UiCommand>,
) {
    state.bin_rect = Some(ui.max_rect());
    ui.heading("Project Bin");
    ui.horizontal_wrapped(|ui| {
        if ui.button("+ Import").on_hover_text("Import video, image, or audio file from disk").clicked() { out.push(UiCommand::ImportMediaDialog); }
        if ui.button("+ Title").on_hover_text("Open the Title Preview window to create a new text clip").clicked() { out.push(UiCommand::OpenTitleEditor(None)); }
        if ui.button("+ Folder").on_hover_text("Create a new folder in the Project Bin").clicked() { out.push(UiCommand::AddFolder("New Bin".into(), state.selected_folder)); }
        if ui.button("+ Color").on_hover_text("Add a solid color clip to the Project Bin").clicked() { out.push(UiCommand::AddColorClip { name: "Color Matte".into(), rgba: [42, 110, 198, 255], duration: 125 }); }
        if ui.button("+ Audio").on_hover_text("Add a sample tone audio clip").clicked() { out.push(UiCommand::AddDemoAudio); }
    });
    ui.horizontal(|ui| {
        ui.label("Search:");
        ui.text_edit_singleline(&mut state.bin_search).on_hover_text("Filter Project Bin assets by name");
    });
    ui.horizontal(|ui| {
        ui.label("Tag:");
        egui::ComboBox::from_id_salt("bin_tag_filter")
            .selected_text(state.bin_filter_tag.map(|t| t.label()).unwrap_or("All"))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.bin_filter_tag, None, "All");
                for tag in ColorTag::all() {
                    if tag != ColorTag::None { ui.selectable_value(&mut state.bin_filter_tag, Some(tag), tag.label()); }
                }
            });
    });
    ui.weak("Drag files from Explorer/Web or Bin items to Timeline:");
    ui.separator();

    egui::ScrollArea::vertical().show(ui, |ui| {
        for (&fid, folder) in &project.folders {
            let sel = state.selected_folder == Some(fid);
            if ui.selectable_label(sel, format!("[Dir] {}", folder.name)).on_hover_text("Click to filter by folder").clicked() {
                state.selected_folder = if sel { None } else { Some(fid) };
            }
        }
        let q = state.bin_search.to_lowercase();
        for (&id, asset) in &project.assets {
            if !q.is_empty() && !asset.name.to_lowercase().contains(&q) { continue; }
            if let Some(tag) = state.bin_filter_tag { if asset.tag != tag { continue; } }
            let selected = state.selected_asset == Some(id);
            let badge = match asset.kind {
                AssetKind::Audio => "[A]",
                AssetKind::Image => "[I]",
                AssetKind::Title => "[T]",
                AssetKind::Color => "[C]",
                _ => "[V]",
            };
            let has_proxy = asset.proxy_path.is_some();
            let proxy_mark = if asset.proxy_path.as_ref().map(|p| p.exists()).unwrap_or(false) { " [P]" } else { "" };

            ui.horizontal(|ui| {
                if let Some(tex) = asset_thumbs.get(&id) {
                    ui.image((tex.id(), Vec2::new(40.0, 24.0)));
                } else if asset.kind == AssetKind::Audio {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(r, 2.0, Color32::from_rgb(24, 42, 36));
                    if let Some(peaks) = state.audio_peaks.get(&id) {
                        let bars = 16usize;
                        let step = (peaks.len() / bars).max(1);
                        for i in 0..bars {
                            let val = peaks.get(i * step).copied().unwrap_or(0.1).clamp(0.05, 1.0);
                            let x = r.left() + 2.0 + (i as f32 / bars as f32) * (r.width() - 4.0);
                            let h = val * (r.height() - 4.0) * 0.5;
                            p.line_segment([Pos2::new(x, r.center().y - h), Pos2::new(x, r.center().y + h)], Stroke::new(1.5_f32, Color32::from_rgb(105, 225, 175)));
                        }
                    }
                } else if let Some(col) = asset.color_rgba {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, Color32::from_rgb(col[0], col[1], col[2]));
                } else {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::hover());
                    ui.painter().rect_filled(Rect::from_min_size(r.min, r.size()), 2.0, Color32::from_rgb(44, 52, 68));
                }

                let label = format!("{badge} {} ({}f){proxy_mark}", asset.name, asset.duration_frames);
                let resp = ui.selectable_label(selected, label).interact(egui::Sense::drag());
                let resp = resp.on_hover_text("Click to select, drag to timeline, right-click for actions");
                if resp.clicked() { state.selected_asset = Some(id); }
                if resp.double_clicked() && asset.kind == AssetKind::Title {
                    out.push(UiCommand::OpenTitleEditor(Some(id)));
                }
                if resp.drag_started() { state.selected_asset = Some(id); state.drag_bin_asset = Some(id); }
                resp.context_menu(|ui| {
                    if asset.kind == AssetKind::Title {
                        if ui.button("Edit Text...").clicked() {
                            out.push(UiCommand::OpenTitleEditor(Some(id)));
                            ui.close_menu();
                        }
                    }
                    if matches!(asset.kind, AssetKind::Video | AssetKind::Image) {
                        if ui.button("Generate Proxy").clicked() {
                            out.push(UiCommand::GenerateProxy(id));
                            ui.close_menu();
                        }
                        if has_proxy && ui.button("Remove Proxy").clicked() {
                            out.push(UiCommand::RemoveProxy(id));
                            ui.close_menu();
                        }
                    }
                    if ui.button("Insert at Playhead").clicked() {
                        if let Some(tid) = project.first_track_of_kind(asset.kind.target_track_kind()) {
                            out.push(UiCommand::InsertAsset { asset_id: id, track_id: tid, position: state.playhead });
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Delete").clicked() {
                        out.push(UiCommand::RequestDeleteAsset(id));
                        ui.close_menu();
                    }
                });
            });
        }
    });

    ui.separator();
    let sel_asset = state.selected_asset.and_then(|aid| project.assets.get(&aid));
    let sel_can_proxy = sel_asset.map(|a| matches!(a.kind, AssetKind::Video | AssetKind::Image)).unwrap_or(false);
    let sel_has_proxy = sel_asset.map(|a| a.proxy_path.is_some()).unwrap_or(false);
    let sel_is_title = sel_asset.map(|a| a.kind == AssetKind::Title).unwrap_or(false);

    ui.horizontal_wrapped(|ui| {
        if ui.button("Insert").on_hover_text("Insert selected Bin item at the playhead").clicked() {
            if let Some(aid) = state.selected_asset {
                if let Some(asset) = project.assets.get(&aid) {
                    if let Some(tid) = project.first_track_of_kind(asset.kind.target_track_kind()) {
                        out.push(UiCommand::InsertAsset { asset_id: aid, track_id: tid, position: state.playhead });
                    }
                }
            }
        }
        if ui.add_enabled(sel_is_title, egui::Button::new("Edit Text")).on_hover_text("Reopen the Title Preview window to edit the selected text clip").clicked() {
            if let Some(aid) = state.selected_asset { out.push(UiCommand::OpenTitleEditor(Some(aid))); }
        }
        if ui.button("Delete").on_hover_text("Delete the selected item from the Project Bin (prompts if used on timeline)").clicked() {
            if let Some(aid) = state.selected_asset { out.push(UiCommand::RequestDeleteAsset(aid)); }
        }
        if ui.add_enabled(sel_can_proxy && state.active_proxy_job.is_none(), egui::Button::new("Proxy")).on_hover_text("Generate a lower-resolution proxy clip for smoother playback").clicked() {
            if let Some(aid) = state.selected_asset { out.push(UiCommand::GenerateProxy(aid)); }
        }
        if ui.add_enabled(sel_has_proxy, egui::Button::new("Remove Proxy")).on_hover_text("Remove the proxy file reference and revert to the original clip").clicked() {
            if let Some(aid) = state.selected_asset { out.push(UiCommand::RemoveProxy(aid)); }
        }
    });
}
