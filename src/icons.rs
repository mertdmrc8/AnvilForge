//! Windows 11 `Segoe Fluent Icons` öncelikli, tam piksel hizalı vektör yedekli arayüz simgeleri.

use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Stroke, Vec2};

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
}

fn fluent_glyph(icon: Icon) -> &'static str {
    match icon {
        Icon::Home => "\u{E80F}",
        Icon::Apps => "\u{F0E2}",
        Icon::Clock => "\u{E81C}",
        Icon::Settings => "\u{E713}",
        Icon::Search => "\u{E721}",
        Icon::Refresh => "\u{E72C}",
        Icon::Folder => "\u{E8B7}",
        Icon::Pin => "\u{E718}",
        Icon::PinFilled => "\u{E840}",
        Icon::Close => "\u{E8BB}",
        Icon::ThemeSun => "\u{E706}",
        Icon::ThemeMoon => "\u{E708}",
        Icon::Plus => "\u{E710}",
        Icon::Download => "\u{E896}",
        Icon::Check => "\u{E73E}",
        Icon::Bug => "\u{EBE8}",
        Icon::Feedback => "\u{ED15}",
        Icon::Backup => "\u{E7B8}",
        Icon::Bridge => "\u{E71B}",
        Icon::Preview => "\u{E8A5}",
        Icon::Storage => "\u{EDA2}",
        Icon::Trash => "\u{E74D}",
    }
}

pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = Pos2::new(rect.center().x.round(), rect.center().y.round());

    if crate::fonts::has_fluent_icons(painter.ctx()) {
        let glyph_px = (s * 0.88).round().clamp(11.0, 24.0);
        painter.text(
            c,
            Align2::CENTER_CENTER,
            fluent_glyph(icon),
            FontId::new(glyph_px, FontFamily::Name("fluent_icons".into())),
            color,
        );
        return;
    }

    let u = s / 16.0;
    let st = Stroke::new((1.4 * u).clamp(1.2, 2.0), color);
    let p = |dx: f32, dy: f32| Pos2::new((c.x + dx * u).round() + 0.5, (c.y + dy * u).round() + 0.5);

    match icon {
        Icon::Home => {
            painter.line_segment([p(-6.0, -0.5), p(0.0, -6.0)], st);
            painter.line_segment([p(0.0, -6.0), p(6.0, -0.5)], st);
            painter.line_segment([p(-4.5, -1.5), p(-4.5, 5.5)], st);
            painter.line_segment([p(4.5, -1.5), p(4.5, 5.5)], st);
            painter.line_segment([p(-4.5, 5.5), p(4.5, 5.5)], st);
            let door = Rect::from_min_max(p(-1.5, 1.2), p(1.5, 5.5));
            painter.rect_stroke(door, 0.0, st, egui::StrokeKind::Inside);
        }
        Icon::Apps => {
            for (gx, gy) in [(-5.2, -5.2), (1.0, -5.2), (-5.2, 1.0), (1.0, 1.0)] {
                let r = Rect::from_min_size(p(gx, gy), Vec2::splat(4.4 * u));
                painter.rect_stroke(r, CornerRadius::same(1), st, egui::StrokeKind::Inside);
            }
        }
        Icon::Clock => {
            painter.circle_stroke(c, 5.6 * u, st);
            painter.line_segment([c, p(0.0, -3.2)], st);
            painter.line_segment([c, p(2.6, 1.4)], st);
        }
        Icon::Settings => {
            painter.circle_stroke(c, 2.4 * u, st);
            painter.circle_stroke(c, 5.0 * u, Stroke::new((1.2 * u).clamp(1.0, 1.6), color));
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = ang.sin_cos();
                painter.line_segment(
                    [p(cs * 4.8, sn * 4.8), p(cs * 6.4, sn * 6.4)],
                    Stroke::new((1.5 * u).clamp(1.2, 2.0), color),
                );
            }
        }
        Icon::Search => {
            painter.circle_stroke(p(-1.2, -1.2), 4.2 * u, st);
            painter.line_segment([p(2.0, 2.0), p(5.6, 5.6)], Stroke::new((1.7 * u).clamp(1.3, 2.2), color));
        }
        Icon::Refresh => {
            let r = 4.8 * u;
            let pts: Vec<Pos2> = (0..=18)
                .map(|i| {
                    let a = -0.35 + (i as f32 / 18.0) * (std::f32::consts::TAU * 0.78);
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            if let Some(&end) = pts.last() {
                painter.line_segment([end, Pos2::new(end.x - 3.2 * u, end.y - 1.2 * u)], st);
                painter.line_segment([end, Pos2::new(end.x + 1.2 * u, end.y - 3.2 * u)], st);
            }
        }
        Icon::Folder => {
            let body = Rect::from_min_max(p(-6.0, -2.5), p(6.0, 5.0));
            painter.rect_stroke(body, CornerRadius::same(1), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-6.0, -2.5), p(-6.0, -4.8)], st);
            painter.line_segment([p(-6.0, -4.8), p(-1.2, -4.8)], st);
            painter.line_segment([p(-1.2, -4.8), p(0.4, -2.5)], st);
        }
        Icon::Pin => {
            painter.line_segment([p(-3.2, -5.0), p(3.2, -5.0)], st);
            painter.line_segment([p(-2.2, -5.0), p(-2.2, 0.5)], st);
            painter.line_segment([p(2.2, -5.0), p(2.2, 0.5)], st);
            painter.line_segment([p(-4.2, 0.8), p(4.2, 0.8)], st);
            painter.line_segment([p(0.0, 0.8), p(0.0, 6.0)], st);
        }
        Icon::PinFilled => {
            let body = Rect::from_min_max(p(-2.6, -5.0), p(2.6, 0.8));
            painter.rect_filled(body, CornerRadius::same(1), color);
            painter.line_segment([p(-4.2, 0.8), p(4.2, 0.8)], st);
            painter.line_segment([p(0.0, 0.8), p(0.0, 6.0)], st);
        }
        Icon::Close => {
            painter.line_segment([p(-4.2, -4.2), p(4.2, 4.2)], st);
            painter.line_segment([p(4.2, -4.2), p(-4.2, 4.2)], st);
        }
        Icon::ThemeSun => {
            painter.circle_stroke(c, 2.8 * u, st);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = ang.sin_cos();
                painter.line_segment([p(cs * 4.5, sn * 4.5), p(cs * 6.2, sn * 6.2)], st);
            }
        }
        Icon::ThemeMoon => {
            painter.circle_stroke(p(-0.5, 0.0), 4.8 * u, st);
            painter.line_segment([p(1.5, -3.5), p(0.0, 0.0)], st);
            painter.line_segment([p(0.0, 0.0), p(2.2, 3.6)], st);
        }
        Icon::Plus => {
            painter.line_segment([p(-4.6, 0.0), p(4.6, 0.0)], st);
            painter.line_segment([p(0.0, -4.6), p(0.0, 4.6)], st);
        }
        Icon::Download => {
            painter.line_segment([p(0.0, -5.2), p(0.0, 2.2)], st);
            painter.line_segment([p(-3.2, -0.8), p(0.0, 2.4)], st);
            painter.line_segment([p(3.2, -0.8), p(0.0, 2.4)], st);
            painter.line_segment([p(-5.0, 4.8), p(5.0, 4.8)], st);
        }
        Icon::Check => {
            painter.line_segment([p(-4.6, 0.4), p(-1.4, 3.8)], st);
            painter.line_segment([p(-1.4, 3.8), p(5.0, -3.6)], st);
        }
        Icon::Bug => {
            let body = Rect::from_min_max(p(-3.2, -2.4), p(3.2, 4.6));
            painter.rect_stroke(body, CornerRadius::same(3), st, egui::StrokeKind::Inside);
            painter.circle_stroke(p(0.0, -3.8), 1.8 * u, st);
            painter.line_segment([p(-1.2, -5.2), p(-2.8, -6.4)], st);
            painter.line_segment([p(1.2, -5.2), p(2.8, -6.4)], st);
            painter.line_segment([p(-3.2, -0.6), p(-5.6, -1.6)], st);
            painter.line_segment([p(3.2, -0.6), p(5.6, -1.6)], st);
            painter.line_segment([p(-3.2, 1.4), p(-5.8, 1.4)], st);
            painter.line_segment([p(3.2, 1.4), p(5.8, 1.4)], st);
            painter.line_segment([p(-3.2, 3.4), p(-5.4, 4.8)], st);
            painter.line_segment([p(3.2, 3.4), p(5.4, 4.8)], st);
            painter.line_segment([p(0.0, -2.0), p(0.0, 4.4)], st);
        }
        Icon::Feedback => {
            let box_r = Rect::from_min_max(p(-5.8, -5.0), p(5.8, 2.4));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-2.4, 2.4), p(-4.4, 5.4)], st);
            painter.line_segment([p(-4.4, 5.4), p(0.6, 2.4)], st);
            painter.line_segment([p(-3.2, -2.2), p(3.2, -2.2)], st);
            painter.line_segment([p(-3.2, 0.2), p(1.6, 0.2)], st);
        }
        Icon::Backup => {
            let box_r = Rect::from_min_max(p(-5.4, -4.6), p(5.4, 4.8));
            painter.rect_stroke(box_r, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-5.4, -1.2), p(5.4, -1.2)], st);
            painter.line_segment([p(-2.0, 1.6), p(2.0, 1.6)], st);
        }
        Icon::Bridge => {
            let left = Rect::from_min_max(p(-6.2, -2.4), p(-0.4, 2.4));
            let right = Rect::from_min_max(p(0.4, -2.4), p(6.2, 2.4));
            painter.rect_stroke(left, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.rect_stroke(right, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-2.2, 0.0), p(2.2, 0.0)], st);
        }
        Icon::Preview => {
            let doc = Rect::from_min_max(p(-4.6, -5.6), p(4.6, 5.6));
            painter.rect_stroke(doc, CornerRadius::same(1), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-2.4, -2.2), p(2.4, -2.2)], st);
            painter.line_segment([p(-2.4, 0.4), p(2.4, 0.4)], st);
            painter.line_segment([p(-2.4, 3.0), p(1.0, 3.0)], st);
        }
        Icon::Storage => {
            let drv = Rect::from_min_max(p(-6.0, -3.2), p(6.0, 3.2));
            painter.rect_stroke(drv, CornerRadius::same(2), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-3.8, 0.0), p(0.8, 0.0)], st);
            painter.circle_filled(p(3.6, 0.0), (1.1 * u).max(1.0), color);
        }
        Icon::Trash => {
            painter.line_segment([p(-5.2, -3.6), p(5.2, -3.6)], st);
            painter.line_segment([p(-2.0, -5.4), p(2.0, -5.4)], st);
            let bin = Rect::from_min_max(p(-4.0, -3.4), p(4.0, 5.4));
            painter.rect_stroke(bin, CornerRadius::same(1), st, egui::StrokeKind::Inside);
            painter.line_segment([p(-1.4, -1.2), p(-1.4, 3.4)], st);
            painter.line_segment([p(1.4, -1.2), p(1.4, 3.4)], st);
        }
    }
}
