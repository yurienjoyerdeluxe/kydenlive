use serde::{Deserialize, Serialize};
use crate::id::{SequenceId, TrackId};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sequence {
    pub id: SequenceId,
    pub name: String,
    pub track_order: Vec<TrackId>,
    pub zone_in: i64,
    pub zone_out: i64,
}
