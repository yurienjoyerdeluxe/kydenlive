use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Instant;

use core_model::command::{
    AddAssetCmd, AddEffectCmd, AddFolderCmd, AddMarkerCmd, AddTrackCmd, AddTransitionCmd,
    DeleteAssetCmd, DeleteClipCmd, DeleteTransitionCmd, GroupClipsCmd, InsertClipCmd,
    InsertLinkedVideoAudioCmd, MoveSelectionCmd, MoveTransitionCmd, RemoveEffectCmd,
    DeleteTrackCmd, ResizeClipCmd, ResizeTransitionCmd, SplitClipCmd, UndoStack, UngroupClipsCmd,
};
use core_model::effects::{EffectRegistry, InterpType};
use core_model::id::AssetId;
use core_model::io::{load_project_json, save_project_json};
use core_model::project::{AssetKind, MediaAsset, Project, VideoProfile};
use core_model::timeline::TrackKind;
use core_model::titles::{format_srt, parse_srt, SubtitleEntry};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use engine_media::analysis::analyze_audio_file;
use engine_media::audio::{decode_audio_pcm, peaks_from_pcm, AudioEngine};
use engine_media::evaluator::TimelineEvaluator;
use engine_media::exporter::{run_export, ExportSpec};
use engine_media::frame::{DecodedFrame, FrameRequest, PreviewQuality};
use engine_media::probe::probe_media;
use engine_media::proxy::{generate_video_proxy, proxy_output_path};
use engine_media::scopes::{compute_histogram, ScopeData};
use engine_media::thumbs::extract_thumbnail_rgba;
use jobs_runner::job::JobEvent;
use jobs_runner::runner::JobRunner;

use crate::dispatch::UiCommand;
use crate::panels;
use crate::state::{BottomRightTab, UiState, WorkspaceTab};

struct DecodeJob {
    project: Project,
    req: FrameRequest,
}

pub struct KdenliveApp {
    project: Project,
    registry: EffectRegistry,
    undo: UndoStack,
    state: UiState,
    audio: AudioEngine,
    jobs: JobRunner,
    decode_slot: Arc<(Mutex<Option<DecodeJob>>, Condvar)>,
    decode_rx: Receiver<(DecodedFrame, usize)>,
    cached_frames_display: usize,
    preview_texture: Option<TextureHandle>,
    title_preview_texture: Option<TextureHandle>,
    title_preview_key: String,
    asset_thumbs: BTreeMap<AssetId, TextureHandle>,
    scope_data: ScopeData,
    playback_anchor: Option<(Instant, i64)>,
    last_requested_frame: i64,
    last_requested_dirty: bool,
    pending_proxy_targets: BTreeMap<jobs_runner::job::JobId, (AssetId, PathBuf)>,
}

impl KdenliveApp {
    pub fn new() -> Self {
        let mut project = Project::new("Untitled", VideoProfile::hd_1080p_25());
        let registry = EffectRegistry::with_builtins();
        let mut undo = UndoStack::new();
        let mut state = UiState::default();
        state.system_fonts = engine_media::fonts::list_system_fonts();

        let demo_v = MediaAsset::color_clip("Sample Intro", [48, 118, 198, 255], 150, 1920, 1080);
        let demo_a = MediaAsset::audio_sample("Demo Music.wav", PathBuf::from("media/demo.wav"), 150);
        let _ = undo.push_and_execute(Box::new(AddAssetCmd::new(demo_v)), &mut project);
        let _ = undo.push_and_execute(Box::new(AddAssetCmd::new(demo_a)), &mut project);
        let asset_ids: Vec<_> = project.assets.keys().copied().collect();
        if let (Some(&vid_aid), Some(v1)) = (asset_ids.first(), project.first_track_of_kind(TrackKind::Video)) {
            state.selected_asset = Some(vid_aid);
            let _ = undo.push_and_execute(Box::new(InsertClipCmd::new(vid_aid, v1, 0, 0, 150)), &mut project);
            if let Some(&cid) = project.clips.keys().next() { state.selected_clips.insert(cid); }
        }
        if let (Some(&aud_aid), Some(a1)) = (asset_ids.get(1), project.first_track_of_kind(TrackKind::Audio)) {
            let _ = undo.push_and_execute(Box::new(InsertClipCmd::new(aud_aid, a1, 0, 0, 150)), &mut project);
        }
        undo.mark_clean();

        // Single-slot latest-frame mailbox (ZERO unbounded queue buildup -> smooth playback & rock-solid stability!).
        let slot: Arc<(Mutex<Option<DecodeJob>>, Condvar)> = Arc::new((Mutex::new(None), Condvar::new()));
        let slot_bg = Arc::clone(&slot);
        let (res_tx, res_rx) = mpsc::channel::<(DecodedFrame, usize)>();
        thread::spawn(move || {
            let mut evaluator = TimelineEvaluator::new(32);
            loop {
                let latest = {
                    let (lock, cvar) = &*slot_bg;
                    let mut guard = match lock.lock() { Ok(g) => g, Err(p) => p.into_inner() };
                    while guard.is_none() {
                        guard = match cvar.wait(guard) { Ok(g) => g, Err(p) => p.into_inner() };
                    }
                    guard.take().unwrap()
                };
                let frame = evaluator.evaluate(&latest.project, &latest.req);
                if res_tx.send((frame, evaluator.cached_frames())).is_err() {
                    break;
                }
            }
        });

        Self {
            project, registry, undo, state,
            audio: AudioEngine::new(48_000),
            jobs: JobRunner::new(),
            decode_slot: slot,
            decode_rx: res_rx,
            cached_frames_display: 0,
            preview_texture: None,
            title_preview_texture: None,
            title_preview_key: String::new(),
            asset_thumbs: BTreeMap::new(),
            scope_data: ScopeData::default(),
            playback_anchor: None,
            last_requested_frame: -1,
            last_requested_dirty: true,
            pending_proxy_targets: BTreeMap::new(),
        }
    }

    fn mark_preview_dirty(&mut self) {
        self.last_requested_dirty = true;
    }

    fn cache_asset_media(&mut self, ctx: &egui::Context, aid: AssetId) {
        let Some(asset) = self.project.assets.get(&aid).cloned() else { return; };
        let full = self.project.resolve_asset_path(&asset);
        if matches!(asset.kind, AssetKind::Video | AssetKind::Image) && !self.asset_thumbs.contains_key(&aid) {
            if let Some(rgba) = extract_thumbnail_rgba(&full, asset.kind, 80, 48) {
                let img = ColorImage::from_rgba_unmultiplied([80, 48], &rgba);
                let tex = ctx.load_texture(format!("thumb_{}", aid.0), img, TextureOptions::LINEAR);
                self.asset_thumbs.insert(aid, tex);
            }
        }
        if asset.has_audio_stream && (!self.audio.has_pcm(aid) || !self.state.audio_peaks.contains_key(&aid)) {
            if let Some(pcm) = decode_audio_pcm(&full, self.audio.sample_rate) {
                let peaks = peaks_from_pcm(&pcm, 240);
                self.state.audio_peaks.insert(aid, peaks);
                self.audio.insert_pcm(aid, pcm);
            }
        }
    }

