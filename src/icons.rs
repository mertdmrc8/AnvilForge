//! Linear / SF Hairline Precision vektör simge motoru (`egui::Painter`).
//!
//! Tüm araç çubuğu, yan menü, kart ve çekmece simgeleri keskin `1.35px–1.45px`
//! optik kontur ağırlığı, sürekli çoklu çizgi (polyline) geometrisi ve sıfır emoji ile çizilir.

use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Home,
    Apps,
    Clock,
    Settings,
    Search,
    Refresh,
    Folder,
    Pin,
    PinFilled,
    Close,
    ThemeSun,
    ThemeMoon,
    Plus,
    Download,
    Check,
    Bug,
    Feedback,
    Backup,
    Bridge,
    Preview,
    Storage,
    Trash,
    Package,
    ReleaseNotes,
}

pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height()).max(8.0);
    let c = rect.center();
    let u = s / 16.0;
    // Linear / SF Hairline Precision: 1.35px–1.45px optik kontur aralığı
    let sw = (1.40 * u).clamp(1.35, 1.45);
    let st = Stroke::new(sw, color);
    let p = |dx: f32, dy: f32| Pos2::new(c.x + dx * u, c.y + dy * u);

    match icon {
        Icon::Home => {
            // Çatı + duvarlar tek sürekli kontur
            painter.add(Shape::line(
                vec![
                    p(-6.0, -0.6),
                    p(0.0, -5.8),
                    p(6.0, -0.6),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![
                    p(-4.6, -1.6),
                    p(-4.6, 5.6),
                    p(4.6, 5.6),
                    p(4.6, -1.6),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![
                    p(-1.6, 5.6),
                    p(-1.6, 1.6),
                    p(1.6, 1.6),
                    p(1.6, 5.6),
                ],
                st,
            ));
        }
        Icon::Apps => {
            // 2×2 Bento kare ızgarası
            let rad = CornerRadius::same((1.6 * u).round().clamp(1.0, 2.0) as u8);
            let cell = 4.6 * u;
            for (gx, gy) in [(-5.4, -5.4), (0.8, -5.4), (-5.4, 0.8), (0.8, 0.8)] {
                let r = Rect::from_min_size(p(gx, gy), Vec2::splat(cell));
                painter.rect_stroke(r, rad, st, egui::StrokeKind::Middle);
            }
        }
        Icon::Clock => {
            painter.circle_stroke(c, 5.8 * u, st);
            painter.add(Shape::line(vec![p(0.0, -3.2), p(0.0, 0.0), p(2.6, 1.6)], st));
        }
        Icon::Settings => {
            painter.circle_stroke(c, 2.1 * u, st);
            painter.circle_stroke(c, 4.6 * u, st);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = ang.sin_cos();
                painter.line_segment([p(cs * 4.6, sn * 4.6), p(cs * 6.4, sn * 6.4)], st);
            }
        }
        Icon::Search => {
            let center = p(-1.1, -1.1);
            let r = 4.4 * u;
            painter.circle_stroke(center, r, st);
            let k = std::f32::consts::FRAC_1_SQRT_2;
            painter.line_segment(
                [
                    Pos2::new(center.x + r * k, center.y + r * k),
                    p(5.8, 5.8),
                ],
                st,
            );
        }
        Icon::Refresh => {
            let r = 5.2 * u;
            let start_ang = -0.35_f32;
            let sweep = std::f32::consts::TAU * 0.78;
            let steps = 22usize;
            let pts: Vec<Pos2> = (0..=steps)
                .map(|i| {
                    let a = start_ang + (i as f32 / steps as f32) * sweep;
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            let tip = *pts.last().unwrap_or(&c);
            painter.add(Shape::line(pts, st));
            painter.add(Shape::line(
                vec![
                    Pos2::new(tip.x - 2.8 * u, tip.y - 1.5 * u),
                    tip,
                    Pos2::new(tip.x - 1.8 * u, tip.y + 2.4 * u),
                ],
                st,
            ));
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    p(-6.0, -4.8),
                    p(-1.4, -4.8),
                    p(0.2, -2.8),
                    p(6.0, -2.8),
                    p(6.0, 5.2),
                    p(-6.0, 5.2),
                ],
                st,
            ));
        }
        Icon::Pin => {
            painter.line_segment([p(-3.2, -5.2), p(3.2, -5.2)], st);
            painter.add(Shape::line(
                vec![p(-2.2, -5.2), p(-2.2, 0.8), p(2.2, 0.8), p(2.2, -5.2)],
                st,
            ));
            painter.line_segment([p(-4.4, 0.8), p(4.4, 0.8)], st);
            painter.line_segment([p(0.0, 0.8), p(0.0, 6.0)], st);
        }
        Icon::PinFilled => {
            let body = Rect::from_min_max(p(-2.6, -5.2), p(2.6, 0.9));
            painter.rect_filled(body, CornerRadius::same(1), color);
            painter.line_segment([p(-4.4, 0.9), p(4.4, 0.9)], st);
            painter.line_segment([p(0.0, 0.9), p(0.0, 6.0)], st);
        }
        Icon::Close => {
            painter.line_segment([p(-4.3, -4.3), p(4.3, 4.3)], st);
            painter.line_segment([p(4.3, -4.3), p(-4.3, 4.3)], st);
        }
        Icon::ThemeSun => {
            painter.circle_stroke(c, 2.7 * u, st);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = ang.sin_cos();
                painter.line_segment([p(cs * 4.6, sn * 4.6), p(cs * 6.3, sn * 6.3)], st);
            }
        }
        Icon::ThemeMoon => {
            // Gerçek hilal (dış yay + iç oyuk yay — sıfır sapmalı çember-çember kesişimi)
            let r_out = 5.4 * u;
            let mut pts = Vec::with_capacity(28);
            let a0 = 0.19_f32;
            let a1 = std::f32::consts::TAU - 1.58_f32;
            for i in 0..=16 {
                let t = i as f32 / 16.0;
                let a = a0 + (a1 - a0) * t;
                pts.push(Pos2::new(c.x + a.cos() * r_out, c.y + a.sin() * r_out));
            }
            // İç yay: sağ üstten oyuk
            let ic = p(2.4, -2.0);
            let r_in = 4.2 * u;
            let b0 = std::f32::consts::TAU - 2.20_f32;
            let b1 = 0.81_f32;
            for i in 1..11 {
                let t = i as f32 / 11.0;
                let a = b0 + (b1 - b0) * t;
                pts.push(Pos2::new(ic.x + a.cos() * r_in, ic.y + a.sin() * r_in));
            }
            painter.add(Shape::closed_line(pts, st));
        }
        Icon::Plus => {
            painter.line_segment([p(-4.8, 0.0), p(4.8, 0.0)], st);
            painter.line_segment([p(0.0, -4.8), p(0.0, 4.8)], st);
        }
        Icon::Download => {
            painter.line_segment([p(0.0, -5.4), p(0.0, 2.2)], st);
            painter.add(Shape::line(vec![p(-3.0, -0.8), p(0.0, 2.4), p(3.0, -0.8)], st));
            painter.add(Shape::line(
                vec![p(-5.2, 2.8), p(-5.2, 5.2), p(5.2, 5.2), p(5.2, 2.8)],
                st,
            ));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![p(-4.8, 0.2), p(-1.4, 3.8), p(5.2, -3.6)],
                st,
            ));
        }
        Icon::Bug => {
            let body = Rect::from_min_max(p(-3.2, -2.2), p(3.2, 4.8));
            painter.rect_stroke(body, CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.circle_stroke(p(0.0, -3.8), 1.7 * u, st);
            painter.line_segment([p(-1.2, -5.2), p(-2.8, -6.4)], st);
            painter.line_segment([p(1.2, -5.2), p(2.8, -6.4)], st);
            painter.line_segment([p(-3.2, -0.4), p(-5.6, -1.4)], st);
            painter.line_segment([p(3.2, -0.4), p(5.6, -1.4)], st);
            painter.line_segment([p(-3.2, 1.5), p(-5.8, 1.5)], st);
            painter.line_segment([p(3.2, 1.5), p(5.8, 1.5)], st);
            painter.line_segment([p(-3.2, 3.5), p(-5.4, 4.8)], st);
            painter.line_segment([p(3.2, 3.5), p(5.4, 4.8)], st);
            painter.line_segment([p(0.0, -2.0), p(0.0, 4.6)], st);
        }
        Icon::Feedback => {
            painter.add(Shape::closed_line(
                vec![
                    p(-5.6, -4.8),
                    p(5.6, -4.8),
                    p(5.6, 2.4),
                    p(0.6, 2.4),
                    p(-3.6, 5.4),
                    p(-2.4, 2.4),
                    p(-5.6, 2.4),
                ],
                st,
            ));
            painter.line_segment([p(-3.0, -2.0), p(3.0, -2.0)], st);
            painter.line_segment([p(-3.0, 0.3), p(1.4, 0.3)], st);
        }
        Icon::Backup => {
            let lid = Rect::from_min_max(p(-5.8, -5.0), p(5.8, -2.0));
            painter.rect_stroke(lid, CornerRadius::same(1), st, egui::StrokeKind::Middle);
            painter.add(Shape::line(
                vec![p(-4.8, -2.0), p(-4.8, 5.0), p(4.8, 5.0), p(4.8, -2.0)],
                st,
            ));
            painter.line_segment([p(-1.8, 1.2), p(1.8, 1.2)], st);
        }
        Icon::Bridge => {
            let left = Rect::from_min_max(p(-6.2, -2.4), p(-0.6, 2.4));
            let right = Rect::from_min_max(p(0.6, -2.4), p(6.2, 2.4));
            painter.rect_stroke(left, CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.rect_stroke(right, CornerRadius::same(3), st, egui::StrokeKind::Middle);
            painter.line_segment([p(-2.2, 0.0), p(2.2, 0.0)], st);
        }
        Icon::Preview => {
            painter.add(Shape::closed_line(
                vec![
                    p(-4.6, -5.6),
                    p(1.8, -5.6),
                    p(4.6, -2.8),
                    p(4.6, 5.6),
                    p(-4.6, 5.6),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![p(1.8, -5.6), p(1.8, -2.8), p(4.6, -2.8)],
                st,
            ));
            painter.line_segment([p(-2.4, -0.4), p(2.4, -0.4)], st);
            painter.line_segment([p(-2.4, 2.0), p(2.4, 2.0)], st);
            painter.line_segment([p(-2.4, 4.0), p(0.8, 4.0)], st);
        }
        Icon::Storage => {
            let drv = Rect::from_min_max(p(-6.0, -3.4), p(6.0, 3.4));
            painter.rect_stroke(drv, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment([p(-3.8, 0.0), p(0.8, 0.0)], st);
            painter.circle_filled(p(3.6, 0.0), (1.1 * u).max(1.1), color);
        }
        Icon::Trash => {
            painter.line_segment([p(-5.4, -3.4), p(5.4, -3.4)], st);
            painter.add(Shape::line(
                vec![p(-2.0, -3.4), p(-2.0, -5.4), p(2.0, -5.4), p(2.0, -3.4)],
                st,
            ));
            painter.add(Shape::line(
                vec![p(-4.2, -3.4), p(-3.6, 5.4), p(3.6, 5.4), p(4.2, -3.4)],
                st,
            ));
            painter.line_segment([p(-1.4, -0.8), p(-1.2, 3.2)], st);
            painter.line_segment([p(1.4, -0.8), p(1.2, 3.2)], st);
        }
        Icon::Package => {
            // 3B izometrik paket kutusu (Yeni Proje Paketi)
            painter.add(Shape::closed_line(
                vec![
                    p(0.0, -5.8),
                    p(5.4, -2.8),
                    p(5.4, 2.8),
                    p(0.0, 5.8),
                    p(-5.4, 2.8),
                    p(-5.4, -2.8),
                ],
                st,
            ));
            painter.add(Shape::line(
                vec![p(-5.4, -2.8), p(0.0, 0.2), p(5.4, -2.8)],
                st,
            ));
            painter.line_segment([p(0.0, 0.2), p(0.0, 5.8)], st);
        }
        Icon::ReleaseNotes => {
            // Sürüm Notları belgesi (satırlar + sağ üst yıldız/nokta)
            let box_r = Rect::from_min_max(p(-5.0, -5.6), p(5.0, 5.6));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            painter.line_segment([p(-2.8, -2.4), p(2.8, -2.4)], st);
            painter.line_segment([p(-2.8, 0.2), p(2.8, 0.2)], st);
            painter.line_segment([p(-2.8, 2.8), p(1.0, 2.8)], st);
        }
    }
}
