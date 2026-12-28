use std::io::Read;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;

use core_model::effects::{ColorGrade, TransitionKind};
use core_model::project::{AssetKind, Project};
use core_model::timeline::{Clip, TrackKind};
use lru::LruCache;

use crate::frame::{DecodedFrame, FrameCache, FrameRequest, PreviewQuality};

/// Persistent sequential FFmpeg pipe reader so continuous video playback doesn't spawn
/// a brand-new `ffmpeg.exe` process for every single frame (20x-50x speedup!).
struct VideoStreamReader {
    path: PathBuf,
    w: u32,
    h: u32,
    next_frame: i64,
    child: Child,
    stdout: ChildStdout,
}

impl VideoStreamReader {
    fn open(path: &Path, start_frame: i64, fps: f64, w: u32, h: u32, hw_accel: bool) -> Option<Self> {
        let secs = (start_frame.max(0) as f64) / fps.max(1.0);
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-v", "error"]);
        if hw_accel {
            cmd.args(["-hwaccel", "auto"]);
        }
        cmd.args(["-threads", "2", "-ss", &format!("{secs:.3}"), "-i"])
            .arg(path)
            .args([
                "-r", &format!("{:.3}", fps.max(1.0)),
                "-sws_flags", "fast_bilinear",
                "-vf", &format!("scale={w}:{h}"),
                "-f", "rawvideo",
                "-pix_fmt", "rgba",
                "-",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().ok()?;
        let stdout = child.stdout.take()?;
        Some(Self {
            path: path.to_path_buf(),
            w,
            h,
            next_frame: start_frame.max(0),
            child,
            stdout,
        })
    }

    fn read_next_frame(&mut self) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; (self.w * self.h * 4) as usize];
        self.stdout.read_exact(&mut buf).ok()?;
        self.next_frame += 1;
        Some(buf)
    }
}

impl Drop for VideoStreamReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct PreviewDecoder {
    cache: FrameCache,
    image_cache: LruCache<(PathBuf, u32, u32), Arc<[u8]>>,
    /// Raw decoded video frames cached before effects so tweaking FX sliders is instant.
    raw_frame_cache: LruCache<(PathBuf, i64, u32, u32), Arc<[u8]>>,
    raw_cache_bytes: usize,
    font_cache: LruCache<PathBuf, Arc<fontdue::Font>>,
    video_stream: Option<VideoStreamReader>,
}

impl PreviewDecoder {
    pub fn new(cache_capacity: usize) -> Self {
        Self {
            cache: FrameCache::new(cache_capacity),
            image_cache: LruCache::new(NonZeroUsize::new(24).unwrap()),
            raw_frame_cache: LruCache::new(NonZeroUsize::new(24).unwrap()),
            raw_cache_bytes: 0,
            font_cache: LruCache::new(NonZeroUsize::new(12).unwrap()),
            video_stream: None,
        }
    }
    pub fn cached_frames(&self) -> usize { self.cache.len() }
    pub fn clear_frame_cache(&mut self) { self.cache.clear(); }

    pub fn decode_frame(&mut self, project: &Project, req: &FrameRequest) -> DecodedFrame {
        if let Some(mut hit) = self.cache.get(req.timeline_frame, req.target_width, req.target_height, req.quality) {
            hit.request_id = req.request_id;
            return hit;
        }

        let w = req.target_width.max(16);
        let h = req.target_height.max(16);

        let layers: Vec<&Clip> = project
            .track_order
            .iter()
            .filter_map(|tid| {
                let track = project.tracks.get(tid)?;
                if track.kind != TrackKind::Video || track.hidden { return None; }
                track.clips.iter().find_map(|cid| {
                    let c = project.clips.get(cid)?;
                    if req.timeline_frame >= c.position && req.timeline_frame < c.end_position() { Some(c) } else { None }
                })
            })
            .collect();

        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = 18; px[1] = 20; px[2] = 26; px[3] = 255;
        }

        let use_proxy = req.quality == PreviewQuality::Draft;
        for &clip in layers.iter().rev() {
            let mut layer = self.render_clip_rgba(project, clip, req.timeline_frame, w, h, use_proxy, req.hw_accel);
            layer = apply_clip_effects_and_transform(layer, w, h, clip, req.timeline_frame);

            let active_tr = project.transitions.values().find(|tr| {
                tr.track_id == clip.track_id
                    && !tr.kind.is_audio()
                    && req.timeline_frame >= tr.position
                    && req.timeline_frame < tr.end_position()
            });

            if let Some(tr) = active_tr {
                let t = ((req.timeline_frame - tr.position) as f32 / tr.duration.max(1) as f32).clamp(0.0, 1.0);
                apply_transition_or_composition(&mut rgba, &layer, w, h, tr.kind, t);
            } else {
                blend_alpha(&mut rgba, &layer);
            }
        }

