use std::collections::{BTreeMap, BTreeSet};

use core_model::effects::TransitionKind;
use core_model::id::{AssetId, ClipId, FolderId, TrackId, TransitionId};
use core_model::marker::ColorTag;
use core_model::timeline::{Clip, ResizeEdge, TrackKind};
use core_model::titles::TitleClipData;
use eframe::egui::{Pos2, Rect};
use engine_media::exporter::ExportPreset;
use jobs_runner::job::JobId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab { Logging, Editing, Audio, Effects, Color }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomRightTab { Mixer, EffectStack, ColorScopes, Titles, Export }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineTool { Select, Razor, Spacer }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorQuality {
    P144,
    P240,
    P360,
    P480,
    P720,
    P1080,
    P1440,
    Uhd4k,
    Native1to1,
}

impl MonitorQuality {
    pub fn label(self) -> &'static str {
        match self {
            Self::P144 => "144p",
            Self::P240 => "240p",
            Self::P360 => "360p",
            Self::P480 => "480p",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::Uhd4k => "4K",
            Self::Native1to1 => "1:1",
        }
    }
    pub fn all() -> [Self; 9] {
        [
            Self::P144,
            Self::P240,
            Self::P360,
            Self::P480,
            Self::P720,
            Self::P1080,
            Self::P1440,
            Self::Uhd4k,
            Self::Native1to1,
        ]
    }
    pub fn target_size(self, prof_w: u32, prof_h: u32) -> (u32, u32) {
        match self {
            Self::P144 => (256, 144),
            Self::P240 => (426, 240),
            Self::P360 => (640, 360),
            Self::P480 => (854, 480),
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P1440 => (2560, 1440),
            Self::Uhd4k => (3840, 2160),
            Self::Native1to1 => (prof_w.max(16), prof_h.max(16)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DragClipState {
    pub anchor_clip_id: ClipId,
    pub grab_offset_frames: i64,
    pub anchor_orig_pos: i64,
    pub anchor_orig_track: TrackId,
    pub duration_frames: i64,
    pub track_kind: TrackKind,
    pub selected_clips_orig: BTreeMap<ClipId, (TrackId, i64)>,
    pub selected_transitions_orig: BTreeMap<TransitionId, (TrackId, i64)>,
}

#[derive(Debug, Clone)]
pub struct DragTransitionState {
    pub transition_id: TransitionId,
    pub grab_offset_frames: i64,
    pub duration_frames: i64,
}

#[derive(Debug, Clone)]
pub struct ResizeClipState { pub clip_id: ClipId, pub edge: ResizeEdge, pub orig_pos: i64, pub orig_end: i64 }

#[derive(Debug, Clone)]
pub struct ResizeTransitionState { pub transition_id: TransitionId, pub edge: ResizeEdge, pub orig_pos: i64, pub orig_dur: i64 }

#[derive(Debug, Clone)]
pub struct UiState {
    pub playhead: i64,
    pub playing: bool,
    pub zoom: f32,
    pub snap_enabled: bool,
    pub use_proxies: bool,
    pub show_clip_monitor: bool,
    pub clip_monitor_quality: MonitorQuality,
    pub project_monitor_quality: MonitorQuality,
    pub hw_accel: bool,
    pub show_about: bool,
    pub show_project_settings: bool,
    pub timeline_tool: TimelineTool,
    pub font_search: String,
    pub whisper_path: String,
    pub system_fonts: Vec<engine_media::fonts::SystemFontEntry>,
    pub workspace: WorkspaceTab,
    pub right_tab: BottomRightTab,
    pub bin_search: String,
    pub effect_search: String,
    pub bin_filter_tag: Option<ColorTag>,
    pub selected_folder: Option<FolderId>,
    pub selected_asset: Option<AssetId>,
    pub selected_clips: BTreeSet<ClipId>,
    pub selected_transitions: BTreeSet<TransitionId>,
    pub clip_clipboard: Vec<Clip>,
    pub clip_clipboard_groups: Vec<Vec<usize>>,
    pub pending_delete_asset: Option<(AssetId, usize)>,
    pub status: String,
    pub analysis_report: String,
    pub next_request_id: u64,
    pub last_rendered_request_id: u64,
    pub export_output_path: String,
    pub export_preset: ExportPreset,
    pub export_width: u32,
    pub export_height: u32,
    pub export_fps: u32,
    pub export_audio_bitrate: String,
    pub export_threads: usize,
    pub max_cpu_threads: usize,
    pub export_progress: Option<f32>,
    pub active_export_job: Option<JobId>,
    pub active_proxy_job: Option<JobId>,
    pub drag_clip: Option<DragClipState>,
    pub drag_transition_item: Option<DragTransitionState>,
    pub resize_clip: Option<ResizeClipState>,
    pub drag_bin_asset: Option<AssetId>,
    pub drag_transition: Option<TransitionKind>,
    pub resize_transition: Option<ResizeTransitionState>,
    pub marquee_start: Option<Pos2>,
    pub marquee_end: Option<Pos2>,
    pub hover_track: Option<TrackId>,
    pub hover_frame: i64,
    pub selected_track: Option<TrackId>,
    pub track_rects: Vec<(TrackId, Rect)>,
    pub timeline_origin_x: f32,
    pub timeline_rect: Option<Rect>,
    pub bin_rect: Option<Rect>,
    pub draft_title: TitleClipData,
    pub show_title_editor: bool,
    pub editing_title_asset_id: Option<AssetId>,
    pub draft_sub_text: String,
    pub draft_sub_len: i64,
    pub audio_peaks: BTreeMap<AssetId, Vec<f32>>,
    pub live_track_levels: BTreeMap<TrackId, f32>,
    pub live_master_level: f32,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            playhead: 0, playing: false, zoom: 1.5, snap_enabled: true,
            use_proxies: true, show_clip_monitor: true, show_about: false,
            show_project_settings: false,
            timeline_tool: TimelineTool::Select,
            font_search: String::new(),
            whisper_path: "whisper".into(),
            system_fonts: Vec::new(),
            clip_monitor_quality: MonitorQuality::P360,
            project_monitor_quality: MonitorQuality::P360,
            hw_accel: false,
            workspace: WorkspaceTab::Editing, right_tab: BottomRightTab::Mixer,
            bin_search: String::new(), effect_search: String::new(), bin_filter_tag: None,
            selected_folder: None, selected_asset: None,
            selected_clips: BTreeSet::new(), selected_transitions: BTreeSet::new(),
            clip_clipboard: Vec::new(),
            clip_clipboard_groups: Vec::new(), pending_delete_asset: None,
            status: "Ready".into(), analysis_report: "No analysis run yet.".into(),
            next_request_id: 1, last_rendered_request_id: 0,
            export_output_path: "output.mp4".into(),
            export_preset: ExportPreset::H264Mp4,
            export_width: 1280, export_height: 720, export_fps: 25, export_audio_bitrate: "192k".into(),
            export_threads: engine_media::exporter::available_cpu_threads().max(1),
            max_cpu_threads: engine_media::exporter::available_cpu_threads().max(1),
            export_progress: None, active_export_job: None, active_proxy_job: None,
            drag_clip: None, drag_transition_item: None, resize_clip: None,
            drag_bin_asset: None, drag_transition: None, resize_transition: None,
            marquee_start: None, marquee_end: None, hover_track: None, hover_frame: 0,
            selected_track: None, track_rects: Vec::new(),
            timeline_origin_x: 120.0, timeline_rect: None, bin_rect: None,
            draft_title: TitleClipData::default(),
            show_title_editor: false,
            editing_title_asset_id: None,
            draft_sub_text: "Subtitle line...".into(),
            draft_sub_len: 75,
            audio_peaks: BTreeMap::new(),
            live_track_levels: BTreeMap::new(),
            live_master_level: 0.0,
        }
    }
}

impl UiState {
    pub fn primary_clip(&self) -> Option<ClipId> { self.selected_clips.iter().next().copied() }
}
