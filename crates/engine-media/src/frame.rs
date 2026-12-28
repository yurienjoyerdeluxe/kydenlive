use std::num::NonZeroUsize;
use std::sync::Arc;
use lru::LruCache;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreviewQuality { Draft, Full }

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameRequest {
    pub timeline_frame: i64,
    pub target_width: u32,
    pub target_height: u32,
    pub quality: PreviewQuality,
    pub request_id: u64,
    pub invalidate: bool,
    pub hw_accel: bool,
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub request_id: u64,
    pub timeline_frame: i64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

pub struct FrameCache {
    lru: LruCache<(i64, u32, u32, u8), DecodedFrame>,
}

impl FrameCache {
    pub fn new(capacity: usize) -> Self {
        Self { lru: LruCache::new(NonZeroUsize::new(capacity.max(1)).unwrap()) }
    }
    pub fn get(&mut self, frame: i64, width: u32, height: u32, quality: PreviewQuality) -> Option<DecodedFrame> {
        let q = match quality { PreviewQuality::Draft => 0, PreviewQuality::Full => 1 };
        self.lru.get(&(frame, width, height, q)).cloned()
    }
    pub fn put(&mut self, frame: DecodedFrame, quality: PreviewQuality) {
        let q = match quality { PreviewQuality::Draft => 0, PreviewQuality::Full => 1 };
        self.lru.put((frame.timeline_frame, frame.width, frame.height, q), frame);
    }
    pub fn len(&self) -> usize { self.lru.len() }
    pub fn is_empty(&self) -> bool { self.lru.is_empty() }
    pub fn clear(&mut self) { self.lru.clear(); }
}