        if !layers.is_empty() && project.master_grade != ColorGrade::default() {
            let grade = project.master_grade;
            let lift = grade.lift;
            let gain = grade.gain;
            let inv_gamma = 1.0 / grade.gamma.max(0.1);
            let brightness = grade.brightness * 255.0;
            let contrast = grade.contrast;
            let saturation = grade.saturation;
            for px in rgba.chunks_exact_mut(4) {
                let mut r = (px[0] as f32 / 255.0 + lift) * gain;
                let mut g = (px[1] as f32 / 255.0 + lift) * gain;
                let mut b = (px[2] as f32 / 255.0 + lift) * gain;
                r = r.clamp(0.0, 1.0).powf(inv_gamma) * 255.0;
                g = g.clamp(0.0, 1.0).powf(inv_gamma) * 255.0;
                b = b.clamp(0.0, 1.0).powf(inv_gamma) * 255.0;
                r = (r - 128.0) * contrast + 128.0 + brightness;
                g = (g - 128.0) * contrast + 128.0 + brightness;
                b = (b - 128.0) * contrast + 128.0 + brightness;
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                px[0] = (lum + (r - lum) * saturation).clamp(0.0, 255.0) as u8;
                px[1] = (lum + (g - lum) * saturation).clamp(0.0, 255.0) as u8;
                px[2] = (lum + (b - lum) * saturation).clamp(0.0, 255.0) as u8;
            }
        }

