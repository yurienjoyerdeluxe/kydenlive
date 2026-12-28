use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::effects::EffectStack;
use crate::error::ModelError;
use crate::id::{AssetId, ClipId, TrackId};
use crate::project::Project;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind { Video, Audio }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResizeEdge { Left, Right }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    pub locked: bool,
    pub muted: bool,
    pub hidden: bool,
    pub clips: Vec<ClipId>,
    pub effects: EffectStack,
}

impl Track {
    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        Self { id, name: name.into(), kind, locked: false, muted: false, hidden: false, clips: Vec::new(), effects: EffectStack::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub asset_id: AssetId,
    pub track_id: TrackId,
    pub position: i64,
    pub in_point: i64,
    pub out_point: i64,
    pub speed: f64,
    pub effects: EffectStack,
}

impl Clip {
    pub fn new(id: ClipId, asset_id: AssetId, track_id: TrackId, position: i64, in_point: i64, out_point: i64) -> Self {
        Self { id, asset_id, track_id, position, in_point, out_point, speed: 1.0, effects: EffectStack::new() }
    }
    pub fn duration(&self) -> i64 {
        let raw = (self.out_point - self.in_point).max(0) as f64;
        (raw / self.speed.abs().max(0.01)).round() as i64
    }
    pub fn end_position(&self) -> i64 { self.position + self.duration() }
}

#[derive(Debug, Default)]
pub struct SnapIndex {
    points: BTreeSet<i64>,
}

impl SnapIndex {
    pub fn from_project(project: &Project, playhead: i64, exclude_clip: Option<ClipId>) -> Self {
        let mut points = BTreeSet::new();
        points.insert(0);
        points.insert(playhead.max(0));
        for (&cid, clip) in &project.clips {
            if exclude_clip == Some(cid) { continue; }
            points.insert(clip.position);
            points.insert(clip.end_position());
        }
        for marker in project.markers.values() {
            points.insert(marker.frame);
            if marker.is_range() { points.insert(marker.end_frame()); }
        }
        Self { points }
    }
    pub fn snap(&self, frame: i64, threshold: i64) -> i64 {
        self.points.iter().copied().filter(|&p| (p - frame).abs() <= threshold).min_by_key(|&p| (p - frame).abs()).unwrap_or(frame)
    }
}

pub fn check_overlap(project: &Project, track_id: TrackId, start: i64, end: i64, ignore_clip: Option<ClipId>) -> Result<(), ModelError> {
    let track = project.tracks.get(&track_id).ok_or(ModelError::TrackNotFound(track_id))?;
    if track.locked { return Err(ModelError::TrackLocked(track_id)); }
    for &cid in &track.clips {
        if ignore_clip == Some(cid) { continue; }
        if let Some(other) = project.clips.get(&cid) {
            if start < other.end_position() && end > other.position {
                return Err(ModelError::Overlap { track: track_id, frame: start });
            }
        }
    }
    Ok(())
}

pub fn sort_track_clips(project: &mut Project, track_id: TrackId) {
    let clip_positions: std::collections::BTreeMap<ClipId, i64> = project.clips.iter().map(|(&id, c)| (id, c.position)).collect();
    if let Some(track) = project.tracks.get_mut(&track_id) {
        track.clips.sort_by_key(|id| clip_positions.get(id).copied().unwrap_or(0));
    }
}
