//! Color Grading (Lift/Gamma/Gain) & live RGB Histogram, Luma Waveform & Vectorscope.

use core_model::project::Project;
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use engine_media::scopes::ScopeData;
use crate::dispatch::UiCommand;

pub fn show(ui: &mut egui::Ui, project: &mut Project, scope: &ScopeData, out: &mut Vec<UiCommand>) {
    ui.heading("Color Grade & Scopes");
    let g = &mut project.master_grade;
    let mut changed = false;
    changed |= ui.add(egui::Slider::new(&mut g.lift, -5.0..=5.0).text("Lift")).changed();
    changed |= ui.add(egui::Slider::new(&mut g.gamma, 0.05..=30.0).text("Gamma")).changed();
    changed |= ui.add(egui::Slider::new(&mut g.gain, 0.0..=25.0).text("Gain")).changed();
    changed |= ui.add(egui::Slider::new(&mut g.brightness, -5.0..=5.0).text("Brightness")).changed();
    changed |= ui.add(egui::Slider::new(&mut g.contrast, 0.0..=25.0).text("Contrast")).changed();
    changed |= ui.add(egui::Slider::new(&mut g.saturation, 0.0..=25.0).text("Saturation")).changed();
    if ui.button("Reset Grade").on_hover_text("Reset Lift, Gamma, Gain, Brightness, Contrast, and Saturation to defaults").clicked() {
        *g = core_model::effects::ColorGrade::default();
        changed = true;
    }
    if changed { out.push(UiCommand::InvalidatePreview); }

    ui.separator();
    ui.strong("RGB Histogram");
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(180.0), 100.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, Color32::from_rgb(14, 16, 22));
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(56, 62, 74)));
    let peak = scope.peak.max(1) as f32;
    let step_x = rect.width() / 64.0;
    for (bins, col) in [
        (&scope.hist_r, Color32::from_rgba_unmultiplied(235, 70, 70, 170)),
        (&scope.hist_g, Color32::from_rgba_unmultiplied(70, 215, 110, 150)),
        (&scope.hist_b, Color32::from_rgba_unmultiplied(75, 145, 245, 150)),
    ] {
        for i in 0..63 {
            let y0 = rect.bottom() - (bins[i] as f32 / peak) * (rect.height() - 6.0);
            let y1 = rect.bottom() - (bins[i + 1] as f32 / peak) * (rect.height() - 6.0);
            let x0 = rect.left() + i as f32 * step_x;
            let x1 = x0 + step_x;
            painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y1)], Stroke::new(1.5_f32, col));
        }
    }

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.weak("Luma Waveform");
            let (wf, _) = ui.allocate_exact_size(Vec2::new(160.0, 140.0), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(wf, 3.0, Color32::from_rgb(12, 16, 18));
            p.rect_stroke(wf, 3.0, Stroke::new(1.0_f32, Color32::from_rgb(50, 62, 68)));
            // Subtle IRE graticule lines (25%, 50%, 75%)
            for frac in [0.25_f32, 0.50, 0.75] {
                let gy = wf.bottom() - frac * (wf.height() - 6.0) - 3.0;
                p.line_segment(
                    [Pos2::new(wf.left() + 2.0, gy), Pos2::new(wf.right() - 2.0, gy)],
                    Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(90, 110, 120, 90)),
                );
            }
            // Connected waveform trace instead of disconnected peak dots
            let mut prev_pt: Option<Pos2> = None;
            let trace_col = Color32::from_rgba_unmultiplied(110, 240, 175, 220);
            for i in 0..64 {
                let lum = (scope.hist_r[i] as f32 * 0.2126
                    + scope.hist_g[i] as f32 * 0.7152
                    + scope.hist_b[i] as f32 * 0.0722) / peak;
                let x = wf.left() + (i as f32 / 63.0) * (wf.width() - 4.0) + 2.0;
                let y = wf.bottom() - lum.clamp(0.0, 1.0) * (wf.height() - 8.0) - 4.0;
                let cur = Pos2::new(x, y);
                if let Some(prev) = prev_pt {
                    p.line_segment([prev, cur], Stroke::new(1.5_f32, trace_col));
                }
                prev_pt = Some(cur);
            }
        });
        ui.vertical(|ui| {
            ui.weak("Vectorscope");
            let side = 156.0_f32;
            let (vs, _) = ui.allocate_exact_size(Vec2::new(side, side), egui::Sense::hover());
            let p = ui.painter();
            let c = vs.center();
            let rad = side * 0.46;
            p.circle_filled(c, rad, Color32::from_rgb(20, 21, 23));
            p.circle_stroke(c, rad, Stroke::new(1.4_f32, Color32::from_rgb(235, 235, 235)));
            // Subtle crosshair
            p.line_segment(
                [Pos2::new(c.x - rad + 4.0, c.y), Pos2::new(c.x + rad - 4.0, c.y)],
                Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(120, 130, 145, 55)),
            );
            p.line_segment(
                [Pos2::new(c.x, c.y - rad + 4.0), Pos2::new(c.x, c.y + rad - 4.0)],
                Stroke::new(0.6_f32, Color32::from_rgba_unmultiplied(120, 130, 145, 55)),
            );
            // Center target ring + dot
            p.circle_stroke(c, 3.6, Stroke::new(1.0_f32, Color32::from_rgb(235, 235, 235)));
            p.circle_filled(c, 0.9, Color32::from_rgb(235, 235, 235));

            // Standard BT.709 Cb/Cr chroma vector targets: outer 100% ring + inner 75% ring + label
            let targets: [(&str, f32, f32, f32, f32, f32); 6] = [
                ("R",  1.0, 0.0, 0.0, -14.0,  2.0),
                ("Mg", 1.0, 0.0, 1.0,  11.0,  2.0),
                ("B",  0.0, 0.0, 1.0,  12.0,  3.0),
                ("Cy", 0.0, 1.0, 1.0,  12.0, -1.0),
                ("G",  0.0, 1.0, 0.0, -14.0, -1.0),
                ("Yl", 1.0, 1.0, 0.0, -15.0, -1.0),
            ];
            let scale = rad * 1.62;
            let ring_col = Color32::from_rgb(240, 240, 240);
            for (lbl, r, g, b, ox, oy) in targets {
                let cb = -0.1146 * r - 0.3854 * g + 0.5000 * b;
                let cr =  0.5000 * r - 0.4542 * g - 0.0458 * b;
                let pt100 = Pos2::new(c.x + cb * scale, c.y - cr * scale);
                let pt75 = Pos2::new(c.x + cb * scale * 0.72, c.y - cr * scale * 0.72);
                p.circle_stroke(pt100, 3.3, Stroke::new(1.3_f32, ring_col));
                p.circle_stroke(pt75, 2.2, Stroke::new(0.9_f32, Color32::from_rgb(210, 210, 210)));
                p.text(
                    Pos2::new(pt100.x + ox, pt100.y + oy),
                    egui::Align2::CENTER_CENTER,
                    lbl,
                    egui::FontId::proportional(10.0),
                    ring_col,
                );
            }

            // Live frame chroma trace using the same BT.709 Cb/Cr transform
            for i in 0..64 {
                let r = scope.hist_r[i] as f32 / peak;
                let g = scope.hist_g[i] as f32 / peak;
                let b = scope.hist_b[i] as f32 / peak;
                let cb = -0.1146 * r - 0.3854 * g + 0.5000 * b;
                let cr =  0.5000 * r - 0.4542 * g - 0.0458 * b;
                p.circle_filled(
                    Pos2::new(c.x + cb * scale, c.y - cr * scale),
                    1.5,
                    Color32::from_rgba_unmultiplied(150, 225, 255, 165),
                );
            }
        });
    });
}
