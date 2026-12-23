//! Anvil Forge ana uygulama durumu ve UI/UX Pro Max Fluent arayüzü.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use egui::{
    Align2, Color32, ColorImage, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::catalog::{
    detect_installed_app, is_newer_version, launch_app, open_external_url, open_folder,
    reveal_in_explorer, route_file_to_app, AppEntry, AppId,
};
use crate::icons::{paint_icon, Icon};
use crate::recent::{collect_recent_files, filter_recent_entries, RecentFileEntry, RecentFilter};
use crate::settings::{sync_theme_to_all_apps, ForgeSettings};
use crate::theme::{
    apply_forge_theme, bold_font, fluent_primary_btn_colored, fluent_secondary_btn, paint_badge,
    regular_font, ForgePalette, ThemeMode,
};
use crate::updater::{
    check_all_releases_async, cleanup_old_binary, download_and_install_async, ForgeBgEvent,
    RepoRelease, UpdateTarget, CURRENT_VERSION,
};
use crate::win_chrome;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavTab {
    Home,
    Apps,
    Recent,
    Settings,
}

impl NavTab {
    pub const ALL: &'static [NavTab] = &[
        NavTab::Home,
        NavTab::Apps,
        NavTab::Recent,
        NavTab::Settings,
    ];

    pub fn label_tr(self) -> &'static str {
        match self {
            Self::Home => "Ana Sayfa",
            Self::Apps => "Uygulamalar",
            Self::Recent => "Son Dosyalar",
            Self::Settings => "Ayarlar",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Home => Icon::Home,
            Self::Apps => Icon::Apps,
            Self::Recent => Icon::Clock,
            Self::Settings => Icon::Settings,
        }
    }
}

pub struct AnvilForgeApp {
    pub settings: ForgeSettings,
    pub active_tab: NavTab,
    pub apps: Vec<AppEntry>,
    pub recent_files: Vec<RecentFileEntry>,
    pub recent_filter: RecentFilter,
    pub recent_search: String,

    pub forge_latest: Option<RepoRelease>,
    pub forge_busy: Option<String>,
    pub checking_updates: bool,
    pub status_banner: Option<(String, bool)>,

    pub command_palette_open: bool,
    pub command_query: String,
    pub command_selected: usize,

    pub ram_mb: f64,
    last_ram_poll: Instant,
    applied_theme: Option<ThemeMode>,

    bg_tx: Sender<ForgeBgEvent>,
    bg_rx: Receiver<ForgeBgEvent>,

    forge_tex: Option<TextureHandle>,
    app_textures: HashMap<AppId, TextureHandle>,

    /// Test & responsive telemetrisi: `(left_end_x, right_min_x)`
    pub last_top_bar_bounds: (f32, f32),
}

impl AnvilForgeApp {
    pub fn new(ctx: &egui::Context) -> Self {
        crate::fonts::init_system_fonts(ctx);
        cleanup_old_binary();

        let settings = ForgeSettings::load();
        apply_forge_theme(ctx, settings.theme);

        let (bg_tx, bg_rx) = mpsc::channel();
        let mut app = Self {
            settings,
            active_tab: NavTab::Home,
            apps: AppId::ALL.iter().copied().map(AppEntry::new).collect(),
            recent_files: Vec::new(),
            recent_filter: RecentFilter::All,
            recent_search: String::new(),
            forge_latest: None,
            forge_busy: None,
            checking_updates: false,
            status_banner: None,
            command_palette_open: false,
            command_query: String::new(),
            command_selected: 0,
            ram_mb: read_rss_mb(),
            last_ram_poll: Instant::now(),
            applied_theme: None,
            bg_tx,
            bg_rx,
            forge_tex: None,
            app_textures: HashMap::new(),
            last_top_bar_bounds: (0.0, 1140.0),
        };
        app.refresh_local_state();
        if !cfg!(test) && app.settings.auto_check_updates {
            app.trigger_update_check(ctx);
        }
        app
    }

    pub fn palette(&self) -> ForgePalette {
        ForgePalette::for_mode(self.settings.theme)
    }

    pub fn refresh_local_state(&mut self) {
        for entry in &mut self.apps {
            entry.installed = detect_installed_app(entry.id, &self.settings.custom_app_paths);
        }
        self.recent_files = collect_recent_files(&self.settings);
    }