    fn update_live_mixer_levels(&mut self) {
        self.state.live_track_levels.clear();
        let frame = self.state.playhead;
        let any_solo = self.project.mixer.tracks.values().any(|s| s.solo);
        let mut master = 0.0_f32;
        for &tid in &self.project.track_order {
            let Some(track) = self.project.tracks.get(&tid) else { continue; };
            if track.kind != TrackKind::Audio { continue; }
            let strip = self.project.mixer.tracks.get(&tid);
            let muted = track.muted || strip.map(|s| s.muted).unwrap_or(false) || (any_solo && !strip.map(|s| s.solo).unwrap_or(false));
            if muted || !self.state.playing {
                self.state.live_track_levels.insert(tid, 0.0);
                continue;
            }
            let gain = strip.map(|s| 10.0_f32.powf(s.gain_db / 20.0)).unwrap_or(1.0);
            let mut track_lvl = 0.0_f32;
            for cid in &track.clips {
                if let Some(c) = self.project.clips.get(cid) {
                    if frame >= c.position && frame < c.end_position() {
                        if let (Some(peaks), Some(asset)) = (self.state.audio_peaks.get(&c.asset_id), self.project.assets.get(&c.asset_id)) {
                            let src_f = (c.in_point + (frame - c.position)).max(0) as f32;
                            let dur = asset.duration_frames.max(1) as f32;
                            let idx = ((src_f / dur) * peaks.len() as f32).clamp(0.0, (peaks.len() - 1) as f32) as usize;
                            track_lvl = track_lvl.max(peaks[idx] * gain);
                        }
                    }
                }
            }
            self.state.live_track_levels.insert(tid, track_lvl.clamp(0.0, 1.0));
            master = master.max(track_lvl);
        }
        let m_gain = if self.project.mixer.master_muted { 0.0 } else { 10.0_f32.powf(self.project.mixer.master_gain_db / 20.0) };
        self.state.live_master_level = (master * m_gain).clamp(0.0, 1.0);
    }

    fn sync_audio_playback(&mut self) {
        if !self.state.playing { self.audio.stop(); return; }
        let frame = self.state.playhead;
        let fps = self.project.profile.fps().max(1.0);
        let active_audio = self.project.track_order.iter().find_map(|tid| {
            let t = self.project.tracks.get(tid)?;
            if t.kind != TrackKind::Audio || t.muted { return None; }
            let strip = self.project.mixer.tracks.get(tid);
            if strip.map(|s| s.muted).unwrap_or(false) { return None; }
            let gain_db = strip.map(|s| s.gain_db).unwrap_or(0.0) + self.project.mixer.master_gain_db;
            t.clips.iter().find_map(|cid| {
                let c = self.project.clips.get(cid)?;
                if frame >= c.position && frame < c.end_position() {
                    let a = self.project.assets.get(&c.asset_id)?;
                    if !a.has_audio_stream { return None; }
                    let offset = (c.in_point + (frame - c.position)).max(0) as f64 / fps;
                    let remaining = (c.end_position() - frame).max(0) as f64 / fps;
                    Some((*cid, c.asset_id, self.project.resolve_asset_path(a), offset, remaining, gain_db))
                } else { None }
            })
        });
        if let Some((cid, aid, path, offset, remaining, gain_db)) = active_audio {
            self.audio.start_clip(aid, cid, &path, offset, remaining, self.project.mixer.master_muted, gain_db);
        } else {
            self.audio.stop();
        }
    }

    fn pump_jobs(&mut self) {
        for ev in self.jobs.drain_events() {
            match ev {
                JobEvent::Started { label, .. } => self.state.status = format!("Started: {label}"),
                JobEvent::Progress { id, fraction } => if self.state.active_export_job == Some(id) { self.state.export_progress = Some(fraction); },
                JobEvent::Finished { id, message } => {
                    if self.state.active_export_job == Some(id) { self.state.active_export_job = None; self.state.export_progress = None; }
                    if let Some((aid, dst)) = self.pending_proxy_targets.remove(&id) {
                        if dst.exists() {
                            if let Some(a) = self.project.assets.get_mut(&aid) { a.proxy_path = Some(dst); }
                        }
                    }
                    if self.state.active_proxy_job == Some(id) { self.state.active_proxy_job = None; self.mark_preview_dirty(); }
                    if message.starts_with("LUFS:") { self.state.analysis_report = message.clone(); }
                    self.state.status = message;
                }
                JobEvent::Canceled { id } => {
                    if self.state.active_export_job == Some(id) { self.state.active_export_job = None; self.state.export_progress = None; }
                    self.pending_proxy_targets.remove(&id);
                    if self.state.active_proxy_job == Some(id) { self.state.active_proxy_job = None; }
                    self.state.status = "Job canceled".into();
                }
                JobEvent::Failed { id, error } => {
                    if self.state.active_export_job == Some(id) { self.state.active_export_job = None; self.state.export_progress = None; }
                    self.pending_proxy_targets.remove(&id);
                    if self.state.active_proxy_job == Some(id) { self.state.active_proxy_job = None; }
                    self.state.status = format!("Job error: {error}");
                }
            }
        }
    }

    fn insert_asset_smart(&mut self, asset_id: AssetId, track_id: core_model::id::TrackId, position: i64) {
        let Some(asset) = self.project.assets.get(&asset_id).cloned() else { return; };
        let dur = asset.duration_frames.max(1);
        let is_video_track = self.project.tracks.get(&track_id).map(|t| t.kind == TrackKind::Video).unwrap_or(false);
        if asset.kind == AssetKind::Video && is_video_track && asset.has_audio_stream {
            if let Some(audio_tid) = self.project.matching_audio_track(track_id) {
                if self.undo.push_and_execute(Box::new(InsertLinkedVideoAudioCmd::new(asset_id, track_id, audio_tid, position, 0, dur)), &mut self.project).is_ok() {
                    self.mark_preview_dirty();
                    self.state.status = format!("Inserted linked video+audio at {position}f");
                    return;
                }
            }
        }
        match self.undo.push_and_execute(Box::new(InsertClipCmd::new(asset_id, track_id, position, 0, dur)), &mut self.project) {
            Ok(()) => { self.mark_preview_dirty(); self.state.status = format!("Inserted clip at {position}f"); }
            Err(e) => self.state.status = format!("Insert blocked: {e}"),
        }
    }

