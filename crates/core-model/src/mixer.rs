//! Phase 4: Audio Mixer state (per-track + Master bus, auto-ducking).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::TrackId;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MixerStrip {
    pub gain_db: f32,
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    pub auto_duck: bool,
}

impl Default for MixerStrip {
    fn default() -> Self {
        Self { gain_db: 0.0, pan: 0.0, muted: false, solo: false, auto_duck: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioMixerState {
    pub master_gain_db: f32,
    pub master_muted: bool,
    pub tracks: BTreeMap<TrackId, MixerStrip>,
}

impl Default for AudioMixerState {
    fn default() -> Self {
        Self { master_gain_db: 0.0, master_muted: false, tracks: BTreeMap::new() }
    }
}

impl AudioMixerState {
    pub fn strip_mut(&mut self, track_id: TrackId) -> &mut MixerStrip {
        self.tracks.entry(track_id).or_default()
    }
}