    pub fn trigger_update_check(&mut self, ctx: &egui::Context) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        self.status_banner = Some(("Güncellemeler denetleniyor...".to_string(), false));
        check_all_releases_async(self.bg_tx.clone(), ctx.clone());
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.settings.theme = mode;
        self.settings.save();
        apply_forge_theme(ctx, mode);
        self.applied_theme = Some(mode);
        if self.settings.sync_theme_to_apps && !cfg!(test) {
            let n = sync_theme_to_all_apps(mode);
            self.status_banner = Some((
                format!(
                    "Tema '{}' olarak güncellendi ({} uygulamaya eşitlendi).",
                    mode.short_label_tr(),
                    n
                ),
                false,
            ));
        }
    }

    pub fn forge_has_update(&self) -> bool {
        self.forge_latest
            .as_ref()
            .map(|r| is_newer_version(CURRENT_VERSION, &r.version))
            .unwrap_or(false)
    }

    pub fn pending_app_update_count(&self) -> usize {
        self.apps.iter().filter(|a| a.has_update()).count()
    }

    pub fn total_update_count(&self) -> usize {
        self.pending_app_update_count() + usize::from(self.forge_has_update())
    }

    pub fn app_entry(&self, id: AppId) -> Option<&AppEntry> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn app_entry_mut(&mut self, id: AppId) -> Option<&mut AppEntry> {
        self.apps.iter_mut().find(|a| a.id == id)
    }

    pub fn launch_app_by_id(&mut self, ctx: &egui::Context, id: AppId, file_arg: Option<&Path>) {
        if id.is_coming_soon() {
            self.status_banner = Some((
                format!("{} henüz geliştirme aşamasında (Yakında).", id.name()),
                false,
            ));
            return;
        }
        let exe = self
            .app_entry(id)
            .and_then(|a| a.installed.as_ref().map(|i| i.exe_path.clone()));
        let Some(exe_path) = exe else {
            self.status_banner = Some((
                format!(
                    "{} kurulu değil — Uygulamalar sekmesinden tek tıkla kurabilirsiniz.",
                    id.name()
                ),
                true,
            ));
            self.active_tab = NavTab::Apps;
            return;
        };

        match launch_app(&exe_path, file_arg) {
            Ok(()) => {
                let msg = match file_arg.and_then(|p| p.file_name()).and_then(|s| s.to_str()) {
                    Some(fname) => format!("{} ile açılıyor: {}", id.name(), fname),
                    None => format!("{} başlatıldı.", id.name()),
                };
                self.status_banner = Some((msg, false));
                if self.settings.minimize_on_launch {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            }
            Err(e) => {
                self.status_banner = Some((e, true));
            }
        }
    }

    pub fn open_file_routed(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(target_app) = route_file_to_app(path) else {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dosya");
            self.status_banner = Some((
                format!(
                    "Desteklenmeyen dosya türü: {} (Desteklenenler: .xlsx, .csv, .ods, .docx, .rtf, .md, .txt, .awdoc)",
                    name
                ),
                true,
            ));
            return;
        };
        self.launch_app_by_id(ctx, target_app, Some(path));
    }

    pub fn open_any_file_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Anvil ile Dosya Aç")
            .add_filter(
                "Desteklenen Belgeler ve Tablolar",
                &[
                    "xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods", "docx", "awdoc", "rtf",
                    "md", "markdown", "txt",
                ],
            )
            .add_filter("Elektronik Tablo (*.xlsx, *.csv, *.ods)", &["xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods"])
            .add_filter("Belge (*.docx, *.rtf, *.md, *.txt, *.awdoc)", &["docx", "awdoc", "rtf", "md", "markdown", "txt"])
            .pick_file()
        {
            self.open_file_routed(ctx, &path);
        }
    }

    pub fn start_install_or_update(&mut self, ctx: &egui::Context, target: UpdateTarget) {
        let (dl_url, is_setup, html_url) = match target {
            UpdateTarget::Forge => {
                if let Some(ref r) = self.forge_latest {
                    (r.download_url.clone(), r.is_setup_installer, Some(r.html_url.clone()))
                } else {
                    (None, true, Some(format!("https://github.com/{}/AnvilForge/releases", crate::updater::GITHUB_OWNER)))
                }
            }
            UpdateTarget::App(id) => {
                if let Some(entry) = self.app_entry(id) {
                    (
                        entry.latest_download_url.clone(),
                        entry.latest_is_setup,
                        entry.latest_html_url.clone(),
                    )
                } else {
                    (None, true, None)
                }
            }
        };

        let Some(url) = dl_url else {
            if let Some(page) = html_url {
                let _ = open_external_url(&page);
                self.status_banner = Some((
                    format!("{} sürüm sayfası tarayıcıda açıldı.", target.display_name()),
                    false,
                ));
            } else {
                self.status_banner = Some((
                    format!("{} için indirme paketi henüz bulunamadı.", target.display_name()),
                    true,
                ));
            }
            return;
        };

        match target {
            UpdateTarget::Forge => self.forge_busy = Some("İndiriliyor...".to_string()),
            UpdateTarget::App(id) => {
                if let Some(e) = self.app_entry_mut(id) {
                    e.busy_status = Some("İndiriliyor...".to_string());
                }
            }
        }
        download_and_install_async(target, url, is_setup, self.bg_tx.clone(), ctx.clone());
    }

    pub fn update_all_available(&mut self, ctx: &egui::Context) {
        let to_update: Vec<UpdateTarget> = self
            .apps
            .iter()
            .filter(|a| a.has_update() && a.busy_status.is_none())
            .map(|a| UpdateTarget::App(a.id))
            .collect();
        if to_update.is_empty() && self.forge_has_update() {
            self.start_install_or_update(ctx, UpdateTarget::Forge);
            return;
        }
        for t in to_update {
            self.start_install_or_update(ctx, t);
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        let mut received_any = false;
        while let Ok(ev) = self.bg_rx.try_recv() {
            received_any = true;
            match ev {
                ForgeBgEvent::ReleaseChecked { target, result } => {
                    self.checking_updates = false;
                    match (target, result) {
                        (UpdateTarget::Forge, Ok(rel)) => {
                            self.forge_latest = rel;
                        }
                        (UpdateTarget::App(id), Ok(Some(rel))) => {
                            if let Some(e) = self.app_entry_mut(id) {
                                e.latest_version = Some(rel.version);
                                e.latest_download_url = rel.download_url;
                                e.latest_is_setup = rel.is_setup_installer;
                                e.latest_html_url = Some(rel.html_url);
                            }
                        }
                        (UpdateTarget::App(_), Ok(None)) => {}
                        (_, Err(err)) => {
                            self.status_banner = Some((
                                format!("{} denetlenemedi: {}", target.display_name(), err),
                                true,
                            ));
                        }
                    }
                }
                ForgeBgEvent::InstallProgress { target, status } => match target {
                    UpdateTarget::Forge => self.forge_busy = Some(status),
                    UpdateTarget::App(id) => {
                        if let Some(e) = self.app_entry_mut(id) {
                            e.busy_status = Some(status);
                        }
                    }
                },
                ForgeBgEvent::InstallLaunched {
                    target,
                    is_self_update,
                } => {
                    match target {
                        UpdateTarget::Forge => self.forge_busy = None,
                        UpdateTarget::App(id) => {
                            if let Some(e) = self.app_entry_mut(id) {
                                e.busy_status = None;
                            }
                        }
                    }
                    self.refresh_local_state();
                    self.status_banner = Some((
                        format!("{} kurulumu tamamlandı / başlatıldı.", target.display_name()),
                        false,
                    ));
                    if is_self_update {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                ForgeBgEvent::InstallError { target, error } => {
                    match target {
                        UpdateTarget::Forge => self.forge_busy = None,
                        UpdateTarget::App(id) => {
                            if let Some(e) = self.app_entry_mut(id) {
                                e.busy_status = None;
                            }
                        }
                    }
                    self.status_banner = Some((
                        format!("{}: {}", target.display_name(), error),
                        true,
                    ));
                }
            }
        }
        if received_any && self.total_update_count() == 0 && !self.checking_updates {
            if self
                .status_banner
                .as_ref()
                .map(|(m, _)| m.contains("denetleniyor"))
                .unwrap_or(false)
            {
                self.status_banner = Some(("Tüm uygulamalar güncel.".to_string(), false));
            }
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if self.forge_tex.is_none() {
            self.forge_tex = load_png_texture(ctx, "anvilforge_icon_tex", crate::FORGE_ICON_PNG);
        }
        for (id, bytes, name) in [
            (AppId::AnvilGrid, crate::GRID_ICON_PNG, "anvilgrid_icon_tex"),
            (AppId::AnvilWrite, crate::WRITE_ICON_PNG, "anvilwrite_icon_tex"),
            (AppId::AnvilPress, crate::PRESS_ICON_PNG, "anvilpress_icon_tex"),
        ] {
            self.app_textures
                .entry(id)
                .or_insert_with(|| load_png_texture(ctx, name, bytes).unwrap_or_else(|| {
                    ctx.load_texture(name, ColorImage::new([1, 1], Color32::TRANSPARENT), TextureOptions::LINEAR)
                }));
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let ctrl = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.command_palette_open {
                self.command_palette_open = false;
            } else if !self.recent_search.is_empty() {
                self.recent_search.clear();
            } else if self.status_banner.is_some() {
                self.status_banner = None;
            }
        }
        if ctrl && ctx.input(|i| i.key_pressed(Key::K)) {
            self.command_palette_open = !self.command_palette_open;
            self.command_query.clear();
            self.command_selected = 0;
        }
        if ctrl && ctx.input(|i| i.key_pressed(Key::Comma)) {
            self.active_tab = NavTab::Settings;
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.refresh_local_state();
            if !cfg!(test) {
                self.trigger_update_check(ctx);
            }
        }
    }

    pub fn render_frame(&mut self, ctx: &egui::Context) {
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        win_chrome::ensure_window_icon_applied();
        let (tb_bg, tb_txt, tb_brd, tb_dark) = self.settings.theme.window_titlebar_colors();
        win_chrome::sync_window_frame(tb_bg, tb_txt, tb_brd, tb_dark);

        if self.applied_theme != Some(self.settings.theme) {
            apply_forge_theme(ctx, self.settings.theme);
            self.applied_theme = Some(self.settings.theme);
        }

        self.ensure_textures(ctx);
        self.poll_background(ctx);
        self.handle_shortcuts(ctx);

        if self.last_ram_poll.elapsed().as_secs() >= 2 {
            self.ram_mb = read_rss_mb();
            self.last_ram_poll = Instant::now();
        }

        // Sürükle-bırak dosyalarını akıllı yönlendirme ile aç
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        for p in dropped {
            self.open_file_routed(ctx, &p);
        }

        let pal = self.palette();

        // 1. Birleşik 36px çerçevesiz Fluent üst başlık çubuğu
        self.draw_top_bar(ctx, &pal);

        // 2. Sol gezinme menüsü (dar ekranda otomatik kompakt 168px)
        let screen_w = ctx.screen_rect().width();
        let side_w = if screen_w < 920.0 { 168.0 } else { 204.0 };
        self.draw_sidebar(ctx, &pal, side_w);

        // 3. Ana içerik alanı
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(pal.canvas_bg)
                    .inner_margin(Margin::symmetric(22, 18)),
            )
            .show(ctx, |ui| {
                // Üst bildirim şeridi (varsa)
                if let Some((msg, is_err)) = self.status_banner.clone() {
                    self.draw_status_banner(ui, &pal, &msg, is_err);
                    ui.add_space(10.0);
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.active_tab {
                        NavTab::Home => self.draw_home_view(ui, ctx, &pal),
                        NavTab::Apps => self.draw_apps_view(ui, ctx, &pal),
                        NavTab::Recent => self.draw_recent_view(ui, ctx, &pal),
                        NavTab::Settings => self.draw_settings_view(ui, ctx, &pal),
                    });
            });

        // 4. Hızlı Komut Paleti (`Ctrl+K`)
        if self.command_palette_open {
            self.draw_command_palette(ctx, &pal);
        }

        // 5. Dosya sürükleme bırakma katmanı
        self.draw_drop_overlay(ctx, &pal);

        // 6. Çerçevesiz pencerede 8 yönlü kenar yeniden boyutlandırma
        win_chrome::handle_borderless_window_resize(ctx);
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let light_top = self.settings.theme.has_light_title_bar();
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let top_icon_col = if pal.dark || light_top {
            pal.icon_stroke
        } else {
            Color32::WHITE
        };
        let top_text_col = if pal.dark || light_top {
            pal.text_primary
        } else {
            Color32::WHITE
        };
        let top_muted_col = if pal.dark || light_top {
            pal.text_muted
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 210)
        };

        egui::TopBottomPanel::top("anvilforge_top_bar")
            .exact_height(36.0)
            .frame(
                Frame::new()
                    .fill(pal.title_bg)
                    .inner_margin(Margin {
                        left: 10,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ctx, |ui| {
                let bar_rect = ui.max_rect();
                ui.horizontal_centered(|ui| {
                    // Sol: Forge PNG simgesi + "Anvil Forge" + sürüm etiketi
                    if let Some(ref tex) = self.forge_tex {
                        ui.image((tex.id(), Vec2::splat(22.0)));
                    }
                    ui.add_space(4.0);
                    let title_resp = ui.add(
                        egui::Label::new(
                            egui::RichText::new("Anvil Forge")
                                .font(bold_font(13.0))
                                .color(top_text_col),
                        )
                        .sense(Sense::click_and_drag()),
                    );
                    if title_resp.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if title_resp.double_clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                    }
                    ui.label(
                        egui::RichText::new(format!("v{}", CURRENT_VERSION))
                            .font(regular_font(10.5))
                            .color(top_muted_col),
                    );

                    ui.add_space(14.0);

                    // Hızlı Komut / Arama tetikleyicisi (`Ctrl+K`)
                    let search_w = (ui.available_width() - 330.0).clamp(150.0, 260.0);
                    let (sr, sresp) =
                        ui.allocate_exact_size(Vec2::new(search_w, 24.0), Sense::click());
                    if sresp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let search_bg = if pal.dark {
                        Color32::from_rgba_unmultiplied(255, 255, 255, if sresp.hovered() { 20 } else { 12 })
                    } else if light_top {
                        Color32::from_rgb(if sresp.hovered() { 232 } else { 238 }, 241, 246)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, if sresp.hovered() { 44 } else { 28 })
                    };
                    ui.painter().rect_filled(sr, CornerRadius::same(12), search_bg);
                    let icon_r = Rect::from_min_size(
                        Pos2::new(sr.min.x + 8.0, sr.center().y - 6.0),
                        Vec2::splat(12.0),
                    );
                    paint_icon(ui.painter(), icon_r, Icon::Search, top_muted_col);
                    ui.painter().text(
                        Pos2::new(icon_r.max.x + 6.0, sr.center().y),
                        Align2::LEFT_CENTER,
                        "Uygulama veya dosya ara...",
                        regular_font(11.0),
                        top_muted_col,
                    );
                    ui.painter().text(
                        Pos2::new(sr.max.x - 8.0, sr.center().y),
                        Align2::RIGHT_CENTER,
                        "Ctrl+K",
                        regular_font(10.0),
                        top_muted_col,
                    );
                    if sresp.clicked() {
                        self.command_palette_open = true;
                        self.command_query.clear();
                        self.command_selected = 0;
                    }

                    let left_end_x = ui.cursor().min.x;
                    let mut right_min_x = ui.max_rect().max.x;

                    // Sağ: Pencere kontrol düğmeleri en sağa yaslı + Tema + Güncelleme hapı
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ctrls_r = win_chrome::draw_window_control_buttons(
                            ui,
                            ctx,
                            top_icon_col,
                            light_top,
                            is_maximized,
                        );
                        right_min_x = right_min_x.min(ctrls_r.min.x);

                        ui.add_space(4.0);
                        let (sep_r, _) = ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
                        ui.painter()
                            .rect_filled(sep_r, 0.0, top_icon_col.gamma_multiply(0.22));
                        ui.add_space(4.0);
                        right_min_x = right_min_x.min(sep_r.min.x - 4.0);

                        // Tema hızlı geçiş düğmesi
                        let theme_icon = if self.settings.theme.is_dark() {
                            Icon::ThemeSun
                        } else {
                            Icon::ThemeMoon
                        };
                        let r_th = top_bar_icon_btn(
                            ui,
                            theme_icon,
                            top_icon_col,
                            light_top,
                            &format!("Tema Değiştir (Şu an: {})", self.settings.theme.short_label_tr()),
                        );
                        right_min_x = right_min_x.min(r_th.rect.min.x);
                        if r_th.clicked() {
                            let next = self.settings.theme.next();
                            self.set_theme(ctx, next);
                        }

                        // Yenile (`F5`)
                        let r_ref = top_bar_icon_btn(
                            ui,
                            Icon::Refresh,
                            top_icon_col,
                            light_top,
                            "Kurulu uygulamaları ve güncellemeleri yenile (F5)",
                        );
                        right_min_x = right_min_x.min(r_ref.rect.min.x);
                        if r_ref.clicked() {
                            self.refresh_local_state();
                            self.trigger_update_check(ctx);
                        }

                        // Güncelleme hapı (sadece yeterli boşluk varsa)
                        let rem = right_min_x - left_end_x - 10.0;
                        let upd_count = self.total_update_count();
                        if upd_count > 0 && rem >= 120.0 {
                            ui.add_space(4.0);
                            let lbl = format!("{} Güncelleme", upd_count);
                            let btn = egui::Button::new(
                                egui::RichText::new(lbl)
                                    .font(bold_font(11.0))
                                    .color(Color32::WHITE),
                            )
                            .fill(if light_top || pal.dark {
                                pal.accent
                            } else {
                                Color32::from_rgb(132, 42, 8)
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(255, 255, 255, 50),
                            ))
                            .corner_radius(CornerRadius::same(11));
                            let r = ui.add(btn);
                            right_min_x = right_min_x.min(r.rect.min.x);
                            if r.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if r.clicked() {
                                self.active_tab = NavTab::Apps;
                            }
                        }
                    });

                    // Boş çubuk alanında sürükle / çift tıkla ekranı kapla
                    let drag_top = if is_maximized {
                        bar_rect.min.y
                    } else {
                        bar_rect.min.y + 4.0
                    };
                    if right_min_x > left_end_x + 4.0 {
                        let drag_rect = Rect::from_min_max(
                            Pos2::new(left_end_x, drag_top),
                            Pos2::new(right_min_x, bar_rect.max.y),
                        );
                        let drag_resp = ui.interact(
                            drag_rect,
                            Id::new("anvilforge_titlebar_drag"),
                            Sense::click_and_drag(),
                        );
                        if drag_resp.drag_started_by(egui::PointerButton::Primary) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        if drag_resp.double_clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                        }
                    }

                    self.last_top_bar_bounds = (left_end_x, right_min_x);
                });
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, pal: &ForgePalette, width: f32) {
        egui::SidePanel::left("anvilforge_sidebar")
            .exact_width(width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(pal.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, pal.divider))
                    .inner_margin(Margin::symmetric(10, 14)),
            )
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let upd_cnt = self.pending_app_update_count();
                    let recent_cnt = self.recent_files.len();

                    for &tab in NavTab::ALL {
                        let selected = self.active_tab == tab;
                        let badge = match tab {
                            NavTab::Apps if upd_cnt > 0 => Some((upd_cnt.to_string(), pal.accent)),
                            NavTab::Recent if recent_cnt > 0 => {
                                Some((recent_cnt.to_string(), pal.border))
                            }
                            _ => None,
                        };
                        if sidebar_nav_item(ui, pal, tab.icon(), tab.label_tr(), selected, badge)
                            .clicked()
                        {
                            self.active_tab = tab;
                        }
                    }
                });

                // Alt bilgi çubuğu (RAM + hızlı dosya aç)
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(2.0);
                    Frame::new()
                        .fill(pal.card_bg)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (dot_r, _) =
                                    ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                ui.painter()
                                    .circle_filled(dot_r.center(), 3.2, pal.grid_green_bright);
                                ui.label(
                                    egui::RichText::new(format!("RAM: {:.0} MB", self.ram_mb))
                                        .font(bold_font(11.0))
                                        .color(pal.text_primary),
                                );
                            });
                            ui.label(
                                egui::RichText::new(format!(
                                    "Tema: {}",
                                    self.settings.theme.short_label_tr()
                                ))
                                .font(regular_font(10.5))
                                .color(pal.text_muted),
                            );
                        });
                });
            });
    }

    fn draw_status_banner(&mut self, ui: &mut Ui, pal: &ForgePalette, msg: &str, is_err: bool) {
        let (bg, border, fg) = if is_err {
            (
                if pal.dark {
                    Color32::from_rgb(64, 24, 28)
                } else {
                    Color32::from_rgb(254, 242, 242)
                },
                pal.danger_red,
                if pal.dark {
                    Color32::from_rgb(254, 202, 202)
                } else {
                    Color32::from_rgb(153, 27, 27)
                },
            )
        } else {
            (
                if pal.dark {
                    Color32::from_rgb(24, 46, 36)
                } else {
                    Color32::from_rgb(236, 253, 245)
                },
                pal.grid_green_bright,
                pal.text_primary,
            )
        };
        Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(msg).font(regular_font(11.5)).color(fg));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            self.status_banner = None;
                        }
                    });
                });
            });
    }

    fn draw_home_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        // 1. Hero Başlık & Hızlı Eylemler
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("Anvil Forge")
                        .font(bold_font(22.0))
                        .color(pal.text_primary),
                );
                ui.label(
                    egui::RichText::new(
                        "Tüm Anvil uygulamalarını tek yerden başlatın, güncelleyin ve dosyalarınıza anında ulaşın.",
                    )
                    .font(regular_font(12.0))
                    .color(pal.text_muted),
                );
            });
        });

        ui.add_space(12.0);

        // Hızlı Oluştur & Dosya Aç şeridi
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            if fluent_primary_btn_colored(ui, pal.grid_green, "+ Yeni Tablo", 118.0).clicked() {
                self.launch_app_by_id(ctx, AppId::AnvilGrid, None);
            }
            if fluent_primary_btn_colored(ui, pal.write_blue, "+ Yeni Belge", 118.0).clicked() {
                self.launch_app_by_id(ctx, AppId::AnvilWrite, None);
            }
            if fluent_secondary_btn(ui, pal, "Dosya Aç...", 104.0).clicked() {
                self.open_any_file_dialog(ctx);
            }
            let upd = self.total_update_count();
            if upd > 0 {
                let lbl = format!("Tümünü Güncelle ({})", upd);
                if fluent_primary_btn_colored(ui, pal.accent, &lbl, 146.0).clicked() {
                    self.update_all_available(ctx);
                }
            }
        });

        ui.add_space(18.0);

        // 2. 3'lü Uygulama Kartları (responsive genişlik)
        ui.label(
            egui::RichText::new("Uygulamalar")
                .font(bold_font(14.0))
                .color(pal.text_primary),
        );
        ui.add_space(8.0);

        let avail_w = ui.available_width().max(520.0);
        let cols = if avail_w >= 760.0 { 3 } else if avail_w >= 500.0 { 2 } else { 1 };
        let gap = 12.0_f32;
        let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

        let mut action_launch: Option<AppId> = None;
        let mut action_install: Option<UpdateTarget> = None;
        let mut action_open_dir: Option<PathBuf> = None;

        let entries_snapshot: Vec<AppEntry> = self.apps.clone();
        for chunk in entries_snapshot.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for entry in chunk {
                    self.draw_app_card(
                        ui,
                        pal,
                        entry,
                        card_w,
                        &mut action_launch,
                        &mut action_install,
                        &mut action_open_dir,
                    );
                }
            });
            ui.add_space(gap);
        }

        if let Some(id) = action_launch {
            self.launch_app_by_id(ctx, id, None);
        }
        if let Some(t) = action_install {
            self.start_install_or_update(ctx, t);
        }
        if let Some(dir) = action_open_dir {
            if let Err(e) = open_folder(&dir) {
                self.status_banner = Some((e, true));
            }
        }

        ui.add_space(12.0);

        // 3. Birleşik Son Dosyalar Önizlemesi
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Son Dosyalar")
                    .font(bold_font(14.0))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let link = ui.add(
                    egui::Label::new(
                        egui::RichText::new("Tümünü Gör →")
                            .font(bold_font(11.5))
                            .color(pal.accent_bright),
                    )
                    .sense(Sense::click()),
                );
                if link.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if link.clicked() {
                    self.active_tab = NavTab::Recent;
                }
            });
        });
        ui.add_space(6.0);

        let top_recent: Vec<RecentFileEntry> = self.recent_files.iter().take(6).cloned().collect();
        self.draw_recent_list(ui, ctx, pal, &top_recent, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_app_card(
        &self,
        ui: &mut Ui,
        pal: &ForgePalette,
        entry: &AppEntry,
        width: f32,
        action_launch: &mut Option<AppId>,
        action_install: &mut Option<UpdateTarget>,
        action_open_dir: &mut Option<PathBuf>,
    ) {
        let (brand, brand_bright) = match entry.id {
            AppId::AnvilGrid => (pal.grid_green, pal.grid_green_bright),
            AppId::AnvilWrite => (pal.write_blue, pal.write_blue_bright),
            AppId::AnvilPress => (pal.press_violet, pal.press_violet_bright),
        };

        let frame = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(
                1.0_f32,
                if entry.has_update() {
                    pal.accent_bright
                } else {
                    pal.border
                },
            ))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14));

        frame.show(ui, |ui| {
            ui.set_width((width - 28.0).max(180.0));
            ui.set_min_height(166.0);

            // Üst satır: PNG simge + Ad + Alt başlık
            ui.horizontal(|ui| {
                if let Some(tex) = self.app_textures.get(&entry.id) {
                    ui.image((tex.id(), Vec2::splat(48.0)));
                }
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(entry.id.name())
                            .font(bold_font(15.0))
                            .color(pal.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(entry.id.tagline_tr())
                            .font(regular_font(11.0))
                            .color(pal.text_muted),
                    );
                });
            });

            ui.add_space(8.0);

            // Durum rozeti
            let badge_text = entry.status_badge_tr();
            let (badge_bg, badge_fg) = if entry.id.is_coming_soon() {
                (
                    if pal.dark {
                        Color32::from_rgb(50, 34, 80)
                    } else {
                        Color32::from_rgb(243, 232, 255)
                    },
                    brand_bright,
                )
            } else if entry.has_update() {
                (pal.accent, Color32::WHITE)
            } else if entry.installed.is_some() {
                (
                    if pal.dark {
                        Color32::from_rgb(24, 52, 38)
                    } else {
                        Color32::from_rgb(228, 246, 235)
                    },
                    if pal.dark {
                        pal.grid_green_bright
                    } else {
                        pal.grid_green
                    },
                )
            } else {
                (pal.sidebar_bg, pal.text_muted)
            };
            paint_badge(ui, &badge_text, badge_bg, badge_fg);

            ui.add_space(8.0);

            ui.label(
                egui::RichText::new(entry.id.description_tr())
                    .font(regular_font(11.2))
                    .color(pal.text_muted),
            );

            ui.add_space(12.0);

            // Alt eylem düğmeleri
            ui.horizontal(|ui| {
                if entry.id.is_coming_soon() {
                    ui.add_enabled_ui(false, |ui| {
                        let _ = fluent_secondary_btn(ui, pal, "Yakında", 86.0);
                    });
                } else if entry.busy_status.is_some() {
                    ui.add_enabled_ui(false, |ui| {
                        let _ = fluent_secondary_btn(ui, pal, "İşleniyor...", 96.0);
                    });
                } else if let Some(ref inst) = entry.installed {
                    if fluent_primary_btn_colored(ui, brand, "Aç", 76.0).clicked() {
                        *action_launch = Some(entry.id);
                    }
                    if entry.has_update() {
                        if fluent_primary_btn_colored(ui, pal.accent, "Güncelle", 84.0).clicked() {
                            *action_install = Some(UpdateTarget::App(entry.id));
                        }
                    }
                    if let Some(dir) = inst.exe_path.parent() {
                        let (fr, fresp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                        if fresp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter()
                                .rect_filled(fr, CornerRadius::same(6), pal.btn_hover_bg);
                        }
                        paint_icon(ui.painter(), fr.shrink(7.0), Icon::Folder, pal.icon_stroke);
                        if fresp.on_hover_text("Kurulum klasörünü aç").clicked() {
                            *action_open_dir = Some(dir.to_path_buf());
                        }
                    }
                } else if fluent_primary_btn_colored(ui, brand, "Kur", 86.0).clicked() {
                    *action_install = Some(UpdateTarget::App(entry.id));
                }
            });
        });
    }

    fn draw_apps_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Uygulama ve Sürüm Yöneticisi")
                    .font(bold_font(18.0))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if fluent_secondary_btn(ui, pal, "Yenile (F5)", 96.0).clicked() {
                    self.refresh_local_state();
                    self.trigger_update_check(ctx);
                }
                let upd = self.total_update_count();
                if upd > 0 {
                    let lbl = format!("Tümünü Güncelle ({})", upd);
                    if fluent_primary_btn_colored(ui, pal.accent, &lbl, 146.0).clicked() {
                        self.update_all_available(ctx);
                    }
                }
            });
        });
        ui.label(
            egui::RichText::new(
                "Kurulu uygulamaları otomatik algılar, GitHub Releases üzerinden kota sınırı olmadan kurar ve günceller.",
            )
            .font(regular_font(11.5))
            .color(pal.text_muted),
        );
        ui.add_space(14.0);

        let snapshot: Vec<AppEntry> = self.apps.clone();
        for entry in &snapshot {
            let (brand, _) = match entry.id {
                AppId::AnvilGrid => (pal.grid_green, pal.grid_green_bright),
                AppId::AnvilWrite => (pal.write_blue, pal.write_blue_bright),
                AppId::AnvilPress => (pal.press_violet, pal.press_violet_bright),
            };
            Frame::new()
                .fill(pal.card_bg)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        if let Some(tex) = self.app_textures.get(&entry.id) {
                            ui.image((tex.id(), Vec2::splat(56.0)));
                        }
                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(entry.id.name())
                                        .font(bold_font(16.0))
                                        .color(pal.text_primary),
                                );
                                paint_badge(
                                    ui,
                                    &entry.status_badge_tr(),
                                    if entry.has_update() { pal.accent } else { pal.sidebar_bg },
                                    if entry.has_update() { Color32::WHITE } else { pal.text_primary },
                                );
                            });
                            ui.label(
                                egui::RichText::new(entry.id.description_tr())
                                    .font(regular_font(11.5))
                                    .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            let path_txt = match &entry.installed {
                                Some(inst) => format!("Kurulum yolu: {}", inst.exe_path.display()),
                                None if entry.id.is_coming_soon() => {
                                    "Durum: Geliştirme planında".to_string()
                                }
                                None => "Kurulum yolu: Bulunamadı (GitHub Releases'tan tek tıkla kurulabilir)".to_string(),
                            };
                            ui.label(
                                egui::RichText::new(path_txt)
                                    .font(regular_font(10.8))
                                    .color(pal.text_muted),
                            );
                            let exts = entry
                                .id
                                .supported_extensions()
                                .iter()
                                .map(|e| format!(".{}", e))
                                .collect::<Vec<_>>()
                                .join("  ");
                            ui.label(
                                egui::RichText::new(format!("Formatlar: {}", exts))
                                    .font(regular_font(10.5))
                                    .color(pal.text_muted),
                            );

                            ui.add_space(10.0);
                            ui.horizontal_wrapped(|ui| {
                                if entry.id.is_coming_soon() {
                                    ui.add_enabled_ui(false, |ui| {
                                        let _ = fluent_secondary_btn(ui, pal, "Yakında", 86.0);
                                    });
                                } else {
                                    if entry.installed.is_some()
                                        && fluent_primary_btn_colored(ui, brand, "Aç", 78.0)
                                            .clicked()
                                    {
                                        self.launch_app_by_id(ctx, entry.id, None);
                                    }
                                    if entry.has_update()
                                        && fluent_primary_btn_colored(ui, pal.accent, "Güncelle", 92.0)
                                            .clicked()
                                    {
                                        self.start_install_or_update(ctx, UpdateTarget::App(entry.id));
                                    } else if entry.installed.is_none()
                                        && fluent_primary_btn_colored(ui, brand, "GitHub'dan Kur", 118.0)
                                            .clicked()
                                    {
                                        self.start_install_or_update(ctx, UpdateTarget::App(entry.id));
                                    }
                                    if fluent_secondary_btn(ui, pal, "Özel Yol Seç...", 114.0)
                                        .clicked()
                                    {
                                        if let Some(p) = rfd::FileDialog::new()
                                            .set_title(format!("{} çalıştırılabilir dosyasını seçin", entry.id.name()))
                                            .add_filter("Uygulama (*.exe)", &["exe"])
                                            .pick_file()
                                        {
                                            self.settings.custom_app_paths.insert(entry.id, p);
                                            self.settings.save();
                                            self.refresh_local_state();
                                        }
                                    }
                                    if let Some(ref inst) = entry.installed {
                                        if let Some(dir) = inst.exe_path.parent() {
                                            if fluent_secondary_btn(ui, pal, "Klasörü Aç", 94.0)
                                                .clicked()
                                            {
                                                let _ = open_folder(dir);
                                            }
                                        }
                                    }
                                    if let Some(ref url) = entry.latest_html_url {
                                        if fluent_secondary_btn(ui, pal, "Sürüm Notları", 104.0)
                                            .clicked()
                                        {
                                            let _ = open_external_url(url);
                                        }
                                    }
                                }
                            });
                        });
                    });
                });
            ui.add_space(10.0);
        }
    }

    fn draw_recent_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Birleşik Son Dosyalar")
                    .font(bold_font(18.0))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if fluent_secondary_btn(ui, pal, "Dosya Aç...", 96.0).clicked() {
                    self.open_any_file_dialog(ctx);
                }
                if fluent_secondary_btn(ui, pal, "Yenile", 76.0).clicked() {
                    self.refresh_local_state();
                }
            });
        });
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.recent_search)
                    .desired_width(240.0)
                    .hint_text("Dosya adı veya klasör ara..."),
            );
            ui.add_space(6.0);
            for &flt in RecentFilter::ALL {
                let active = self.recent_filter == flt;
                let btn = egui::Button::new(
                    egui::RichText::new(flt.label_tr())
                        .font(if active { bold_font(11.5) } else { regular_font(11.5) })
                        .color(if active { Color32::WHITE } else { pal.text_primary }),
                )
                .fill(if active { pal.accent } else { pal.card_bg })
                .stroke(Stroke::new(1.0_f32, if active { pal.accent } else { pal.border }))
                .corner_radius(CornerRadius::same(14));
                let r = ui.add(btn);
                if r.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if r.clicked() {
                    self.recent_filter = flt;
                }
            }
        });

        ui.add_space(10.0);
        let filtered: Vec<RecentFileEntry> =
            filter_recent_entries(&self.recent_files, self.recent_filter, &self.recent_search)
                .into_iter()
                .cloned()
                .collect();
        self.draw_recent_list(ui, ctx, pal, &filtered, false);
    }

    fn draw_recent_list(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
        entries: &[RecentFileEntry],
        compact: bool,
    ) {
        if entries.is_empty() {
            Frame::new()
                .fill(pal.card_bg)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Henüz son dosya bulunamadı.")
                                .font(bold_font(13.0))
                                .color(pal.text_primary),
                        );
                        ui.label(
                            egui::RichText::new(
                                "AnvilGrid veya AnvilWrite ile dosya açtığınızda ya da bu pencereye sürükleyip bıraktığınızda burada listelenir.",
                            )
                            .font(regular_font(11.2))
                            .color(pal.text_muted),
                        );
                    });
                });
            return;
        }

        let mut open_target: Option<PathBuf> = None;
        let mut pin_target: Option<PathBuf> = None;
        let mut reveal_target: Option<PathBuf> = None;

        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (idx, item) in entries.iter().enumerate() {
                    if idx > 0 {
                        let y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.max_rect().min.x + 8.0, y),
                                Pos2::new(ui.max_rect().max.x - 8.0, y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                    }
                    let row_h = if compact { 42.0 } else { 46.0 };
                    ui.horizontal_centered(|ui| {
                        ui.set_min_height(row_h);
                        let badge_col = match item.app {
                            AppId::AnvilGrid => pal.grid_green,
                            AppId::AnvilWrite => pal.write_blue,
                            AppId::AnvilPress => pal.press_violet,
                        };
                        paint_badge(ui, item.app.short_badge(), badge_col, Color32::WHITE);
                        ui.add_space(4.0);

                        let main_w = (ui.available_width() - 160.0).max(140.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(main_w, row_h),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.add_space(4.0);
                                let name_resp = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&item.file_name)
                                            .font(bold_font(12.2))
                                            .color(if item.exists {
                                                pal.text_primary
                                            } else {
                                                pal.text_muted
                                            }),
                                    )
                                    .truncate()
                                    .sense(Sense::click()),
                                );
                                if name_resp.hovered() && item.exists {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if name_resp.clicked() && item.exists {
                                    open_target = Some(item.path.clone());
                                }
                                let sub = if item.exists {
                                    item.folder_display.clone()
                                } else {
                                    format!("(Dosya taşındı veya silindi) • {}", item.folder_display)
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(sub)
                                            .font(regular_font(10.3))
                                            .color(pal.text_muted),
                                    )
                                    .truncate(),
                                );
                            },
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // Gezginde göster
                            let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                            if rresp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                ui.painter()
                                    .rect_filled(rr, CornerRadius::same(5), pal.btn_hover_bg);
                            }
                            paint_icon(ui.painter(), rr.shrink(5.0), Icon::Folder, pal.icon_stroke);
                            if rresp.on_hover_text("Klasörde Göster").clicked() {
                                reveal_target = Some(item.path.clone());
                            }

                            // Sabitle / Kaldır
                            let (pr, presp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                            if presp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                ui.painter()
                                    .rect_filled(pr, CornerRadius::same(5), pal.btn_hover_bg);
                            }
                            paint_icon(
                                ui.painter(),
                                pr.shrink(5.0),
                                if item.pinned { Icon::PinFilled } else { Icon::Pin },
                                if item.pinned { pal.accent_bright } else { pal.text_muted },
                            );
                            if presp
                                .on_hover_text(if item.pinned {
                                    "Sabitlemeyi Kaldır"
                                } else {
                                    "Üste Sabitle"
                                })
                                .clicked()
                            {
                                pin_target = Some(item.path.clone());
                            }

                            // Aç düğmesi
                            if item.exists {
                                let (or, oresp) =
                                    ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                                if oresp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    ui.painter()
                                        .rect_filled(or, CornerRadius::same(5), pal.btn_hover_bg);
                                }
                                paint_icon(ui.painter(), or.shrink(6.0), Icon::Play, badge_col);
                                if oresp
                                    .on_hover_text(format!("{} ile Aç", item.app.name()))
                                    .clicked()
                                {
                                    open_target = Some(item.path.clone());
                                }
                            }

                            ui.label(
                                egui::RichText::new(item.size_display())
                                    .font(regular_font(10.5))
                                    .color(pal.text_muted),
                            );
                        });
                    });
                }
            });

        if let Some(p) = open_target {
            self.open_file_routed(ctx, &p);
        }
        if let Some(p) = pin_target {
            self.settings.toggle_pin(&p);
            self.refresh_local_state();
        }
        if let Some(p) = reveal_target {
            if let Err(e) = reveal_in_explorer(&p) {
                self.status_banner = Some((e, true));
            }
        }
    }

    fn draw_settings_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        ui.label(
            egui::RichText::new("Ayarlar ve Tema Eşitleme")
                .font(bold_font(18.0))
                .color(pal.text_primary),
        );
        ui.add_space(10.0);

        // 1. 5 Ortak Tema Kartı
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new("Arayüz Teması (Anvil Forge · AnvilGrid · AnvilWrite)")
                        .font(bold_font(13.5))
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);

                let mut picked_theme: Option<ThemeMode> = None;
                for &mode in ThemeMode::ALL {
                    let selected = self.settings.theme == mode;
                    let prev = ForgePalette::for_mode(mode);
                    let card_w = (ui.available_width() - 4.0).max(280.0);
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::new(card_w, 46.0), Sense::click());
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let bg = if selected {
                        pal.btn_active_bg
                    } else if resp.hovered() {
                        pal.btn_hover_bg
                    } else {
                        pal.input_bg
                    };
                    let stroke = if selected {
                        Stroke::new(1.5_f32, pal.accent_bright)
                    } else {
                        Stroke::new(1.0_f32, pal.border)
                    };
                    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
                    ui.painter()
                        .rect_stroke(rect, CornerRadius::same(8), stroke, egui::StrokeKind::Inside);

                    // 48×30 mini pencere önizlemesi
                    let mini = Rect::from_min_size(
                        Pos2::new(rect.min.x + 10.0, rect.center().y - 15.0),
                        Vec2::new(48.0, 30.0),
                    );
                    ui.painter()
                        .rect_filled(mini, CornerRadius::same(4), prev.canvas_bg);
                    let top_bar = Rect::from_min_size(mini.min, Vec2::new(48.0, 8.0));
                    ui.painter()
                        .rect_filled(top_bar, CornerRadius::same(2), prev.title_bg);
                    let side_bar =
                        Rect::from_min_size(Pos2::new(mini.min.x, mini.min.y + 8.0), Vec2::new(12.0, 22.0));
                    ui.painter()
                        .rect_filled(side_bar, CornerRadius::ZERO, prev.sidebar_bg);
                    ui.painter().rect_stroke(
                        mini,
                        CornerRadius::same(4),
                        Stroke::new(1.0_f32, prev.border),
                        egui::StrokeKind::Inside,
                    );

                    let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(mini.max.x + 10.0, rect.min.y),
                        Pos2::new(rect.max.x - 10.0, rect.max.y),
                    ));
                    clip.text(
                        Pos2::new(mini.max.x + 12.0, rect.min.y + 15.0),
                        Align2::LEFT_CENTER,
                        mode.label_tr(),
                        bold_font(12.2),
                        pal.text_primary,
                    );
                    clip.text(
                        Pos2::new(mini.max.x + 12.0, rect.min.y + 32.0),
                        Align2::LEFT_CENTER,
                        mode.desc_tr(),
                        regular_font(10.5),
                        pal.text_muted,
                    );
                    if resp.clicked() {
                        picked_theme = Some(mode);
                    }
                    ui.add_space(4.0);
                }

                if let Some(m) = picked_theme {
                    self.set_theme(ctx, m);
                }

                ui.add_space(8.0);
                let mut changed = false;
                changed |= ui
                    .checkbox(
                        &mut self.settings.sync_theme_to_apps,
                        "Tema değişikliğini AnvilGrid ve AnvilWrite ayarlarına otomatik eşitle",
                    )
                    .changed();
                if changed {
                    self.settings.save();
                }
                ui.add_space(4.0);
                if fluent_secondary_btn(ui, pal, "Şimdi Tüm Uygulamalara Eşitle", 190.0).clicked() {
                    let n = sync_theme_to_all_apps(self.settings.theme);
                    self.status_banner = Some((
                        format!(
                            "'{}' teması {} uygulamaya eşitlendi.",
                            self.settings.theme.short_label_tr(),
                            n
                        ),
                        false,
                    ));
                }
            });

        ui.add_space(12.0);

        // 2. Başlatıcı Davranışı & Hakkında
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new("Genel Tercihler ve Güncelleme")
                        .font(bold_font(13.5))
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                let mut changed = false;
                changed |= ui
                    .checkbox(
                        &mut self.settings.auto_check_updates,
                        "Başlangıçta tüm uygulamalar için GitHub Releases güncellemelerini denetle",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.settings.minimize_on_launch,
                        "Bir uygulama başlatıldığında Anvil Forge'u simge durumuna küçült",
                    )
                    .changed();
                if changed {
                    self.settings.save();
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(
                    egui::RichText::new(format!("Anvil Forge v{}", CURRENT_VERSION))
                        .font(bold_font(13.0))
                        .color(pal.accent_bright),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "Ayar dosyası: {}",
                        ForgeSettings::config_path().display()
                    ))
                    .font(regular_font(10.8))
                    .color(pal.text_muted),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if fluent_secondary_btn(ui, pal, "Güncellemeleri Denetle", 156.0).clicked() {
                        self.trigger_update_check(ctx);
                    }
                    if self.forge_has_update() {
                        let ver = self
                            .forge_latest
                            .as_ref()
                            .map(|r| r.version.as_str())
                            .unwrap_or("yeni");
                        if fluent_primary_btn_colored(
                            ui,
                            pal.accent,
                            &format!("Anvil Forge v{} Güncelle", ver),
                            172.0,
                        )
                        .clicked()
                        {
                            self.start_install_or_update(ctx, UpdateTarget::Forge);
                        }
                    }
                });
            });
    }

    fn draw_command_palette(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        #[derive(Clone)]
        enum CmdAction {
            Launch(AppId),
            OpenFile(PathBuf),
            Nav(NavTab),
            Theme(ThemeMode),
            CheckUpdates,
        }

        let mut items: Vec<(String, String, CmdAction)> = vec![
            (
                "AnvilGrid — Yeni Tablo Başlat".to_string(),
                "Uygulama".to_string(),
                CmdAction::Launch(AppId::AnvilGrid),
            ),
            (
                "AnvilWrite — Yeni Belge Başlat".to_string(),
                "Uygulama".to_string(),
                CmdAction::Launch(AppId::AnvilWrite),
            ),
            (
                "Güncellemeleri Denetle (Tümü)".to_string(),
                "F5".to_string(),
                CmdAction::CheckUpdates,
            ),
            (
                "Uygulamalar ve Sürüm Yöneticisi".to_string(),
                "Sekme".to_string(),
                CmdAction::Nav(NavTab::Apps),
            ),
            (
                "Son Dosyalar".to_string(),
                "Sekme".to_string(),
                CmdAction::Nav(NavTab::Recent),
            ),
            (
                "Ayarlar ve Tema Eşitleme".to_string(),
                "Ctrl+,".to_string(),
                CmdAction::Nav(NavTab::Settings),
            ),
        ];
        for &m in ThemeMode::ALL {
            items.push((
                format!("Tema: {}", m.label_tr()),
                "Tema".to_string(),
                CmdAction::Theme(m),
            ));
        }
        for r in self.recent_files.iter().filter(|f| f.exists).take(12) {
            items.push((
                r.file_name.clone(),
                r.app.name().to_string(),
                CmdAction::OpenFile(r.path.clone()),
            ));
        }

        let q = self.command_query.trim().to_lowercase();
        let filtered: Vec<(String, String, CmdAction)> = items
            .into_iter()
            .filter(|(t, c, _)| {
                q.is_empty() || t.to_lowercase().contains(&q) || c.to_lowercase().contains(&q)
            })
            .collect();

        if !filtered.is_empty() {
            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                self.command_selected = (self.command_selected + 1) % filtered.len();
            } else if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                self.command_selected = (self.command_selected + filtered.len() - 1) % filtered.len();
            }
            self.command_selected = self.command_selected.min(filtered.len() - 1);
        } else {
            self.command_selected = 0;
        }

        let mut exec: Option<CmdAction> = None;
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            if let Some((_, _, act)) = filtered.get(self.command_selected) {
                exec = Some(act.clone());
            }
        }

        let mut open = true;
        egui::Window::new("Hızlı Başlatıcı (Ctrl+K)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 68.0))
            .show(ctx, |ui| {
                ui.set_width(480.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.command_query)
                        .desired_width(480.0)
                        .hint_text("Uygulama, tema veya son dosya yazın... (↑/↓, Enter, Esc)"),
                );
                resp.request_focus();
                ui.add_space(6.0);

                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (idx, (title, cat, act)) in filtered.iter().enumerate() {
                            let sel = idx == self.command_selected;
                            let (r, bresp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 30.0),
                                Sense::click(),
                            );
                            if bresp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                self.command_selected = idx;
                            }
                            if sel || bresp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    if sel { pal.btn_active_bg } else { pal.btn_hover_bg },
                                );
                            }
                            ui.painter().text(
                                Pos2::new(r.min.x + 10.0, r.center().y),
                                Align2::LEFT_CENTER,
                                title,
                                if sel { bold_font(12.0) } else { regular_font(12.0) },
                                pal.text_primary,
                            );
                            ui.painter().text(
                                Pos2::new(r.max.x - 10.0, r.center().y),
                                Align2::RIGHT_CENTER,
                                cat,
                                regular_font(10.5),
                                pal.text_muted,
                            );
                            if bresp.clicked() {
                                exec = Some(act.clone());
                            }
                        }
                        if filtered.is_empty() {
                            ui.label(
                                egui::RichText::new("Eşleşen sonuç bulunamadı.")
                                    .color(pal.text_muted),
                            );
                        }
                    });
            });

        if !open {
            self.command_palette_open = false;
        }
        if let Some(act) = exec {
            self.command_palette_open = false;
            match act {
                CmdAction::Launch(id) => self.launch_app_by_id(ctx, id, None),
                CmdAction::OpenFile(p) => self.open_file_routed(ctx, &p),
                CmdAction::Nav(tab) => self.active_tab = tab,
                CmdAction::Theme(m) => self.set_theme(ctx, m),
                CmdAction::CheckUpdates => self.trigger_update_check(ctx),
            }
        }
    }

    fn draw_drop_overlay(&self, ctx: &egui::Context, pal: &ForgePalette) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let target = hovered
            .first()
            .and_then(|f| f.path.as_deref())
            .and_then(route_file_to_app);
        let (box_bg, label) = match target {
            Some(AppId::AnvilGrid) => (pal.grid_green, "AnvilGrid ile açmak için bırakın"),
            Some(AppId::AnvilWrite) => (pal.write_blue, "AnvilWrite ile açmak için bırakın"),
            Some(AppId::AnvilPress) => (pal.press_violet, "AnvilPress (Yakında)"),
            None => (pal.accent, "Dosyayı açmak için buraya bırakın"),
        };

        let screen = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::new("anvilforge_drop_overlay"),
        ));
        painter.rect_filled(
            screen,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(12, 18, 30, 145),
        );
        let box_r = Rect::from_center_size(screen.center(), Vec2::new(380.0, 92.0));
        painter.rect_filled(box_r, CornerRadius::same(12), box_bg);
        painter.rect_stroke(
            box_r,
            CornerRadius::same(12),
            Stroke::new(2.0_f32, Color32::WHITE),
            egui::StrokeKind::Inside,
        );
        painter.text(
            box_r.center(),
            Align2::CENTER_CENTER,
            label,
            bold_font(14.5),
            Color32::WHITE,
        );
    }
}