    fn handle_commands(&mut self, ctx: &egui::Context, commands: Vec<UiCommand>) {
        for cmd in commands {
            match cmd {
                UiCommand::ImportMediaDialog => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Media", &["mp4", "mkv", "mov", "avi", "wav", "mp3", "flac", "png", "jpg", "jpeg", "bmp", "webp"]).pick_file() {
                        self.handle_commands(ctx, vec![UiCommand::ImportMediaPath { path, insert_on_track: None }]);
                    }
                }
                UiCommand::ImportMediaPath { path, insert_on_track } => match probe_media(&path, self.project.profile.fps()) {
                    Ok(mut asset) => {
                        asset.folder_id = self.state.selected_folder;
                        let name = asset.name.clone();
                        match self.undo.push_and_execute(Box::new(AddAssetCmd::new(asset)), &mut self.project) {
                            Ok(()) => {
                                if let Some(aid) = self.project.assets.keys().last().copied() {
                                    self.state.selected_asset = Some(aid);
                                    self.cache_asset_media(ctx, aid);
                                    self.state.status = format!("Imported {name}");
                                    if let Some((tid, pos)) = insert_on_track { self.insert_asset_smart(aid, tid, pos); }
                                }
                            }
                            Err(e) => self.state.status = format!("Import failed: {e}"),
                        }
                    }
                    Err(e) => self.state.status = format!("Probe failed: {e}"),
                },
                UiCommand::AddFolder(name, parent) => { let _ = self.undo.push_and_execute(Box::new(AddFolderCmd::new(name, parent)), &mut self.project); }
                UiCommand::AddColorClip { name, rgba, duration } => {
                    let asset = MediaAsset::color_clip(name, rgba, duration, self.project.profile.width, self.project.profile.height);
                    let _ = self.undo.push_and_execute(Box::new(AddAssetCmd::new(asset)), &mut self.project);
                    self.state.selected_asset = self.project.assets.keys().last().copied();
                }
                UiCommand::OpenTitleEditor(opt_aid) => {
                    if let Some(aid) = opt_aid {
                        if let Some(td) = self.project.assets.get(&aid).and_then(|a| a.title_data.clone()) {
                            self.state.draft_title = td;
                            self.state.editing_title_asset_id = Some(aid);
                            self.state.show_title_editor = true;
                        }
                    } else {
                        self.state.editing_title_asset_id = None;
                        self.state.show_title_editor = true;
                    }
                }
                UiCommand::UpdateTitleAsset { asset_id, data } => {
                    if let Some(a) = self.project.assets.get_mut(&asset_id) {
                        a.name = format!("Title: {}", data.text.chars().take(18).collect::<String>());
                        a.title_data = Some(data);
                        self.mark_preview_dirty();
                        self.state.status = "Updated title clip".into();
                    }
                }
                UiCommand::AddTitleClip { name, data, duration } => {
                    let asset = MediaAsset::title_clip(name, data, duration, self.project.profile.width, self.project.profile.height);
                    let _ = self.undo.push_and_execute(Box::new(AddAssetCmd::new(asset)), &mut self.project);
                    if let Some(aid) = self.project.assets.keys().last().copied() {
                        self.state.selected_asset = Some(aid);
                        if let Some(tid) = self.project.first_track_of_kind(TrackKind::Video) {
                            self.insert_asset_smart(aid, tid, self.state.playhead);
                        }
                    }
                }
                UiCommand::AddDemoAudio => {
                    let asset = MediaAsset::audio_sample("Tone Clip.wav", PathBuf::from("media/tone.wav"), 125);
                    let _ = self.undo.push_and_execute(Box::new(AddAssetCmd::new(asset)), &mut self.project);
                    self.state.selected_asset = self.project.assets.keys().last().copied();
                }
                UiCommand::RequestDeleteAsset(aid) => {
                    let count = self.project.clips_using_asset(aid).len();
                    if count > 0 { self.state.pending_delete_asset = Some((aid, count)); }
                    else { self.handle_commands(ctx, vec![UiCommand::ConfirmDeleteAsset(aid)]); }
                }
                UiCommand::ConfirmDeleteAsset(aid) => {
                    self.state.pending_delete_asset = None;
                    if self.undo.push_and_execute(Box::new(DeleteAssetCmd::new(aid)), &mut self.project).is_ok() {
                        self.asset_thumbs.remove(&aid);
                        self.state.audio_peaks.remove(&aid);
                        self.audio.remove_pcm(aid);
                        self.state.selected_asset = None;
                        self.state.selected_clips.retain(|cid| self.project.clips.contains_key(cid));
                        self.mark_preview_dirty();
                        self.state.status = "Deleted asset (Ctrl+Z to undo)".into();
                    }
                }
                UiCommand::GenerateProxy(aid) => {
                    let Some(asset) = self.project.assets.get(&aid).cloned() else { continue; };
                    if !matches!(asset.kind, AssetKind::Video | AssetKind::Image) { continue; }
                    let src = self.project.resolve_asset_path(&asset);
                    let dst = proxy_output_path(&PathBuf::from("proxies"), &asset);
                    let dst_for_map = dst.clone();
                    let kind = asset.kind;
                    let jid = self.jobs.spawn("Proxy Generation", move |id, _cancel, tx| {
                        match generate_video_proxy(&src, &dst, kind) {
                            Ok(p) => { let _ = tx.send(JobEvent::Finished { id, message: format!("Proxy ready: {}", p.display()) }); }
                            Err(e) => { let _ = tx.send(JobEvent::Failed { id, error: e.to_string() }); }
                        }
                    });
                    self.pending_proxy_targets.insert(jid, (aid, dst_for_map));
                    self.state.active_proxy_job = Some(jid);
                }
                UiCommand::RemoveProxy(aid) => {
                    if let Some(asset) = self.project.assets.get_mut(&aid) {
                        if let Some(p) = asset.proxy_path.take() {
                            if p.starts_with("proxies") && p.exists() {
                                let _ = std::fs::remove_file(&p);
                            }
                        }
                        self.mark_preview_dirty();
                        self.state.status = "Removed proxy from clip".into();
                    }
                }
                UiCommand::AnalyzeSelectedAudio => {
                    if let Some(aid) = self.state.selected_asset {
                        if let Some(asset) = self.project.assets.get(&aid) {
                            let path = self.project.resolve_asset_path(asset);
                            self.jobs.spawn("LUFS & Silence Analysis", move |id, _cancel, tx| {
                                let rep = analyze_audio_file(&path);
                                let _ = tx.send(JobEvent::Finished { id, message: rep.summary });
                            });
                        }
                    } else {
                        self.state.status = "Select an audio/video asset in the Bin first.".into();
                    }
                }
                UiCommand::RunSpeechToText => {
                    self.state.status = "Speech-to-Text job queued (requires whisper CLI on PATH).".into();
                }
                UiCommand::AddTrack(name, kind) => { let _ = self.undo.push_and_execute(Box::new(AddTrackCmd::new(name, kind)), &mut self.project); }
                UiCommand::DeleteTrack(tid) => {
                    match self.undo.push_and_execute(Box::new(DeleteTrackCmd::new(tid)), &mut self.project) {
                        Ok(()) => {
                            self.state.selected_clips.retain(|cid| self.project.clips.contains_key(cid));
                            self.state.selected_transitions.retain(|trid| self.project.transitions.contains_key(trid));
                            self.mark_preview_dirty();
                            self.state.status = "Deleted track (Ctrl+Z to undo)".into();
                        }
                        Err(_) => {
                            self.state.status = "Cannot delete the last track of this type.".into();
                        }
                    }
                }
                UiCommand::InsertAsset { asset_id, track_id, position } => self.insert_asset_smart(asset_id, track_id, position),
                UiCommand::MoveSelection { clip_moves, transition_moves } => {
                    if self.undo.push_and_execute(Box::new(MoveSelectionCmd::new(clip_moves, transition_moves)), &mut self.project).is_ok() {
                        self.mark_preview_dirty();
                    }
                }
                UiCommand::MoveTransition { transition_id, track_id, position } => {
                    let _ = self.undo.push_and_execute(Box::new(MoveTransitionCmd::new(transition_id, track_id, position)), &mut self.project);
                    self.mark_preview_dirty();
                }
                UiCommand::ResizeClip { clip_id, edge, target_frame } => {
                    if self.undo.push_and_execute(Box::new(ResizeClipCmd::new(clip_id, edge, target_frame)), &mut self.project).is_ok() {
                        self.mark_preview_dirty();
                    }
                }
                UiCommand::ResizeTransition { transition_id, new_position, new_duration } => {
                    let _ = self.undo.push_and_execute(Box::new(ResizeTransitionCmd::new(transition_id, new_position, new_duration)), &mut self.project);
                    self.mark_preview_dirty();
                }
                UiCommand::GroupSelectedClips => {
                    let _ = self.undo.push_and_execute(Box::new(GroupClipsCmd::new(self.state.selected_clips.clone())), &mut self.project);
                    self.state.status = "Grouped selected clips".into();
                }
                UiCommand::UngroupSelectedClips => {
                    let _ = self.undo.push_and_execute(Box::new(UngroupClipsCmd::new(self.state.selected_clips.clone())), &mut self.project);
                    self.state.status = "Ungrouped selected clips".into();
                }
                UiCommand::CopySelectedClips => {
                    let copied: Vec<_> = self.state.selected_clips.iter().filter_map(|cid| self.project.clips.get(cid).cloned()).collect();
                    let mut group_buckets: BTreeMap<core_model::id::GroupId, Vec<usize>> = BTreeMap::new();
                    for (idx, c) in copied.iter().enumerate() {
                        if let Some(gid) = self.project.group_for_clip(c.id) {
                            group_buckets.entry(gid).or_default().push(idx);
                        }
                    }
                    self.state.clip_clipboard_groups = group_buckets.into_values().filter(|v| v.len() >= 2).collect();
                    self.state.clip_clipboard = copied;
                    self.state.status = format!("Copied {} clip(s)", self.state.clip_clipboard.len());
                }
                UiCommand::CutSelectedClips => {
                    let copied: Vec<_> = self.state.selected_clips.iter().filter_map(|cid| self.project.clips.get(cid).cloned()).collect();
                    let mut group_buckets: BTreeMap<core_model::id::GroupId, Vec<usize>> = BTreeMap::new();
                    for (idx, c) in copied.iter().enumerate() {
                        if let Some(gid) = self.project.group_for_clip(c.id) {
                            group_buckets.entry(gid).or_default().push(idx);
                        }
                    }
                    self.state.clip_clipboard_groups = group_buckets.into_values().filter(|v| v.len() >= 2).collect();
                    self.state.clip_clipboard = copied;
                    let ids: Vec<_> = self.state.selected_clips.iter().copied().collect();
                    for cid in ids { let _ = self.undo.push_and_execute(Box::new(DeleteClipCmd::new(cid)), &mut self.project); }
                    self.state.selected_clips.clear();
                    self.mark_preview_dirty();
                }
                UiCommand::PasteClipsAtPlayhead => {
                    if let Some(first_pos) = self.state.clip_clipboard.iter().map(|c| c.position).min() {
                        let clones = self.state.clip_clipboard.clone();
                        let groups = self.state.clip_clipboard_groups.clone();
                        let video_tracks: Vec<_> = self.project.track_order.iter().copied()
                            .filter(|id| self.project.tracks.get(id).map(|t| t.kind == TrackKind::Video).unwrap_or(false))
                            .collect();
                        let audio_tracks: Vec<_> = self.project.track_order.iter().copied()
                            .filter(|id| self.project.tracks.get(id).map(|t| t.kind == TrackKind::Audio).unwrap_or(false))
                            .collect();
                        let sel_track = self.state.selected_track.filter(|id| self.project.tracks.contains_key(id));
                        let sel_kind = sel_track.and_then(|id| self.project.tracks.get(&id).map(|t| t.kind));
                        let anchor_orig = clones.iter().find(|c| {
                            sel_kind.is_some() && self.project.tracks.get(&c.track_id).map(|t| t.kind) == sel_kind
                        });
                        let logical_delta: isize = if let (Some(st), Some(sk), Some(ac)) = (sel_track, sel_kind, anchor_orig) {
                            let list = if sk == TrackKind::Video { &video_tracks } else { &audio_tracks };
                            let a_i = list.iter().position(|&id| id == ac.track_id).unwrap_or(0) as isize;
                            let s_i = list.iter().position(|&id| id == st).unwrap_or(a_i as usize) as isize;
                            s_i - a_i
                        } else { 0 };

                        let mut new_ids: Vec<Option<core_model::id::ClipId>> = Vec::with_capacity(clones.len());
                        for c in &clones {
                            let target = (self.state.playhead + (c.position - first_pos)).max(0);
                            let c_kind = self.project.tracks.get(&c.track_id).map(|t| t.kind)
                                .or_else(|| self.project.assets.get(&c.asset_id).map(|a| if a.kind == AssetKind::Audio { TrackKind::Audio } else { TrackKind::Video }))
                                .unwrap_or(TrackKind::Video);
                            let dest_tid = if clones.len() == 1 {
                                if sel_kind == Some(c_kind) { sel_track.unwrap_or(c.track_id) } else { c.track_id }
                            } else if let Some(sk) = sel_kind {
                                let list = if c_kind == TrackKind::Video { &video_tracks } else { &audio_tracks };
                                if list.is_empty() {
                                    c.track_id
                                } else {
                                    let cur_i = list.iter().position(|&id| id == c.track_id).unwrap_or(0) as isize;
                                    let step = if c_kind == sk { logical_delta } else { -logical_delta };
                                    list[(cur_i + step).clamp(0, (list.len() - 1) as isize) as usize]
                                }
                            } else {
                                c.track_id
                            };
                            let before: std::collections::BTreeSet<_> = self.project.clips.keys().copied().collect();
                            if self.undo.push_and_execute(Box::new(InsertClipCmd::new(c.asset_id, dest_tid, target, c.in_point, c.out_point)), &mut self.project).is_ok() {
                                let created = self.project.clips.keys().copied().find(|id| !before.contains(id));
                                new_ids.push(created);
                            } else {
                                new_ids.push(None);
                            }
                        }
                        // Restore original group memberships on pasted clips!
                        for grp in groups {
                            let mut set = std::collections::BTreeSet::new();
                            for idx in grp {
                                if let Some(Some(nid)) = new_ids.get(idx) { set.insert(*nid); }
                            }
                            if set.len() >= 2 {
                                let _ = self.undo.push_and_execute(Box::new(GroupClipsCmd::new(set)), &mut self.project);
                            }
                        }
                        self.mark_preview_dirty();
                        self.state.status = format!("Pasted {} clip(s) at {}f", new_ids.iter().filter(|x| x.is_some()).count(), self.state.playhead);
                    }
                }
                UiCommand::SplitAtPlayhead => {
                    let frame = self.state.playhead;
                    let target = self.state.primary_clip().or_else(|| self.project.clips.iter().find(|(_, c)| frame > c.position && frame < c.end_position()).map(|(&id, _)| id));
                    if let Some(cid) = target {
                        if self.undo.push_and_execute(Box::new(SplitClipCmd::new(cid, frame)), &mut self.project).is_ok() {
                            self.mark_preview_dirty();
                            self.state.status = "Split clip(s) at playhead".into();
                        }
                    }
                }
                UiCommand::SplitClipAtFrame { clip_id, frame } => {
                    if self.undo.push_and_execute(Box::new(SplitClipCmd::new(clip_id, frame)), &mut self.project).is_ok() {
                        self.mark_preview_dirty();
                        self.state.status = format!("Razor split at {frame}f");
                    }
                }
                UiCommand::SpacerShiftFromFrame { start_frame, delta_frames } => {
                    let clip_moves: Vec<_> = self.project.clips.values()
                        .filter(|c| c.position >= start_frame)
                        .map(|c| (c.id, c.track_id, (c.position + delta_frames).max(0)))
                        .collect();
                    let tr_moves: Vec<_> = self.project.transitions.values()
                        .filter(|t| t.position >= start_frame)
                        .map(|t| (t.id, t.track_id, (t.position + delta_frames).max(0)))
                        .collect();
                    if !clip_moves.is_empty() || !tr_moves.is_empty() {
                        let _ = self.undo.push_and_execute(Box::new(MoveSelectionCmd::new(clip_moves, tr_moves)), &mut self.project);
                        self.mark_preview_dirty();
                        self.state.status = format!("Spacer shifted clips >= {start_frame}f by +{delta_frames}f");
                    }
                }
                UiCommand::DeleteSelectedClips => {
                    let cids: Vec<_> = self.state.selected_clips.iter().copied().collect();
                    let tids: Vec<_> = self.state.selected_transitions.iter().copied().collect();
                    for cid in cids { let _ = self.undo.push_and_execute(Box::new(DeleteClipCmd::new(cid)), &mut self.project); }
                    for tid in tids { let _ = self.undo.push_and_execute(Box::new(DeleteTransitionCmd::new(tid)), &mut self.project); }
                    self.state.selected_clips.clear();
                    self.state.selected_transitions.clear();
                    self.mark_preview_dirty();
                }
                UiCommand::AddMarkerAtPlayhead { label, duration, tag } => { let _ = self.undo.push_and_execute(Box::new(AddMarkerCmd::new(self.state.playhead, duration, label, tag)), &mut self.project); }
                UiCommand::AddEffect { clip_id, descriptor_id } => {
                    let mut defaults = BTreeMap::new();
                    if let Some(desc) = self.registry.get(&descriptor_id) { for spec in &desc.params { defaults.insert(spec.id.clone(), spec.default); } }
                    let _ = self.undo.push_and_execute(Box::new(AddEffectCmd::new(clip_id, descriptor_id, defaults)), &mut self.project);
                    self.mark_preview_dirty();
                }
                UiCommand::RemoveEffect { clip_id, effect_id } => {
                    let _ = self.undo.push_and_execute(Box::new(RemoveEffectCmd::new(clip_id, effect_id)), &mut self.project);
                    self.mark_preview_dirty();
                }
                UiCommand::AddKeyframe { clip_id, effect_id, param_id, value } => {
                    if let Some(clip) = self.project.clips.get_mut(&clip_id) {
                        let local_f = (self.state.playhead - clip.position).max(0);
                        if let Some(fx) = clip.effects.items.iter_mut().find(|f| f.id == effect_id) {
                            fx.keyframes.entry(param_id).or_default().insert(local_f, value, InterpType::Linear);
                            self.mark_preview_dirty();
                            self.state.status = format!("Added keyframe @ {local_f}f");
                        }
                    }
                }
                UiCommand::ToggleKeyframeAtPlayhead { clip_id, effect_id } => {
                    if let Some(clip) = self.project.clips.get_mut(&clip_id) {
                        let local_f = (self.state.playhead - clip.position).max(0);
                        if let Some(fx) = clip.effects.items.iter_mut().find(|f| f.id == effect_id) {
                            let exists = fx.keyframes.values().any(|t| t.keyframes.iter().any(|k| k.frame == local_f));
                            if exists {
                                for track in fx.keyframes.values_mut() {
                                    track.keyframes.retain(|k| k.frame != local_f);
                                }
                                self.state.status = format!("Removed keyframe @ {local_f}f");
                            } else if let Some(desc) = self.registry.get(&fx.descriptor_id) {
                                for spec in &desc.params {
                                    if spec.keyframable {
                                        let v = fx.params.get(&spec.id).copied().unwrap_or(spec.default);
                                        fx.keyframes.entry(spec.id.clone()).or_default().insert(local_f, v, InterpType::Linear);
                                    }
                                }
                                self.state.status = format!("Added keyframe @ {local_f}f");
                            }
                            self.mark_preview_dirty();
                        }
                    }
                }
                UiCommand::MoveKeyframe { clip_id, effect_id, old_frame, new_frame } => {
                    if let Some(clip) = self.project.clips.get_mut(&clip_id) {
                        if let Some(fx) = clip.effects.items.iter_mut().find(|f| f.id == effect_id) {
                            for track in fx.keyframes.values_mut() {
                                if let Some(k) = track.keyframes.iter_mut().find(|k| k.frame == old_frame) {
                                    k.frame = new_frame.max(0);
                                }
                                track.keyframes.sort_by_key(|k| k.frame);
                            }
                            self.mark_preview_dirty();
                        }
                    }
                }
                UiCommand::SetKeyframeInterp { clip_id, effect_id, frame, interp } => {
                    if let Some(clip) = self.project.clips.get_mut(&clip_id) {
                        if let Some(fx) = clip.effects.items.iter_mut().find(|f| f.id == effect_id) {
                            for track in fx.keyframes.values_mut() {
                                if let Some(k) = track.keyframes.iter_mut().find(|k| k.frame == frame) {
                                    k.interp = interp;
                                }
                            }
                            self.mark_preview_dirty();
                        }
                    }
                }
                UiCommand::AddTransition { kind, track_id, position, duration } => {
                    let _ = self.undo.push_and_execute(Box::new(AddTransitionCmd::new(kind, track_id, position, duration, false)), &mut self.project);
                    self.mark_preview_dirty();
                }
                UiCommand::AddSubtitleAtPlayhead { text, duration_frames } => {
                    self.project.subtitles.push(SubtitleEntry { start_frame: self.state.playhead, end_frame: self.state.playhead + duration_frames.max(5), text });
                    self.project.subtitles.sort_by_key(|s| s.start_frame);
                }
                UiCommand::DeleteSubtitle(i) => if i < self.project.subtitles.len() { self.project.subtitles.remove(i); },
                UiCommand::ImportSrtDialog => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Subtitles", &["srt"]).pick_file() {
                        if let Ok(raw) = std::fs::read_to_string(&path) {
                            self.project.subtitles = parse_srt(&raw, self.project.profile.fps());
                            self.state.status = format!("Imported {} subtitle(s)", self.project.subtitles.len());
                        }
                    }
                }
                UiCommand::ExportSrtDialog => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Subtitles", &["srt"]).set_file_name("subtitles.srt").save_file() {
                        let srt = format_srt(&self.project.subtitles, self.project.profile.fps());
                        if std::fs::write(&path, srt).is_ok() { self.state.status = format!("Exported SRT: {}", path.display()); }
                    }
                }
                UiCommand::InvalidatePreview => self.mark_preview_dirty(),
                UiCommand::Undo => if let Ok(Some(l)) = self.undo.undo(&mut self.project) { self.mark_preview_dirty(); self.state.status = format!("Undid: {l}"); },
                UiCommand::Redo => if let Ok(Some(l)) = self.undo.redo(&mut self.project) { self.mark_preview_dirty(); self.state.status = format!("Redid: {l}"); },
                UiCommand::SaveProjectDialog => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("kdenlive-rs", &["json"]).set_file_name("project.kdenlive-rs.json").save_file() {
                        self.project.project_root = path.parent().map(|p| p.to_path_buf());
                        if save_project_json(&self.project, &path).is_ok() { self.undo.mark_clean(); self.state.status = format!("Saved {}", path.display()); }
                    }
                }
                UiCommand::LoadProjectDialog => {
                    if let Some(path) = rfd::FileDialog::new().add_filter("kdenlive-rs", &["json"]).pick_file() {
                        if let Ok(loaded) = load_project_json(&path) {
                            self.project = loaded;
                            self.undo.clear();
                            self.asset_thumbs.clear();
                            self.state.audio_peaks.clear();
                            let aids: Vec<_> = self.project.assets.keys().copied().collect();
                            for aid in aids { self.cache_asset_media(ctx, aid); }
                            self.mark_preview_dirty();
                            self.state.playhead = 0;
                        }
                    }
                }
                UiCommand::BrowseExportPath => {
                    let ext = self.state.export_preset.ext();
                    if let Some(path) = rfd::FileDialog::new().add_filter("Video", &[ext]).set_file_name(format!("output.{ext}")).save_file() {
                        self.state.export_output_path = path.to_string_lossy().into_owned();
                    }
                }
                UiCommand::StartExport => {
                    let spec = ExportSpec::from_preset(
                        PathBuf::from(&self.state.export_output_path),
                        self.state.export_preset,
                        self.state.export_width,
                        self.state.export_height,
                        self.state.export_fps,
                        1,
                        &self.state.export_audio_bitrate,
                        self.state.export_threads,
                    );
                    let proj_clone = self.project.clone();
                    self.state.export_progress = Some(0.0);
                    let jid = self.jobs.spawn("FFmpeg Export", move |id, cancel, tx| {
                        match run_export(proj_clone, &spec, &cancel.raw(), |fraction| { let _ = tx.send(JobEvent::Progress { id, fraction }); }) {
                            Ok(p) => { let _ = tx.send(JobEvent::Finished { id, message: format!("Exported: {}", p.display()) }); }
                            Err(e) => if cancel.is_canceled() { let _ = tx.send(JobEvent::Canceled { id }); } else { let _ = tx.send(JobEvent::Failed { id, error: e.to_string() }); },
                        }
                    });
                    self.state.active_export_job = Some(jid);
                }
                UiCommand::CancelExport => if let Some(jid) = self.state.active_export_job { self.jobs.cancel(jid); },
                UiCommand::Seek(frame) => {
                    self.state.playhead = frame.max(0);
                    if self.state.playing {
                        self.playback_anchor = Some((Instant::now(), self.state.playhead));
                        self.sync_audio_playback();
                    }
                }
                UiCommand::StepFrame(delta) => self.state.playhead = (self.state.playhead + delta).max(0),
                UiCommand::TogglePlay => {
                    self.state.playing = !self.state.playing;
                    if self.state.playing { self.playback_anchor = Some((Instant::now(), self.state.playhead)); }
                    else { self.playback_anchor = None; }
                    self.sync_audio_playback();
                }
            }
        }
    }

    fn pump_async_preview(&mut self, ctx: &egui::Context) {
        if self.last_requested_frame != self.state.playhead || self.last_requested_dirty {
            let req_id = self.state.next_request_id;
            self.state.next_request_id += 1;
            let (tw, th) = self.state.project_monitor_quality.target_size(self.project.profile.width, self.project.profile.height);
            let q = if self.state.use_proxies { PreviewQuality::Draft } else { PreviewQuality::Full };
            let job = DecodeJob {
                project: self.project.clone(),
                req: FrameRequest {
                    timeline_frame: self.state.playhead,
                    target_width: tw,
                    target_height: th,
                    quality: q,
                    request_id: req_id,
                    invalidate: self.last_requested_dirty,
                    hw_accel: self.state.hw_accel,
                },
            };
            let (lock, cvar) = &*self.decode_slot;
            if let Ok(mut guard) = lock.lock() {
                *guard = Some(job);
                cvar.notify_one();
            }
            self.last_requested_frame = self.state.playhead;
            self.last_requested_dirty = false;
        }
        while let Ok((frame, cached)) = self.decode_rx.try_recv() {
            self.cached_frames_display = cached;
            if frame.request_id < self.state.last_rendered_request_id { continue; }
            self.state.last_rendered_request_id = frame.request_id;
            if self.state.right_tab == BottomRightTab::ColorScopes {
                self.scope_data = compute_histogram(&frame.rgba);
            }
            let image = ColorImage::from_rgba_unmultiplied([frame.width as usize, frame.height as usize], &frame.rgba);
            match &mut self.preview_texture {
                Some(tex) => tex.set(image, TextureOptions::LINEAR),
                None => self.preview_texture = Some(ctx.load_texture("preview_monitor", image, TextureOptions::LINEAR)),
            }
        }
    }
}