        let frame = DecodedFrame { request_id: req.request_id, timeline_frame: req.timeline_frame, width: w, height: h, rgba: Arc::from(rgba) };
        self.cache.put(frame.clone(), req.quality);
        frame
    }

    fn put_raw_frame(&mut self, key: (PathBuf, i64, u32, u32), arc: Arc<[u8]>) {
        const MAX_RAW_BYTES: usize = 96 * 1024 * 1024;
        let add_bytes = arc.len();
        if add_bytes > MAX_RAW_BYTES / 2 {
            self.raw_frame_cache.clear();
            self.raw_cache_bytes = 0;
            return;
        }
        while self.raw_cache_bytes + add_bytes > MAX_RAW_BYTES {
            if let Some((_, evicted)) = self.raw_frame_cache.pop_lru() {
                self.raw_cache_bytes = self.raw_cache_bytes.saturating_sub(evicted.len());
            } else {
                break;
            }
        }
        if let Some(old) = self.raw_frame_cache.put(key, arc) {
            self.raw_cache_bytes = self.raw_cache_bytes.saturating_sub(old.len());
        }
        self.raw_cache_bytes += add_bytes;
    }

    fn load_video_frame_cached(&mut self, path: &Path, src_frame: i64, fps: f64, w: u32, h: u32, hw_accel: bool) -> Option<Arc<[u8]>> {
        let f = src_frame.max(0);
        let key = (path.to_path_buf(), f, w, h);
        if let Some(hit) = self.raw_frame_cache.get(&key) {
            return Some(Arc::clone(hit));
        }
        // Reuse persistent sequential FFmpeg pipe when advancing forward within 8 frames!
        let can_reuse = self.video_stream.as_ref().map(|s| {
            s.path == path && s.w == w && s.h == h && f >= s.next_frame && f <= s.next_frame + 8
        }).unwrap_or(false);
        if !can_reuse {
            self.video_stream = VideoStreamReader::open(path, f, fps, w, h, hw_accel);
        }
        let mut decoded = None;
        if let Some(mut stream) = self.video_stream.take() {
            let mut keep_stream = true;
            while stream.next_frame <= f {
                match stream.read_next_frame() {
                    Some(buf) => {
                        let got_f = stream.next_frame - 1;
                        let arc: Arc<[u8]> = Arc::from(buf);
                        self.put_raw_frame((path.to_path_buf(), got_f, w, h), Arc::clone(&arc));
                        if got_f == f {
                            decoded = Some(arc);
                            break;
                        }
                    }
                    None => {
                        keep_stream = false;
                        break;
                    }
                }
            }
            if keep_stream {
                self.video_stream = Some(stream);
            }
        }
        if decoded.is_some() {
            return decoded;
        }
        // One-shot fallback if stream hit EOF or failed to seek.
        let secs = (f as f64) / fps.max(1.0);
        let buf = extract_video_frame_ffmpeg(path, secs, w, h, hw_accel)?;
        let arc: Arc<[u8]> = Arc::from(buf);
        self.put_raw_frame(key, Arc::clone(&arc));
        Some(arc)
    }

    fn get_or_load_font(&mut self, font_path: Option<&str>) -> Option<Arc<fontdue::Font>> {
        let p = font_path
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .or_else(crate::fonts::default_system_font_path)?;
        if let Some(hit) = self.font_cache.get(&p) {
            return Some(Arc::clone(hit));
        }
        let font = Arc::new(crate::fonts::load_font(Some(&p))?);
        self.font_cache.put(p, Arc::clone(&font));
        Some(font)
    }

    fn render_clip_rgba(&mut self, project: &Project, clip: &Clip, timeline_frame: i64, w: u32, h: u32, use_proxy: bool, hw_accel: bool) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        if let Some(asset) = project.assets.get(&clip.asset_id) {
            let orig_path = project.resolve_asset_path(asset);
            let proxy_path = if use_proxy {
                asset.proxy_path.clone().filter(|p| p.exists())
            } else {
                None
            };
            let src_frame = (clip.in_point + (timeline_frame - clip.position)).max(0);
            let fps = project.profile.fps().max(1.0);
            match asset.kind {
                AssetKind::Image => {
                    if let Some(pp) = &proxy_path {
                        if let Some(buf) = self.load_image_rgba(pp, w, h) {
                            rgba.copy_from_slice(&buf);
                            return rgba;
                        }
                    }
                    if let Some(buf) = self.load_image_rgba(&orig_path, w, h) {
                        rgba.copy_from_slice(&buf);
                        return rgba;
                    }
                }
                AssetKind::Video => {
                    // Try proxy first; if proxy fails (e.g. seek edge), fall back cleanly to original file!
                    if let Some(pp) = &proxy_path {
                        if let Some(buf) = self.load_video_frame_cached(pp, src_frame, fps, w, h, hw_accel) {
                            rgba.copy_from_slice(&buf);
                            return rgba;
                        }
                    }
                    if let Some(buf) = self.load_video_frame_cached(&orig_path, src_frame, fps, w, h, hw_accel) {
                        rgba.copy_from_slice(&buf);
                        return rgba;
                    }
                }
                AssetKind::Title => {
                    if let Some(td) = &asset.title_data {
                        if td.bg_rgba[3] > 0 {
                            let cy = (td.pos_y.clamp(0.05, 0.95) * h as f32) as i32;
                            let half_h = ((td.font_size * 0.45).clamp(10.0, h as f32 * 0.4)) as i32;
                            let y0 = (cy - half_h).max(0) as u32;
                            let y1 = (cy + half_h).min(h as i32).max(0) as u32;
                            let x0 = (w as f32 * 0.10) as u32;
                            let x1 = (w as f32 * 0.90) as u32;
                            for y in y0..y1 {
                                let row = (y * w) as usize;
                                for x in x0..x1 {
                                    let i = (row + x as usize) * 4;
                                    rgba[i] = td.bg_rgba[0];
                                    rgba[i + 1] = td.bg_rgba[1];
                                    rgba[i + 2] = td.bg_rgba[2];
                                    rgba[i + 3] = td.bg_rgba[3];
                                }
                            }
                        }
                        // Rasterize title text directly into the clip RGBA buffer so ALL effects
                        // (blur, color, transform, blend modes, keyframes) affect text in realtime!
                        if let Some(font) = self.get_or_load_font(td.font_path.as_deref()) {
                            let scaled_px = (td.font_size * (h as f32 / project.profile.height.max(1) as f32)).max(10.0);
                            crate::fonts::draw_text_rgba(
                                &mut rgba, w, h, &font, &td.text, scaled_px, td.pos_x, td.pos_y, td.color_rgba,
                            );
                        }
                        return rgba;
                    }
                }
                AssetKind::Color => {
                    if let Some(col) = asset.color_rgba {
                        let bar_x = ((timeline_frame.max(0) as u32) * 7) % w;
                        for y in 0..h {
                            let shade = ((y as f32 / h as f32) * 28.0) as u8;
                            for x in 0..w {
                                let i = ((y * w + x) * 4) as usize;
                                if x.abs_diff(bar_x) < 4 {
                                    rgba[i] = 240; rgba[i + 1] = 245; rgba[i + 2] = 255; rgba[i + 3] = col[3];
                                } else {
                                    rgba[i] = col[0].saturating_sub(shade);
                                    rgba[i + 1] = col[1].saturating_sub(shade);
                                    rgba[i + 2] = col[2].saturating_sub(shade);
                                    rgba[i + 3] = col[3];
                                }
                            }
                        }
                        return rgba;
                    }
                }
                _ => {}
            }
        }
        let seed = (clip.id.0 * 73) as u8;
        let (base_r, base_g, base_b) = (40u8.wrapping_add(seed % 140), 90u8.wrapping_add((seed / 2) % 120), 155u8.wrapping_add((seed / 3) % 85));
        for y in 0..h {
            let shade = ((y as f32 / h as f32) * 28.0) as u8;
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = base_r.saturating_sub(shade);
                rgba[i + 1] = base_g.saturating_sub(shade);
                rgba[i + 2] = base_b.saturating_sub(shade);
                rgba[i + 3] = 255;
            }
        }
        rgba
    }

    fn load_image_rgba(&mut self, path: &Path, w: u32, h: u32) -> Option<Arc<[u8]>> {
        let key = (path.to_path_buf(), w, h);
        if let Some(hit) = self.image_cache.get(&key) { return Some(Arc::clone(hit)); }
        let img = image::open(path).ok()?;
        let resized = img.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8();
        let arc: Arc<[u8]> = Arc::from(resized.into_raw());
        self.image_cache.put(key, Arc::clone(&arc));
        Some(arc)
    }

    pub fn invalidate(&mut self) {
        self.cache.clear();
        self.image_cache.clear();
        self.raw_frame_cache.clear();
        self.raw_cache_bytes = 0;
        self.video_stream = None;
    }
}

#[inline]
fn blend_alpha(dst: &mut [u8], src: &[u8]) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let sa = s[3];
        if sa == 0 { continue; }
        if sa == 255 { d.copy_from_slice(s); continue; }
        let a = sa as f32 / 255.0;
        let ia = 1.0 - a;
        d[0] = (d[0] as f32 * ia + s[0] as f32 * a).clamp(0.0, 255.0) as u8;
        d[1] = (d[1] as f32 * ia + s[1] as f32 * a).clamp(0.0, 255.0) as u8;
        d[2] = (d[2] as f32 * ia + s[2] as f32 * a).clamp(0.0, 255.0) as u8;
        d[3] = 255;
    }
}

