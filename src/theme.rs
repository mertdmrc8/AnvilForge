//! Anvil Forge — 5 ortak Anvil teması (AnvilGrid & AnvilWrite ile birebir uyumlu)
//! ve UI/UX Pro Max Flat Fluent tasarım jetonları.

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
            Self::Dark => "Koyu (Siyah)",
            Self::DarkGray => "Koyu Gri",
            Self::Light => "Renkli (Anvil Turuncusu)",
            Self::White => "Beyaz (Minimal)",
            Self::Midnight => "Gece Mavisi",
        }
    }

    pub fn desc_tr(self) -> &'static str {
        match self {
            Self::Dark => "Yüksek kontrastlı modern koyu Anvil Forge görünümü",
            Self::DarkGray => "Koyu Gri — göz yormayan nötr grafit tonlar",
            Self::Light => "İmza Anvil kor turuncusu üst bar ve aydınlık çalışma alanı",
            Self::White => "Beyaz — ultra sade ve minimalist açık tema",
            Self::Midnight => "Derin lacivert-slate arka plan ve kor turuncusu vurgular",
        }
    }

    pub fn short_label_tr(self) -> &'static str {
        match self {
            Self::Dark => "Koyu",
            Self::DarkGray => "Koyu Gri",
            Self::Light => "Renkli",
            Self::White => "Beyaz",
            Self::Midnight => "Gece",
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
        matches!(self, Self::White)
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
    /// Anvil Forge kor turuncusu ana vurgu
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

    pub fn dark() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(217, 78, 20),
            accent_bright: Color32::from_rgb(251, 146, 60),
            grid_green: Color32::from_rgb(24, 128, 72),
            grid_green_bright: Color32::from_rgb(62, 198, 122),
            write_blue: Color32::from_rgb(24, 90, 189),
            write_blue_bright: Color32::from_rgb(96, 165, 250),
            press_violet: Color32::from_rgb(109, 40, 217),
            press_violet_bright: Color32::from_rgb(167, 139, 250),
            danger_red: Color32::from_rgb(220, 62, 66),

            title_bg: Color32::from_rgb(22, 25, 30),
            sidebar_bg: Color32::from_rgb(24, 27, 33),
            canvas_bg: Color32::from_rgb(19, 22, 27),
            card_bg: Color32::from_rgb(31, 35, 42),
            border: Color32::from_rgb(52, 58, 68),
            divider: Color32::from_rgb(44, 50, 58),
            btn_hover_bg: Color32::from_rgb(46, 52, 62),
            btn_active_bg: Color32::from_rgb(76, 40, 22),

            input_bg: Color32::from_rgb(22, 25, 30),
            text_primary: Color32::from_rgb(240, 243, 248),
            text_muted: Color32::from_rgb(158, 168, 182),
            icon_stroke: Color32::from_rgb(218, 226, 236),
        }
    }

    pub fn dark_gray() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(217, 78, 20),
            accent_bright: Color32::from_rgb(253, 160, 84),
            grid_green: Color32::from_rgb(33, 138, 82),
            grid_green_bright: Color32::from_rgb(76, 208, 136),
            write_blue: Color32::from_rgb(32, 102, 204),
            write_blue_bright: Color32::from_rgb(112, 176, 255),
            press_violet: Color32::from_rgb(124, 58, 237),
            press_violet_bright: Color32::from_rgb(180, 154, 255),
            danger_red: Color32::from_rgb(226, 74, 78),

            title_bg: Color32::from_rgb(48, 52, 58),
            sidebar_bg: Color32::from_rgb(54, 58, 66),
            canvas_bg: Color32::from_rgb(44, 48, 55),
            card_bg: Color32::from_rgb(62, 67, 76),
            border: Color32::from_rgb(86, 93, 104),
            divider: Color32::from_rgb(76, 82, 92),
            btn_hover_bg: Color32::from_rgb(80, 87, 98),
            btn_active_bg: Color32::from_rgb(104, 54, 28),

            input_bg: Color32::from_rgb(46, 50, 58),
            text_primary: Color32::from_rgb(242, 245, 249),
            text_muted: Color32::from_rgb(186, 194, 206),
            icon_stroke: Color32::from_rgb(228, 234, 242),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            accent: Color32::from_rgb(194, 65, 12),
            accent_bright: Color32::from_rgb(194, 65, 12),
            grid_green: Color32::from_rgb(16, 124, 65),
            grid_green_bright: Color32::from_rgb(16, 124, 65),
            write_blue: Color32::from_rgb(24, 90, 189),
            write_blue_bright: Color32::from_rgb(24, 90, 189),
            press_violet: Color32::from_rgb(109, 40, 217),
            press_violet_bright: Color32::from_rgb(109, 40, 217),
            danger_red: Color32::from_rgb(196, 43, 28),

            title_bg: Color32::from_rgb(194, 65, 12),
            sidebar_bg: Color32::from_rgb(244, 246, 249),
            canvas_bg: Color32::from_rgb(238, 241, 246),
            card_bg: Color32::WHITE,
            border: Color32::from_rgb(214, 221, 230),
            divider: Color32::from_rgb(224, 229, 236),
            btn_hover_bg: Color32::from_rgb(253, 237, 227),
            btn_active_bg: Color32::from_rgb(254, 215, 192),

            input_bg: Color32::WHITE,
            text_primary: Color32::from_rgb(24, 30, 38),
            text_muted: Color32::from_rgb(90, 100, 114),
            icon_stroke: Color32::from_rgb(48, 56, 68),
        }
    }

    pub fn white() -> Self {
        Self {
            dark: false,
            accent: Color32::from_rgb(194, 65, 12),
            accent_bright: Color32::from_rgb(194, 65, 12),
            grid_green: Color32::from_rgb(16, 124, 65),
            grid_green_bright: Color32::from_rgb(16, 124, 65),
            write_blue: Color32::from_rgb(24, 90, 189),
            write_blue_bright: Color32::from_rgb(24, 90, 189),
            press_violet: Color32::from_rgb(109, 40, 217),
            press_violet_bright: Color32::from_rgb(109, 40, 217),
            danger_red: Color32::from_rgb(196, 43, 28),

            title_bg: Color32::from_rgb(246, 248, 250),
            sidebar_bg: Color32::from_rgb(250, 251, 253),
            canvas_bg: Color32::from_rgb(245, 247, 250),
            card_bg: Color32::WHITE,
            border: Color32::from_rgb(222, 227, 234),
            divider: Color32::from_rgb(232, 236, 242),
            btn_hover_bg: Color32::from_rgb(241, 245, 249),
            btn_active_bg: Color32::from_rgb(254, 226, 208),

            input_bg: Color32::WHITE,
            text_primary: Color32::from_rgb(22, 26, 33),
            text_muted: Color32::from_rgb(96, 106, 120),
            icon_stroke: Color32::from_rgb(46, 56, 68),
        }
    }

    pub fn midnight() -> Self {
        Self {
            dark: true,
            accent: Color32::from_rgb(234, 88, 12),
            accent_bright: Color32::from_rgb(251, 146, 60),
            grid_green: Color32::from_rgb(16, 148, 96),
            grid_green_bright: Color32::from_rgb(52, 211, 153),
            write_blue: Color32::from_rgb(37, 99, 235),
            write_blue_bright: Color32::from_rgb(96, 165, 250),
            press_violet: Color32::from_rgb(124, 58, 237),
            press_violet_bright: Color32::from_rgb(167, 139, 250),
            danger_red: Color32::from_rgb(244, 63, 94),

            title_bg: Color32::from_rgb(15, 23, 42),
            sidebar_bg: Color32::from_rgb(17, 26, 47),
            canvas_bg: Color32::from_rgb(12, 19, 36),
            card_bg: Color32::from_rgb(23, 35, 58),
            border: Color32::from_rgb(45, 64, 96),
            divider: Color32::from_rgb(36, 52, 82),
            btn_hover_bg: Color32::from_rgb(36, 54, 88),
            btn_active_bg: Color32::from_rgb(86, 42, 24),

            input_bg: Color32::from_rgb(12, 19, 36),
            text_primary: Color32::from_rgb(241, 245, 249),
            text_muted: Color32::from_rgb(148, 165, 190),
            icon_stroke: Color32::from_rgb(203, 215, 232),
        }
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
    visuals.selection.bg_fill = pal.accent;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = pal.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    let (btn_idle, btn_border, btn_hover, btn_active) = if pal.dark {
        (pal.sidebar_bg, pal.border, pal.btn_hover_bg, pal.btn_active_bg)
    } else {
        (
            Color32::from_rgb(252, 253, 254),
            Color32::from_rgb(206, 212, 220),
            pal.btn_hover_bg,
            pal.btn_active_bg,
        )
    };

    visuals.widgets.inactive.bg_fill = pal.input_bg;
    visuals.widgets.inactive.weak_bg_fill = btn_idle;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, btn_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = btn_hover;
    visuals.widgets.hovered.weak_bg_fill = btn_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.accent_bright);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = btn_active;
    visuals.widgets.active.weak_bg_fill = btn_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.accent_bright);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.widgets.open.bg_fill = btn_hover;
    visuals.widgets.open.weak_bg_fill = btn_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.accent_bright);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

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
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), Color32::WHITE);
    let w = (galley.size().x + 24.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if !enabled {
        bg.gamma_multiply(0.45)
    } else if resp.is_pointer_button_down_on() {
        bg.gamma_multiply(0.85)
    } else if resp.hovered() {
        Color32::from_rgb(
            bg.r().saturating_add(16),
            bg.g().saturating_add(16),
            bg.b().saturating_add(16),
        )
    } else {
        bg
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if enabled {
            Color32::WHITE
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 160)
        },
    );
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
        pal.accent_bright
    } else {
        pal.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(6),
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

/// İnce çerçeveli klavye kısayol tuş başlığı (`Ctrl+1`, `Ctrl+2`, `Ctrl+3`).
pub fn paint_keycap(ui: &mut Ui, pal: &ForgePalette, text: &str) -> Rect {
    let font = bold_font(9.8);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font.clone(), pal.text_muted);
    let sz = Vec2::new(galley.size().x + 12.0, 19.0);
    let (rect, _) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(5), pal.sidebar_bg);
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

/// Modern Fluent geçiş anahtarı (toggle switch) — `CursorIcon::PointingHand` destekli.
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
                pal.accent_bright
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
                Color32::WHITE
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