impl eframe::App for KdenliveApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump_jobs();
        if self.state.playing {
            if let Some((start_t, start_f)) = self.playback_anchor {
                let elapsed = Instant::now().duration_since(start_t).as_secs_f64();
                let next_f = start_f + (elapsed * self.project.profile.fps().max(1.0)).floor() as i64;
                let end = self.project.duration_frames().max(1);
                if next_f >= end {
                    self.state.playhead = 0; self.state.playing = false; self.playback_anchor = None; self.audio.stop();
                } else if next_f != self.state.playhead {
                    self.state.playhead = next_f;
                    let fps = self.project.profile.fps().max(1.0);
                    let any_solo = self.project.mixer.tracks.values().any(|s| s.solo);
                    let active_cid = self.project.track_order.iter().find_map(|tid| {
                        let t = self.project.tracks.get(tid)?;
                        if t.kind != TrackKind::Audio || t.muted { return None; }
                        let strip = self.project.mixer.tracks.get(tid);
                        if strip.map(|s| s.muted).unwrap_or(false) { return None; }
                        if any_solo && !strip.map(|s| s.solo).unwrap_or(false) { return None; }
                        let gain_db = strip.map(|s| s.gain_db).unwrap_or(0.0) + self.project.mixer.master_gain_db;
                        t.clips.iter().find_map(|cid| {
                            let c = self.project.clips.get(cid)?;
                            if next_f >= c.position && next_f < c.end_position() {
                                let a = self.project.assets.get(&c.asset_id)?;
                                if a.has_audio_stream { Some((*cid, c.asset_id, self.project.resolve_asset_path(a), (c.in_point + (next_f - c.position)).max(0) as f64 / fps, (c.end_position() - next_f).max(0) as f64 / fps, gain_db)) } else { None }
                            } else { None }
                        })
                    });
                    match active_cid {
                        Some((cid, aid, path, off, rem, gain_db)) if !self.audio.is_playing_clip(cid) => {
                            self.audio.start_clip(aid, cid, &path, off, rem, self.project.mixer.master_muted, gain_db);
                        }
                        None if self.audio.playing => self.audio.stop(),
                        _ => {}
                    }
                }
            }
            ctx.request_repaint();
        }
        self.update_live_mixer_levels();
        self.pump_async_preview(ctx);
        if self.state.active_export_job.is_some() || self.state.active_proxy_job.is_some() { ctx.request_repaint(); }

        let mut commands = Vec::new();
        let (dropped, drop_pos) = ctx.input(|i| {
            (i.raw.dropped_files.clone(), i.pointer.hover_pos().or_else(|| i.pointer.latest_pos()))
        });
        if !dropped.is_empty() {
            let px_per_frame = (self.state.zoom * 4.0).max(0.5);
            let insert_target = if let Some(dp) = drop_pos {
                self.state.track_rects.iter().find(|(_, r)| r.contains(dp)).map(|(tid, r)| {
                    let f = ((dp.x - r.left()) / px_per_frame).round().max(0.0) as i64;
                    (*tid, f)
                }).or_else(|| {
                    if self.state.timeline_rect.map(|tr| tr.contains(dp)).unwrap_or(false) {
                        self.state.selected_track
                            .or_else(|| self.project.track_order.first().copied())
                            .map(|tid| {
                                let f = ((dp.x - self.state.timeline_origin_x) / px_per_frame).round().max(0.0) as i64;
                                (tid, f)
                            })
                    } else {
                        None
                    }
                })
            } else {
                self.state.hover_track.map(|tid| (tid, self.state.hover_frame))
            };
            for df in dropped {
                if let Some(p) = df.path {
                    commands.push(UiCommand::ImportMediaPath { path: p, insert_on_track: insert_target });
                } else if let Some(bytes) = df.bytes {
                    let dir = std::env::temp_dir().join("kdenlive-rs-drops");
                    let _ = std::fs::create_dir_all(&dir);
                    let name = if df.name.is_empty() { format!("dropped_{}.png", self.state.next_request_id) } else { df.name };
                    let dst = dir.join(name);
                    if std::fs::write(&dst, bytes.as_ref()).is_ok() {
                        commands.push(UiCommand::ImportMediaPath { path: dst, insert_on_track: insert_target });
                    }
                }
            }
        }

        if !ctx.wants_keyboard_input() {
            ctx.input(|i| {
                let mut did_copy = false;
                let mut did_cut = false;
                let mut did_paste = false;
                for ev in &i.events {
                    match ev {
                        egui::Event::Copy => did_copy = true,
                        egui::Event::Cut => did_cut = true,
                        egui::Event::Paste(_) => did_paste = true,
                        _ => {}
                    }
                }
                let mod_down = i.modifiers.ctrl || i.modifiers.command;
                if i.key_pressed(egui::Key::Space) { commands.push(UiCommand::TogglePlay); }
                if i.key_pressed(egui::Key::S) { commands.push(UiCommand::SplitAtPlayhead); }
                if i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace) { commands.push(UiCommand::DeleteSelectedClips); }
                if i.key_pressed(egui::Key::ArrowLeft) { commands.push(UiCommand::StepFrame(-1)); }
                if i.key_pressed(egui::Key::ArrowRight) { commands.push(UiCommand::StepFrame(1)); }
                if mod_down && i.key_pressed(egui::Key::G) { commands.push(UiCommand::GroupSelectedClips); }
                if did_copy || (mod_down && i.key_pressed(egui::Key::C)) { commands.push(UiCommand::CopySelectedClips); }
                if did_cut || (mod_down && i.key_pressed(egui::Key::X)) { commands.push(UiCommand::CutSelectedClips); }
                if did_paste || (mod_down && i.key_pressed(egui::Key::V)) { commands.push(UiCommand::PasteClipsAtPlayhead); }
                if mod_down && i.modifiers.shift && i.key_pressed(egui::Key::Z) { commands.push(UiCommand::Redo); }
                else if mod_down && i.key_pressed(egui::Key::Z) { commands.push(UiCommand::Undo); }
                else if mod_down && i.key_pressed(egui::Key::Y) { commands.push(UiCommand::Redo); }
            });
        }

        // Top menu bar with Kdenlive workspace switcher pills
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            ui.horizontal(|ui| {
                egui::menu::bar(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        if ui.button("Import Media...").clicked() { commands.push(UiCommand::ImportMediaDialog); ui.close_menu(); }
                        if ui.button("Open Project...").clicked() { commands.push(UiCommand::LoadProjectDialog); ui.close_menu(); }
                        if ui.button("Save Project...").clicked() { commands.push(UiCommand::SaveProjectDialog); ui.close_menu(); }
                        ui.separator();
                        if ui.button("Project Settings...").clicked() { self.state.show_project_settings = true; ui.close_menu(); }
                    });
                    ui.menu_button("Edit", |ui| {
                        if ui.add_enabled(self.undo.can_undo(), egui::Button::new("Undo (Ctrl+Z)")).clicked() { commands.push(UiCommand::Undo); ui.close_menu(); }
                        if ui.add_enabled(self.undo.can_redo(), egui::Button::new("Redo (Ctrl+Shift+Z)")).clicked() { commands.push(UiCommand::Redo); ui.close_menu(); }
                    });
                    ui.menu_button("View", |ui| {
                        ui.checkbox(&mut self.state.show_clip_monitor, "Clip Monitor");
                        if ui.checkbox(&mut self.state.use_proxies, "Use Proxies").changed() { commands.push(UiCommand::InvalidatePreview); }
                        if ui.checkbox(&mut self.state.hw_accel, "Hardware Acceleration (FFmpeg)").on_hover_text("Enable -hwaccel auto for FFmpeg decoding (off by default because some Windows drivers stall or cause audio desync)").changed() { commands.push(UiCommand::InvalidatePreview); }
                    });
                    ui.menu_button("Help", |ui| {
                        if ui.button("About Kdenlive (Rust)").clicked() { self.state.show_about = true; ui.close_menu(); }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (ws, lbl) in [
                        (WorkspaceTab::Color, "Color"),
                        (WorkspaceTab::Effects, "Effects"),
                        (WorkspaceTab::Audio, "Audio"),
                        (WorkspaceTab::Editing, "Editing"),
                        (WorkspaceTab::Logging, "Logging"),
                    ] {
                        if ui.selectable_label(self.state.workspace == ws, lbl).clicked() {
                            self.state.workspace = ws;
                            match ws {
                                WorkspaceTab::Audio => self.state.right_tab = BottomRightTab::Mixer,
                                WorkspaceTab::Effects => self.state.right_tab = BottomRightTab::EffectStack,
                                WorkspaceTab::Color => self.state.right_tab = BottomRightTab::ColorScopes,
                                _ => {}
                            }
                        }
                    }
                });
            });
        });

        // Bottom status bar matching Kdenlive screenshot hints
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.weak("Shift drag for rubber-band selection, Shift click for multiple selection, drag empty lane to seek");
                ui.separator();
                let dirty = if self.undo.is_dirty() { "*" } else { "" };
                ui.label(format!("{}{dirty} â€” {}", self.project.title, self.state.status));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.colored_label(Color32::from_rgb(160, 175, 195), format!("{}x{} @ {:.0} fps | {}f", self.project.profile.width, self.project.profile.height, self.project.profile.fps(), self.project.duration_frames()));
                });
            });
        });

        // Lower half: Timeline (left) + Vertical Audio Mixer / Stack / Scopes / Titles / Export (right)
        let screen_h = ctx.screen_rect().height().max(640.0);
        egui::TopBottomPanel::bottom("lower_dock")
            .resizable(true)
            .default_height(screen_h * 0.48)
            .min_height(240.0)
            .show(ctx, |ui| {
                egui::SidePanel::right("bottom_right_tabs")
                    .resizable(true)
                    .default_width(340.0)
                    .show_inside(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.selectable_value(&mut self.state.right_tab, BottomRightTab::Mixer, "Audio Mixer");
                            ui.selectable_value(&mut self.state.right_tab, BottomRightTab::EffectStack, "Effect Stack");
                            ui.selectable_value(&mut self.state.right_tab, BottomRightTab::ColorScopes, "Color");
                            ui.selectable_value(&mut self.state.right_tab, BottomRightTab::Titles, "Subtitles/Titles");
                            ui.selectable_value(&mut self.state.right_tab, BottomRightTab::Export, "Export");
                        });
                        ui.separator();
                        match self.state.right_tab {
                            BottomRightTab::Mixer => panels::mixer::show(ui, &mut self.project, &self.state, &mut commands),
                            BottomRightTab::EffectStack => panels::effects::show(ui, &mut self.project, &self.registry, &mut self.state, &mut commands),
                            BottomRightTab::ColorScopes => panels::scopes::show(ui, &mut self.project, &self.scope_data, &mut commands),
                            BottomRightTab::Titles => panels::titles::show(ui, &mut self.project, &mut self.state, &mut commands),
                            BottomRightTab::Export => panels::export::show(ui, &mut self.state, &mut commands),
                        }
                    });
                panels::timeline::show(ui, &mut self.project, &self.registry, &mut self.state, &self.asset_thumbs, &mut commands);
            });

        // Upper half: Project Bin (left) + Large Clip & Project Monitors (center/right)
        egui::SidePanel::left("bin_panel").resizable(true).default_width(320.0).show(ctx, |ui| {
            panels::bin::show(ui, &self.project, &mut self.state, &self.asset_thumbs, &mut commands);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            panels::monitor::show(ui, &self.project, &mut self.state, self.preview_texture.as_ref(), &self.asset_thumbs, self.cached_frames_display, &mut commands);
        });

        if let Some((aid, count)) = self.state.pending_delete_asset {
            let mut open = true;
            egui::Window::new("Confirm Bin Deletion").collapsible(false).open(&mut open).show(ctx, |ui| {
                ui.label(format!("This asset is used by {count} clip(s) on the timeline."));
                ui.label("Delete the asset and remove those clips? (Undoable with Ctrl+Z)");
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() { commands.push(UiCommand::ConfirmDeleteAsset(aid)); }
                    if ui.button("Cancel").clicked() { self.state.pending_delete_asset = None; }
                });
            });
            if !open { self.state.pending_delete_asset = None; }
        }
        if self.state.show_title_editor {
            let mut open = true;
            let is_edit = self.state.editing_title_asset_id.is_some();
            let win_title = if is_edit { "Edit Title Clip (Live Preview)" } else { "New Title Clip (Live Preview)" };
            egui::Window::new(win_title)
                .collapsible(false)
                .resizable(true)
                .default_width(540.0)
                .open(&mut open)
                .show(ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::new(ui.available_width().max(320.0), 220.0), egui::Sense::click_and_drag());
                    let p = ui.painter_at(rect);
                    p.rect_filled(rect, 4.0, Color32::from_rgb(16, 18, 24));
                    p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, Color32::from_rgb(65, 75, 92)));
                    // Safe area guide box
                    let safe = rect.shrink(18.0);
                    p.rect_stroke(safe, 2.0, egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 160, 210, 60)));

                    if resp.clicked() || resp.dragged() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            self.state.draft_title.pos_x = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.05, 0.95);
                            self.state.draft_title.pos_y = ((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.05, 0.95);
                        }
                    }

                    let td = &self.state.draft_title;
                    let pw = 512u32;
                    let ph = 220u32;
                    let key = format!(
                        "{}|{:?}|{:.1}|{:.3}|{:.3}|{:?}|{:?}",
                        td.text, td.font_path, td.font_size, td.pos_x, td.pos_y, td.color_rgba, td.bg_rgba
                    );
                    if self.title_preview_key != key || self.title_preview_texture.is_none() {
                        let fp = td.font_path.as_deref().map(std::path::Path::new);
                        let rgba = engine_media::fonts::render_title_preview_rgba(
                            pw, ph, &td.text, fp, (td.font_size * 0.85).clamp(10.0, 120.0),
                            td.pos_x, td.pos_y, td.color_rgba, td.bg_rgba,
                        );
                        let img = ColorImage::from_rgba_unmultiplied([pw as usize, ph as usize], &rgba);
                        match &mut self.title_preview_texture {
                            Some(tex) => tex.set(img, TextureOptions::LINEAR),
                            None => self.title_preview_texture = Some(ctx.load_texture("title_live_preview", img, TextureOptions::LINEAR)),
                        }
                        self.title_preview_key = key;
                    }
                    if let Some(tex) = &self.title_preview_texture {
                        p.image(tex.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                    p.rect_stroke(safe, 2.0, egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 160, 210, 75)));
                    ui.weak("Drag directly inside the preview canvas to position text.");
                    ui.separator();

                    ui.horizontal(|ui| {
                        ui.label("Text:");
                        ui.text_edit_singleline(&mut self.state.draft_title.text);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Font:");
                        ui.text_edit_singleline(&mut self.state.font_search).on_hover_text("Filter installed system fonts");
                        let fq = self.state.font_search.to_lowercase();
                        egui::ComboBox::from_id_salt("title_font_picker")
                            .width(210.0)
                            .selected_text(&self.state.draft_title.font_name)
                            .show_ui(ui, |ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.state.font_search).hint_text("Search fonts..."));
                                ui.separator();
                                let fq_in = self.state.font_search.to_lowercase();
                                if ui.selectable_label(self.state.draft_title.font_path.is_none(), "System Default").clicked() {
                                    self.state.draft_title.font_name = "System Default".into();
                                    self.state.draft_title.font_path = None;
                                }
                                egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                    for f in &self.state.system_fonts {
                                        if !fq_in.is_empty() && !f.name.to_lowercase().contains(&fq_in) { continue; }
                                        let sel = self.state.draft_title.font_name == f.name;
                                        if ui.selectable_label(sel, &f.name).clicked() {
                                            self.state.draft_title.font_name = f.name.clone();
                                            self.state.draft_title.font_path = Some(f.path.to_string_lossy().into_owned());
                                        }
                                    }
                                });
                            });
                        let _ = fq;
                    });
                    ui.add(egui::Slider::new(&mut self.state.draft_title.font_size, 8.0..=1400.0).text("Font Size"));
                    ui.horizontal(|ui| {
                        ui.label("Text Color:");
                        let mut rgb = [self.state.draft_title.color_rgba[0], self.state.draft_title.color_rgba[1], self.state.draft_title.color_rgba[2]];
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            self.state.draft_title.color_rgba[0] = rgb[0];
                            self.state.draft_title.color_rgba[1] = rgb[1];
                            self.state.draft_title.color_rgba[2] = rgb[2];
                        }
                        ui.add(egui::Slider::new(&mut self.state.draft_title.color_rgba[3], 0..=255).text("Alpha"));
                    });
                    ui.horizontal(|ui| {
                        ui.label("BG Color:");
                        let mut rgb = [self.state.draft_title.bg_rgba[0], self.state.draft_title.bg_rgba[1], self.state.draft_title.bg_rgba[2]];
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            self.state.draft_title.bg_rgba[0] = rgb[0];
                            self.state.draft_title.bg_rgba[1] = rgb[1];
                            self.state.draft_title.bg_rgba[2] = rgb[2];
                        }
                        ui.add(egui::Slider::new(&mut self.state.draft_title.bg_rgba[3], 0..=255).text("BG Alpha"));
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if let Some(aid) = self.state.editing_title_asset_id {
                            if ui.button("Save Changes").on_hover_text("Update this title clip in the Project Bin and on the timeline").clicked() {
                                commands.push(UiCommand::UpdateTitleAsset { asset_id: aid, data: self.state.draft_title.clone() });
                                self.state.show_title_editor = false;
                                self.state.editing_title_asset_id = None;
                            }
                        } else if ui.button("+ Add to Bin & Timeline").on_hover_text("Create this title clip and insert it at the playhead").clicked() {
                            let name = format!("Title: {}", self.state.draft_title.text.chars().take(18).collect::<String>());
                            commands.push(UiCommand::AddTitleClip { name, data: self.state.draft_title.clone(), duration: 125 });
                            self.state.show_title_editor = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.state.show_title_editor = false;
                            self.state.editing_title_asset_id = None;
                        }
                    });
                });
            if !open {
                self.state.show_title_editor = false;
                self.state.editing_title_asset_id = None;
            }
        }
        if self.state.show_project_settings {
            let mut open = true;
            egui::Window::new("Project Settings").collapsible(false).open(&mut open).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Project Title:");
                    ui.text_edit_singleline(&mut self.project.title);
                });
                ui.horizontal(|ui| {
                    ui.label("Resolution:");
                    for (lbl, w, h) in [("4K", 3840, 2160), ("1080p", 1920, 1080), ("720p", 1280, 720), ("Vertical", 1080, 1920)] {
                        if ui.selectable_label(self.project.profile.width == w && self.project.profile.height == h, lbl).clicked() {
                            self.project.profile.width = w;
                            self.project.profile.height = h;
                            self.mark_preview_dirty();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("FPS:");
                    for fps in [24u32, 25, 30, 50, 60] {
                        if ui.selectable_label(self.project.profile.fps_num == fps && self.project.profile.fps_den == 1, format!("{fps}")).clicked() {
                            self.project.profile.fps_num = fps;
                            self.project.profile.fps_den = 1;
                            self.mark_preview_dirty();
                        }
                    }
                });
            });
            if !open { self.state.show_project_settings = false; }
        }
        if self.state.show_about {
            egui::Window::new("About kdenlive-rs").collapsible(false).open(&mut self.state.show_about).show(ctx, |ui| {
                ui.heading(format!("Kdenlive {} (Rust)", core_model::KDENLIVE_VERSION));
                ui.label("Phase 8: Persistent video pipe, all system fonts + fontdue text FX, Ctrl+Scroll zoom, Project Settings, Luma Waveform & Vectorscope.");
            });
        }

        self.handle_commands(ctx, commands);
    }
}
