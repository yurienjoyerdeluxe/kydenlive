use core_model::project::Project;
use crate::decoder::PreviewDecoder;
use crate::frame::{DecodedFrame, FrameRequest};

pub struct TimelineEvaluator { decoder: PreviewDecoder }
impl TimelineEvaluator {
    pub fn new(cache_frames: usize) -> Self { Self { decoder: PreviewDecoder::new(cache_frames) } }
    pub fn evaluate(&mut self, project: &Project, req: &FrameRequest) -> DecodedFrame {
        if req.invalidate {
            self.decoder.clear_frame_cache();
        }
        self.decoder.decode_frame(project, req)
    }
    pub fn cached_frames(&self) -> usize { self.decoder.cached_frames() }
    pub fn clear_cache(&mut self) { self.decoder.invalidate(); }
}
