use std::collections::BTreeMap;

use core_model::id::{AssetId, ClipId, TrackId, TransitionId};
use core_model::effects::EffectRegistry;
use core_model::project::{AssetKind, Project};
use core_model::timeline::{ResizeEdge, SnapIndex, TrackKind};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, Vec2};

use crate::dispatch::UiCommand;
use crate::state::{DragClipState, DragTransitionState, ResizeClipState, ResizeTransitionState, TimelineTool, UiState};

pub fn show(
    ui: &mut egui::Ui,
    project: &mut Project,
    registry: &EffectRegistry,
    state: &mut UiState,
    asset_thumbs: &BTreeMap<AssetId, TextureHandle>,
    out: &mut Vec<UiCommand>,
) {
    ui.horizontal(|ui| {
        ui.strong("Timeline");
        ui.separator();
        ui.checkbox(&mut state.snap_enabled, "Snap");
        ui.separator();
        if ui.button("+ Video Track").on_hover_text("Add a new video track on top").clicked() {
            let n = project.tracks.values().filter(|t| t.kind == TrackKind::Video).count() + 1;
            out.push(UiCommand::AddTrack(format!("Video {n}"), TrackKind::Video));
        }
        if ui.button("+ Audio Track").on_hover_text("Add a new audio track at the bottom").clicked() {
            let n = project.tracks.values().filter(|t| t.kind == TrackKind::Audio).count() + 1;
            out.push(UiCommand::AddTrack(format!("Audio {n}"), TrackKind::Audio));
        }
        ui.separator();
        ui.separator();
        ui.selectable_value(&mut state.timeline_tool, TimelineTool::Select, "Select").on_hover_text("Select, move, and resize clips/edges (V)");
        ui.selectable_value(&mut state.timeline_tool, TimelineTool::Razor, "Razor").on_hover_text("Click on any clip to split it right at the cursor (S)");
        ui.selectable_value(&mut state.timeline_tool, TimelineTool::Spacer, "Spacer").on_hover_text("Click or drag to group and slide all clips/transitions from that point forward or backward");
        ui.separator();
        ui.label("Zoom:");
        ui.add(egui::Slider::new(&mut state.zoom, 0.05..=100.0).fixed_decimals(1)).on_hover_text("Optional zoom slider (or hold Ctrl + Scroll Wheel)");
        ui.weak(format!("Sel: {}c {}t", state.selected_clips.len(), state.selected_transitions.len()));
    });

    let px_per_frame = 2.0_f32 * state.zoom;
    let track_h = 48.0_f32;
    let header_w = 104.0_f32;
    let lane_w = ((project.duration_frames().max(300) + 240) as f32 * px_per_frame)
        .max((ui.available_width() - header_w - 24.0).max(460.0));
    let track_ids = project.track_order.clone();
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let pointer_released = ui.input(|i| i.pointer.any_released());
    let shift_down = ui.input(|i| i.modifiers.shift);
    // egui 0.29 converts Ctrl+Scroll into `zoom_delta()` and zeroes `smooth_scroll_delta`!
    let (zoom_d, raw_scroll_y, ctrl_down) = ui.input(|i| (i.zoom_delta(), i.raw_scroll_delta.y, i.modifiers.ctrl || i.modifiers.command));
    let over_timeline = pointer_pos
        .map(|p| state.timeline_rect.map(|r| r.contains(p)).unwrap_or_else(|| ui.max_rect().contains(p)))
        .unwrap_or(false);
    if over_timeline {
        if (zoom_d - 1.0).abs() > 0.001 {
            state.zoom = (state.zoom * zoom_d).clamp(0.25, 10.0);
        } else if ctrl_down && raw_scroll_y.abs() > 0.1 {
            let factor = (1.0 + raw_scroll_y * 0.0025).clamp(0.75, 1.35);
            state.zoom = (state.zoom * factor).clamp(0.25, 10.0);
        }
    }

    state.hover_track = None;
    state.track_rects.clear();
    state.timeline_rect = Some(ui.max_rect());
    let mut clip_rects: Vec<(ClipId, Rect)> = Vec::new();
    let mut tr_rects: Vec<(TransitionId, Rect)> = Vec::new();

    egui::ScrollArea::both().show(ui, |ui| {
        // Clickable / draggable timecode ruler.
        ui.horizontal(|ui| {
            ui.allocate_exact_size(Vec2::new(header_w, 24.0), Sense::hover());
            let (ruler_rect, ruler_resp) = ui.allocate_exact_size(Vec2::new(lane_w, 24.0), Sense::click_and_drag());
            state.timeline_origin_x = ruler_rect.left();
            let painter = ui.painter();
            painter.rect_filled(ruler_rect, 2.0, Color32::from_rgb(24, 27, 34));
            let max_f = (lane_w / px_per_frame).ceil() as i64;
            let mut f = 0;
            while f <= max_f {
                let x = ruler_rect.left() + f as f32 * px_per_frame;
                painter.line_segment([Pos2::new(x, ruler_rect.bottom() - 8.0), Pos2::new(x, ruler_rect.bottom())], Stroke::new(1.0_f32, Color32::from_rgb(100, 110, 130)));
                painter.text(Pos2::new(x + 3.0, ruler_rect.top() + 3.0), egui::Align2::LEFT_TOP, format!("{f}f"), egui::FontId::proportional(10.0), Color32::from_rgb(160, 170, 190));
                f += 25;
            }
            if ruler_resp.clicked() || ruler_resp.dragged() {
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let target = ((pos.x - ruler_rect.left()) / px_per_frame).round().max(0.0) as i64;
                    out.push(UiCommand::Seek(target));
                }
            }
            let px = ruler_rect.left() + state.playhead as f32 * px_per_frame;
            painter.circle_filled(Pos2::new(px, ruler_rect.bottom() - 4.0), 5.0, Color32::from_rgb(240, 85, 85));
        });

        // Continuously update hover_frame from pointer X even if slightly above/below track lane.
        if let Some(p) = pointer_pos {
            state.hover_frame = ((p.x - state.timeline_origin_x) / px_per_frame).round().max(0.0) as i64;
        }
        // NOTE: Empty-lane seeking is handled inside each track lane AFTER clip & edge handle hit-testing
        // so dragging clip/composition edges never jumps the playhead instead of resizing.

        for tid in &track_ids {
            let tid = *tid;
            let Some(track) = project.tracks.get_mut(&tid) else { continue; };
            let is_video = track.kind == TrackKind::Video;
            let track_kind = track.kind;
            let name = track.name.clone();
            let mut locked = track.locked;
            let mut muted = track.muted;
            let mut hidden = track.hidden;
            let clips = track.clips.clone();

            ui.horizontal(|ui| {
                let is_sel_track = state.selected_track == Some(tid);
                ui.vertical(|ui| {
                    ui.set_width(header_w);
                    ui.horizontal(|ui| {
                        if ui.selectable_label(is_sel_track, &name)
                            .on_hover_text("Select target track for pasting clips at playhead (Ctrl+V)")
                            .clicked()
                        {
                            state.selected_track = Some(tid);
                        }
                        if ui.small_button("âœ•").on_hover_text("Delete this track (undoable with Ctrl+Z)").clicked() {
                            out.push(UiCommand::DeleteTrack(tid));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.toggle_value(&mut locked, "L").on_hover_text("Lock/unlock track");
                        ui.toggle_value(&mut muted, "M").on_hover_text("Mute/unmute track audio");
                        ui.toggle_value(&mut hidden, "H").on_hover_text("Hide/show track video");
                    });
                });
                if let Some(t) = project.tracks.get_mut(&tid) {
                    t.locked = locked; t.muted = muted; t.hidden = hidden;
                }

                let (lane_rect, response) = ui.allocate_exact_size(Vec2::new(lane_w, track_h), Sense::click_and_drag());
                state.track_rects.push((tid, lane_rect));
                if let Some(p) = pointer_pos {
                    if lane_rect.contains(p) {
                        state.hover_track = Some(tid);
                    }
                }
                let painter = ui.painter();
                let lane_bg = if is_video { Color32::from_rgb(30, 34, 42) } else { Color32::from_rgb(26, 36, 34) };
                painter.rect_filled(lane_rect, 2.0, lane_bg);
                if state.selected_track == Some(tid) {
                    painter.rect_stroke(lane_rect, 2.0, Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(90, 195, 255, 165)));
                }
                let hovering_os_file = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
                if hovering_os_file && pointer_pos.map(|p| lane_rect.contains(p)).unwrap_or(false) {
                    painter.rect_filled(lane_rect, 2.0, Color32::from_rgba_unmultiplied(70, 165, 255, 45));
                    painter.rect_stroke(lane_rect, 2.0, Stroke::new(2.0_f32, Color32::from_rgb(100, 200, 255)));
                }

                let mut lane_clip_hits: Vec<(ClipId, Rect, Rect, Rect)> = Vec::new();
                for cid in clips {
                    if let Some(clip) = project.clips.get(&cid) {
                        // Compute live preview rect if currently resizing this clip (with live edge snapping!)
                        let (draw_pos, draw_end) = if let Some(rsz) = &state.resize_clip {
                            if rsz.clip_id == cid {
                                let asset_opt = project.assets.get(&clip.asset_id);
                                let unlim = asset_opt.map(|a| a.kind.has_unlimited_duration()).unwrap_or(false);
                                let max_src = asset_opt.map(|a| a.duration_frames.max(1)).unwrap_or(100);
                                let snapped_f = if state.snap_enabled {
                                    let sf = SnapIndex::from_project(project, state.playhead, Some(cid)).snap(state.hover_frame, 10);
                                    if sf != state.hover_frame {
                                        let sx = lane_rect.left() + sf as f32 * px_per_frame;
                                        painter.line_segment([Pos2::new(sx, lane_rect.top()), Pos2::new(sx, lane_rect.bottom())], Stroke::new(1.5_f32, Color32::from_rgb(90, 235, 255)));
                                    }
                                    sf
                                } else { state.hover_frame };
                                match rsz.edge {
                                    ResizeEdge::Left => {
                                        let min_pos = if unlim { 0 } else { (clip.position - clip.in_point).max(0) };
                                        (snapped_f.clamp(min_pos, rsz.orig_end - 1), rsz.orig_end)
                                    }
                                    ResizeEdge::Right => {
                                        let max_end = if unlim { snapped_f.max(rsz.orig_pos + 1) } else { (clip.position + (max_src - clip.in_point)).max(rsz.orig_pos + 1) };
                                        (rsz.orig_pos, snapped_f.clamp(rsz.orig_pos + 1, max_end))
                                    }
                                }
                            } else { (clip.position, clip.end_position()) }
                        } else { (clip.position, clip.end_position()) };

                        let x0 = lane_rect.left() + draw_pos as f32 * px_per_frame;
                        let x1 = lane_rect.left() + draw_end as f32 * px_per_frame;
                        let crect = Rect::from_min_max(Pos2::new(x0, lane_rect.top() + 3.0), Pos2::new(x1.max(x0 + 18.0), lane_rect.bottom() - 3.0));
                        let hw = (crect.width() * 0.28).clamp(8.0, 14.0);
                        let left_handle = Rect::from_min_max(
                            Pos2::new(crect.left() - 4.0, crect.top()),
                            Pos2::new(crect.left() + hw, crect.bottom()),
                        );
                        let right_handle = Rect::from_min_max(
                            Pos2::new(crect.right() - hw, crect.top()),
                            Pos2::new(crect.right() + 4.0, crect.bottom()),
                        );
                        clip_rects.push((cid, crect));
                        lane_clip_hits.push((cid, crect, left_handle, right_handle));

                        let selected = state.selected_clips.contains(&cid);
                        let being_dragged = state.drag_clip.as_ref().map(|d| d.selected_clips_orig.contains_key(&cid)).unwrap_or(false);
                        let fill = if is_video {
                            if selected { Color32::from_rgb(56, 128, 210) } else { Color32::from_rgb(44, 88, 140) }
                        } else if selected { Color32::from_rgb(56, 168, 132) } else { Color32::from_rgb(36, 110, 88) };
                        let alpha = if being_dragged { 95 } else { 255 };
                        painter.rect_filled(crect, 3.0, Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha));

                        // Render thumbnail strip for video/image clips or waveform bars for audio clips.
                        if is_video {
                            if let Some(tex) = asset_thumbs.get(&clip.asset_id) {
                                let tw = (crect.height() * 1.5).min(crect.width() - 4.0).max(12.0);
                                let trect = Rect::from_min_size(crect.min + Vec2::new(2.0, 2.0), Vec2::new(tw, crect.height() - 4.0));
                                painter.image(tex.id(), trect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_rgba_unmultiplied(255, 255, 255, alpha));
                            }
                        } else if let Some(peaks) = state.audio_peaks.get(&clip.asset_id) {
                            let asset_dur = project.assets.get(&clip.asset_id).map(|a| a.duration_frames.max(1)).unwrap_or(1);
                            let nbars = ((crect.width() / 4.0) as usize).clamp(4, 180);
                            for b in 0..nbars {
                                let frac = b as f32 / nbars as f32;
                                let src_f = clip.in_point as f32 + frac * (clip.out_point - clip.in_point).max(1) as f32;
                                let pidx = ((src_f / asset_dur as f32) * peaks.len() as f32).clamp(0.0, (peaks.len() - 1) as f32) as usize;
                                let amp = peaks[pidx].clamp(0.04, 1.0);
                                let bx = crect.left() + frac * crect.width();
                                let bh = amp * (crect.height() * 0.42);
                                painter.line_segment([Pos2::new(bx, crect.center().y - bh), Pos2::new(bx, crect.center().y + bh)], Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(150, 255, 210, alpha)));
                            }
                        }

                        // Border & group indicator badge
                        let grouped = project.group_for_clip(cid).is_some();
                        let border_col = if selected { Color32::from_rgb(255, 235, 130) } else if grouped { Color32::from_rgb(130, 220, 255) } else { Color32::from_rgb(210, 224, 240) };
                        painter.rect_stroke(crect, 3.0, Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, border_col));
                        painter.rect_filled(left_handle, 1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 55));
                        painter.rect_filled(right_handle, 1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 55));
                        let name_str = project.assets.get(&clip.asset_id).map(|a| a.name.as_str()).unwrap_or("clip");
                        let tag = if grouped { " [G]" } else { "" };
                        let text_x = if is_video && asset_thumbs.contains_key(&clip.asset_id) { crect.left() + (crect.height() * 1.5).min(48.0) + 6.0 } else { crect.left() + 10.0 };
                        painter.text(Pos2::new(text_x, crect.center().y), egui::Align2::LEFT_CENTER, format!("{name_str}{tag} ({}f)", (draw_end - draw_pos).max(1)), egui::FontId::proportional(10.5), Color32::WHITE);
                    }
                }

                // Render transitions on this track with draggable bodies & resizable edge handles.
                let mut lane_tr_hits: Vec<(TransitionId, Rect, Rect, Rect)> = Vec::new();
                for (&tr_id, tr) in &project.transitions {
                    if tr.track_id != tid { continue; }
                    let (dpos, ddur) = if let Some(rt) = &state.resize_transition {
                        if rt.transition_id == tr_id {
                            match rt.edge {
                                ResizeEdge::Right => (rt.orig_pos, (state.hover_frame - rt.orig_pos).max(5)),
                                ResizeEdge::Left => {
                                    let end = rt.orig_pos + rt.orig_dur;
                                    let np = state.hover_frame.clamp(0, end - 5);
                                    (np, (end - np).max(5))
                                }
                            }
                        } else { (tr.position, tr.duration) }
                    } else { (tr.position, tr.duration) };

                    let tx0 = lane_rect.left() + dpos as f32 * px_per_frame;
                    let tx1 = lane_rect.left() + (dpos + ddur) as f32 * px_per_frame;
                    let trect = Rect::from_min_max(Pos2::new(tx0, lane_rect.bottom() - 16.0), Pos2::new(tx1.max(tx0 + 20.0), lane_rect.bottom() - 1.0));
                    let thw = (trect.width() * 0.25).clamp(8.0, 14.0);
                    let tl = Rect::from_min_max(trect.min, Pos2::new(trect.left() + thw, trect.bottom()));
                    let tr_r = Rect::from_min_max(Pos2::new(trect.right() - thw, trect.top()), trect.max);
                    tr_rects.push((tr_id, trect));
                    lane_tr_hits.push((tr_id, trect, tl, tr_r));

                    let tsel = state.selected_transitions.contains(&tr_id);
                    let tfill = if tr.kind.is_composition() {
                        Color32::from_rgba_unmultiplied(110, 185, 250, 220)
                    } else {
                        Color32::from_rgba_unmultiplied(245, 190, 65, 220)
                    };
                    painter.rect_filled(trect, 2.0, tfill);
                    painter.rect_filled(tl, 1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 95));
                    painter.rect_filled(tr_r, 1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 95));
                    if tsel { painter.rect_stroke(trect, 2.0, Stroke::new(2.0_f32, Color32::WHITE)); }
                    painter.text(trect.center(), egui::Align2::CENTER_CENTER, tr.kind.label(), egui::FontId::proportional(9.5), Color32::BLACK);
                }

                // Tool & edge resize cursor feedback (matching Kdenlive UX)
                if let Some(p) = pointer_pos {
                    if lane_rect.contains(p) && state.timeline_tool == TimelineTool::Razor {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                        let cx = lane_rect.left() + state.hover_frame as f32 * px_per_frame;
                        painter.line_segment([Pos2::new(cx, lane_rect.top()), Pos2::new(cx, lane_rect.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(255, 165, 55)));
                    } else if lane_rect.contains(p) && state.timeline_tool == TimelineTool::Spacer {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        let cx = lane_rect.left() + state.hover_frame as f32 * px_per_frame;
                        painter.line_segment([Pos2::new(cx, lane_rect.top()), Pos2::new(cx, lane_rect.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(100, 220, 255)));
                    } else {
                        let on_edge = lane_tr_hits.iter().any(|(_, _, tl, tr_r)| tl.contains(p) || tr_r.contains(p))
                            || lane_clip_hits.iter().any(|(_, _, lh, rh)| lh.contains(p) || rh.contains(p))
                            || state.resize_clip.is_some()
                            || state.resize_transition.is_some();
                        if on_edge {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        } else if state.drag_clip.is_some() || state.drag_transition_item.is_some() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        } else if lane_clip_hits.iter().any(|(_, r, _, _)| r.contains(p)) {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                        }
                    }
                }

                // Deterministic click hit-testing: Razor/Spacer tools -> Transition -> Clip -> Empty lane
                if response.clicked() {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let click_frame = ((pos.x - lane_rect.left()) / px_per_frame).round().max(0.0) as i64;
                        if state.timeline_tool == TimelineTool::Razor {
                            if let Some((cid, _, _, _)) = lane_clip_hits.iter().find(|(_, r, _, _)| r.contains(pos)) {
                                out.push(UiCommand::SplitClipAtFrame { clip_id: *cid, frame: click_frame });
                            }
                        } else if state.timeline_tool == TimelineTool::Spacer {
                            // Select all clips & transitions from click_frame onward so user can drag them forward/backward
                            state.selected_clips = project.clips.values()
                                .filter(|c| c.position >= click_frame)
                                .map(|c| c.id)
                                .collect();
                            state.selected_transitions = project.transitions.values()
                                .filter(|t| t.position >= click_frame)
                                .map(|t| t.id)
                                .collect();
                            state.selected_track = Some(tid);
                        } else if let Some((tr_id, _, _, _)) = lane_tr_hits.iter().find(|(_, r, _, _)| r.contains(pos)) {
                            if shift_down {
                                if state.selected_transitions.contains(tr_id) { state.selected_transitions.remove(tr_id); } else { state.selected_transitions.insert(*tr_id); }
                            } else {
                                state.selected_clips.clear();
                                state.selected_transitions.clear();
                                state.selected_transitions.insert(*tr_id);
                            }
                        } else if let Some((cid, _, _, _)) = lane_clip_hits.iter().find(|(_, r, _, _)| r.contains(pos)) {
                            if shift_down {
                                if state.selected_clips.contains(cid) { state.selected_clips.remove(cid); } else { state.selected_clips.insert(*cid); }
                            } else {
                                let mut base = std::collections::BTreeSet::new();
                                base.insert(*cid);
                                state.selected_clips = project.expand_selection_with_groups(&base);
                                state.selected_transitions.clear();
                            }
                        } else if !shift_down {
                            state.selected_clips.clear();
                            state.selected_transitions.clear();
                            state.selected_track = Some(tid);
                            let target = ((pos.x - lane_rect.left()) / px_per_frame).round().max(0.0) as i64;
                            out.push(UiCommand::Seek(target));
                        }
                    }
                }

                // Deterministic drag hit-testing:
                // 1) Transition edge handle, 2) Transition body, 3) Clip edge handle, 4) Clip body, 5) Marquee box
                if response.drag_started() {
                    // Use the exact initial press position so moving 5-6px to cross the drag threshold
                    // never drifts off a clip edge handle and jumps the playhead instead!
                    let press_pos = ui.input(|i| i.pointer.press_origin()).or_else(|| response.interact_pointer_pos());
                    if let Some(pos) = press_pos {
                        let grab_f = ((pos.x - lane_rect.left()) / px_per_frame).round().max(0.0) as i64;
                        if state.timeline_tool == TimelineTool::Spacer {
                            let mut sc = BTreeMap::new();
                            let mut anchor_clip: Option<(ClipId, TrackId, i64, i64, TrackKind)> = None;
                            for c in project.clips.values() {
                                if c.position >= grab_f || (c.position < grab_f && c.end_position() > grab_f) {
                                    sc.insert(c.id, (c.track_id, c.position));
                                    if anchor_clip.map(|a| c.position < a.2).unwrap_or(true) {
                                        let k = project.tracks.get(&c.track_id).map(|t| t.kind).unwrap_or(TrackKind::Video);
                                        anchor_clip = Some((c.id, c.track_id, c.position, c.duration(), k));
                                    }
                                }
                            }
                            let mut st = BTreeMap::new();
                            for t in project.transitions.values() {
                                if t.position >= grab_f {
                                    st.insert(t.id, (t.track_id, t.position));
                                }
                            }
                            state.selected_clips = sc.keys().copied().collect();
                            state.selected_transitions = st.keys().copied().collect();
                            if let Some((aid, atid, apos, adur, akind)) = anchor_clip {
                                state.drag_clip = Some(DragClipState {
                                    anchor_clip_id: aid,
                                    grab_offset_frames: grab_f - apos,
                                    anchor_orig_pos: apos,
                                    anchor_orig_track: atid,
                                    duration_frames: adur,
                                    track_kind: akind,
                                    selected_clips_orig: sc,
                                    selected_transitions_orig: st,
                                });
                            }
                        } else if let Some(&(tr_id, _, tl, tr_r)) = lane_tr_hits.iter().find(|(_, r, tl, tr_r)| r.contains(pos) || tl.contains(pos) || tr_r.contains(pos)) {
                            if let Some(tr) = project.transitions.get(&tr_id) {
                                if tl.contains(pos) {
                                    state.resize_transition = Some(ResizeTransitionState { transition_id: tr_id, edge: ResizeEdge::Left, orig_pos: tr.position, orig_dur: tr.duration });
                                } else if tr_r.contains(pos) {
                                    state.resize_transition = Some(ResizeTransitionState { transition_id: tr_id, edge: ResizeEdge::Right, orig_pos: tr.position, orig_dur: tr.duration });
                                } else {
                                    state.drag_transition_item = Some(DragTransitionState { transition_id: tr_id, grab_offset_frames: (grab_f - tr.position).max(0), duration_frames: tr.duration });
                                }
                            }
                        } else if let Some(&(cid, _, lh, rh)) = lane_clip_hits.iter().find(|(_, r, lh, rh)| r.contains(pos) || lh.contains(pos) || rh.contains(pos)) {
                            if let Some(clip) = project.clips.get(&cid).cloned() {
                                if lh.contains(pos) {
                                    state.resize_clip = Some(ResizeClipState { clip_id: cid, edge: ResizeEdge::Left, orig_pos: clip.position, orig_end: clip.end_position() });
                                } else if rh.contains(pos) {
                                    state.resize_clip = Some(ResizeClipState { clip_id: cid, edge: ResizeEdge::Right, orig_pos: clip.position, orig_end: clip.end_position() });
                                } else {
                                    if !state.selected_clips.contains(&cid) {
                                        let mut base = std::collections::BTreeSet::new();
                                        base.insert(cid);
                                        state.selected_clips = project.expand_selection_with_groups(&base);
                                    } else {
                                        state.selected_clips = project.expand_selection_with_groups(&state.selected_clips);
                                    }
                                    let mut sc = BTreeMap::new();
                                    for &scid in &state.selected_clips {
                                        if let Some(c) = project.clips.get(&scid) { sc.insert(scid, (c.track_id, c.position)); }
                                    }
                                    let mut st = BTreeMap::new();
                                    for &trid in &state.selected_transitions {
                                        if let Some(t) = project.transitions.get(&trid) { st.insert(trid, (t.track_id, t.position)); }
                                    }
                                    state.drag_clip = Some(DragClipState {
                                        anchor_clip_id: cid,
                                        grab_offset_frames: (grab_f - clip.position).max(0),
                                        anchor_orig_pos: clip.position,
                                        anchor_orig_track: clip.track_id,
                                        duration_frames: clip.duration(),
                                        track_kind,
                                        selected_clips_orig: sc,
                                        selected_transitions_orig: st,
                                    });
                                }
                            }
                        } else if shift_down {
                            state.marquee_start = Some(pos);
                            state.marquee_end = Some(pos);
                        } else {
                            let target = ((pos.x - lane_rect.left()) / px_per_frame).round().max(0.0) as i64;
                            out.push(UiCommand::Seek(target));
                        }
                    }
                }
                if response.dragged()
                    && !shift_down
                    && state.drag_clip.is_none()
                    && state.drag_transition_item.is_none()
                    && state.resize_clip.is_none()
                    && state.resize_transition.is_none()
                    && state.drag_bin_asset.is_none()
                    && state.drag_transition.is_none()
                    && state.marquee_start.is_none()
                {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                        let on_any = lane_clip_hits.iter().any(|(_, r, lh, rh)| r.contains(origin) || lh.contains(origin) || rh.contains(origin) || r.contains(pos))
                            || lane_tr_hits.iter().any(|(_, r, tl, tr_r)| r.contains(origin) || tl.contains(origin) || tr_r.contains(origin) || r.contains(pos));
                        if !on_any {
                            let target = ((pos.x - lane_rect.left()) / px_per_frame).round().max(0.0) as i64;
                            out.push(UiCommand::Seek(target));
                        }
                    }
                }

                // Context menu (right-click on lane / clip).
                response.context_menu(|ui| {
                    if let Some(p) = pointer_pos {
                        if let Some((cid, _)) = clip_rects.iter().find(|(_, r)| r.contains(p)) {
                            if !state.selected_clips.contains(cid) {
                                let mut base = std::collections::BTreeSet::new();
                                base.insert(*cid);
                                state.selected_clips = project.expand_selection_with_groups(&base);
                            }
                        }
                    }
                    if ui.button("Copy").clicked() { out.push(UiCommand::CopySelectedClips); ui.close_menu(); }
                    if ui.button("Cut").clicked() { out.push(UiCommand::CutSelectedClips); ui.close_menu(); }
                    if ui.button("Paste at Playhead").clicked() { out.push(UiCommand::PasteClipsAtPlayhead); ui.close_menu(); }
                    if ui.button("Cut at Playhead (Split)").clicked() { out.push(UiCommand::SplitAtPlayhead); ui.close_menu(); }
                    ui.separator();
                    if ui.add_enabled(state.selected_clips.len() >= 2, egui::Button::new("Group Clips (Ctrl+G)")).clicked() {
                        out.push(UiCommand::GroupSelectedClips); ui.close_menu();
                    }
                    if ui.button("Ungroup").clicked() {
                        out.push(UiCommand::UngroupSelectedClips); ui.close_menu();
                    }
                    ui.menu_button("Add Effect", |ui| {
                        if let Some(cid) = state.primary_clip() {
                            for desc in registry.all() {
                                if ui.button(&desc.name).clicked() {
                                    out.push(UiCommand::AddEffect { clip_id: cid, descriptor_id: desc.id.clone() });
                                    ui.close_menu();
                                }
                            }
                        } else {
                            ui.weak("Select a clip first");
                        }
                    });
                    ui.separator();
                    if ui.button("Delete").clicked() { out.push(UiCommand::DeleteSelectedClips); ui.close_menu(); }
                });

                // Ghost previews for drags.
                if let Some(drag) = &state.drag_clip {
                    if state.hover_track == Some(tid) {
                        let raw = (state.hover_frame - drag.grab_offset_frames).max(0);
                        let snapped = if state.snap_enabled { SnapIndex::from_project(project, state.playhead, Some(drag.anchor_clip_id)).snap(raw, 6) } else { raw };
                        let gx0 = lane_rect.left() + snapped as f32 * px_per_frame;
                        let grect = Rect::from_min_max(Pos2::new(gx0, lane_rect.top() + 2.0), Pos2::new(gx0 + (drag.duration_frames as f32 * px_per_frame).max(12.0), lane_rect.bottom() - 2.0));
                        let stroke = if drag.track_kind == track_kind { Color32::from_rgb(160, 230, 255) } else { Color32::from_rgb(255, 120, 120) };
                        painter.rect_filled(grect, 3.0, Color32::from_rgba_unmultiplied(stroke.r(), stroke.g(), stroke.b(), 90));
                        painter.rect_stroke(grect, 3.0, Stroke::new(2.0_f32, stroke));
                    }
                }
                if let Some(dtr) = &state.drag_transition_item {
                    if state.hover_track == Some(tid) {
                        let gx0 = lane_rect.left() + (state.hover_frame - dtr.grab_offset_frames).max(0) as f32 * px_per_frame;
                        let grect = Rect::from_min_max(Pos2::new(gx0, lane_rect.bottom() - 16.0), Pos2::new(gx0 + (dtr.duration_frames as f32 * px_per_frame).max(20.0), lane_rect.bottom() - 1.0));
                        painter.rect_filled(grect, 2.0, Color32::from_rgba_unmultiplied(255, 215, 90, 150));
                        painter.rect_stroke(grect, 2.0, Stroke::new(1.5_f32, Color32::WHITE));
                    }
                }
                if let Some(aid) = state.drag_bin_asset {
                    if state.hover_track == Some(tid) {
                        if let Some(asset) = project.assets.get(&aid) {
                            let snapped = if state.snap_enabled { SnapIndex::from_project(project, state.playhead, None).snap(state.hover_frame, 6) } else { state.hover_frame };
                            let gx0 = lane_rect.left() + snapped as f32 * px_per_frame;
                            let grect = Rect::from_min_max(Pos2::new(gx0, lane_rect.top() + 2.0), Pos2::new(gx0 + (asset.duration_frames as f32 * px_per_frame).max(16.0), lane_rect.bottom() - 2.0));
                            let stroke = if asset.kind.target_track_kind() == track_kind { Color32::from_rgb(120, 255, 170) } else { Color32::from_rgb(255, 110, 110) };
                            painter.rect_filled(grect, 3.0, Color32::from_rgba_unmultiplied(stroke.r(), stroke.g(), stroke.b(), 80));
                            painter.rect_stroke(grect, 3.0, Stroke::new(2.0_f32, stroke));
                        }
                    }
                }
                if let Some(kind) = state.drag_transition {
                    if state.hover_track == Some(tid) {
                        let gx0 = lane_rect.left() + state.hover_frame as f32 * px_per_frame;
                        let grect = Rect::from_min_max(Pos2::new(gx0, lane_rect.bottom() - 15.0), Pos2::new(gx0 + 25.0 * px_per_frame, lane_rect.bottom() - 1.0));
                        painter.rect_filled(grect, 2.0, Color32::from_rgba_unmultiplied(255, 200, 60, 150));
                        painter.text(grect.center(), egui::Align2::CENTER_CENTER, kind.label(), egui::FontId::proportional(9.5), Color32::BLACK);
                    }
                }

                // Playhead line.
                let px = lane_rect.left() + state.playhead as f32 * px_per_frame;
                painter.line_segment([Pos2::new(px, lane_rect.top()), Pos2::new(px, lane_rect.bottom())], Stroke::new(2.0_f32, Color32::from_rgb(240, 85, 85)));
            });
            ui.add_space(3.0);
        }
    });

    // Update & render rubber-band marquee box.
    if let Some(start) = state.marquee_start {
        if let Some(cur) = pointer_pos {
            state.marquee_end = Some(cur);
            let mrect = Rect::from_two_pos(start, cur);
            ui.painter().rect_filled(mrect, 2.0, Color32::from_rgba_unmultiplied(120, 180, 255, 45));
            ui.painter().rect_stroke(mrect, 2.0, Stroke::new(1.5_f32, Color32::from_rgb(140, 200, 255)));
        }
    }

    if pointer_released {
        if let (Some(s), Some(e)) = (state.marquee_start.take(), state.marquee_end.take()) {
            let mrect = Rect::from_two_pos(s, e);
            for (cid, crect) in clip_rects {
                if mrect.intersects(crect) { state.selected_clips.insert(cid); }
            }
            for (trid, trect) in tr_rects {
                if mrect.intersects(trect) { state.selected_transitions.insert(trid); }
            }
        }
        if let Some(rsz) = state.resize_clip.take() {
            let target = if state.snap_enabled { SnapIndex::from_project(project, state.playhead, Some(rsz.clip_id)).snap(state.hover_frame, 10) } else { state.hover_frame };
            out.push(UiCommand::ResizeClip { clip_id: rsz.clip_id, edge: rsz.edge, target_frame: target });
        }
        if let Some(rt) = state.resize_transition.take() {
            let (new_pos, new_dur) = match rt.edge {
                ResizeEdge::Right => (rt.orig_pos, (state.hover_frame - rt.orig_pos).max(5)),
                ResizeEdge::Left => {
                    let end = rt.orig_pos + rt.orig_dur;
                    let np = state.hover_frame.clamp(0, end - 5);
                    (np, (end - np).max(5))
                }
            };
            out.push(UiCommand::ResizeTransition { transition_id: rt.transition_id, new_position: new_pos, new_duration: new_dur });
        }
        if let Some(dtr) = state.drag_transition_item.take() {
            if let Some(tid) = state.hover_track {
                let np = (state.hover_frame - dtr.grab_offset_frames).max(0);
                out.push(UiCommand::MoveTransition { transition_id: dtr.transition_id, track_id: tid, position: np });
            }
        }
        if let Some(drag) = state.drag_clip.take() {
            let raw = (state.hover_frame - drag.grab_offset_frames).max(0);
            let final_anchor_pos = if state.snap_enabled { SnapIndex::from_project(project, state.playhead, Some(drag.anchor_clip_id)).snap(raw, 10) } else { raw };
            let delta_f = final_anchor_pos - drag.anchor_orig_pos;
            let video_tracks: Vec<_> = track_ids.iter().copied().filter(|id| project.tracks.get(id).map(|t| t.kind == TrackKind::Video).unwrap_or(false)).collect();
            let audio_tracks: Vec<_> = track_ids.iter().copied().filter(|id| project.tracks.get(id).map(|t| t.kind == TrackKind::Audio).unwrap_or(false)).collect();
            let anchor_kind = drag.track_kind;
            // Compute track shift symmetrically within tracks of the SAME kind (V1->V2 mirrors A1->A2!).
            let logical_delta: isize = if let Some(ht) = state.hover_track {
                let h_kind = project.tracks.get(&ht).map(|t| t.kind).unwrap_or(anchor_kind);
                if h_kind == anchor_kind {
                    let list = if anchor_kind == TrackKind::Video { &video_tracks } else { &audio_tracks };
                    let a_i = list.iter().position(|&id| id == drag.anchor_orig_track).unwrap_or(0) as isize;
                    let h_i = list.iter().position(|&id| id == ht).unwrap_or(a_i as usize) as isize;
                    h_i - a_i
                } else { 0 }
            } else { 0 };

            let mut clip_moves = Vec::new();
            for (&cid, &(orig_tid, orig_pos)) in &drag.selected_clips_orig {
                let c_kind = project.tracks.get(&orig_tid).map(|t| t.kind).unwrap_or(TrackKind::Video);
                let new_tid = if drag.selected_clips_orig.len() == 1 {
                    let ht = state.hover_track.unwrap_or(orig_tid);
                    if project.tracks.get(&ht).map(|t| t.kind) == Some(c_kind) { ht } else { orig_tid }
                } else {
                    let list = if c_kind == TrackKind::Video { &video_tracks } else { &audio_tracks };
                    if list.is_empty() { orig_tid }
                    else {
                        let cur_i = list.iter().position(|&id| id == orig_tid).unwrap_or(0) as isize;
                        // Video tracks stack upward (V2 above V1), audio downward (A2 below A1),
                        // so opposite kinds move with mirrored sign!
                        let step = if c_kind == anchor_kind { logical_delta } else { -logical_delta };
                        let new_i = (cur_i + step).clamp(0, (list.len() - 1) as isize) as usize;
                        list[new_i]
                    }
                };
                clip_moves.push((cid, new_tid, (orig_pos + delta_f).max(0)));
            }
            let mut tr_moves = Vec::new();
            for (&trid, &(orig_tid, orig_pos)) in &drag.selected_transitions_orig {
                tr_moves.push((trid, orig_tid, (orig_pos + delta_f).max(0)));
            }
            out.push(UiCommand::MoveSelection { clip_moves, transition_moves: tr_moves });
        }
        if let Some(aid) = state.drag_bin_asset.take() {
            if let Some(tid) = state.hover_track {
                let final_pos = if state.snap_enabled { SnapIndex::from_project(project, state.playhead, None).snap(state.hover_frame, 6) } else { state.hover_frame };
                out.push(UiCommand::InsertAsset { asset_id: aid, track_id: tid, position: final_pos });
            }
        }
        if let Some(kind) = state.drag_transition.take() {
            if let Some(tid) = state.hover_track {
                let dur = if kind.is_composition() { (project.duration_frames().max(150) / 2).max(75) } else { 25 };
                out.push(UiCommand::AddTransition { kind, track_id: tid, position: state.hover_frame, duration: dur });
            }
        }
    }
    let _ = AssetKind::Video;
}
