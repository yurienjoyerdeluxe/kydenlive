use std::collections::{BTreeMap, BTreeSet};

use crate::effects::{EffectInstance, Transition, TransitionKind};
use crate::error::ModelError;
use crate::id::{AssetId, ClipId, EffectId, FolderId, GroupId, MarkerId, TrackId, TransitionId};
use crate::marker::{ColorTag, Marker};
use crate::project::{BinFolder, MediaAsset, Project};
use crate::timeline::{check_overlap, sort_track_clips, Clip, ResizeEdge, TrackKind};

pub trait Command: std::fmt::Debug + Send {
    fn label(&self) -> &str;
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError>;
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError>;
}

#[derive(Debug, Default)]
pub struct UndoStack {
    history: Vec<Box<dyn Command>>,
    cursor: usize,
    clean_cursor: usize,
}

impl UndoStack {
    pub fn new() -> Self { Self::default() }
    pub fn push_and_execute(&mut self, mut cmd: Box<dyn Command>, project: &mut Project) -> Result<(), ModelError> {
        cmd.execute(project)?;
        self.history.truncate(self.cursor);
        self.history.push(cmd);
        self.cursor += 1;
        Ok(())
    }
    pub fn undo(&mut self, project: &mut Project) -> Result<Option<String>, ModelError> {
        if self.cursor == 0 { return Ok(None); }
        self.cursor -= 1;
        let cmd = &mut self.history[self.cursor];
        cmd.undo(project)?;
        Ok(Some(cmd.label().to_string()))
    }
    pub fn redo(&mut self, project: &mut Project) -> Result<Option<String>, ModelError> {
        if self.cursor >= self.history.len() { return Ok(None); }
        let cmd = &mut self.history[self.cursor];
        cmd.execute(project)?;
        self.cursor += 1;
        Ok(Some(cmd.label().to_string()))
    }
    pub fn can_undo(&self) -> bool { self.cursor > 0 }
    pub fn can_redo(&self) -> bool { self.cursor < self.history.len() }
    pub fn mark_clean(&mut self) { self.clean_cursor = self.cursor; }
    pub fn is_dirty(&self) -> bool { self.cursor != self.clean_cursor }
    pub fn clear(&mut self) { self.history.clear(); self.cursor = 0; self.clean_cursor = 0; }
}

#[derive(Debug)]
pub struct AddFolderCmd { pub name: String, pub parent_id: Option<FolderId>, assigned_id: Option<FolderId> }
impl AddFolderCmd { pub fn new(name: impl Into<String>, parent_id: Option<FolderId>) -> Self { Self { name: name.into(), parent_id, assigned_id: None } } }
impl Command for AddFolderCmd {
    fn label(&self) -> &str { "Add Bin Folder" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_folder_id());
        self.assigned_id = Some(id);
        project.folders.insert(id, BinFolder { id, name: self.name.clone(), parent_id: self.parent_id });
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.assigned_id { project.folders.remove(&id); }
        Ok(())
    }
}

#[derive(Debug)]
pub struct AddAssetCmd { pub asset: MediaAsset, assigned_id: Option<AssetId> }
impl AddAssetCmd { pub fn new(asset: MediaAsset) -> Self { Self { asset, assigned_id: None } } }
impl Command for AddAssetCmd {
    fn label(&self) -> &str { "Add Media Asset" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_asset_id());
        self.assigned_id = Some(id);
        let mut a = self.asset.clone();
        a.id = id;
        if !a.path.as_os_str().is_empty() { a.path = project.relativize_path(&a.path); }
        project.assets.insert(id, a);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.assigned_id { project.assets.remove(&id); }
        Ok(())
    }
}

