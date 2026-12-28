use std::collections::BTreeSet;

use core_model::effects::{EffectCategory, EffectRegistry, InterpType, TransitionKind};
use core_model::project::Project;
use core_model::timeline::TrackKind;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use crate::dispatch::UiCommand;
use crate::state::UiState;

fn format_tc(frame: i64, fps: f64) -> String {
    let f = frame.max(0);
    let fi = fps.max(1.0).round() as i64;
    format!("{:02}:{:02}:{:02}:{:02}", f / (fi * 3600), (f / (fi * 60)) % 60, (f / fi) % 60, f % fi)
}

pub fn show(ui: &mut egui::Ui, project: &mut Project, registry: &EffectRegistry, state: &mut UiState, out: &mut Vec<UiCommand>) {
    let fps = project.profile.fps().max(1.0);
    ui.strong("Effect / Composition Stack");

    if let Some(cid) = state.primary_clip() {
        if let Some(clip) = project.clips.get_mut(&cid) {
            let clip_pos = clip.position;
            let clip_dur = clip.duration().max(1);
            let local_f = (state.playhead - clip_pos).clamp(0, clip_dur);
            ui.weak(format!("Clip #{} ({}..{}) • {}f", cid.0, clip_pos, clip.end_position(), clip_dur));

            let mut changed = false;
            let mut remove_id = None;

            for fx in &mut clip.effects.items {
                let title = registry.get(&fx.descriptor_id).map(|d| d.name.as_str()).unwrap_or(&fx.descriptor_id);
                ui.group(|ui| {
                    // Header row matching Kdenlive screenshot
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut fx.enabled, egui::RichText::new(title).strong()).on_hover_text("Toggle this effect on/off").changed() {
                            changed = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("🗑").on_hover_text("Remove this effect from the clip").clicked() {
                                remove_id = Some(fx.id);
                            }
                        });
                    });

                    // Collect all keyframe positions across this effect's parameters
                    let kf_frames: BTreeSet<i64> = fx
                        .keyframes
                        .values()
                        .flat_map(|t| t.keyframes.iter().map(|k| k.frame))
                        .collect();
                    let has_kf_at_now = kf_frames.contains(&local_f);
                    let cur_interp = fx
                        .keyframes
                        .values()
                        .flat_map(|t| t.keyframes.iter())
                        .find(|k| k.frame == local_f)
                        .map(|k| k.interp)
                        .unwrap_or(InterpType::Linear);

                    // --- Kdenlive-style Keyframe Timeline Ruler (matching reference image) ---
                    let bar_w = ui.available_width().max(160.0);
                    let (ruler_rect, ruler_resp) = ui.allocate_exact_size(Vec2::new(bar_w, 26.0), Sense::click_and_drag());
                    let p = ui.painter_at(ruler_rect);
                    let line_y = ruler_rect.top() + 14.0;
                    p.line_segment(
                        [Pos2::new(ruler_rect.left() + 4.0, line_y), Pos2::new(ruler_rect.right() - 4.0, line_y)],
                        Stroke::new(1.5_f32, Color32::from_rgb(205, 215, 225)),
                    );
                    // End & quarter ticks
                    for i in 0..=4 {
                        let tx = ruler_rect.left() + 4.0 + (i as f32 / 4.0) * (ruler_rect.width() - 8.0);
                        p.line_segment([Pos2::new(tx, line_y - 4.0), Pos2::new(tx, line_y + 3.0)], Stroke::new(1.0_f32, Color32::from_rgb(175, 185, 200)));
                    }
                    // Blue active bar underneath ruler
                    let blue_rect = Rect::from_min_max(
                        Pos2::new(ruler_rect.left() + 4.0, ruler_rect.bottom() - 7.0),
                        Pos2::new(ruler_rect.right() - 4.0, ruler_rect.bottom() - 1.0),
                    );
                    p.rect_filled(blue_rect, 2.0, Color32::from_rgb(56, 178, 228));

                    // White diamond markers for each keyframe
                    for &kf in &kf_frames {
                        let frac = (kf as f32 / clip_dur as f32).clamp(0.0, 1.0);
                        let dx = ruler_rect.left() + 4.0 + frac * (ruler_rect.width() - 8.0);
                        let dy = line_y - 2.0;
                        let r = 4.5_f32;
                        let pts = vec![
                            Pos2::new(dx, dy - r),
                            Pos2::new(dx + r, dy),
                            Pos2::new(dx, dy + r),
                            Pos2::new(dx - r, dy),
                        ];
                        let fill = if kf == local_f { Color32::from_rgb(255, 230, 110) } else { Color32::WHITE };
                        p.add(egui::Shape::convex_polygon(pts, fill, Stroke::new(1.0_f32, Color32::from_rgb(30, 35, 45))));
                    }

                    // Playhead triangle marker
                    let ph_frac = (local_f as f32 / clip_dur as f32).clamp(0.0, 1.0);
                    let ph_x = ruler_rect.left() + 4.0 + ph_frac * (ruler_rect.width() - 8.0);
                    p.add(egui::Shape::convex_polygon(
                        vec![Pos2::new(ph_x, line_y - 1.0), Pos2::new(ph_x + 4.0, line_y + 5.0), Pos2::new(ph_x - 4.0, line_y + 5.0)],
                        Color32::WHITE,
                        Stroke::NONE,
                    ));

                    // Click/drag on the keyframe ruler seeks the playhead relative to the clip
                    if ruler_resp.clicked() || ruler_resp.dragged() {
                        if let Some(pos) = ruler_resp.interact_pointer_pos() {
                            let frac = ((pos.x - (ruler_rect.left() + 4.0)) / (ruler_rect.width() - 8.0).max(1.0)).clamp(0.0, 1.0);
                            let target_local = (frac * clip_dur as f32).round() as i64;
                            out.push(UiCommand::Seek(clip_pos + target_local));
                        }
                    }

                    // --- Keyframe Transport Row ---
                    ui.horizontal(|ui| {
                        let prev_kf = kf_frames.range(..local_f).next_back().copied();
                        let next_kf = kf_frames.range((local_f + 1)..).next().copied();
                        if ui.add_enabled(prev_kf.is_some(), egui::Button::new("◀◆").small())
                            .on_hover_text("Jump to previous keyframe")
                            .clicked()
                        {
                            if let Some(pk) = prev_kf { out.push(UiCommand::Seek(clip_pos + pk)); }
                        }
                        let toggle_lbl = if has_kf_at_now { "◆−" } else { "◆+" };
                        let toggle_tip = if has_kf_at_now { "Remove keyframe at current playhead" } else { "Add keyframe at current playhead for all parameters" };
                        if ui.small_button(toggle_lbl).on_hover_text(toggle_tip).clicked() {
                            out.push(UiCommand::ToggleKeyframeAtPlayhead { clip_id: cid, effect_id: fx.id });
                        }
                        if ui.add_enabled(next_kf.is_some(), egui::Button::new("◆▶").small())
                            .on_hover_text("Jump to next keyframe")
                            .clicked()
                        {
                            if let Some(nk) = next_kf { out.push(UiCommand::Seek(clip_pos + nk)); }
                        }
                        ui.monospace(egui::RichText::new(format_tc(local_f, fps)).color(Color32::from_rgb(165, 195, 220)).font(FontId::monospace(11.0)))
                            .on_hover_text("Playhead position inside this clip");
                        let mut interp = cur_interp;
                        egui::ComboBox::from_id_salt(("kf_interp", fx.id.0))
                            .width(70.0)
                            .selected_text(format!("{interp:?}"))
                            .show_ui(ui, |ui| {
                                for it in [InterpType::Linear, InterpType::Discrete, InterpType::Smooth, InterpType::CubicIn, InterpType::CubicOut] {
                                    if ui.selectable_value(&mut interp, it, format!("{it:?}")).clicked() && has_kf_at_now {
                                        out.push(UiCommand::SetKeyframeInterp { clip_id: cid, effect_id: fx.id, frame: local_f, interp: it });
                                    }
                                }
                            });
                    });

                    // --- Parameter Sliders (live-updating keyframes & realtime preview) ---
                    if let Some(desc) = registry.get(&fx.descriptor_id) {
                        for spec in &desc.params {
                            let val = fx.params.entry(spec.id.clone()).or_insert(spec.default);
                            let mut cur = fx
                                .keyframes
                                .get(&spec.id)
                                .map(|t| t.evaluate(local_f, *val))
                                .unwrap_or(*val);
                            if ui.add(egui::Slider::new(&mut cur, spec.min..=spec.max).text(&spec.label)).changed() {
                                *val = cur;
                                if let Some(track) = fx.keyframes.get_mut(&spec.id) {
                                    if !track.keyframes.is_empty() {
                                        track.insert(local_f, cur, cur_interp);
                                    }
                                }
                                changed = true;
                            }
                        }
                    }
                });
            }

            if let Some(eid) = remove_id { out.push(UiCommand::RemoveEffect { clip_id: cid, effect_id: eid }); }
            if changed { out.push(UiCommand::InvalidatePreview); }

            // --- Effects Browser grouped by category (NO square bracket suffixes!) ---
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Search FX:");
                ui.text_edit_singleline(&mut state.effect_search).on_hover_text("Search effects strictly by name");
                if !state.effect_search.is_empty() && ui.small_button("✕").on_hover_text("Clear search").clicked() {
                    state.effect_search.clear();
                }
            });
            let q = state.effect_search.to_lowercase();
            let searching = !q.is_empty();
            egui::ScrollArea::vertical().id_salt("fx_cat_scroll").max_height(190.0).show(ui, |ui| {
                let all_fx = registry.all();
                for cat in EffectCategory::all() {
                    let matching: Vec<_> = all_fx
                        .iter()
                        .copied()
                        .filter(|d| d.category == cat)
                        .filter(|d| !searching || d.name.to_lowercase().contains(&q) || d.id.to_lowercase().contains(&q))
                        .collect();
                    if matching.is_empty() { continue; }
                    let hdr = egui::CollapsingHeader::new(cat.label()).id_salt(("fx_cat", cat.label()));
                    let hdr = if searching { hdr.open(Some(true)) } else { hdr.default_open(false) };
                    hdr.show(ui, |ui| {
                        for desc in matching {
                            if ui.button(format!("+ {}", desc.name))
                                .on_hover_text(format!("Add {} to selected clip", desc.name))
                                .clicked()
                            {
                                out.push(UiCommand::AddEffect { clip_id: cid, descriptor_id: desc.id.clone() });
                            }
                        }
                    });
                }
            });
        }
    } else {
        ui.weak("Select a clip on the timeline to view/add effects.");
    }

    // --- Compositions & Transitions (Blend Modes + Alpha Operations) ---
    ui.separator();
    ui.strong("Compositions & Transitions");
    let default_comp_dur = (project.duration_frames().max(150) / 2).max(75);
    egui::ScrollArea::vertical().id_salt("comp_scroll").max_height(160.0).show(ui, |ui| {
        for (group_name, items) in [
            ("Transitions", TransitionKind::transitions().as_slice()),
            ("Blend Modes", TransitionKind::blend_modes().as_slice()),
            ("Alpha Operations", TransitionKind::alpha_ops().as_slice()),
        ] {
            egui::CollapsingHeader::new(group_name).default_open(group_name == "Transitions").show(ui, |ui| {
                for &kind in items {
                    let dur = if kind.is_composition() { default_comp_dur } else { 25 };
                    ui.horizontal(|ui| {
                        let lbl = ui.selectable_label(false, kind.label())
                            .interact(egui::Sense::drag())
                            .on_hover_text("Drag onto a timeline track, or click + Add");
                        if lbl.drag_started() { state.drag_transition = Some(kind); }
                        if ui.small_button("+ Add").on_hover_text(format!("Add {} covering at least half the track", kind.label())).clicked() {
                            if let Some(cid) = state.primary_clip() {
                                if let Some(c) = project.clips.get(&cid) {
                                    out.push(UiCommand::AddTransition { kind, track_id: c.track_id, position: c.position, duration: dur });
                                }
                            } else if let Some(tid) = project.first_track_of_kind(if kind.is_audio() { TrackKind::Audio } else { TrackKind::Video }) {
                                out.push(UiCommand::AddTransition { kind, track_id: tid, position: state.playhead, duration: dur });
                            }
                        }
                        if !kind.is_composition() && ui.small_button("End").on_hover_text("Add transition at the end of the selected clip").clicked() {
                            if let Some(cid) = state.primary_clip() {
                                if let Some(c) = project.clips.get(&cid) {
                                    let d = 25.min(c.duration().max(1));
                                    out.push(UiCommand::AddTransition { kind, track_id: c.track_id, position: (c.end_position() - d).max(0), duration: d });
                                }
                            }
                        }
                    });
                }
            });
        }
    });
}
