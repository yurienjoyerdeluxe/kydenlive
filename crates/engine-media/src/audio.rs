//! Instant low-latency audio playback via in-memory PCM buffers (`rodio` / WASAPI on Windows)
//! decoded once per asset with `ffmpeg`, eliminating subprocess spawn delay completely.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use core_model::id::{AssetId, ClipId};
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};

#[derive(Clone)]
pub struct CachedPcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Arc<Vec<i16>>,
}

/// Zero-copy `rodio::Source` indexing directly into a shared `Arc<Vec<i16>>` buffer
/// so starting/switching audio clips never allocates or copies megabytes on the UI thread.
struct PcmSliceSource {
    samples: Arc<Vec<i16>>,
    idx: usize,
    end: usize,
    channels: u16,
    sample_rate: u32,
}

impl Iterator for PcmSliceSource {
    type Item = i16;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.idx < self.end {
            let s = self.samples[self.idx];
            self.idx += 1;
            Some(s)
        } else {
            None
        }
    }
}

impl Source for PcmSliceSource {
    #[inline]
    fn current_frame_len(&self) -> Option<usize> {
        let ch = self.channels.max(1) as usize;
        Some((self.end.saturating_sub(self.idx)) / ch)
    }

    #[inline]
    fn channels(&self) -> u16 {
        self.channels
    }

    #[inline]
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[inline]
    fn total_duration(&self) -> Option<std::time::Duration> {
        let ch = self.channels.max(1) as usize;
        let frames = (self.end.saturating_sub(self.idx)) / ch;
        Some(std::time::Duration::from_secs_f64(
            frames as f64 / self.sample_rate.max(1) as f64,
        ))
    }
}

pub struct AudioEngine {
    pub playing: bool,
    pub sample_rate: u32,
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
    current_clip_id: Option<ClipId>,
    pcm_cache: BTreeMap<AssetId, CachedPcm>,
}

impl AudioEngine {
    pub fn new(sample_rate: u32) -> Self {
        let (stream, handle) = match OutputStream::try_default() {
            Ok((s, h)) => (Some(s), Some(h)),
            Err(_) => (None, None),
        };
        Self {
            playing: false,
            sample_rate,
            _stream: stream,
            handle,
            sink: None,
            current_clip_id: None,
            pcm_cache: BTreeMap::new(),
        }
    }

    pub fn has_pcm(&self, asset_id: AssetId) -> bool {
        self.pcm_cache.contains_key(&asset_id)
    }

    pub fn insert_pcm(&mut self, asset_id: AssetId, pcm: CachedPcm) {
        self.pcm_cache.insert(asset_id, pcm);
    }

    pub fn remove_pcm(&mut self, asset_id: AssetId) {
        self.pcm_cache.remove(&asset_id);
    }

    pub fn clear_pcm(&mut self) {
        self.stop();
        self.pcm_cache.clear();
    }

    pub fn is_playing_clip(&self, clip_id: ClipId) -> bool {
        self.playing && self.current_clip_id == Some(clip_id)
    }

    /// Starts playing `[offset_secs .. offset_secs + remaining_secs]` instantaneously from RAM.
    pub fn start_clip(
        &mut self,
        asset_id: AssetId,
        clip_id: ClipId,
        path: &Path,
        offset_secs: f64,
        remaining_secs: f64,
        muted: bool,
        gain_db: f32,
    ) {
        self.stop();
        if muted || remaining_secs <= 0.02 {
            return;
        }
        let Some(handle) = self.handle.as_ref() else {
            return;
        };

        // Avoid blocking the UI thread if PCM is still missing during playback;
        // pre-decode runs on import/load. Return cleanly instead of stalling WASAPI.
        if !self.pcm_cache.contains_key(&asset_id) {
            let _ = path;
            return;
        }
        let Some(pcm) = self.pcm_cache.get(&asset_id) else {
            return;
        };

        let ch = pcm.channels as usize;
        let start_frame = (offset_secs.max(0.0) * pcm.sample_rate as f64).round() as usize;
        let len_frames = (remaining_secs.max(0.0) * pcm.sample_rate as f64).round() as usize;
        let start_idx = (start_frame * ch).min(pcm.samples.len());
        let end_idx = ((start_frame + len_frames) * ch).min(pcm.samples.len());
        if end_idx <= start_idx {
            return;
        }

        let linear = 10.0_f32.powf(gain_db / 20.0).clamp(0.0, 2.5);
        if let Ok(sink) = Sink::try_new(handle) {
            let src = PcmSliceSource {
                samples: Arc::clone(&pcm.samples),
                idx: start_idx,
                end: end_idx,
                channels: pcm.channels,
                sample_rate: pcm.sample_rate,
            };
            sink.set_volume(linear);
            sink.append(src);
            sink.play();
            self.sink = Some(sink);
            self.current_clip_id = Some(clip_id);
            self.playing = true;
        }
    }

    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.current_clip_id = None;
        self.playing = false;
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Decodes any audio/video file once into stereo 16-bit PCM in memory via `ffmpeg`.
pub fn decode_audio_pcm(path: &Path, sample_rate: u32) -> Option<CachedPcm> {
    if !path.exists() {
        return None;
    }
    let sr = sample_rate.max(8_000);
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-vn", "-ac", "2", "-ar", &sr.to_string(), "-f", "s16le", "-"])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < 4 {
        return None;
    }
    let mut samples = Vec::with_capacity(out.stdout.len() / 2);
    for chunk in out.stdout.chunks_exact(2) {
        samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    Some(CachedPcm {
        sample_rate: sr,
        channels: 2,
        samples: Arc::new(samples),
    })
}

/// Computes normalized waveform peaks directly from cached PCM (avoids a second ffmpeg call).
pub fn peaks_from_pcm(pcm: &CachedPcm, num_buckets: usize) -> Vec<f32> {
    if num_buckets == 0 || pcm.samples.is_empty() {
        return Vec::new();
    }
    let ch = pcm.channels.max(1) as usize;
    let total_frames = pcm.samples.len() / ch;
    let bucket_size = (total_frames / num_buckets).max(1);
    let mut peaks = Vec::with_capacity(num_buckets);
    for b in 0..num_buckets {
        let start = b * bucket_size * ch;
        let end = ((b + 1) * bucket_size * ch).min(pcm.samples.len());
        let mut max_abs = 0.0_f32;
        for &s in &pcm.samples[start..end] {
            let a = (s as f32 / 32768.0).abs();
            if a > max_abs {
                max_abs = a;
            }
        }
        peaks.push(max_abs.clamp(0.0, 1.0));
    }
    peaks
}

/// Fallback peak extraction if PCM is not cached yet.
pub fn compute_audio_peaks(path: &Path, num_buckets: usize) -> Option<Vec<f32>> {
    let pcm = decode_audio_pcm(path, 8_000)?;
    Some(peaks_from_pcm(&pcm, num_buckets))
}