#[inline]
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 { return (0.0, 0.0, l); }
    let s = if l > 0.5 { d / (2.0 - max - min).max(1e-5) } else { d / (max + min).max(1e-5) };
    let h = if (max - r).abs() < 1e-5 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, l)
}

#[inline]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 { t += 1.0; }
    if t > 1.0 { t -= 1.0; }
    if t < 1.0 / 6.0 { p + (q - p) * 6.0 * t }
    else if t < 0.5 { q }
    else if t < 2.0 / 3.0 { p + (q - p) * (2.0 / 3.0 - t) * 6.0 }
    else { p }
}

#[inline]
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s < 1e-5 { return (l, l, l); }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    (hue_to_rgb(p, q, h + 1.0 / 3.0), hue_to_rgb(p, q, h), hue_to_rgb(p, q, h - 1.0 / 3.0))
}

#[inline]
fn blend_channel(kind: TransitionKind, a: f32, b: f32) -> f32 {
    match kind {
        TransitionKind::Addition | TransitionKind::AdditionAlpha => (a + b).min(1.0),
        TransitionKind::Burn => if b <= 1e-4 { 0.0 } else { (1.0 - (1.0 - a) / b).clamp(0.0, 1.0) },
        TransitionKind::Darken => a.min(b),
        TransitionKind::Difference => (a - b).abs(),
        TransitionKind::Divide => if b <= 1e-4 { 1.0 } else { (a / b).clamp(0.0, 1.0) },
        TransitionKind::Dodge => if b >= 0.9999 { 1.0 } else { (a / (1.0 - b)).clamp(0.0, 1.0) },
        TransitionKind::GrainExtract => (a - b + 0.5).clamp(0.0, 1.0),
        TransitionKind::GrainMerge => (a + b - 0.5).clamp(0.0, 1.0),
        TransitionKind::Hardlight => if b < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) },
        TransitionKind::Lighten => a.max(b),
        TransitionKind::Multiply => a * b,
        TransitionKind::Overlay => if a < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) },
        TransitionKind::Screen => 1.0 - (1.0 - a) * (1.0 - b),
        TransitionKind::Softlight => {
            if b < 0.5 { 2.0 * a * b + a * a * (1.0 - 2.0 * b) }
            else { 2.0 * a * (1.0 - b) + a.sqrt() * (2.0 * b - 1.0) }
        }
        TransitionKind::Subtract => (a - b).max(0.0),
        _ => b,
    }
}

