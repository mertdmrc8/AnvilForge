//! Anvil Forge — Obsidian Bento Studio (Koyu & Açık) ve 5 ortak Anvil teması
//! tasarım jetonları (AnvilGrid, AnvilWrite & AnvilPress ile uyumlu).

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, Style, Ui,
    Vec2, Visuals,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    Dark,
    DarkGray,
    #[serde(alias = "Colorful")]
    Light,
    White,
    Midnight,
}

impl ThemeMode {
    pub const ALL: &'static [ThemeMode] = &[
        ThemeMode::Dark,
        ThemeMode::DarkGray,
        ThemeMode::Light,
        ThemeMode::White,
        ThemeMode::Midnight,
    ];

    pub fn label_tr(self) -> &'static str {
        match self {
            Self::Dark => "Koyu",
            Self::DarkGray => "Koyu Gri",
            Self::Light => "Açık",
            Self::White => "Beyaz",
            Self::Midnight => "Renkli (Gece Mavisi)",
        }
    }

    pub fn desc_tr(self) -> &'static str {
        match self {
            Self::Dark => "Derin obsidian yüzeyler, 1px hairline çerçeve ve kehribar vurgular",
            Self::DarkGray => "Koyu Gri — göz yormayan nötr grafit Bento yüzeyler",
            Self::Light => "Aydınlık alabaster tuval, net beyaz kartlar ve kor turuncusu vurgular",
            Self::White => "Beyaz — ultra sade ve minimalist açık Bento tema",
            Self::Midnight => "Renkli — derin lacivert-slate Bento yüzeyler ve kor kehribar vurgular",
        }
    }

    pub fn short_label_tr(self) -> &'static str {
        match self {
            Self::Dark => "Koyu",
            Self::DarkGray => "Koyu Gri",
            Self::Light => "Açık",
            Self::White => "Beyaz",
            Self::Midnight => "Renkli",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::DarkGray,
            Self::DarkGray => Self::Light,
            Self::Light => Self::White,
            Self::White => Self::Midnight,
            Self::Midnight => Self::Dark,
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::DarkGray | Self::Midnight)
    }

    pub fn has_light_title_bar(self) -> bool {
        matches!(self, Self::Light | Self::White)
    }

    /// JSON `"theme"` alanı için exact serde enum adı (`AnvilGrid` ve `AnvilWrite` ile birebir).
    pub fn serde_name(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::DarkGray => "DarkGray",
            Self::Light => "Light",
            Self::White => "White",
            Self::Midnight => "Midnight",
        }
    }

    pub fn window_titlebar_colors(self) -> ([u8; 3], [u8; 3], [u8; 3], bool) {
        let pal = ForgePalette::for_mode(self);
        let dark_caption = !self.has_light_title_bar();
        let text = if dark_caption {
            if pal.dark {
                pal.text_primary
            } else {
                Color32::WHITE
            }
        } else {
            pal.text_primary
        };
        (
            [pal.title_bg.r(), pal.title_bg.g(), pal.title_bg.b()],
            [text.r(), text.g(), text.b()],
            [pal.border.r(), pal.border.g(), pal.border.b()],
            dark_caption,
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ForgePalette {
    pub dark: bool,
    /// Anvil Forge imza vurgu rengi
    pub accent: Color32,
    pub accent_bright: Color32,
    /// Uygulama marka renkleri
    pub grid_green: Color32,
    pub grid_green_bright: Color32,
    pub write_blue: Color32,
    pub write_blue_bright: Color32,
    pub press_violet: Color32,
    pub press_violet_bright: Color32,
    pub danger_red: Color32,

    pub title_bg: Color32,
    pub sidebar_bg: Color32,
    pub canvas_bg: Color32,
    pub card_bg: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub btn_hover_bg: Color32,
    pub btn_active_bg: Color32,

    pub input_bg: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub icon_stroke: Color32,
}

impl ForgePalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::DarkGray => Self::dark_gray(),
            ThemeMode::Light => Self::light(),
            ThemeMode::White => Self::white(),
            ThemeMode::Midnight => Self::midnight(),
        }
    }

    /// Obsidian Bento Studio — Koyu
    pub fn dark() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(245, 158, 11),        // #F59E0B Forge Accent
            accent_bright: Color32::from_rgb(245, 158, 11), // #F59E0B
            grid_green: Color32::from_rgb(16, 185, 129),    // #10B981 Grid
            grid_green_bright: Color32::from_rgb(52, 211, 153),
            write_blue: Color32::from_rgb(59, 130, 246),    // #3B82F6 Write
            write_blue_bright: Color32::from_rgb(96, 165, 250),
            press_violet: Color32::from_rgb(139, 92, 246),  // #8B5CF6 Press
            press_violet_bright: Color32::from_rgb(167, 139, 250),
            danger_red: Color32::from_rgb(239, 68, 68),

            title_bg: Color32::from_rgb(18, 22, 32),        // #121620
            sidebar_bg: Color32::from_rgb(18, 22, 32),      // #121620
            canvas_bg: Color32::from_rgb(14, 17, 23),       // #0E1117
            card_bg: Color32::from_rgb(21, 26, 37),         // #151A25
            border: Color32::from_rgb(38, 48, 68),          // #263044
            divider: Color32::from_rgb(31, 39, 56),         // #1F2738
            btn_hover_bg: Color32::from_rgb(34, 41, 58),    // #22293A
            btn_active_bg: Color32::from_rgb(52, 43, 29),

            input_bg: Color32::from_rgb(26, 32, 46),        // #1A202E
            text_primary: Color32::from_rgb(241, 245, 249), // #F1F5F9
            text_muted: Color32::from_rgb(139, 149, 167),   // #8B95A7
            icon_stroke: Color32::from_rgb(154, 164, 184),  // #9AA4B8
        }
    }

    pub fn dark_gray() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(245, 158, 11),
            accent_bright: Color32::from_rgb(251, 191, 36),
            grid_green: Color32::from_rgb(16, 185, 129),
            grid_green_bright: Color32::from_rgb(52, 211, 153),
            write_blue: Color32::from_rgb(59, 130, 246),
            write_blue_bright: Color32::from_rgb(96, 165, 250),
            press_violet: Color32::from_rgb(139, 92, 246),
            press_violet_bright: Color32::from_rgb(167, 139, 250),
            danger_red: Color32::from_rgb(239, 68, 68),

            title_bg: Color32::from_rgb(34, 38, 46),
            sidebar_bg: Color32::from_rgb(36, 40, 48),
            canvas_bg: Color32::from_rgb(28, 32, 39),
            card_bg: Color32::from_rgb(43, 48, 58),
            border: Color32::from_rgb(66, 74, 88),
            divider: Color32::from_rgb(56, 63, 76),
            btn_hover_bg: Color32::from_rgb(58, 65, 78),
            btn_active_bg: Color32::from_rgb(72, 58, 36),

            input_bg: Color32::from_rgb(34, 39, 48),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_muted: Color32::from_rgb(166, 175, 190),
            icon_stroke: Color32::from_rgb(162, 172, 190),
        }
    }

    /// Alabaster Bento Studio — Açık
    pub fn light() -> Self {
        Self {
            dark: false,
            accent: Color32::from_rgb(234, 88, 12),         // #EA580C Forge Accent
            accent_bright: Color32::from_rgb(234, 88, 12),  // #EA580C
            grid_green: Color32::from_rgb(5, 150, 105),     // #059669 Grid
            grid_green_bright: Color32::from_rgb(5, 150, 105),
            write_blue: Color32::from_rgb(37, 99, 235),     // #2563EB Write
            write_blue_bright: Color32::from_rgb(37, 99, 235),
            press_violet: Color32::from_rgb(124, 58, 237),  // #7C3AED Press
            press_violet_bright: Color32::from_rgb(124, 58, 237),
            danger_red: Color32::from_rgb(220, 38, 38),

            title_bg: Color32::from_rgb(248, 250, 252),     // #F8FAFC
            sidebar_bg: Color32::from_rgb(248, 250, 252),   // #F8FAFC
            canvas_bg: Color32::from_rgb(241, 245, 249),    // #F1F5F9
            card_bg: Color32::from_rgb(255, 255, 255),      // #FFFFFF
            border: Color32::from_rgb(216, 224, 236),       // #D8E0EC
            divider: Color32::from_rgb(226, 232, 240),      // #E2E8F0
            btn_hover_bg: Color32::from_rgb(233, 239, 247), // #E9EFF7
            btn_active_bg: Color32::from_rgb(252, 232, 219),

            input_bg: Color32::from_rgb(244, 247, 251),     // #F4F7FB
            text_primary: Color32::from_rgb(15, 23, 42),    // #0F172A
            text_muted: Color32::from_rgb(71, 85, 105),     // #475569
            icon_stroke: Color32::from_rgb(71, 85, 105),    // #475569
        }
    }

    pub fn white() -> Self {
        Self {
            dark: false,
            accent: Color32::from_rgb(234, 88, 12),
            accent_bright: Color32::from_rgb(234, 88, 12),
            grid_green: Color32::from_rgb(5, 150, 105),
            grid_green_bright: Color32::from_rgb(5, 150, 105),
            write_blue: Color32::from_rgb(37, 99, 235),
            write_blue_bright: Color32::from_rgb(37, 99, 235),
            press_violet: Color32::from_rgb(124, 58, 237),
            press_violet_bright: Color32::from_rgb(124, 58, 237),
            danger_red: Color32::from_rgb(220, 38, 38),

            title_bg: Color32::from_rgb(252, 253, 254),
            sidebar_bg: Color32::from_rgb(252, 253, 254),
            canvas_bg: Color32::from_rgb(248, 250, 252),
            card_bg: Color32::WHITE,
            border: Color32::from_rgb(222, 228, 238),
            divider: Color32::from_rgb(232, 237, 244),
            btn_hover_bg: Color32::from_rgb(241, 245, 249),
            btn_active_bg: Color32::from_rgb(253, 236, 224),

            input_bg: Color32::from_rgb(248, 250, 252),
            text_primary: Color32::from_rgb(15, 23, 42),
            text_muted: Color32::from_rgb(71, 85, 105),
            icon_stroke: Color32::from_rgb(71, 85, 105),
        }
    }

    pub fn midnight() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(245, 158, 11),
            accent_bright: Color32::from_rgb(251, 191, 36),
            grid_green: Color32::from_rgb(16, 185, 129),
            grid_green_bright: Color32::from_rgb(52, 211, 153),
            write_blue: Color32::from_rgb(59, 130, 246),
            write_blue_bright: Color32::from_rgb(96, 165, 250),
            press_violet: Color32::from_rgb(139, 92, 246),
            press_violet_bright: Color32::from_rgb(167, 139, 250),
            danger_red: Color32::from_rgb(244, 63, 94),

            title_bg: Color32::from_rgb(13, 21, 38),
            sidebar_bg: Color32::from_rgb(15, 24, 44),
            canvas_bg: Color32::from_rgb(10, 16, 31),
            card_bg: Color32::from_rgb(19, 30, 52),
            border: Color32::from_rgb(41, 58, 90),
            divider: Color32::from_rgb(31, 46, 74),
            btn_hover_bg: Color32::from_rgb(30, 46, 76),
            btn_active_bg: Color32::from_rgb(54, 46, 34),

            input_bg: Color32::from_rgb(22, 35, 60),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_muted: Color32::from_rgb(148, 165, 190),
            icon_stroke: Color32::from_rgb(154, 168, 194),
        }
    }

    /// Aktif yan menü / satır hapı için ince ~%14 opaklıklı vurgu dolgusu.
    pub fn active_pill_fill(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), 36)
    }

    /// Aktif yan menü / satır hapı için ~%50 opaklıklı ince 1px vurgu kenarlığı.
    pub fn active_pill_border(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), 128)
    }

    /// Hover durumunda simge parlaklığı (koyuda `#F1F5F9`, açıkta `#0F172A`).
    pub fn icon_hover(&self) -> Color32 {
        self.text_primary
    }

    /// Tüm 5 temada aktif yan menü, bağlantı ve vurgu metinleri için WCAG AA (>= 4.5:1) rengi.
    pub fn accent_text(&self) -> Color32 {
        if self.dark {
            self.accent_bright
        } else {
            Color32::from_rgb(154, 52, 18)
        }
    }

    /// Tüm 5 temada yeşil durum rozetleri için WCAG AA (>= 4.5:1) ön plan rengi.
    pub fn success_text(&self) -> Color32 {
        if self.dark {
            self.grid_green_bright
        } else {
            Color32::from_rgb(6, 95, 70)
        }
    }

    /// Tüm 5 temada mavi bilgi / şablon / indirme rozetleri için WCAG AA (>= 4.5:1) ön plan rengi.
    pub fn info_text(&self) -> Color32 {
        if self.dark {
            self.write_blue_bright
        } else {
            Color32::from_rgb(29, 78, 216)
        }
    }

    /// Tüm 5 temada tehlike düğmeleri ve hata rozetleri için WCAG AA (>= 4.5:1) ön plan rengi.
    pub fn danger_text(&self) -> Color32 {
        if self.dark {
            Color32::from_rgb(252, 165, 165)
        } else {
            Color32::from_rgb(185, 28, 28)
        }
    }
}

