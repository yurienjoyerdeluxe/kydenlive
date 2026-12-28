use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::effects::{ColorGrade, EffectStack, Transition};
use crate::id::{AssetId, ClipId, EffectId, FolderId, GroupId, MarkerId, SequenceId, TrackId, TransitionId};
use crate::marker::{ColorTag, Marker};
use crate::mixer::AudioMixerState;
use crate::sequence::Sequence;
use crate::timeline::{Clip, Track, TrackKind};
use crate::titles::{SubtitleEntry, TitleClipData};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoProfile {
    pub id: String,
    pub description: String,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub sample_rate: u32,
}

impl VideoProfile {
    pub fn hd_1080p_25() -> Self {
        Self { id: "hd_1080p_25".into(), description: "HD 1080p 25 fps".into(), width: 1920, height: 1080, fps_num: 25, fps_den: 1, sample_rate: 48_000 }
    }
    pub fn fps(&self) -> f64 {
        if self.fps_den == 0 { 25.0 } else { self.fps_num as f64 / self.fps_den as f64 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetKind { Video, Audio, Image, Color, Slideshow, Title, Sequence(SequenceId) }

impl AssetKind {
    pub fn target_track_kind(self) -> TrackKind {
        match self { AssetKind::Audio => TrackKind::Audio, _ => TrackKind::Video }
    }
    /// Images, color mattes, slideshows, and titles can be lengthened beyond their Bin duration.
    pub fn has_unlimited_duration(self) -> bool {
        matches!(self, AssetKind::Image | AssetKind::Color | AssetKind::Slideshow | AssetKind::Title)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinFolder {
    pub id: FolderId,
    pub name: String,
    pub parent_id: Option<FolderId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: AssetId,
    pub name: String,
    pub path: PathBuf,
    pub kind: AssetKind,
    pub folder_id: Option<FolderId>,
    pub tag: ColorTag,
    pub proxy_path: Option<PathBuf>,
    pub duration_frames: i64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps_num: Option<u32>,
    pub fps_den: Option<u32>,
    pub codec: Option<String>,
    pub audio_channels: Option<u16>,
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub has_audio_stream: bool,
    pub color_rgba: Option<[u8; 4]>,
    pub slideshow_frame_duration: Option<i64>,
    #[serde(default)]
    pub title_data: Option<TitleClipData>,
}

impl MediaAsset {
    pub fn color_clip(name: impl Into<String>, rgba: [u8; 4], duration_frames: i64, w: u32, h: u32) -> Self {
        Self {
            id: AssetId(0), name: name.into(), path: PathBuf::new(), kind: AssetKind::Color,
            folder_id: None, tag: ColorTag::None, proxy_path: None,
            duration_frames: duration_frames.max(1), width: Some(w), height: Some(h),
            fps_num: None, fps_den: None, codec: Some("color-generator".into()),
            audio_channels: None, sample_rate: None, has_audio_stream: false,
            color_rgba: Some(rgba), slideshow_frame_duration: None, title_data: None,
        }
    }
    pub fn title_clip(name: impl Into<String>, data: TitleClipData, duration_frames: i64, w: u32, h: u32) -> Self {
        Self {
            id: AssetId(0), name: name.into(), path: PathBuf::new(), kind: AssetKind::Title,
            folder_id: None, tag: ColorTag::Purple, proxy_path: None,
            duration_frames: duration_frames.max(1), width: Some(w), height: Some(h),
            fps_num: None, fps_den: None, codec: Some("title".into()),
            audio_channels: None, sample_rate: None, has_audio_stream: false,
            color_rgba: None, slideshow_frame_duration: None, title_data: Some(data),
        }
    }
    pub fn audio_sample(name: impl Into<String>, path: PathBuf, duration_frames: i64) -> Self {
        Self {
            id: AssetId(0), name: name.into(), path, kind: AssetKind::Audio,
            folder_id: None, tag: ColorTag::Green, proxy_path: None,
            duration_frames: duration_frames.max(1), width: None, height: None,
            fps_num: None, fps_den: None, codec: Some("aac".into()),
            audio_channels: Some(2), sample_rate: Some(48_000), has_audio_stream: true,
            color_rgba: None, slideshow_frame_duration: None, title_data: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub kdenlive_version: String,
    pub title: String,
    pub project_root: Option<PathBuf>,
    pub profile: VideoProfile,
    pub folders: BTreeMap<FolderId, BinFolder>,
    pub assets: BTreeMap<AssetId, MediaAsset>,
    pub sequences: BTreeMap<SequenceId, Sequence>,
    pub active_sequence: SequenceId,
    pub tracks: BTreeMap<TrackId, Track>,
    pub clips: BTreeMap<ClipId, Clip>,
    pub groups: BTreeMap<GroupId, BTreeSet<ClipId>>,
    pub markers: BTreeMap<MarkerId, Marker>,
    pub transitions: BTreeMap<TransitionId, Transition>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleEntry>,
    pub master_effects: EffectStack,
    pub master_grade: ColorGrade,
    pub mixer: AudioMixerState,
    pub track_order: Vec<TrackId>,
    next_folder_id: u64,
    next_asset_id: u64,
    next_sequence_id: u64,
    next_track_id: u64,
    next_clip_id: u64,
    next_group_id: u64,
    next_marker_id: u64,
    next_effect_id: u64,
    next_transition_id: u64,
}

impl Project {
    pub fn new(title: impl Into<String>, profile: VideoProfile) -> Self {
        let seq_id = SequenceId(1);
        let mut p = Self {
            schema_version: crate::SCHEMA_VERSION,
            kdenlive_version: crate::KDENLIVE_VERSION.to_string(),
            title: title.into(),
            project_root: None,
            profile,
            folders: BTreeMap::new(),
            assets: BTreeMap::new(),
            sequences: BTreeMap::new(),
            active_sequence: seq_id,
            tracks: BTreeMap::new(),
            clips: BTreeMap::new(),
            groups: BTreeMap::new(),
            markers: BTreeMap::new(),
            transitions: BTreeMap::new(),
            subtitles: Vec::new(),
            master_effects: EffectStack::new(),
            master_grade: ColorGrade::default(),
            mixer: AudioMixerState::default(),
            track_order: Vec::new(),
            next_folder_id: 1, next_asset_id: 1, next_sequence_id: 2, next_track_id: 1,
            next_clip_id: 1, next_group_id: 1, next_marker_id: 1, next_effect_id: 1, next_transition_id: 1,
        };
        let v1 = p.add_track("Video 1", TrackKind::Video);
        let v2 = p.add_track("Video 2", TrackKind::Video);
        let a1 = p.add_track("Audio 1", TrackKind::Audio);
        let a2 = p.add_track("Audio 2", TrackKind::Audio);
        p.sequences.insert(seq_id, Sequence { id: seq_id, name: "Main Sequence".into(), track_order: vec![v2, v1, a1, a2], zone_in: 0, zone_out: 0 });
        p
    }

    pub fn alloc_folder_id(&mut self) -> FolderId { let id = FolderId(self.next_folder_id); self.next_folder_id += 1; id }
    pub fn alloc_asset_id(&mut self) -> AssetId { let id = AssetId(self.next_asset_id); self.next_asset_id += 1; id }
    pub fn alloc_track_id(&mut self) -> TrackId { let id = TrackId(self.next_track_id); self.next_track_id += 1; id }
    pub fn alloc_clip_id(&mut self) -> ClipId { let id = ClipId(self.next_clip_id); self.next_clip_id += 1; id }
    pub fn alloc_group_id(&mut self) -> GroupId { let id = GroupId(self.next_group_id); self.next_group_id += 1; id }
    pub fn alloc_marker_id(&mut self) -> MarkerId { let id = MarkerId(self.next_marker_id); self.next_marker_id += 1; id }
    pub fn alloc_effect_id(&mut self) -> EffectId { let id = EffectId(self.next_effect_id); self.next_effect_id += 1; id }
    pub fn alloc_transition_id(&mut self) -> TransitionId { let id = TransitionId(self.next_transition_id); self.next_transition_id += 1; id }

    pub fn add_track(&mut self, name: impl Into<String>, kind: TrackKind) -> TrackId {
        let id = self.alloc_track_id();
        self.insert_track_with_id(id, name, kind);
        id
    }

    pub fn insert_track_with_id(&mut self, id: TrackId, name: impl Into<String>, kind: TrackKind) {
        self.tracks.insert(id, Track::new(id, name, kind));
        match kind {
            TrackKind::Video => self.track_order.insert(0, id),
            TrackKind::Audio => self.track_order.push(id),
        }
        if kind == TrackKind::Audio {
            self.mixer.strip_mut(id);
        }
    }

    pub fn first_track_of_kind(&self, kind: TrackKind) -> Option<TrackId> {
        match kind {
            TrackKind::Video => self.track_order.iter().rev().copied().find(|id| self.tracks.get(id).map(|t| t.kind == TrackKind::Video).unwrap_or(false)),
            TrackKind::Audio => self.track_order.iter().copied().find(|id| self.tracks.get(id).map(|t| t.kind == TrackKind::Audio).unwrap_or(false)),
        }
    }

    /// Finds the corresponding audio track matching the video track's layer index (Video 1 -> Audio 1, etc.).
    pub fn matching_audio_track(&self, video_track_id: TrackId) -> Option<TrackId> {
        let videos_bottom_up: Vec<TrackId> = self.track_order.iter().rev().copied()
            .filter(|id| self.tracks.get(id).map(|t| t.kind == TrackKind::Video).unwrap_or(false))
            .collect();
        let audios_top_down: Vec<TrackId> = self.track_order.iter().copied()
            .filter(|id| self.tracks.get(id).map(|t| t.kind == TrackKind::Audio).unwrap_or(false))
            .collect();
        let idx = videos_bottom_up.iter().position(|&id| id == video_track_id).unwrap_or(0);
        audios_top_down.get(idx).or_else(|| audios_top_down.first()).copied()
    }

    pub fn group_for_clip(&self, clip_id: ClipId) -> Option<GroupId> {
        self.groups.iter().find(|(_, members)| members.contains(&clip_id)).map(|(&gid, _)| gid)
    }

    pub fn expand_selection_with_groups(&self, base: &BTreeSet<ClipId>) -> BTreeSet<ClipId> {
        let mut out = base.clone();
        for &cid in base {
            if let Some(gid) = self.group_for_clip(cid) {
                if let Some(members) = self.groups.get(&gid) {
                    out.extend(members.iter().copied());
                }
            }
        }
        out
    }

    pub fn clips_using_asset(&self, asset_id: AssetId) -> Vec<ClipId> {
        self.clips.iter().filter(|(_, c)| c.asset_id == asset_id).map(|(&id, _)| id).collect()
    }

    pub fn duration_frames(&self) -> i64 {
        self.clips.values().map(|c| c.end_position()).max().unwrap_or(0)
    }

    pub fn relativize_path(&self, path: &Path) -> PathBuf {
        if let Some(root) = &self.project_root {
            if let Ok(rel) = path.strip_prefix(root) { return rel.to_path_buf(); }
        }
        path.to_path_buf()
    }

    pub fn resolve_asset_path(&self, asset: &MediaAsset) -> PathBuf {
        if asset.path.is_relative() {
            if let Some(root) = &self.project_root { return root.join(&asset.path); }
        }
        asset.path.clone()
    }
}