fn apply_transition_or_composition(dst: &mut [u8], src: &[u8], w: u32, h: u32, kind: TransitionKind, t: f32) {
    match kind {
        TransitionKind::Dissolve => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let a = (s[3] as f32 / 255.0) * t;
                let ia = 1.0 - a;
                d[0] = (d[0] as f32 * ia + s[0] as f32 * a).clamp(0.0, 255.0) as u8;
                d[1] = (d[1] as f32 * ia + s[1] as f32 * a).clamp(0.0, 255.0) as u8;
                d[2] = (d[2] as f32 * ia + s[2] as f32 * a).clamp(0.0, 255.0) as u8;
                d[3] = 255;
            }
        }
        TransitionKind::Luma => {
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let lum = (0.2126 * src[i] as f32 + 0.7152 * src[i + 1] as f32 + 0.0722 * src[i + 2] as f32) / 255.0;
                    let mask = ((t * 1.35 - lum * 0.5) * 4.0).clamp(0.0, 1.0) * (src[i + 3] as f32 / 255.0);
                    let im = 1.0 - mask;
                    dst[i] = (dst[i] as f32 * im + src[i] as f32 * mask).clamp(0.0, 255.0) as u8;
                    dst[i + 1] = (dst[i + 1] as f32 * im + src[i + 1] as f32 * mask).clamp(0.0, 255.0) as u8;
                    dst[i + 2] = (dst[i + 2] as f32 * im + src[i + 2] as f32 * mask).clamp(0.0, 255.0) as u8;
                    dst[i + 3] = 255;
                }
            }
        }
        TransitionKind::AlphaAtop => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let da = d[3] as f32 / 255.0;
                let sa = s[3] as f32 / 255.0;
                if da > 0.01 && sa > 0.01 {
                    let ia = 1.0 - da;
                    d[0] = (s[0] as f32 * ia + d[0] as f32 * da) as u8;
                    d[1] = (s[1] as f32 * ia + d[1] as f32 * da) as u8;
                    d[2] = (s[2] as f32 * ia + d[2] as f32 * da) as u8;
                } else if sa > 0.01 {
                    d.copy_from_slice(s);
                }
                d[3] = (sa * 255.0) as u8;
            }
        }
        TransitionKind::AlphaIn => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let sa = s[3] as f32 / 255.0;
                d[0] = (d[0] as f32 * sa) as u8;
                d[1] = (d[1] as f32 * sa) as u8;
                d[2] = (d[2] as f32 * sa) as u8;
                d[3] = (d[3] as f32 * sa) as u8;
            }
        }
        TransitionKind::AlphaOut => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let inv_sa = 1.0 - (s[3] as f32 / 255.0);
                d[0] = (d[0] as f32 * inv_sa) as u8;
                d[1] = (d[1] as f32 * inv_sa) as u8;
                d[2] = (d[2] as f32 * inv_sa) as u8;
                d[3] = (d[3] as f32 * inv_sa) as u8;
            }
        }
        TransitionKind::AlphaOver => blend_alpha(dst, src),
        TransitionKind::AlphaXor => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let da = d[3] as f32 / 255.0;
                let sa = s[3] as f32 / 255.0;
                let wa = da * (1.0 - sa);
                let wb = sa * (1.0 - da);
                let oa = (wa + wb).clamp(0.0, 1.0);
                if oa > 0.001 {
                    d[0] = ((d[0] as f32 * wa + s[0] as f32 * wb) / oa).clamp(0.0, 255.0) as u8;
                    d[1] = ((d[1] as f32 * wa + s[1] as f32 * wb) / oa).clamp(0.0, 255.0) as u8;
                    d[2] = ((d[2] as f32 * wa + s[2] as f32 * wb) / oa).clamp(0.0, 255.0) as u8;
                } else { d[0] = 0; d[1] = 0; d[2] = 0; }
                d[3] = (oa * 255.0) as u8;
            }
        }
        TransitionKind::ColorOnly | TransitionKind::Hue | TransitionKind::Saturation => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let sa = s[3] as f32 / 255.0;
                if sa <= 0.001 { continue; }
                let (dh, ds, dl) = rgb_to_hsl(d[0] as f32 / 255.0, d[1] as f32 / 255.0, d[2] as f32 / 255.0);
                let (sh, ss, _sl) = rgb_to_hsl(s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0);
                let (rr, gg, bb) = match kind {
                    TransitionKind::ColorOnly => hsl_to_rgb(sh, ss, dl),
                    TransitionKind::Hue => hsl_to_rgb(sh, ds, dl),
                    TransitionKind::Saturation => hsl_to_rgb(dh, ss, dl),
                    _ => unreachable!(),
                };
                let ia = 1.0 - sa;
                d[0] = (d[0] as f32 * ia + rr * 255.0 * sa).clamp(0.0, 255.0) as u8;
                d[1] = (d[1] as f32 * ia + gg * 255.0 * sa).clamp(0.0, 255.0) as u8;
                d[2] = (d[2] as f32 * ia + bb * 255.0 * sa).clamp(0.0, 255.0) as u8;
                d[3] = 255;
            }
        }
        _ => {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                let sa = s[3] as f32 / 255.0;
                if sa <= 0.001 { continue; }
                let (dr, dg, db) = (d[0] as f32 / 255.0, d[1] as f32 / 255.0, d[2] as f32 / 255.0);
                let (sr, sg, sb) = (s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0);
                let ia = 1.0 - sa;
                d[0] = ((dr * ia + blend_channel(kind, dr, sr) * sa) * 255.0).clamp(0.0, 255.0) as u8;
                d[1] = ((dg * ia + blend_channel(kind, dg, sg) * sa) * 255.0).clamp(0.0, 255.0) as u8;
                d[2] = ((db * ia + blend_channel(kind, db, sb) * sa) * 255.0).clamp(0.0, 255.0) as u8;
                d[3] = 255;
            }
        }
    }
}

fn box_blur_fast(rgba: &mut [u8], w: u32, h: u32, radius: usize) {
    let r = radius.clamp(1, 6);
    let src = rgba.to_vec();
    let wi = w as usize;
    let hi = h as usize;
    for y in 0..hi {
        for x in 0..wi {
            let mut sr = 0u32; let mut sg = 0u32; let mut sb = 0u32; let mut cnt = 0u32;
            let x0 = x.saturating_sub(r);
            let x1 = (x + r).min(wi - 1);
            for xx in x0..=x1 {
                let i = (y * wi + xx) * 4;
                sr += src[i] as u32; sg += src[i + 1] as u32; sb += src[i + 2] as u32; cnt += 1;
            }
            let di = (y * wi + x) * 4;
            rgba[di] = (sr / cnt) as u8;
            rgba[di + 1] = (sg / cnt) as u8;
            rgba[di + 2] = (sb / cnt) as u8;
        }
    }
    let tmp = rgba.to_vec();
    for y in 0..hi {
        for x in 0..wi {
            let mut sr = 0u32; let mut sg = 0u32; let mut sb = 0u32; let mut cnt = 0u32;
            let y0 = y.saturating_sub(r);
            let y1 = (y + r).min(hi - 1);
            for yy in y0..=y1 {
                let i = (yy * wi + x) * 4;
                sr += tmp[i] as u32; sg += tmp[i + 1] as u32; sb += tmp[i + 2] as u32; cnt += 1;
            }
            let di = (y * wi + x) * 4;
            rgba[di] = (sr / cnt) as u8;
            rgba[di + 1] = (sg / cnt) as u8;
            rgba[di + 2] = (sb / cnt) as u8;
        }
    }
}