/// Atomically deletes a Bin asset AND any timeline clips referencing it (fully undoable).
#[derive(Debug)]
pub struct DeleteAssetCmd {
    pub asset_id: AssetId,
    removed_asset: Option<MediaAsset>,
    removed_clips: Vec<Clip>,
}
impl DeleteAssetCmd {
    pub fn new(asset_id: AssetId) -> Self { Self { asset_id, removed_asset: None, removed_clips: Vec::new() } }
}
impl Command for DeleteAssetCmd {
    fn label(&self) -> &str { "Delete Bin Asset" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let asset = project.assets.remove(&self.asset_id).ok_or(ModelError::AssetNotFound(self.asset_id))?;
        self.removed_asset = Some(asset);
        self.removed_clips.clear();
        let clip_ids = project.clips_using_asset(self.asset_id);
        for cid in clip_ids {
            if let Some(clip) = project.clips.remove(&cid) {
                if let Some(t) = project.tracks.get_mut(&clip.track_id) {
                    t.clips.retain(|&c| c != cid);
                }
                for members in project.groups.values_mut() { members.remove(&cid); }
                self.removed_clips.push(clip);
            }
        }
        project.groups.retain(|_, m| m.len() >= 2);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(asset) = self.removed_asset.clone() {
            project.assets.insert(asset.id, asset);
        }
        for clip in self.removed_clips.clone() {
            let tid = clip.track_id;
            let cid = clip.id;
            project.clips.insert(cid, clip);
            if let Some(t) = project.tracks.get_mut(&tid) { t.clips.push(cid); }
            sort_track_clips(project, tid);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct AddTrackCmd { pub name: String, pub kind: TrackKind, assigned_id: Option<TrackId> }
impl AddTrackCmd { pub fn new(name: impl Into<String>, kind: TrackKind) -> Self { Self { name: name.into(), kind, assigned_id: None } } }
impl Command for AddTrackCmd {
    fn label(&self) -> &str { "Add Track" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_track_id());
        self.assigned_id = Some(id);
        project.insert_track_with_id(id, self.name.clone(), self.kind);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.assigned_id {
            project.tracks.remove(&id);
            project.track_order.retain(|&t| t != id);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct InsertClipCmd {
    pub asset_id: AssetId,
    pub track_id: TrackId,
    pub position: i64,
    pub in_point: i64,
    pub out_point: i64,
    pub created_id: Option<ClipId>,
}
impl InsertClipCmd {
    pub fn new(asset_id: AssetId, track_id: TrackId, position: i64, in_point: i64, out_point: i64) -> Self {
        Self { asset_id, track_id, position: position.max(0), in_point, out_point, created_id: None }
    }
}
impl Command for InsertClipCmd {
    fn label(&self) -> &str { "Insert Clip" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let asset = project.assets.get(&self.asset_id).ok_or(ModelError::AssetNotFound(self.asset_id))?;
        let track = project.tracks.get(&self.track_id).ok_or(ModelError::TrackNotFound(self.track_id))?;
        if asset.kind.target_track_kind() != track.kind && !(asset.kind == crate::project::AssetKind::Video && track.kind == TrackKind::Audio && asset.has_audio_stream) {
            return Err(ModelError::IncompatibleTrackKind);
        }
        let duration = self.out_point - self.in_point;
        if duration <= 0 { return Err(ModelError::InvalidDuration(duration)); }
        check_overlap(project, self.track_id, self.position, self.position + duration, None)?;
        let id = self.created_id.unwrap_or_else(|| project.alloc_clip_id());
        self.created_id = Some(id);
        let clip = Clip::new(id, self.asset_id, self.track_id, self.position, self.in_point, self.out_point);
        project.clips.insert(id, clip);
        if let Some(t) = project.tracks.get_mut(&self.track_id) { t.clips.push(id); }
        sort_track_clips(project, self.track_id);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.created_id {
            project.clips.remove(&id);
            if let Some(t) = project.tracks.get_mut(&self.track_id) { t.clips.retain(|&c| c != id); }
        }
        Ok(())
    }
}

/// Inserts a Video clip AND a linked Audio clip on the matching audio track, grouped together.
#[derive(Debug)]
pub struct InsertLinkedVideoAudioCmd {
    pub asset_id: AssetId,
    pub video_track_id: TrackId,
    pub audio_track_id: TrackId,
    pub position: i64,
    pub in_point: i64,
    pub out_point: i64,
    video_clip_id: Option<ClipId>,
    audio_clip_id: Option<ClipId>,
    group_id: Option<GroupId>,
}
impl InsertLinkedVideoAudioCmd {
    pub fn new(asset_id: AssetId, video_track_id: TrackId, audio_track_id: TrackId, position: i64, in_point: i64, out_point: i64) -> Self {
        Self { asset_id, video_track_id, audio_track_id, position: position.max(0), in_point, out_point, video_clip_id: None, audio_clip_id: None, group_id: None }
    }
}
impl Command for InsertLinkedVideoAudioCmd {
    fn label(&self) -> &str { "Insert Video + Audio" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let duration = self.out_point - self.in_point;
        if duration <= 0 { return Err(ModelError::InvalidDuration(duration)); }
        check_overlap(project, self.video_track_id, self.position, self.position + duration, None)?;
        check_overlap(project, self.audio_track_id, self.position, self.position + duration, None)?;
        let vid = self.video_clip_id.unwrap_or_else(|| project.alloc_clip_id());
        let aid = self.audio_clip_id.unwrap_or_else(|| project.alloc_clip_id());
        let gid = self.group_id.unwrap_or_else(|| project.alloc_group_id());
        self.video_clip_id = Some(vid);
        self.audio_clip_id = Some(aid);
        self.group_id = Some(gid);

        project.clips.insert(vid, Clip::new(vid, self.asset_id, self.video_track_id, self.position, self.in_point, self.out_point));
        project.clips.insert(aid, Clip::new(aid, self.asset_id, self.audio_track_id, self.position, self.in_point, self.out_point));
        if let Some(t) = project.tracks.get_mut(&self.video_track_id) { t.clips.push(vid); }
        if let Some(t) = project.tracks.get_mut(&self.audio_track_id) { t.clips.push(aid); }
        sort_track_clips(project, self.video_track_id);
        sort_track_clips(project, self.audio_track_id);
        let mut set = BTreeSet::new();
        set.insert(vid);
        set.insert(aid);
        project.groups.insert(gid, set);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(gid) = self.group_id { project.groups.remove(&gid); }
        if let Some(vid) = self.video_clip_id {
            project.clips.remove(&vid);
            if let Some(t) = project.tracks.get_mut(&self.video_track_id) { t.clips.retain(|&c| c != vid); }
        }
        if let Some(aid) = self.audio_clip_id {
            project.clips.remove(&aid);
            if let Some(t) = project.tracks.get_mut(&self.audio_track_id) { t.clips.retain(|&c| c != aid); }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct GroupClipsCmd {
    pub clip_ids: BTreeSet<ClipId>,
    assigned_id: Option<GroupId>,
}
impl GroupClipsCmd {
    pub fn new(clip_ids: BTreeSet<ClipId>) -> Self { Self { clip_ids, assigned_id: None } }
}
impl Command for GroupClipsCmd {
    fn label(&self) -> &str { "Group Clips" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if self.clip_ids.len() < 2 { return Ok(()); }
        let gid = self.assigned_id.unwrap_or_else(|| project.alloc_group_id());
        self.assigned_id = Some(gid);
        project.groups.insert(gid, self.clip_ids.clone());
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(gid) = self.assigned_id { project.groups.remove(&gid); }
        Ok(())
    }
}

#[derive(Debug)]
pub struct UngroupClipsCmd {
    pub clip_ids: BTreeSet<ClipId>,
    removed_groups: Vec<(GroupId, BTreeSet<ClipId>)>,
}
impl UngroupClipsCmd {
    pub fn new(clip_ids: BTreeSet<ClipId>) -> Self { Self { clip_ids, removed_groups: Vec::new() } }
}
impl Command for UngroupClipsCmd {
    fn label(&self) -> &str { "Ungroup Clips" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        self.removed_groups.clear();
        let gids: Vec<GroupId> = project.groups.iter()
            .filter(|(_, m)| m.iter().any(|c| self.clip_ids.contains(c)))
            .map(|(&gid, _)| gid)
            .collect();
        for gid in gids {
            if let Some(set) = project.groups.remove(&gid) {
                self.removed_groups.push((gid, set));
            }
        }
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        for (gid, set) in self.removed_groups.clone() {
            project.groups.insert(gid, set);
        }
        Ok(())
    }
}

/// Atomically moves multiple clips AND transitions together (fully undoable).
#[derive(Debug)]
pub struct MoveSelectionCmd {
    pub clip_moves: Vec<(ClipId, TrackId, i64)>,
    pub transition_moves: Vec<(TransitionId, TrackId, i64)>,
    old_clips: Vec<(ClipId, TrackId, i64)>,
    old_transitions: Vec<(TransitionId, TrackId, i64)>,
}
impl MoveSelectionCmd {
    pub fn new(clip_moves: Vec<(ClipId, TrackId, i64)>, transition_moves: Vec<(TransitionId, TrackId, i64)>) -> Self {
        Self { clip_moves, transition_moves, old_clips: Vec::new(), old_transitions: Vec::new() }
    }
}
impl Command for MoveSelectionCmd {
    fn label(&self) -> &str { "Move Selection" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let moving_set: BTreeSet<ClipId> = self.clip_moves.iter().map(|(c, _, _)| *c).collect();
        // Validate all clip moves before mutating
        for &(cid, new_tid, new_pos) in &self.clip_moves {
            let clip = project.clips.get(&cid).ok_or(ModelError::ClipNotFound(cid))?;
            let old_kind = project.tracks.get(&clip.track_id).ok_or(ModelError::TrackNotFound(clip.track_id))?.kind;
            let new_track = project.tracks.get(&new_tid).ok_or(ModelError::TrackNotFound(new_tid))?;
            if old_kind != new_track.kind { return Err(ModelError::IncompatibleTrackKind); }
            if new_track.locked { return Err(ModelError::TrackLocked(new_tid)); }
            let end = new_pos.max(0) + clip.duration();
            for &other_id in &new_track.clips {
                if moving_set.contains(&other_id) { continue; }
                if let Some(other) = project.clips.get(&other_id) {
                    if new_pos.max(0) < other.end_position() && end > other.position {
                        return Err(ModelError::Overlap { track: new_tid, frame: new_pos.max(0) });
                    }
                }
            }
        }
        self.old_clips.clear();
        self.old_transitions.clear();
        let mut affected_tracks = BTreeSet::new();
        for &(cid, new_tid, new_pos) in &self.clip_moves {
            if let Some(c) = project.clips.get(&cid).cloned() {
                self.old_clips.push((cid, c.track_id, c.position));
                affected_tracks.insert(c.track_id);
                affected_tracks.insert(new_tid);
                if c.track_id != new_tid {
                    if let Some(t) = project.tracks.get_mut(&c.track_id) { t.clips.retain(|&x| x != cid); }
                    if let Some(t) = project.tracks.get_mut(&new_tid) { t.clips.push(cid); }
                }
                if let Some(cm) = project.clips.get_mut(&cid) {
                    cm.track_id = new_tid;
                    cm.position = new_pos.max(0);
                }
            }
        }
        for tid in affected_tracks { sort_track_clips(project, tid); }
        for &(trid, new_tid, new_pos) in &self.transition_moves {
            if let Some(tr) = project.transitions.get_mut(&trid) {
                self.old_transitions.push((trid, tr.track_id, tr.position));
                tr.track_id = new_tid;
                tr.position = new_pos.max(0);
            }
        }
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let mut affected_tracks = BTreeSet::new();
        for &(cid, old_tid, old_pos) in &self.old_clips {
            if let Some(c) = project.clips.get(&cid).cloned() {
                affected_tracks.insert(c.track_id);
                affected_tracks.insert(old_tid);
                if c.track_id != old_tid {
                    if let Some(t) = project.tracks.get_mut(&c.track_id) { t.clips.retain(|&x| x != cid); }
                    if let Some(t) = project.tracks.get_mut(&old_tid) { t.clips.push(cid); }
                }
                if let Some(cm) = project.clips.get_mut(&cid) {
                    cm.track_id = old_tid;
                    cm.position = old_pos;
                }
            }
        }
        for tid in affected_tracks { sort_track_clips(project, tid); }
        for &(trid, old_tid, old_pos) in &self.old_transitions {
            if let Some(tr) = project.transitions.get_mut(&trid) {
                tr.track_id = old_tid;
                tr.position = old_pos;
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct MoveClipCmd {
    pub clip_id: ClipId, pub new_track_id: TrackId, pub new_position: i64,
    old_track_id: Option<TrackId>, old_position: Option<i64>,
}
impl MoveClipCmd {
    pub fn new(clip_id: ClipId, new_track_id: TrackId, new_position: i64) -> Self {
        Self { clip_id, new_track_id, new_position: new_position.max(0), old_track_id: None, old_position: None }
    }
}
impl Command for MoveClipCmd {
    fn label(&self) -> &str { "Move Clip" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let clip = project.clips.get(&self.clip_id).cloned().ok_or(ModelError::ClipNotFound(self.clip_id))?;
        let old_track = clip.track_id;
        let old_kind = project.tracks.get(&old_track).ok_or(ModelError::TrackNotFound(old_track))?.kind;
        let new_kind = project.tracks.get(&self.new_track_id).ok_or(ModelError::TrackNotFound(self.new_track_id))?.kind;
        if old_kind != new_kind { return Err(ModelError::IncompatibleTrackKind); }
        check_overlap(project, self.new_track_id, self.new_position, self.new_position + clip.duration(), Some(self.clip_id))?;
        self.old_track_id = Some(old_track);
        self.old_position = Some(clip.position);
        if old_track != self.new_track_id {
            if let Some(t) = project.tracks.get_mut(&old_track) { t.clips.retain(|&c| c != self.clip_id); }
            if let Some(t) = project.tracks.get_mut(&self.new_track_id) { t.clips.push(self.clip_id); }
        }
        if let Some(c) = project.clips.get_mut(&self.clip_id) { c.track_id = self.new_track_id; c.position = self.new_position; }
        sort_track_clips(project, self.new_track_id);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let (Some(old_track), Some(old_pos)) = (self.old_track_id, self.old_position) else { return Ok(()); };
        if old_track != self.new_track_id {
            if let Some(t) = project.tracks.get_mut(&self.new_track_id) { t.clips.retain(|&c| c != self.clip_id); }
            if let Some(t) = project.tracks.get_mut(&old_track) { t.clips.push(self.clip_id); }
        }
        if let Some(c) = project.clips.get_mut(&self.clip_id) { c.track_id = old_track; c.position = old_pos; }
        sort_track_clips(project, old_track);
        Ok(())
    }
}

/// Resizes a clip from its left or right edge (and all grouped partner clips together!).
/// Video/Audio clips hard-clamp to `asset.duration_frames`; Images/Color/Slideshow/Title can extend arbitrarily.
#[derive(Debug)]
pub struct ResizeClipCmd {
    pub clip_id: ClipId,
    pub edge: ResizeEdge,
    pub target_frame: i64,
    snapshots: Vec<Clip>,
}
impl ResizeClipCmd {
    pub fn new(clip_id: ClipId, edge: ResizeEdge, target_frame: i64) -> Self {
        Self { clip_id, edge, target_frame: target_frame.max(0), snapshots: Vec::new() }
    }
}
impl Command for ResizeClipCmd {
    fn label(&self) -> &str { "Resize Clip" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let anchor = project.clips.get(&self.clip_id).cloned().ok_or(ModelError::ClipNotFound(self.clip_id))?;
        let mut group_members = BTreeSet::new();
        group_members.insert(self.clip_id);
        if let Some(gid) = project.group_for_clip(self.clip_id) {
            if let Some(members) = project.groups.get(&gid) {
                group_members.extend(members.iter().copied());
            }
        }

        // Compute desired delta from anchor first (hard-clamped to anchor source duration).
        let anchor_asset = project.assets.get(&anchor.asset_id).ok_or(ModelError::AssetNotFound(anchor.asset_id))?;
        let anchor_unlim = anchor_asset.kind.has_unlimited_duration();
        let anchor_max = anchor_asset.duration_frames.max(1);
        let applied_delta = match self.edge {
            ResizeEdge::Right => {
                let end = self.target_frame.max(anchor.position + 1);
                let desired_out = anchor.in_point + (end - anchor.position);
                let clamped_out = if anchor_unlim { desired_out.max(anchor.in_point + 1) } else { desired_out.clamp(anchor.in_point + 1, anchor_max) };
                clamped_out - anchor.out_point
            }
            ResizeEdge::Left => {
                let max_pos = anchor.end_position() - 1;
                let desired_pos = self.target_frame.clamp(0, max_pos);
                let raw_delta = desired_pos - anchor.position;
                let cand_in = anchor.in_point + raw_delta;
                if anchor_unlim {
                    let clamped_in = cand_in.max(0);
                    clamped_in - anchor.in_point
                } else {
                    let clamped_in = cand_in.clamp(0, anchor.out_point - 1);
                    clamped_in - anchor.in_point
                }
            }
        };

        self.snapshots.clear();
        let mut affected_tracks = BTreeSet::new();
        for cid in group_members {
            let Some(clip) = project.clips.get(&cid).cloned() else { continue; };
            if project.tracks.get(&clip.track_id).map(|t| t.locked).unwrap_or(false) {
                continue;
            }
            let Some(asset) = project.assets.get(&clip.asset_id) else { continue; };
            let unlim = asset.kind.has_unlimited_duration();
            let max_src = asset.duration_frames.max(1);

            let (mut new_pos, mut new_in, mut new_out) = (clip.position, clip.in_point, clip.out_point);
            match self.edge {
                ResizeEdge::Right => {
                    let d = clip.out_point + applied_delta;
                    new_out = if unlim { d.max(clip.in_point + 1) } else { d.clamp(clip.in_point + 1, max_src) };
                }
                ResizeEdge::Left => {
                    let cand_in = clip.in_point + applied_delta;
                    if unlim {
                        new_in = cand_in.max(0);
                        new_pos = (clip.position + (new_in - clip.in_point)).max(0);
                        if new_out <= new_in { new_out = new_in + 1; }
                    } else {
                        new_in = cand_in.clamp(0, clip.out_point - 1);
                        new_pos = (clip.position + (new_in - clip.in_point)).max(0);
                    }
                }
            }
            if check_overlap(project, clip.track_id, new_pos, new_pos + (new_out - new_in), Some(cid)).is_ok() {
                self.snapshots.push(clip.clone());
                affected_tracks.insert(clip.track_id);
                if let Some(c) = project.clips.get_mut(&cid) {
                    c.position = new_pos;
                    c.in_point = new_in;
                    c.out_point = new_out;
                }
            }
        }
        for tid in affected_tracks { sort_track_clips(project, tid); }
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let mut affected_tracks = BTreeSet::new();
        for old in self.snapshots.clone() {
            affected_tracks.insert(old.track_id);
            project.clips.insert(old.id, old);
        }
        for tid in affected_tracks { sort_track_clips(project, tid); }
        Ok(())
    }
}

/// Splits a clip (AND all grouped partner clips spanning `frame`) atomically, preserving group links.
#[derive(Debug)]
pub struct SplitClipCmd {
    pub clip_id: ClipId,
    pub frame: i64,
    left_snapshots: Vec<(ClipId, i64)>,
    created_rights: Vec<(ClipId, TrackId)>,
    created_right_group: Option<GroupId>,
}
impl SplitClipCmd {
    pub fn new(clip_id: ClipId, frame: i64) -> Self {
        Self { clip_id, frame, left_snapshots: Vec::new(), created_rights: Vec::new(), created_right_group: None }
    }
}
impl Command for SplitClipCmd {
    fn label(&self) -> &str { "Split Clip" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let anchor = project.clips.get(&self.clip_id).cloned().ok_or(ModelError::ClipNotFound(self.clip_id))?;
        if self.frame <= anchor.position || self.frame >= anchor.end_position() {
            return Err(ModelError::InvalidSplitPoint(self.frame));
        }

        let mut targets = BTreeSet::new();
        targets.insert(self.clip_id);
        let was_grouped = if let Some(gid) = project.group_for_clip(self.clip_id) {
            if let Some(members) = project.groups.get(&gid) {
                targets.extend(members.iter().copied());
            }
            true
        } else {
            false
        };

        self.left_snapshots.clear();
        self.created_rights.clear();
        let mut right_ids = BTreeSet::new();

        for cid in targets {
            let Some(clip) = project.clips.get(&cid).cloned() else { continue; };
            if self.frame <= clip.position || self.frame >= clip.end_position() { continue; }
            let split_source = clip.in_point + (self.frame - clip.position);
            self.left_snapshots.push((cid, clip.out_point));
            let right_id = project.alloc_clip_id();
            if let Some(left) = project.clips.get_mut(&cid) { left.out_point = split_source; }
            let mut right = Clip::new(right_id, clip.asset_id, clip.track_id, self.frame, split_source, clip.out_point);
            right.effects = clip.effects.clone();
            project.clips.insert(right_id, right);
            if let Some(t) = project.tracks.get_mut(&clip.track_id) { t.clips.push(right_id); }
            sort_track_clips(project, clip.track_id);
            self.created_rights.push((right_id, clip.track_id));
            right_ids.insert(right_id);
        }

        if was_grouped && right_ids.len() >= 2 {
            let rgid = project.alloc_group_id();
            self.created_right_group = Some(rgid);
            project.groups.insert(rgid, right_ids);
        }
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(rgid) = self.created_right_group.take() { project.groups.remove(&rgid); }
        for (rid, tid) in self.created_rights.drain(..) {
            project.clips.remove(&rid);
            if let Some(t) = project.tracks.get_mut(&tid) { t.clips.retain(|&c| c != rid); }
        }
        for (cid, old_out) in self.left_snapshots.drain(..) {
            if let Some(left) = project.clips.get_mut(&cid) { left.out_point = old_out; }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct DeleteClipCmd { pub clip_id: ClipId, removed: Option<Clip> }
impl DeleteClipCmd { pub fn new(clip_id: ClipId) -> Self { Self { clip_id, removed: None } } }
impl Command for DeleteClipCmd {
    fn label(&self) -> &str { "Delete Clip" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let clip = project.clips.get(&self.clip_id).cloned().ok_or(ModelError::ClipNotFound(self.clip_id))?;
        project.clips.remove(&self.clip_id);
        if let Some(t) = project.tracks.get_mut(&clip.track_id) { t.clips.retain(|&c| c != self.clip_id); }
        for members in project.groups.values_mut() { members.remove(&self.clip_id); }
        project.groups.retain(|_, m| m.len() >= 2);
        self.removed = Some(clip);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(clip) = self.removed.clone() {
            let tid = clip.track_id; let cid = clip.id;
            project.clips.insert(cid, clip);
            if let Some(t) = project.tracks.get_mut(&tid) { t.clips.push(cid); }
            sort_track_clips(project, tid);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct AddMarkerCmd { pub frame: i64, pub duration: i64, pub label: String, pub tag: ColorTag, assigned_id: Option<MarkerId> }
impl AddMarkerCmd {
    pub fn new(frame: i64, duration: i64, label: impl Into<String>, tag: ColorTag) -> Self {
        Self { frame: frame.max(0), duration: duration.max(0), label: label.into(), tag, assigned_id: None }
    }
}
impl Command for AddMarkerCmd {
    fn label(&self) -> &str { "Add Marker" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_marker_id());
        self.assigned_id = Some(id);
        project.markers.insert(id, Marker { id, frame: self.frame, duration: self.duration, label: self.label.clone(), tag: self.tag });
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.assigned_id { project.markers.remove(&id); }
        Ok(())
    }
}

#[derive(Debug)]
pub struct AddEffectCmd { pub clip_id: ClipId, pub descriptor_id: String, pub defaults: BTreeMap<String, f64>, assigned_id: Option<EffectId> }
impl AddEffectCmd {
    pub fn new(clip_id: ClipId, descriptor_id: impl Into<String>, defaults: BTreeMap<String, f64>) -> Self {
        Self { clip_id, descriptor_id: descriptor_id.into(), defaults, assigned_id: None }
    }
}
impl Command for AddEffectCmd {
    fn label(&self) -> &str { "Add Effect" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_effect_id());
        self.assigned_id = Some(id);
        let clip = project.clips.get_mut(&self.clip_id).ok_or(ModelError::ClipNotFound(self.clip_id))?;
        clip.effects.items.push(EffectInstance { id, descriptor_id: self.descriptor_id.clone(), enabled: true, params: self.defaults.clone(), keyframes: BTreeMap::new() });
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let (Some(eid), Some(clip)) = (self.assigned_id, project.clips.get_mut(&self.clip_id)) {
            clip.effects.items.retain(|e| e.id != eid);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct RemoveEffectCmd { pub clip_id: ClipId, pub effect_id: EffectId, removed: Option<EffectInstance> }
impl RemoveEffectCmd { pub fn new(clip_id: ClipId, effect_id: EffectId) -> Self { Self { clip_id, effect_id, removed: None } } }
impl Command for RemoveEffectCmd {
    fn label(&self) -> &str { "Remove Effect" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let clip = project.clips.get_mut(&self.clip_id).ok_or(ModelError::ClipNotFound(self.clip_id))?;
        if let Some(pos) = clip.effects.items.iter().position(|e| e.id == self.effect_id) {
            self.removed = Some(clip.effects.items.remove(pos));
            Ok(())
        } else { Err(ModelError::EffectNotFound(self.effect_id)) }
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let (Some(inst), Some(clip)) = (self.removed.clone(), project.clips.get_mut(&self.clip_id)) { clip.effects.items.push(inst); }
        Ok(())
    }
}

#[derive(Debug)]
pub struct AddTransitionCmd { pub kind: TransitionKind, pub track_id: TrackId, pub position: i64, pub duration: i64, pub is_same_track_mix: bool, assigned_id: Option<TransitionId> }
impl AddTransitionCmd {
    pub fn new(kind: TransitionKind, track_id: TrackId, position: i64, duration: i64, is_same_track_mix: bool) -> Self {
        Self { kind, track_id, position: position.max(0), duration: duration.max(1), is_same_track_mix, assigned_id: None }
    }
}
impl Command for AddTransitionCmd {
    fn label(&self) -> &str { "Add Transition" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let id = self.assigned_id.unwrap_or_else(|| project.alloc_transition_id());
        self.assigned_id = Some(id);
        project.transitions.insert(id, Transition { id, kind: self.kind, track_id: self.track_id, position: self.position, duration: self.duration, is_same_track_mix: self.is_same_track_mix });
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(id) = self.assigned_id { project.transitions.remove(&id); }
        Ok(())
    }
}

#[derive(Debug)]
pub struct MoveTransitionCmd { pub transition_id: TransitionId, pub new_track_id: TrackId, pub new_position: i64, old: Option<(TrackId, i64)> }
impl MoveTransitionCmd {
    pub fn new(transition_id: TransitionId, new_track_id: TrackId, new_position: i64) -> Self {
        Self { transition_id, new_track_id, new_position: new_position.max(0), old: None }
    }
}
impl Command for MoveTransitionCmd {
    fn label(&self) -> &str { "Move Transition" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let t = project.transitions.get_mut(&self.transition_id).ok_or(ModelError::TransitionNotFound(self.transition_id))?;
        self.old = Some((t.track_id, t.position));
        t.track_id = self.new_track_id;
        t.position = self.new_position;
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let (Some((tid, p)), Some(t)) = (self.old, project.transitions.get_mut(&self.transition_id)) {
            t.track_id = tid;
            t.position = p;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct ResizeTransitionCmd { pub transition_id: TransitionId, pub new_position: i64, pub new_duration: i64, old: Option<(i64, i64)> }
impl ResizeTransitionCmd {
    pub fn new(transition_id: TransitionId, new_position: i64, new_duration: i64) -> Self {
        Self { transition_id, new_position: new_position.max(0), new_duration: new_duration.max(1), old: None }
    }
}
impl Command for ResizeTransitionCmd {
    fn label(&self) -> &str { "Resize Transition" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let t = project.transitions.get_mut(&self.transition_id).ok_or(ModelError::TransitionNotFound(self.transition_id))?;
        self.old = Some((t.position, t.duration));
        t.position = self.new_position;
        t.duration = self.new_duration;
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let (Some((p, d)), Some(t)) = (self.old, project.transitions.get_mut(&self.transition_id)) {
            t.position = p;
            t.duration = d;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct DeleteTransitionCmd { pub transition_id: TransitionId, removed: Option<Transition> }
impl DeleteTransitionCmd {
    pub fn new(transition_id: TransitionId) -> Self { Self { transition_id, removed: None } }
}
impl Command for DeleteTransitionCmd {
    fn label(&self) -> &str { "Delete Transition" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let t = project.transitions.remove(&self.transition_id).ok_or(ModelError::TransitionNotFound(self.transition_id))?;
        self.removed = Some(t);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(t) = self.removed.clone() {
            project.transitions.insert(t.id, t);
        }
        Ok(())
    }
}


/// Deletes a video or audio track along with its clips, transitions, and mixer strip (undoable).
#[derive(Debug)]
pub struct DeleteTrackCmd {
    pub track_id: TrackId,
    removed_index: Option<usize>,
    removed_track: Option<crate::timeline::Track>,
    removed_clips: Vec<Clip>,
    removed_transitions: Vec<Transition>,
}

impl DeleteTrackCmd {
    pub fn new(track_id: TrackId) -> Self {
        Self {
            track_id,
            removed_index: None,
            removed_track: None,
            removed_clips: Vec::new(),
            removed_transitions: Vec::new(),
        }
    }
}

impl Command for DeleteTrackCmd {
    fn label(&self) -> &str { "Delete Track" }
    fn execute(&mut self, project: &mut Project) -> Result<(), ModelError> {
        let Some(track) = project.tracks.get(&self.track_id) else {
            return Err(ModelError::TrackNotFound(self.track_id));
        };
        let same_kind_count = project.tracks.values().filter(|t| t.kind == track.kind).count();
        if same_kind_count <= 1 {
            return Err(ModelError::TrackLocked(self.track_id));
        }
        let idx = project.track_order.iter().position(|&id| id == self.track_id);
        self.removed_index = idx;
        if let Some(i) = idx { project.track_order.remove(i); }
        let removed_t = project.tracks.remove(&self.track_id).unwrap();
        self.removed_clips.clear();
        for &cid in &removed_t.clips {
            if let Some(c) = project.clips.remove(&cid) {
                for members in project.groups.values_mut() { members.remove(&cid); }
                self.removed_clips.push(c);
            }
        }
        project.groups.retain(|_, m| m.len() >= 2);
        self.removed_transitions.clear();
        let tr_ids: Vec<_> = project.transitions.iter().filter(|(_, tr)| tr.track_id == self.track_id).map(|(&id, _)| id).collect();
        for tid in tr_ids {
            if let Some(tr) = project.transitions.remove(&tid) {
                self.removed_transitions.push(tr);
            }
        }
        self.removed_track = Some(removed_t);
        Ok(())
    }
    fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
        if let Some(t) = self.removed_track.clone() {
            let tid = t.id;
            project.tracks.insert(tid, t);
            let idx = self.removed_index.unwrap_or(project.track_order.len()).min(project.track_order.len());
            project.track_order.insert(idx, tid);
            for c in self.removed_clips.clone() { project.clips.insert(c.id, c); }
            for tr in self.removed_transitions.clone() { project.transitions.insert(tr.id, tr); }
        }
        Ok(())
    }
}