impl eframe::App for AnvilForgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_frame(ctx);
    }
}

fn top_bar_icon_btn(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    light_top: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let hover_bg = if light_top {
            Color32::from_rgba_unmultiplied(15, 23, 42, 16)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 26)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(5), hover_bg);
    }
    paint_icon(ui.painter(), rect.shrink(6.0), icon, color);
    resp.on_hover_text(tooltip)
}

fn sidebar_nav_item(
    ui: &mut Ui,
    pal: &ForgePalette,
    icon: Icon,
    label: &str,
    selected: bool,
    badge: Option<(String, Color32)>,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.btn_active_bg);
        let pill = Rect::from_min_size(
            Pos2::new(rect.min.x + 2.0, rect.center().y - 9.0),
            Vec2::new(3.0, 18.0),
        );
        ui.painter()
            .rect_filled(pill, CornerRadius::same(2), pal.accent_bright);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.btn_hover_bg);
    }

    let icon_r = Rect::from_min_size(
        Pos2::new(rect.min.x + 12.0, rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    paint_icon(
        ui.painter(),
        icon_r,
        icon,
        if selected { pal.accent_bright } else { pal.icon_stroke },
    );

    ui.painter().text(
        Pos2::new(icon_r.max.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected { bold_font(12.2) } else { regular_font(12.2) },
        pal.text_primary,
    );

    if let Some((txt, bg)) = badge {
        let g = ui
            .painter()
            .layout_no_wrap(txt.clone(), bold_font(10.0), Color32::WHITE);
        let bw = (g.size().x + 10.0).max(18.0);
        let br = Rect::from_center_size(Pos2::new(rect.max.x - bw * 0.5 - 8.0, rect.center().y), Vec2::new(bw, 17.0));
        ui.painter().rect_filled(br, CornerRadius::same(8), bg);
        ui.painter().text(
            br.center(),
            Align2::CENTER_CENTER,
            txt,
            bold_font(10.0),
            Color32::WHITE,
        );
    }
    resp
}

fn load_png_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let cimg = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    Some(ctx.load_texture(name, cimg, TextureOptions::LINEAR))
}

fn read_rss_mb() -> f64 {
    memory_stats::memory_stats()
        .map(|m| m.physical_mem as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0)
}