fn apply_clip_effects_and_transform(mut rgba: Vec<u8>, w: u32, h: u32, clip: &Clip, timeline_frame: i64) -> Vec<u8> {
    if !clip.effects.enabled || clip.effects.items.is_empty() { return rgba; }
    let local_f = timeline_frame - clip.position;
    let mut brightness = 0.0_f32;
    let mut contrast = 1.0_f32;
    let mut saturation = 1.0_f32;
    let mut gamma = 1.0_f32;
    let mut r_off = 0.0_f32;
    let mut g_off = 0.0_f32;
    let mut b_off = 0.0_f32;
    let mut chroma: Option<(f32, f32, f32, f32, f32)> = None;
    let mut xform: Option<(f32, f32, f32, f32, f32)> = None;

    for fx in &clip.effects.items {
        if !fx.enabled { continue; }
        match fx.descriptor_id.as_str() {
            "brightness" => brightness += fx.param_at("amount", local_f, 0.0) as f32,
            "exposure" => brightness += fx.param_at("amount", local_f, 0.0) as f32 * 0.25,
            "contrast" => contrast *= fx.param_at("amount", local_f, 1.0) as f32,
            "saturation" => saturation *= fx.param_at("amount", local_f, 1.0) as f32,
            "gamma" => gamma *= (fx.param_at("amount", local_f, 1.0) as f32).max(0.1),
            "greyscale" => saturation *= 1.0 - (fx.param_at("mix", local_f, 1.0) as f32).clamp(0.0, 1.0),
            "color_temperature" => {
                let w_val = fx.param_at("warmth", local_f, 0.0) as f32;
                r_off += w_val * 0.2;
                b_off -= w_val * 0.2;
            }
            "color_balance" => {
                r_off += fx.param_at("r", local_f, 0.0) as f32 * 0.5;
                g_off += fx.param_at("g", local_f, 0.0) as f32 * 0.5;
                b_off += fx.param_at("b", local_f, 0.0) as f32 * 0.5;
            }
            "lift_gamma_gain" => {
                brightness += fx.param_at("lift", local_f, 0.0) as f32;
                gamma *= (fx.param_at("gamma", local_f, 1.0) as f32).max(0.1);
                contrast *= fx.param_at("gain", local_f, 1.0) as f32;
            }
            "invert" => {
                let mix = (fx.param_at("mix", local_f, 1.0) as f32).clamp(0.0, 1.0);
                let im = 1.0 - mix;
                for px in rgba.chunks_exact_mut(4) {
                    px[0] = (px[0] as f32 * im + (255 - px[0]) as f32 * mix) as u8;
                    px[1] = (px[1] as f32 * im + (255 - px[1]) as f32 * mix) as u8;
                    px[2] = (px[2] as f32 * im + (255 - px[2]) as f32 * mix) as u8;
                }
            }
            "sepia" => {
                let amt = (fx.param_at("amount", local_f, 0.85) as f32).clamp(0.0, 1.0);
                let ia = 1.0 - amt;
                for px in rgba.chunks_exact_mut(4) {
                    let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
                    let sr = (r * 0.393 + g * 0.769 + b * 0.189).min(255.0);
                    let sg = (r * 0.349 + g * 0.686 + b * 0.168).min(255.0);
                    let sb = (r * 0.272 + g * 0.534 + b * 0.131).min(255.0);
                    px[0] = (r * ia + sr * amt) as u8;
                    px[1] = (g * ia + sg * amt) as u8;
                    px[2] = (b * ia + sb * amt) as u8;
                }
            }
            "tint0r" => {
                let amt = (fx.param_at("amount", local_f, 0.4) as f32).clamp(0.0, 1.0);
                let tr = fx.param_at("r", local_f, 0.9) as f32 * 255.0;
                let tg = fx.param_at("g", local_f, 0.6) as f32 * 255.0;
                let tb = fx.param_at("b", local_f, 0.2) as f32 * 255.0;
                let ia = 1.0 - amt;
                for px in rgba.chunks_exact_mut(4) {
                    px[0] = (px[0] as f32 * ia + tr * amt) as u8;
                    px[1] = (px[1] as f32 * ia + tg * amt) as u8;
                    px[2] = (px[2] as f32 * ia + tb * amt) as u8;
                }
            }
            "gblur" | "boxblur" | "avgblur" | "smartblur" => {
                let r = fx.param_at("sigma", local_f, fx.param_at("radius", local_f, fx.param_at("size", local_f, 2.0)));
                box_blur_fast(&mut rgba, w, h, r.round() as usize);
            }
            "threshold" => {
                let lvl = fx.param_at("level", local_f, 0.5) as f32 * 255.0;
                for px in rgba.chunks_exact_mut(4) {
                    let lum = 0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32;
                    let v = if lum >= lvl { 255 } else { 0 };
                    px[0] = v; px[1] = v; px[2] = v;
                }
            }
            "posterize" | "cartoon" => {
                let lv = (fx.param_at("levels", local_f, 5.0) as f32).max(2.0);
                let step = 255.0 / (lv - 1.0);
                for px in rgba.chunks_exact_mut(4) {
                    px[0] = ((px[0] as f32 / step).round() * step).clamp(0.0, 255.0) as u8;
                    px[1] = ((px[1] as f32 / step).round() * step).clamp(0.0, 255.0) as u8;
                    px[2] = ((px[2] as f32 / step).round() * step).clamp(0.0, 255.0) as u8;
                }
            }
            "vignette" => {
                let strg = (fx.param_at("strength", local_f, 0.55) as f32).clamp(0.0, 1.0);
                let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
                for y in 0..h {
                    let dy = (y as f32 - cy) / cy;
                    for x in 0..w {
                        let dx = (x as f32 - cx) / cx;
                        let f = (1.0 - (dx * dx + dy * dy) * 0.65 * strg).clamp(0.0, 1.0);
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i] = (rgba[i] as f32 * f) as u8;
                        rgba[i + 1] = (rgba[i + 1] as f32 * f) as u8;
                        rgba[i + 2] = (rgba[i + 2] as f32 * f) as u8;
                    }
                }
            }
            "scanline0r" => {
                let inten = (fx.param_at("intensity", local_f, 0.35) as f32).clamp(0.0, 1.0);
                let mul = 1.0 - inten;
                for y in (1..h).step_by(2) {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i] = (rgba[i] as f32 * mul) as u8;
                        rgba[i + 1] = (rgba[i + 1] as f32 * mul) as u8;
                        rgba[i + 2] = (rgba[i + 2] as f32 * mul) as u8;
                    }
                }
            }
            "letterbox" => {
                let ratio = (fx.param_at("ratio", local_f, 0.12) as f32).clamp(0.0, 0.35);
                let bar = (h as f32 * ratio) as u32;
                for y in 0..bar.min(h) {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i] = 0; rgba[i + 1] = 0; rgba[i + 2] = 0;
                    }
                }
                for y in h.saturating_sub(bar)..h {
                    for x in 0..w {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i] = 0; rgba[i + 1] = 0; rgba[i + 2] = 0;
                    }
                }
            }
            "rgb_split" => {
                let off = (fx.param_at("offset", local_f, 6.0) as i32).clamp(1, 30);
                let src = rgba.clone();
                let wi = w as i32;
                for y in 0..h as i32 {
                    for x in 0..wi {
                        let di = ((y * wi + x) * 4) as usize;
                        let rx = (x - off).clamp(0, wi - 1);
                        let bx = (x + off).clamp(0, wi - 1);
                        rgba[di] = src[((y * wi + rx) * 4) as usize];
                        rgba[di + 2] = src[((y * wi + bx) * 4) as usize + 2];
                    }
                }
            }
            "hflip" => {
                for y in 0..h {
                    for x in 0..(w / 2) {
                        let a = ((y * w + x) * 4) as usize;
                        let b = ((y * w + (w - 1 - x)) * 4) as usize;
                        for c in 0..4 { rgba.swap(a + c, b + c); }
                    }
                }
            }
            "vflip" => {
                for y in 0..(h / 2) {
                    for x in 0..w {
                        let a = ((y * w + x) * 4) as usize;
                        let b = (((h - 1 - y) * w + x) * 4) as usize;
                        for c in 0..4 { rgba.swap(a + c, b + c); }
                    }
                }
            }
            "mirror" => {
                for y in 0..h {
                    for x in (w / 2)..w {
                        let src_x = w - 1 - x;
                        let si = ((y * w + src_x) * 4) as usize;
                        let di = ((y * w + x) * 4) as usize;
                        rgba[di] = rgba[si]; rgba[di + 1] = rgba[si + 1]; rgba[di + 2] = rgba[si + 2];
                    }
                }
            }
            "pixeliz0r" | "obscure" => {
                let bs = (fx.param_at("block", local_f, 8.0) as u32).max(2);
                for y in (0..h).step_by(bs as usize) {
                    for x in (0..w).step_by(bs as usize) {
                        let si = ((y * w + x) * 4) as usize;
                        let (r, g, b) = (rgba[si], rgba[si + 1], rgba[si + 2]);
                        for dy in 0..bs {
                            for dx in 0..bs {
                                if y + dy < h && x + dx < w {
                                    let di = (((y + dy) * w + (x + dx)) * 4) as usize;
                                    rgba[di] = r; rgba[di + 1] = g; rgba[di + 2] = b;
                                }
                            }
                        }
                    }
                }
            }
            "transparency" => {
                let op = (fx.param_at("opacity", local_f, 0.8) as f32).clamp(0.0, 1.0);
                for px in rgba.chunks_exact_mut(4) { px[3] = (px[3] as f32 * op) as u8; }
            }
            "fade_in" => {
                let dur = (fx.param_at("frames", local_f, 25.0) as f32).max(1.0);
                if (local_f as f32) < dur {
                    let f = (local_f.max(0) as f32 / dur).clamp(0.0, 1.0);
                    for px in rgba.chunks_exact_mut(4) {
                        px[0] = (px[0] as f32 * f) as u8; px[1] = (px[1] as f32 * f) as u8; px[2] = (px[2] as f32 * f) as u8;
                    }
                }
            }
            "fade_out" => {
                let dur = (fx.param_at("frames", local_f, 25.0) as f32).max(1.0);
                let rem = (clip.duration() - local_f).max(0) as f32;
                if rem < dur {
                    let f = (rem / dur).clamp(0.0, 1.0);
                    for px in rgba.chunks_exact_mut(4) {
                        px[0] = (px[0] as f32 * f) as u8; px[1] = (px[1] as f32 * f) as u8; px[2] = (px[2] as f32 * f) as u8;
                    }
                }
            }
            "chroma_key" => {
                chroma = Some((
                    fx.param_at("key_r", local_f, 0.0) as f32,
                    fx.param_at("key_g", local_f, 1.0) as f32,
                    fx.param_at("key_b", local_f, 0.0) as f32,
                    fx.param_at("similarity", local_f, 0.35) as f32,
                    fx.param_at("smoothness", local_f, 0.08) as f32,
                ));
            }
            "transform" => {
                xform = Some((
                    fx.param_at("pos_x", local_f, 0.0) as f32,
                    fx.param_at("pos_y", local_f, 0.0) as f32,
                    (fx.param_at("scale", local_f, 1.0) as f32).max(0.05),
                    fx.param_at("rotation", local_f, 0.0) as f32,
                    (fx.param_at("opacity", local_f, 1.0) as f32).clamp(0.0, 1.0),
                ));
            }
            _ => {}
        }
    }

    let need_color = brightness.abs() > 1e-4
        || (contrast - 1.0).abs() > 1e-4
        || (saturation - 1.0).abs() > 1e-4
        || (gamma - 1.0).abs() > 1e-4
        || r_off.abs() > 1e-4
        || g_off.abs() > 1e-4
        || b_off.abs() > 1e-4
        || chroma.is_some();

    if need_color {
        let inv_g = 1.0 / gamma.max(0.1);
        let b_px = brightness * 255.0;
        for px in rgba.chunks_exact_mut(4) {
            let mut r = px[0] as f32;
            let mut g = px[1] as f32;
            let mut b = px[2] as f32;
            if let Some((kr, kg, kb, sim, smooth)) = chroma {
                let dr = r / 255.0 - kr;
                let dg = g / 255.0 - kg;
                let db = b / 255.0 - kb;
                let dist = (dr * dr + dg * dg + db * db).sqrt();
                if dist < sim { px[3] = 0; }
                else if smooth > 0.0001 && dist < sim + smooth {
                    px[3] = (px[3] as f32 * ((dist - sim) / smooth)).clamp(0.0, 255.0) as u8;
                }
            }
            if (gamma - 1.0).abs() > 1e-4 {
                r = (r / 255.0).powf(inv_g) * 255.0;
                g = (g / 255.0).powf(inv_g) * 255.0;
                b = (b / 255.0).powf(inv_g) * 255.0;
            }
            r = (r - 128.0) * contrast + 128.0 + b_px + r_off * 255.0;
            g = (g - 128.0) * contrast + 128.0 + b_px + g_off * 255.0;
            b = (b - 128.0) * contrast + 128.0 + b_px + b_off * 255.0;
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            px[0] = (lum + (r - lum) * saturation).clamp(0.0, 255.0) as u8;
            px[1] = (lum + (g - lum) * saturation).clamp(0.0, 255.0) as u8;
            px[2] = (lum + (b - lum) * saturation).clamp(0.0, 255.0) as u8;
        }
    }

    if let Some((px_off, py_off, scale, rot_deg, opacity)) = xform {
        let mut out = vec![0u8; (w * h * 4) as usize];
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let tx = px_off * w as f32 * 0.5;
        let ty = py_off * h as f32 * 0.5;
        let rad = -rot_deg.to_radians();
        let (sin_r, cos_r) = rad.sin_cos();
        let inv_s = 1.0 / scale;
        for y in 0..h {
            for x in 0..w {
                let dx = (x as f32 - cx - tx) * inv_s;
                let dy = (y as f32 - cy - ty) * inv_s;
                let sx = dx * cos_r - dy * sin_r + cx;
                let sy = dx * sin_r + dy * cos_r + cy;
                if sx >= 0.0 && sx < (w as f32 - 1.0) && sy >= 0.0 && sy < (h as f32 - 1.0) {
                    let si = ((sy as u32 * w + sx as u32) * 4) as usize;
                    let di = ((y * w + x) * 4) as usize;
                    out[di] = rgba[si];
                    out[di + 1] = rgba[si + 1];
                    out[di + 2] = rgba[si + 2];
                    out[di + 3] = (rgba[si + 3] as f32 * opacity).clamp(0.0, 255.0) as u8;
                }
            }
        }
        return out;
    }
    rgba
}

fn extract_video_frame_ffmpeg(path: &Path, secs: f64, w: u32, h: u32, hw_accel: bool) -> Option<Vec<u8>> {
    if !path.exists() { return None; }
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error"]);
    if hw_accel {
        cmd.args(["-hwaccel", "auto"]);
    }
    let out = cmd
        .args(["-ss", &format!("{secs:.3}"), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-sws_flags", "fast_bilinear", "-vf", &format!("scale={w}:{h}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .output()
        .ok()?;
    let expected = (w * h * 4) as usize;
    if out.status.success() && out.stdout.len() == expected { Some(out.stdout) } else { None }
}