fn relative_luminance(c: Color32) -> f32 {
    let lin = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// İki sRGB rengi arasındaki WCAG 2.1 kontrast oranını (`1.0..=21.0`) hesaplar.
pub fn wcag_contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Dolgu rengi üzerinde WCAG 2.1 AA (`>= 4.5:1`) kontrastını tüm renk uzayında matematiksel
/// olarak garanti eden en yüksek kontrastlı ön plan rengini seçer (`#0E1117` koyu mürekkep,
/// `#000000` derin siyah veya `#FFFFFF` net beyaz).
pub fn readable_on(bg: Color32) -> Color32 {
    const DARK_INK: Color32 = Color32::from_rgb(14, 17, 23);
    let c_white = wcag_contrast_ratio(bg, Color32::WHITE);
    let c_dark = wcag_contrast_ratio(bg, DARK_INK);
    if c_dark >= c_white {
        if c_dark >= 4.5 {
            DARK_INK
        } else {
            Color32::BLACK
        }
    } else if c_white >= 4.5 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size.round(), FontFamily::Name("semibold".into()))
}

pub fn regular_font(size: f32) -> FontId {
    FontId::new(size.round(), FontFamily::Proportional)
}

pub fn apply_forge_theme(ctx: &egui::Context, mode: ThemeMode) {
    let pal = ForgePalette::for_mode(mode);
    let mut style = Style::default();
    let mut visuals = if pal.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = pal.canvas_bg;
    visuals.window_fill = pal.card_bg;
    visuals.extreme_bg_color = pal.input_bg;
    visuals.faint_bg_color = pal.sidebar_bg;
    visuals.selection.bg_fill = pal.btn_active_bg;
    visuals.selection.stroke = Stroke::new(
        1.0_f32,
        if pal.dark {
            pal.accent_bright
        } else {
            Color32::from_rgb(154, 52, 18)
        },
    );

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = pal.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = pal.input_bg;
    visuals.widgets.inactive.weak_bg_fill = pal.input_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = pal.btn_hover_bg;
    visuals.widgets.hovered.weak_bg_fill = pal.btn_hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = pal.btn_active_bg;
    visuals.widgets.active.weak_bg_fill = pal.btn_active_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.widgets.open.bg_fill = pal.btn_hover_bg;
    visuals.widgets.open.weak_bg_fill = pal.btn_hover_bg;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);

    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    ctx.set_style(style);
}

