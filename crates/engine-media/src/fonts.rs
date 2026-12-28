//! System font enumeration & pure-Rust anti-aliased text rasterization (`fontdue`).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFontEntry {
    pub name: String,
    pub path: PathBuf,
}

fn scan_dir(dir: &Path, out: &mut Vec<SystemFontEntry>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return; };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            scan_dir(&p, out);
        } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
            let ext_l = ext.to_ascii_lowercase();
            if matches!(ext_l.as_str(), "ttf" | "otf" | "ttc") {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    out.push(SystemFontEntry { name: stem.to_string(), path: p });
                }
            }
        }
    }
}

/// Scans standard OS and per-user font directories (Windows, Linux, macOS).
pub fn list_system_fonts() -> Vec<SystemFontEntry> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }

    let mut list = Vec::new();
    for d in dirs {
        scan_dir(&d, &mut list);
    }
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    list
}

pub fn default_system_font_path() -> Option<PathBuf> {
    let candidates = [
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ];
    candidates.iter().map(PathBuf::from).find(|p| p.exists())
}

/// Loads a `fontdue::Font` from the chosen path or system default fallback.
pub fn load_font(font_path: Option<&Path>) -> Option<fontdue::Font> {
    let path = font_path
        .filter(|p| p.exists())
        .map(|p| p.to_path_buf())
        .or_else(default_system_font_path)?;
    let bytes = std::fs::read(path).ok()?;
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
}

/// Rasterizes centered text directly onto an RGBA buffer with alpha compositing.
pub fn draw_text_rgba(
    rgba: &mut [u8],
    w: u32,
    h: u32,
    font: &fontdue::Font,
    text: &str,
    font_size_px: f32,
    center_x_norm: f32,
    center_y_norm: f32,
    color: [u8; 4],
) {
    let px = font_size_px.clamp(8.0, 240.0);
    let mut glyphs = Vec::new();
    let mut total_w = 0.0_f32;
    let mut max_h = 0.0_f32;
    for ch in text.chars() {
        let (metrics, bitmap) = font.rasterize(ch, px);
        total_w += metrics.advance_width;
        max_h = max_h.max(metrics.height as f32);
        glyphs.push((metrics, bitmap));
    }
    let start_x = center_x_norm.clamp(0.05, 0.95) * w as f32 - total_w * 0.5;
    let baseline_y = center_y_norm.clamp(0.05, 0.95) * h as f32 + max_h * 0.35;
    let ca = color[3] as f32 / 255.0;
    let mut pen_x = start_x;
    let wi = w as i32;
    let hi = h as i32;

    for (metrics, bitmap) in glyphs {
        let gx = pen_x.round() as i32 + metrics.xmin;
        let gy = baseline_y.round() as i32 - metrics.height as i32 - metrics.ymin;
        for row in 0..metrics.height {
            let py = gy + row as i32;
            if py < 0 || py >= hi { continue; }
            for col in 0..metrics.width {
                let px_x = gx + col as i32;
                if px_x < 0 || px_x >= wi { continue; }
                let cov = bitmap[row * metrics.width + col] as f32 / 255.0;
                let a = (cov * ca).clamp(0.0, 1.0);
                if a <= 0.002 { continue; }
                let di = ((py * wi + px_x) * 4) as usize;
                let ia = 1.0 - a;
                let dst_a = rgba[di + 3] as f32 / 255.0;
                let out_a = (a + dst_a * ia).clamp(0.0, 1.0);
                if out_a > 0.001 {
                    rgba[di] = ((color[0] as f32 * a + rgba[di] as f32 * dst_a * ia) / out_a).clamp(0.0, 255.0) as u8;
                    rgba[di + 1] = ((color[1] as f32 * a + rgba[di + 1] as f32 * dst_a * ia) / out_a).clamp(0.0, 255.0) as u8;
                    rgba[di + 2] = ((color[2] as f32 * a + rgba[di + 2] as f32 * dst_a * ia) / out_a).clamp(0.0, 255.0) as u8;
                    rgba[di + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
        pen_x += metrics.advance_width;
    }
}


/// Renders a live Title Preview RGBA buffer using the exact `fontdue` font selected by the user
/// (cached across frames so typing/dragging inside the Title Preview Window stays responsive).
pub fn render_title_preview_rgba(
    w: u32,
    h: u32,
    text: &str,
    font_path: Option<&Path>,
    font_size_px: f32,
    pos_x_norm: f32,
    pos_y_norm: f32,
    color_rgba: [u8; 4],
    bg_rgba: [u8; 4],
) -> Vec<u8> {
    use std::sync::{Mutex, OnceLock};
    static FONT_CACHE: OnceLock<Mutex<Option<(Option<PathBuf>, fontdue::Font)>>> = OnceLock::new();

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for px in rgba.chunks_exact_mut(4) {
        px[0] = 16;
        px[1] = 18;
        px[2] = 24;
        px[3] = 255;
    }

    if bg_rgba[3] > 0 {
        let cy = (pos_y_norm.clamp(0.05, 0.95) * h as f32) as i32;
        let hh = (font_size_px * 0.65).clamp(14.0, 90.0) as i32;
        let x0 = (w as f32 * 0.08) as usize;
        let x1 = (w as f32 * 0.92) as usize;
        let y0 = (cy - hh).clamp(0, h as i32) as usize;
        let y1 = (cy + hh).clamp(0, h as i32) as usize;
        let ba = bg_rgba[3] as f32 / 255.0;
        let ia = 1.0 - ba;
        for y in y0..y1 {
            for x in x0..x1 {
                let di = (y * w as usize + x) * 4;
                rgba[di] = (bg_rgba[0] as f32 * ba + rgba[di] as f32 * ia) as u8;
                rgba[di + 1] = (bg_rgba[1] as f32 * ba + rgba[di + 1] as f32 * ia) as u8;
                rgba[di + 2] = (bg_rgba[2] as f32 * ba + rgba[di + 2] as f32 * ia) as u8;
            }
        }
    }

    let wanted = font_path.map(|p| p.to_path_buf());
    let cache = FONT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cache.lock() {
        let needs_load = guard.as_ref().map(|(k, _)| k != &wanted).unwrap_or(true);
        if needs_load {
            if let Some(font) = load_font(wanted.as_deref()) {
                *guard = Some((wanted, font));
            }
        }
        if let Some((_, font)) = guard.as_ref() {
            draw_text_rgba(&mut rgba, w, h, font, text, font_size_px, pos_x_norm, pos_y_norm, color_rgba);
        }
    }
    rgba
}
