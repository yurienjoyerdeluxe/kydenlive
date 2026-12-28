//! Phase 4: Histogram & RGB Parade computation from the active RGBA8 preview frame.

#[derive(Debug, Clone)]
pub struct ScopeData {
    pub hist_r: [u32; 64],
    pub hist_g: [u32; 64],
    pub hist_b: [u32; 64],
    pub peak: u32,
}

impl Default for ScopeData {
    fn default() -> Self {
        Self { hist_r: [0; 64], hist_g: [0; 64], hist_b: [0; 64], peak: 1 }
    }
}

pub fn compute_histogram(rgba: &[u8]) -> ScopeData {
    let mut s = ScopeData::default();
    let total_px = rgba.len() / 4;
    let stride = (total_px / 80_000).max(1);
    for px in rgba.chunks_exact(4).step_by(stride) {
        let br = (px[0] as usize) / 4;
        let bg = (px[1] as usize) / 4;
        let bb = (px[2] as usize) / 4;
        s.hist_r[br] += 1;
        s.hist_g[bg] += 1;
        s.hist_b[bb] += 1;
    }
    let mut peak = 1u32;
    for i in 0..64 {
        peak = peak.max(s.hist_r[i]).max(s.hist_g[i]).max(s.hist_b[i]);
    }
    s.peak = peak;
    s
}