pub fn fluent_primary_btn_colored(
    ui: &mut Ui,
    bg: Color32,
    label: &str,
    min_w: f32,
) -> Response {
    let enabled = ui.is_enabled();
    let font = bold_font(12.0);
    let fg_base = readable_on(bg);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), fg_base);
    let w = (galley.size().x + 24.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let dark = ui.visuals().dark_mode;
    let fill = if !enabled {
        let (sr, sg, sb): (f32, f32, f32) = if dark {
            (30.0, 36.0, 48.0)
        } else {
            (226.0, 232.0, 240.0)
        };
        let r = (bg.r() as f32 * 0.30 + sr * 0.70).round().clamp(0.0, 255.0) as u8;
        let g = (bg.g() as f32 * 0.30 + sg * 0.70).round().clamp(0.0, 255.0) as u8;
        let b = (bg.b() as f32 * 0.30 + sb * 0.70).round().clamp(0.0, 255.0) as u8;
        Color32::from_rgb(r, g, b)
    } else if resp.is_pointer_button_down_on() {
        let factor = if fg_base == Color32::WHITE { 0.82 } else { 0.94 };
        Color32::from_rgb(
            (bg.r() as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (bg.g() as f32 * factor).round().clamp(0.0, 255.0) as u8,
            (bg.b() as f32 * factor).round().clamp(0.0, 255.0) as u8,
        )
    } else if resp.hovered() {
        // Beyaz metinli koyu düğmelerde hover tonunu koyulaştır, koyu mürekkepli parlak düğmelerde
        // hafifçe aydınlat — her iki yönde de WCAG AA (>= 4.5:1) kontrastı artar!
        if fg_base == Color32::WHITE {
            Color32::from_rgb(
                (bg.r() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
                (bg.g() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
                (bg.b() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
            )
        } else {
            Color32::from_rgb(
                bg.r().saturating_add(14),
                bg.g().saturating_add(14),
                bg.b().saturating_add(14),
            )
        }
    } else {
        bg
    };
    let fg = if !enabled {
        if dark {
            Color32::from_rgb(196, 205, 220)
        } else {
            Color32::from_rgb(51, 65, 85)
        }
    } else {
        readable_on(fill)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter()
        .text(rect.center(), egui::Align2::CENTER_CENTER, label, font, fg);
    resp
}

pub fn fluent_secondary_btn(ui: &mut Ui, pal: &ForgePalette, label: &str, min_w: f32) -> Response {
    let enabled = ui.is_enabled();
    let font = regular_font(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), pal.text_primary);
    let w = (galley.size().x + 22.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if !enabled {
        pal.sidebar_bg
    } else if resp.hovered() {
        pal.btn_hover_bg
    } else {
        pal.input_bg
    };
    let border = if enabled && resp.hovered() {
        pal.accent
    } else {
        pal.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if enabled { pal.text_primary } else { pal.text_muted },
    );
    resp
}

pub fn paint_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) -> Rect {
    let font = bold_font(10.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), fg);
    let sz = Vec2::new(galley.size().x + 14.0, 20.0);
    let (rect, _) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().text(
        Pos2::new(rect.center().x, rect.center().y),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        fg,
    );
    rect
}

/// İnce hairline çerçeveli klavye kısayol tuş başlığı (`Ctrl+1`, `Ctrl+2`, `Ctrl+3`).
pub fn paint_keycap(ui: &mut Ui, pal: &ForgePalette, text: &str) -> Rect {
    let font = bold_font(9.8);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), pal.text_muted);
    let sz = Vec2::new(galley.size().x + 12.0, 19.0);
    let (rect, _) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(5), pal.input_bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0_f32, pal.border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        pal.text_muted,
    );
    rect
}

