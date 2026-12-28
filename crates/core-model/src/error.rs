use thiserror::Error;

use crate::id::{AssetId, ClipId, EffectId, FolderId, GroupId, MarkerId, SequenceId, TrackId, TransitionId};

#[derive(Debug, Error)]
pub enum ModelError {
    #[error("track {0:?} not found")]
    TrackNotFound(TrackId),
    #[error("clip {0:?} not found")]
    ClipNotFound(ClipId),
    #[error("asset {0:?} not found")]
    AssetNotFound(AssetId),
    #[error("folder {0:?} not found")]
    FolderNotFound(FolderId),
    #[error("group {0:?} not found")]
    GroupNotFound(GroupId),
    #[error("marker {0:?} not found")]
    MarkerNotFound(MarkerId),
    #[error("effect {0:?} not found")]
    EffectNotFound(EffectId),
    #[error("transition {0:?} not found")]
    TransitionNotFound(TransitionId),
    #[error("sequence {0:?} not found")]
    SequenceNotFound(SequenceId),
    #[error("track {0:?} is locked")]
    TrackLocked(TrackId),
    #[error("incompatible track kind for asset")]
    IncompatibleTrackKind,
    #[error("clip overlap on track {track:?} at frame {frame}")]
    Overlap { track: TrackId, frame: i64 },
    #[error("split frame {0} is outside clip bounds")]
    InvalidSplitPoint(i64),
    #[error("invalid clip duration ({0} frames)")]
    InvalidDuration(i64),
    #[error("io/serialization error: {0}")]
    Io(String),
}