/// Modern Obsidian Bento geçiş anahtarı (toggle switch) — `CursorIcon::PointingHand` destekli.
pub fn fluent_toggle_switch(
    ui: &mut Ui,
    pal: &ForgePalette,
    value: &mut bool,
    label: &str,
) -> Response {
    let mut toggled = false;
    let resp = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let track_sz = Vec2::new(38.0, 20.0);
            let (rect, mut sw_resp) = ui.allocate_exact_size(track_sz, Sense::click());
            let lbl_resp = ui.add(
                egui::Label::new(
                    egui::RichText::new(label)
                        .font(regular_font(12.0))
                        .color(pal.text_primary),
                )
                .sense(Sense::click())
                .wrap(),
            );
            let hovered = sw_resp.hovered() || lbl_resp.hovered();
            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if sw_resp.clicked() || lbl_resp.clicked() {
                *value = !*value;
                toggled = true;
                sw_resp.mark_changed();
            }

            let track_bg = if *value {
                if hovered {
                    pal.accent_bright
                } else {
                    pal.accent
                }
            } else if hovered {
                pal.btn_hover_bg
            } else {
                pal.input_bg
            };
            let track_border = if *value {
                pal.accent
            } else if hovered {
                pal.accent
            } else {
                pal.border
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), track_bg);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(10),
                Stroke::new(1.0_f32, track_border),
                egui::StrokeKind::Inside,
            );

            let knob_x = if *value {
                rect.max.x - 10.0
            } else {
                rect.min.x + 10.0
            };
            let knob_col = if *value {
                readable_on(track_bg)
            } else {
                pal.text_muted
            };
            ui.painter()
                .circle_filled(Pos2::new(knob_x, rect.center().y), 6.5, knob_col);
            sw_resp
        })
        .inner;
    let mut out = resp;
    if toggled {
        out.mark_changed();
    }
    out
}
