//! Anvil Forge — UI/UX Pro Max tam duyarlı (responsive) Fluent arayüzü.
//!
//! 640px'ten 2560px'e kadar sıfır sıkışma, sıfır taşma ve sıfır boşluk:
//! - 3 kademeli duyarlı sol menü (`200px` tam → `164px` kompakt → `56px` simge rayı)
//! - Eşit yükseklikli, alt eylem şeridi sabitli uygulama kartları (3 / 2 / 1 sütun)
//! - Sabit 46px piksel-hizalı Son Dosyalar satırları (sıfır dikey boşluk, tam kırpma)
//! - Çerçevesiz 36px birleşik Fluent üst bar (`− □/❐ ×`)

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use egui::{
    Align2, Color32, ColorImage, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::catalog::{
    detect_installed_app, fold_turkish_search, is_newer_version, launch_app,
    launch_app_with_template, open_external_url, open_folder, reveal_in_explorer,
    route_file_to_app, AppEntry, AppId, QuickTemplate,
};
use crate::icons::{paint_icon, Icon};
use crate::recent::{
    collect_recent_files, filter_recent_entries, remove_recent_from_app_files, RecentFileEntry,
    RecentFilter,
};
use crate::settings::{sync_theme_to_installed_apps, ForgeSettings};
use crate::theme::{
    apply_forge_theme, bold_font, fluent_primary_btn_colored, fluent_secondary_btn, paint_badge,
    regular_font, ForgePalette, ThemeMode,
};
use crate::updater::{
    check_all_releases_async, cleanup_old_binary, download_and_install_async, uninstall_app_async,
    ForgeBgEvent, RepoRelease, UpdateTarget, CURRENT_VERSION,
};
use crate::win_chrome;
use crate::win_tray::{self, SystemTrayHandle, TrayCommand};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    pub pending_release_checks: usize,
    pub check_generation: u64,
    pub check_had_error: bool,
    pub update_queue: VecDeque<UpdateTarget>,
    pub status_banner: Option<(String, bool)>,
    pub confirm_uninstall: Option<AppId>,

    pub command_palette_open: bool,
    pub command_query: String,
    pub command_selected: usize,

    pub ram_mb: f64,
    last_ram_poll: Instant,
    last_bg_update_poll: Instant,
    applied_theme: Option<ThemeMode>,

    bg_tx: Sender<ForgeBgEvent>,
    bg_rx: Receiver<ForgeBgEvent>,

    tray_tx: Sender<TrayCommand>,
    tray_rx: Receiver<TrayCommand>,
    tray_handle: Option<SystemTrayHandle>,
    pub allow_quit_from_tray: bool,
    pub hidden_in_tray: bool,
    pending_start_minimized: bool,

    forge_tex: Option<TextureHandle>,
    app_textures: HashMap<AppId, TextureHandle>,
    last_icon_ppp: f32,

    /// Duyarlı yerleşim ve çakışma testi telemetrisi
    #[allow(dead_code)]
    pub last_top_bar_bounds: (f32, f32),
    #[allow(dead_code)]
    pub last_sidebar_width: f32,
    #[allow(dead_code)]
    pub last_card_rects: Vec<Rect>,
    #[allow(dead_code)]
    pub last_recent_row_rects: Vec<Rect>,
    #[allow(dead_code)]
    pub last_banner_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_scroll_rect: Option<Rect>,
}

impl AnvilForgeApp {
    #[allow(dead_code)]
    pub fn new(ctx: &egui::Context) -> Self {
        Self::new_with_opts(ctx, false)
    }

    pub fn new_with_opts(ctx: &egui::Context, start_minimized: bool) -> Self {
        crate::fonts::init_system_fonts(ctx);
        cleanup_old_binary();

        let mut settings = ForgeSettings::load();
        if !cfg!(test) {
            settings.start_with_windows = win_tray::is_windows_autostart_enabled();
        }
        apply_forge_theme(ctx, settings.theme);

        let (bg_tx, bg_rx) = mpsc::channel();
        let (tray_tx, tray_rx) = mpsc::channel();
        let tray_handle = if !cfg!(test) && settings.minimize_to_tray {
            Some(SystemTrayHandle::start(tray_tx.clone(), ctx.clone()))
        } else {
            None
        };
        let mut app = Self {
            settings,
            active_tab: NavTab::Home,
            apps: AppId::ALL.iter().copied().map(AppEntry::new).collect(),
            recent_files: Vec::new(),
            recent_filter: RecentFilter::All,
            recent_search: String::new(),
            forge_latest: None,
            forge_busy: None,
            pending_release_checks: 0,
            check_generation: 0,
            check_had_error: false,
            update_queue: VecDeque::new(),
            status_banner: None,
            confirm_uninstall: None,
            command_palette_open: false,
            command_query: String::new(),
            command_selected: 0,
            ram_mb: read_rss_mb(),
            last_ram_poll: Instant::now(),
            last_bg_update_poll: Instant::now(),
            applied_theme: None,
            bg_tx,
            bg_rx,
            tray_tx,
            tray_rx,
            tray_handle,
            allow_quit_from_tray: false,
            hidden_in_tray: false,
            pending_start_minimized: start_minimized && !cfg!(test),
            forge_tex: None,
            app_textures: HashMap::new(),
            last_icon_ppp: 0.0,
            last_top_bar_bounds: (0.0, 1140.0),
            last_sidebar_width: 200.0,
            last_card_rects: Vec::new(),
            last_recent_row_rects: Vec::new(),
            last_banner_rect: None,
            last_scroll_rect: None,
        };
        app.refresh_local_state();
        if !cfg!(test) && app.settings.auto_check_updates {
            app.trigger_update_check(ctx);
        }
        app
    }

    fn sync_tray_handle(&mut self, ctx: &egui::Context) {
        if cfg!(test) {
            return;
        }
        if self.settings.minimize_to_tray {
            if self.tray_handle.is_none() {
                self.tray_handle = Some(SystemTrayHandle::start(
                    self.tray_tx.clone(),
                    ctx.clone(),
                ));
            }
        } else {
            self.tray_handle = None;
            self.hidden_in_tray = false;
        }
    }

    pub fn launch_quick_template(&mut self, ctx: &egui::Context, tpl: QuickTemplate) {
        let id = tpl.app();
        let exe = self
            .app_entry(id)
            .and_then(|a| a.installed.as_ref().map(|i| i.exe_path.clone()));
        let Some(exe_path) = exe else {
            self.status_banner = Some((
                format!(
                    "{} şablonu için önce {} uygulamasını kurun (Uygulamalar sekmesi).",
                    tpl.label_tr(),
                    id.name()
                ),
                true,
            ));
            self.active_tab = NavTab::Apps;
            return;
        };
        match launch_app_with_template(&exe_path, tpl.cli_slug()) {
            Ok(()) => {
                self.status_banner = Some((
                    format!("{} — '{}' şablonu ile başlatıldı.", id.name(), tpl.label_tr()),
                    false,
                ));
                if self.settings.minimize_on_launch {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
            }
            Err(e) => {
                self.status_banner = Some((e, true));
            }
        }
    }

    pub fn start_uninstall(&mut self, ctx: &egui::Context, id: AppId) {
        self.confirm_uninstall = None;
        if self.is_any_install_busy() {
            self.status_banner = Some((
                "Devam eden bir kurulum veya kaldırma işlemi var; bitmesini bekleyin.".to_string(),
                true,
            ));
            return;
        }
        let uninst = self
            .app_entry(id)
            .and_then(|a| a.installed.as_ref())
            .and_then(|i| i.uninstaller_path.clone());
        let Some(path) = uninst else {
            self.status_banner = Some((
                format!("{} için kaldırıcı (unins000.exe) bulunamadı.", id.name()),
                true,
            ));
            return;
        };
        if let Some(e) = self.app_entry_mut(id) {
            e.busy_status = Some("Kaldırılıyor...".to_string());
        }
        uninstall_app_async(id, path, self.bg_tx.clone(), ctx.clone());
    }

    pub fn palette(&self) -> ForgePalette {
        ForgePalette::for_mode(self.settings.theme)
    }

    pub fn is_any_install_busy(&self) -> bool {
        self.forge_busy.is_some() || self.apps.iter().any(|a| a.busy_status.is_some())
    }

    pub fn installed_app_ids(&self) -> Vec<AppId> {
        self.apps
            .iter()
            .filter(|a| a.installed.is_some())
            .map(|a| a.id)
            .collect()
    }

    pub fn refresh_local_state(&mut self) {
        for entry in &mut self.apps {
            entry.installed = detect_installed_app(entry.id, &self.settings.custom_app_paths);
        }
        self.recent_files = collect_recent_files(&self.settings);
    }

    pub fn trigger_update_check(&mut self, ctx: &egui::Context) {
        if self.pending_release_checks > 0 {
            return;
        }
        self.check_generation = self.check_generation.wrapping_add(1);
        self.check_had_error = false;
        self.status_banner = Some(("Güncellemeler denetleniyor...".to_string(), false));
        self.pending_release_checks =
            check_all_releases_async(self.check_generation, self.bg_tx.clone(), ctx.clone());
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.settings.theme = mode;
        self.settings.save();
        apply_forge_theme(ctx, mode);
        self.applied_theme = Some(mode);
        if self.settings.sync_theme_to_apps && !cfg!(test) {
            let ids = self.installed_app_ids();
            let n = sync_theme_to_installed_apps(mode, &ids);
            self.status_banner = Some((
                if n > 0 {
                    format!(
                        "Tema '{}' olarak güncellendi ({} uygulamaya eşitlendi).",
                        mode.short_label_tr(),
                        n
                    )
                } else {
                    format!("Tema '{}' olarak güncellendi.", mode.short_label_tr())
                },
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

    pub fn installed_available_count(&self) -> (usize, usize) {
        let total = self.apps.iter().filter(|a| !a.id.is_coming_soon()).count();
        let inst = self
            .apps
            .iter()
            .filter(|a| !a.id.is_coming_soon() && a.installed.is_some())
            .count();
        (inst, total)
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
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("klasör");
            self.status_banner = Some((
                format!(
                    "Klasör doğrudan açılamaz: {} (Lütfen bir belge, tablo veya PDF dosyası bırakın).",
                    name
                ),
                true,
            ));
            return;
        }
        let Some(target_app) = route_file_to_app(path) else {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dosya");
            self.status_banner = Some((
                format!(
                    "Desteklenmeyen dosya türü: {} (Desteklenenler: .xlsx, .csv, .ods, .docx, .rtf, .md, .txt, .awdoc, .pdf)",
                    name
                ),
                true,
            ));
            return;
        };
        self.settings.unhide_recent(path);
        self.launch_app_by_id(ctx, target_app, Some(path));
    }

    pub fn open_any_file_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Anvil ile Dosya Aç")
            .add_filter(
                "Desteklenen Belgeler, Tablolar ve PDF",
                &[
                    "xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods", "docx", "awdoc", "rtf",
                    "md", "markdown", "txt", "pdf",
                ],
            )
            .add_filter("PDF Belgesi (*.pdf)", &["pdf"])
            .add_filter(
                "Elektronik Tablo (*.xlsx, *.csv, *.ods)",
                &["xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods"],
            )
            .add_filter(
                "Belge (*.docx, *.rtf, *.md, *.txt, *.awdoc)",
                &["docx", "awdoc", "rtf", "md", "markdown", "txt"],
            )
            .pick_file()
        {
            self.open_file_routed(ctx, &path);
        }
    }

    pub fn start_install_or_update(&mut self, ctx: &egui::Context, target: UpdateTarget) {
        // Eşzamanlı UAC / geçici dosya çakışmasını önle: bir kurulum sürüyorsa kuyruğa ekle!
        if self.is_any_install_busy() {
            if !self.update_queue.contains(&target) {
                self.update_queue.push_back(target);
                self.status_banner = Some((
                    format!(
                        "{} sıraya alındı (mevcut kurulum bitince otomatik başlayacak).",
                        target.display_name()
                    ),
                    false,
                ));
            }
            return;
        }

        let (dl_url, is_setup, html_url) = match target {
            UpdateTarget::Forge => {
                if let Some(ref r) = self.forge_latest {
                    (
                        r.download_url.clone(),
                        r.is_setup_installer,
                        Some(r.html_url.clone()),
                    )
                } else {
                    (
                        None,
                        false,
                        Some(format!(
                            "https://github.com/{}/AnvilForge/releases",
                            crate::updater::GITHUB_OWNER
                        )),
                    )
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
                    (None, false, None)
                }
            }
        };

        let Some(url) = dl_url.filter(|_| is_setup) else {
            if let Some(page) = html_url {
                match open_external_url(&page) {
                    Ok(()) => {
                        self.status_banner = Some((
                            format!("{} sürüm sayfası tarayıcıda açıldı.", target.display_name()),
                            false,
                        ));
                    }
                    Err(e) => {
                        self.status_banner = Some((e, true));
                    }
                }
            } else {
                self.status_banner = Some((
                    format!(
                        "{} için kurulum paketi bulunamadı. Önce Yenile (F5) deneyin.",
                        target.display_name()
                    ),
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
        download_and_install_async(target, url, self.bg_tx.clone(), ctx.clone());
    }

    pub fn update_all_available(&mut self, ctx: &egui::Context) {
        let mut targets: Vec<UpdateTarget> = self
            .apps
            .iter()
            .filter(|a| a.has_update() && a.busy_status.is_none())
            .map(|a| UpdateTarget::App(a.id))
            .collect();
        // Anvil Forge kendini en sona koyar (çünkü kendi güncellemesi uygulamayı kapatır!)
        if self.forge_has_update() && self.forge_busy.is_none() {
            targets.push(UpdateTarget::Forge);
        }
        for t in targets {
            self.start_install_or_update(ctx, t);
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        let mut finished_batch = false;
        let mut launch_next_queued = false;

        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                ForgeBgEvent::ReleaseChecked {
                    generation,
                    target,
                    result,
                } => {
                    if generation != self.check_generation {
                        continue;
                    }
                    self.pending_release_checks = self.pending_release_checks.saturating_sub(1);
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
                            self.check_had_error = true;
                            self.status_banner = Some((
                                format!("{} denetlenemedi: {}", target.display_name(), err),
                                true,
                            ));
                        }
                    }
                    if self.pending_release_checks == 0 {
                        finished_batch = true;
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
                ForgeBgEvent::InstallFinished {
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
                        format!("{} kurulumu tamamlandı.", target.display_name()),
                        false,
                    ));
                    if is_self_update {
                        self.update_queue.clear();
                        self.allow_quit_from_tray = true;
                        self.hidden_in_tray = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        launch_next_queued = true;
                    }
                }
                ForgeBgEvent::UninstallFinished { id } => {
                    if let Some(e) = self.app_entry_mut(id) {
                        e.busy_status = None;
                    }
                    self.refresh_local_state();
                    self.status_banner = Some((
                        format!("{} kaldırma işlemi tamamlandı.", id.name()),
                        false,
                    ));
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
                    self.status_banner =
                        Some((format!("{}: {}", target.display_name(), error), true));
                    launch_next_queued = true;
                }
            }
        }

        if finished_batch && !self.check_had_error {
            let upd = self.total_update_count();
            if upd == 0 {
                self.status_banner = Some(("Tüm uygulamalar güncel.".to_string(), false));
            } else {
                self.status_banner = Some((
                    format!("{} yeni güncelleme bulundu.", upd),
                    false,
                ));
                if self.hidden_in_tray {
                    if let Some(ref tray) = self.tray_handle {
                        tray.show_balloon(
                            "Anvil Forge — Güncelleme Hazır",
                            &format!(
                                "{} yeni güncelleme mevcut. Yüklemek için tepsi simgesine tıklayın.",
                                upd
                            ),
                        );
                    }
                }
            }
        }

        if launch_next_queued && !self.is_any_install_busy() {
            if let Some(next_target) = self.update_queue.pop_front() {
                self.start_install_or_update(ctx, next_target);
            }
        }
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        if self.pending_start_minimized {
            self.pending_start_minimized = false;
            if self.settings.minimize_to_tray {
                self.hidden_in_tray = true;
                win_tray::hide_main_window();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }

        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::ShowWindow => {
                    self.hidden_in_tray = false;
                    win_tray::show_and_focus_main_window();
                }
                TrayCommand::NewGrid => {
                    self.launch_app_by_id(ctx, AppId::AnvilGrid, None);
                }
                TrayCommand::NewWrite => {
                    self.launch_app_by_id(ctx, AppId::AnvilWrite, None);
                }
                TrayCommand::CheckUpdates => {
                    self.trigger_update_check(ctx);
                }
                TrayCommand::Quit => {
                    self.allow_quit_from_tray = true;
                    self.hidden_in_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && self.settings.minimize_to_tray
            && !self.allow_quit_from_tray
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hidden_in_tray = true;
            win_tray::hide_main_window();
        }

        if self.hidden_in_tray && self.settings.auto_check_updates {
            if self.last_bg_update_poll.elapsed().as_secs() >= 1800 {
                self.last_bg_update_poll = Instant::now();
                self.trigger_update_check(ctx);
            } else {
                // Tepside gizliyken 30 dakikalık güncelleme kontrolünün uyuyakalmasını önler.
                ctx.request_repaint_after(std::time::Duration::from_secs(60));
            }
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        let ppp = ctx.pixels_per_point().clamp(1.0, 3.0);
        if (ppp - self.last_icon_ppp).abs() > 0.05 {
            self.forge_tex = None;
            self.app_textures.clear();
            self.last_icon_ppp = ppp;
        }
        let title_px = (20.0 * ppp).round().clamp(20.0, 64.0) as u32;
        let card_px = (40.0 * ppp).round().clamp(40.0, 128.0) as u32;
        if self.forge_tex.is_none() {
            self.forge_tex =
                load_png_texture_sized(ctx, "anvilforge_icon_tex", crate::FORGE_ICON_PNG, title_px);
        }
        for (id, bytes, name) in [
            (AppId::AnvilGrid, crate::GRID_ICON_PNG, "anvilgrid_icon_tex"),
            (AppId::AnvilWrite, crate::WRITE_ICON_PNG, "anvilwrite_icon_tex"),
            (AppId::AnvilPress, crate::PRESS_ICON_PNG, "anvilpress_icon_tex"),
        ] {
            self.app_textures.entry(id).or_insert_with(|| {
                load_png_texture_sized(ctx, name, bytes, card_px).unwrap_or_else(|| {
                    ctx.load_texture(
                        name,
                        ColorImage::new([1, 1], Color32::TRANSPARENT),
                        TextureOptions::LINEAR,
                    )
                })
            });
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
        win_chrome::ensure_safe_file_drop_registered(ctx);
        let (tb_bg, tb_txt, tb_brd, tb_dark) = self.settings.theme.window_titlebar_colors();
        win_chrome::sync_window_frame(tb_bg, tb_txt, tb_brd, tb_dark);

        if self.applied_theme != Some(self.settings.theme) {
            apply_forge_theme(ctx, self.settings.theme);
            self.applied_theme = Some(self.settings.theme);
        }

        self.ensure_textures(ctx);
        self.poll_tray(ctx);
        self.poll_background(ctx);
        self.handle_shortcuts(ctx);
        self.last_card_rects.clear();
        self.last_recent_row_rects.clear();
        self.last_banner_rect = None;
        self.last_scroll_rect = None;

        if self.last_ram_poll.elapsed().as_secs() >= 2 {
            self.ram_mb = read_rss_mb();
            self.last_ram_poll = Instant::now();
        }

        // Güvenli Win32 `WM_DROPFILES` kuyruğu + testlerdeki `raw.dropped_files` (en fazla 5 dosya/bırakma)
        let mut dropped = win_chrome::take_dropped_files();
        let raw_dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        dropped.extend(raw_dropped);
        if !dropped.is_empty() {
            let total_dropped = dropped.len();
            for p in dropped.into_iter().take(5) {
                self.open_file_routed(ctx, &p);
            }
            if total_dropped > 5 {
                self.status_banner = Some((
                    format!(
                        "{} dosya bırakıldı; güvenlik için ilk 5 dosya açıldı.",
                        total_dropped
                    ),
                    false,
                ));
            }
        }

        let pal = self.palette();
        let screen_w = ctx.screen_rect().width();

        // 1. Birleşik 36px çerçevesiz Fluent üst başlık çubuğu
        self.draw_top_bar(ctx, &pal, screen_w);

        // 2. 3 kademeli duyarlı sol menü: >=1040 → 200px, 760..1040 → 164px, <760 → 56px simge rayı!
        let (side_w, icon_rail) = if screen_w < 760.0 {
            (56.0, true)
        } else if screen_w < 1040.0 {
            (164.0, false)
        } else {
            (200.0, false)
        };
        self.last_sidebar_width = side_w;
        self.draw_sidebar(ctx, &pal, side_w, icon_rail);

        // 3. Ana içerik alanı (kaydırma çubuğu için sağda temiz 14px nefes payı!)
        let pad_left: i8 = if screen_w < 760.0 { 14 } else { 22 };
        let pad_right: i8 = if screen_w < 760.0 { 14 } else { 20 };
        let pad_y: i8 = if screen_w < 760.0 { 12 } else { 18 };
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(pal.canvas_bg)
                    .inner_margin(Margin {
                        left: pad_left,
                        right: pad_right,
                        top: pad_y,
                        bottom: pad_y,
                    }),
            )
            .show(ctx, |ui| {
                if let Some((msg, is_err)) = self.status_banner.clone() {
                    self.draw_status_banner(ui, &pal, &msg, is_err);
                    ui.add_space(10.0);
                }

                let scroll_out = egui::ScrollArea::vertical()
                    .id_salt(("anvilforge_main_scroll", self.active_tab))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Kayan dikey kaydırma çubuğunun sağdaki butonları kapatmaması için 12px sağ boşluk
                        let safe_w = (ui.available_width() - 12.0).max(240.0);
                        ui.set_max_width(safe_w);
                        match self.active_tab {
                            NavTab::Home => self.draw_home_view(ui, ctx, &pal),
                            NavTab::Apps => self.draw_apps_view(ui, ctx, &pal),
                            NavTab::Recent => self.draw_recent_view(ui, ctx, &pal),
                            NavTab::Settings => self.draw_settings_view(ui, ctx, &pal),
                        }
                    });
                self.last_scroll_rect = Some(scroll_out.inner_rect);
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

    fn draw_top_bar(&mut self, ctx: &egui::Context, pal: &ForgePalette, screen_w: f32) {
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
                    .stroke(Stroke::new(
                        1.0_f32,
                        if pal.dark || light_top {
                            pal.divider
                        } else {
                            Color32::from_rgba_unmultiplied(0, 0, 0, 30)
                        },
                    ))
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
                    if screen_w >= 720.0 {
                        ui.label(
                            egui::RichText::new(format!("v{}", CURRENT_VERSION))
                                .font(regular_font(10.5))
                                .color(top_muted_col),
                        );
                    }

                    if screen_w >= 700.0 {
                        ui.add_space(12.0);
                        let (search_w, placeholder) = if screen_w >= 920.0 {
                            (236.0, "Uygulama veya dosya ara...")
                        } else {
                            (146.0, "Ara...")
                        };
                        let (sr, sresp) =
                            ui.allocate_exact_size(Vec2::new(search_w, 24.0), Sense::click());
                        if sresp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let search_bg = if pal.dark {
                            Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                if sresp.hovered() { 22 } else { 12 },
                            )
                        } else if light_top {
                            Color32::from_rgb(if sresp.hovered() { 230 } else { 238 }, 241, 246)
                        } else {
                            Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                if sresp.hovered() { 46 } else { 28 },
                            )
                        };
                        ui.painter().rect_filled(sr, CornerRadius::same(12), search_bg);
                        let icon_r = Rect::from_min_size(
                            Pos2::new(sr.min.x + 8.0, sr.center().y - 6.0),
                            Vec2::splat(12.0),
                        );
                        paint_icon(ui.painter(), icon_r, Icon::Search, top_muted_col);
                        let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                            Pos2::new(icon_r.max.x + 5.0, sr.min.y),
                            Pos2::new(sr.max.x - 42.0, sr.max.y),
                        ));
                        clip.text(
                            Pos2::new(icon_r.max.x + 6.0, sr.center().y),
                            Align2::LEFT_CENTER,
                            placeholder,
                            regular_font(11.0),
                            top_muted_col,
                        );
                        ui.painter().text(
                            Pos2::new(sr.max.x - 8.0, sr.center().y),
                            Align2::RIGHT_CENTER,
                            "Ctrl+K",
                            regular_font(9.8),
                            top_muted_col,
                        );
                        if sresp.clicked() {
                            self.command_palette_open = true;
                            self.command_query.clear();
                            self.command_selected = 0;
                        }
                    }

                    let left_end_x = ui.cursor().min.x;
                    let mut right_min_x = ui.max_rect().max.x;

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
                        let (sep_r, _) =
                            ui.allocate_exact_size(Vec2::new(1.0, 18.0), Sense::hover());
                        ui.painter()
                            .rect_filled(sep_r, 0.0, top_icon_col.gamma_multiply(0.22));
                        ui.add_space(4.0);
                        right_min_x = right_min_x.min(sep_r.min.x - 4.0);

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
                            &format!(
                                "Tema Değiştir (Şu an: {})",
                                self.settings.theme.short_label_tr()
                            ),
                        );
                        right_min_x = right_min_x.min(r_th.rect.min.x);
                        if r_th.clicked() {
                            let next = self.settings.theme.next();
                            self.set_theme(ctx, next);
                        }

                        let r_ref = top_bar_icon_btn(
                            ui,
                            Icon::Refresh,
                            top_icon_col,
                            light_top,
                            "Uygulamaları ve güncellemeleri yenile (F5)",
                        );
                        right_min_x = right_min_x.min(r_ref.rect.min.x);
                        if r_ref.clicked() {
                            self.refresh_local_state();
                            self.trigger_update_check(ctx);
                        }

                        if screen_w < 700.0 && right_min_x - left_end_x >= 38.0 {
                            let r_s = top_bar_icon_btn(
                                ui,
                                Icon::Search,
                                top_icon_col,
                                light_top,
                                "Hızlı Arama (Ctrl+K)",
                            );
                            right_min_x = right_min_x.min(r_s.rect.min.x);
                            if r_s.clicked() {
                                self.command_palette_open = true;
                                self.command_query.clear();
                                self.command_selected = 0;
                            }
                        }

                        let rem = right_min_x - left_end_x - 14.0;
                        let upd_count = self.total_update_count();
                        if upd_count > 0 && rem >= 116.0 {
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
                                if self.pending_app_update_count() > 0 {
                                    self.active_tab = NavTab::Apps;
                                } else {
                                    self.active_tab = NavTab::Settings;
                                }
                            }
                        }
                    });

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

    fn draw_sidebar(
        &mut self,
        ctx: &egui::Context,
        pal: &ForgePalette,
        width: f32,
        icon_rail: bool,
    ) {
        let pad_x = if icon_rail { 6 } else { 10 };
        egui::SidePanel::left("anvilforge_sidebar")
            .exact_width(width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(pal.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, pal.divider))
                    .inner_margin(Margin::symmetric(pad_x, 12)),
            )
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let upd_cnt = self.pending_app_update_count();
                    let recent_cnt = self.recent_files.len();

                    for &tab in NavTab::ALL {
                        let selected = self.active_tab == tab;
                        let badge = match tab {
                            NavTab::Apps if upd_cnt > 0 => {
                                Some((upd_cnt.to_string(), pal.accent, Color32::WHITE))
                            }
                            NavTab::Recent if recent_cnt > 0 => {
                                // Açık/Beyaz ve Koyu tüm temalarda yüksek kontrastlı rozet
                                Some((recent_cnt.to_string(), pal.divider, pal.text_primary))
                            }
                            _ => None,
                        };
                        if sidebar_nav_item(
                            ui,
                            pal,
                            tab.icon(),
                            tab.label_tr(),
                            selected,
                            badge,
                            icon_rail,
                        )
                        .clicked()
                        {
                            self.active_tab = tab;
                        }
                    }
                });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(2.0);
                    if icon_rail {
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(42.0, 28.0), Sense::hover());
                        ui.painter()
                            .rect_filled(r, CornerRadius::same(6), pal.card_bg);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(6),
                            Stroke::new(1.0_f32, pal.border),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter()
                            .circle_filled(r.center(), 4.0, pal.grid_green_bright);
                        resp.on_hover_text(format!(
                            "Anvil Forge v{}\nRAM: {:.0} MB\nTema: {}",
                            CURRENT_VERSION,
                            self.ram_mb,
                            self.settings.theme.short_label_tr()
                        ));
                    } else {
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 50.0), Sense::hover());
                        ui.painter()
                            .rect_filled(r, CornerRadius::same(8), pal.card_bg);
                        ui.painter().rect_stroke(
                            r,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, pal.border),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().circle_filled(
                            Pos2::new(r.min.x + 14.0, r.min.y + 17.0),
                            3.5,
                            pal.grid_green_bright,
                        );
                        let clip = ui.painter().with_clip_rect(r.shrink2(Vec2::new(8.0, 2.0)));
                        clip.text(
                            Pos2::new(r.min.x + 23.0, r.min.y + 17.0),
                            Align2::LEFT_CENTER,
                            format!("RAM: {:.0} MB", self.ram_mb),
                            bold_font(11.0),
                            pal.text_primary,
                        );
                        clip.text(
                            Pos2::new(r.min.x + 11.0, r.min.y + 35.0),
                            Align2::LEFT_CENTER,
                            format!("Tema: {}", self.settings.theme.short_label_tr()),
                            regular_font(10.5),
                            pal.text_muted,
                        );
                    }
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
        let mut close_clicked = false;
        let frame_resp = Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(12, 7))
            .show(ui, |ui| {
                let inner_w = ui.available_width().max(180.0);
                ui.set_width(inner_w);
                // horizontal_top: dikeyde asla tüm pencereye genişlemez; sabit metin genişliği + sağda ×
                let text_w = (inner_w - 30.0).max(120.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_min_width(text_w);
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(msg).font(regular_font(11.5)).color(fg),
                                )
                                .wrap(),
                            );
                        },
                    );
                    let close_btn = ui.add(
                        egui::Button::new(
                            egui::RichText::new("×").font(bold_font(13.0)).color(fg),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::splat(22.0)),
                    );
                    if close_btn.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if close_btn.clicked() {
                        close_clicked = true;
                    }
                });
            });
        self.last_banner_rect = Some(frame_resp.response.rect);
        if close_clicked {
            self.status_banner = None;
        }
    }

    fn draw_home_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        let avail_w = ui.available_width().max(240.0);
        let (inst_cnt, total_cnt) = self.installed_available_count();
        let upd_cnt = self.total_update_count();

        // 1. Hero & Hızlı Başlat Kartı
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width((avail_w - 32.0).max(200.0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                    ui.label(
                        egui::RichText::new("Anvil Forge")
                            .font(bold_font(20.0))
                            .color(pal.text_primary),
                    );
                    paint_badge(
                        ui,
                        &format!("{}/{} Kurulu", inst_cnt, total_cnt),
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
                    );
                    if upd_cnt > 0 {
                        paint_badge(
                            ui,
                            &format!("{} Güncelleme Hazır", upd_cnt),
                            pal.accent,
                            Color32::WHITE,
                        );
                    } else {
                        paint_badge(ui, "Güncel", pal.sidebar_bg, pal.text_muted);
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Uygulamalarınızı tek yerden başlatın, güncelleyin veya dosya sürükleyip bırakarak anında açın.",
                        )
                        .font(regular_font(11.5))
                        .color(pal.text_muted),
                    )
                    .wrap(),
                );
                ui.add_space(12.0);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if fluent_primary_btn_colored(ui, pal.grid_green, "+ Yeni Tablo", 112.0)
                        .clicked()
                    {
                        self.launch_app_by_id(ctx, AppId::AnvilGrid, None);
                    }
                    if fluent_primary_btn_colored(ui, pal.write_blue, "+ Yeni Belge", 112.0)
                        .clicked()
                    {
                        self.launch_app_by_id(ctx, AppId::AnvilWrite, None);
                    }
                    if fluent_primary_btn_colored(ui, pal.press_violet, "+ PDF Düzenle", 114.0)
                        .clicked()
                    {
                        self.launch_app_by_id(ctx, AppId::AnvilPress, None);
                    }
                    if fluent_secondary_btn(ui, pal, "Dosya Aç...", 98.0).clicked() {
                        self.open_any_file_dialog(ctx);
                    }
                    if upd_cnt > 0 {
                        let busy = self.is_any_install_busy();
                        ui.add_enabled_ui(!busy, |ui| {
                            let lbl = if busy {
                                "Güncelleniyor...".to_string()
                            } else {
                                format!("Tümünü Güncelle ({})", upd_cnt)
                            };
                            if fluent_primary_btn_colored(ui, pal.accent, &lbl, 142.0).clicked() {
                                self.update_all_available(ctx);
                            }
                        });
                    }
                });
            });

        ui.add_space(16.0);

        // 2. Duyarlı Uygulama Kartları (3 / 2 / 1 sütun, sıfır çakışma, eşit yükseklik)
        ui.label(
            egui::RichText::new("Uygulamalar")
                .font(bold_font(13.5))
                .color(pal.text_primary),
        );
        ui.add_space(8.0);

        let gap = 12.0_f32;
        let grid_w = avail_w;
        let cols: usize = if grid_w >= 860.0 {
            3
        } else if grid_w >= 560.0 {
            2
        } else {
            1
        };
        let card_w = ((grid_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let card_h: f32 = if cols == 1 { 168.0 } else { 204.0 };

        let mut action_launch: Option<AppId> = None;
        let mut action_install: Option<UpdateTarget> = None;
        let mut action_open_dir: Option<PathBuf> = None;

        let entries_snapshot: Vec<AppEntry> = self.apps.clone();
        for chunk in entries_snapshot.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                for entry in chunk {
                    let r = self.draw_app_card(
                        ui,
                        pal,
                        entry,
                        card_w,
                        card_h,
                        &mut action_launch,
                        &mut action_install,
                        &mut action_open_dir,
                    );
                    self.last_card_rects.push(r);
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

        ui.add_space(8.0);

        // 2b. Görsel Önizlemeli Hızlı Şablonlar Galerisi (duyarlı 5 / 3 / 2 sütun!)
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Hızlı Şablonlar")
                    .font(bold_font(13.5))
                    .color(pal.text_primary),
            );
            ui.label(
                egui::RichText::new("• Tek tıkla hazır belge veya tablo başlatın")
                    .font(regular_font(11.0))
                    .color(pal.text_muted),
            );
        });
        ui.add_space(8.0);

        let tpl_gap = 10.0_f32;
        let tpl_cols: usize = if avail_w >= 860.0 {
            5
        } else if avail_w >= 540.0 {
            3
        } else {
            2
        };
        let tpl_card_w = ((avail_w - tpl_gap * (tpl_cols as f32 - 1.0)) / tpl_cols as f32).floor();
        let tpl_card_h = 122.0_f32;
        let mut picked_tpl: Option<QuickTemplate> = None;

        for chunk in QuickTemplate::ALL.chunks(tpl_cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(tpl_gap, 0.0);
                for &tpl in chunk {
                    let brand = match tpl.app() {
                        AppId::AnvilGrid => pal.grid_green_bright,
                        AppId::AnvilWrite => pal.write_blue_bright,
                        AppId::AnvilPress => pal.press_violet_bright,
                    };
                    let (r, resp) = ui.allocate_exact_size(
                        Vec2::new(tpl_card_w, tpl_card_h),
                        Sense::click(),
                    );
                    let hov = resp.hovered();
                    if hov {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let fill = if hov {
                        if pal.dark {
                            Color32::from_rgb(
                                pal.card_bg.r().saturating_add(8),
                                pal.card_bg.g().saturating_add(8),
                                pal.card_bg.b().saturating_add(10),
                            )
                        } else {
                            Color32::from_rgb(248, 250, 255)
                        }
                    } else {
                        pal.card_bg
                    };
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(9), fill);
                    ui.painter().rect_stroke(
                        r,
                        CornerRadius::same(9),
                        Stroke::new(if hov { 1.5_f32 } else { 1.0_f32 }, if hov { brand } else { pal.border }),
                        egui::StrokeKind::Inside,
                    );

                    let stage_r = Rect::from_min_max(
                        Pos2::new(r.min.x + 8.0, r.min.y + 8.0),
                        Pos2::new(r.max.x - 8.0, r.min.y + 74.0),
                    );
                    ui.painter().rect_filled(
                        stage_r,
                        CornerRadius::same(6),
                        if pal.dark {
                            Color32::from_rgb(20, 23, 30)
                        } else {
                            Color32::from_rgb(236, 240, 247)
                        },
                    );
                    paint_template_mini_preview(ui.painter(), stage_r, tpl, brand);

                    let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(r.min.x + 8.0, stage_r.max.y + 4.0),
                        Pos2::new(r.max.x - 8.0, r.max.y - 6.0),
                    ));
                    clip.text(
                        Pos2::new(r.min.x + 10.0, stage_r.max.y + 15.0),
                        Align2::LEFT_CENTER,
                        tpl.label_tr(),
                        bold_font(11.3),
                        pal.text_primary,
                    );
                    clip.circle_filled(
                        Pos2::new(r.min.x + 14.0, stage_r.max.y + 32.0),
                        3.2,
                        brand,
                    );
                    clip.text(
                        Pos2::new(r.min.x + 22.0, stage_r.max.y + 32.0),
                        Align2::LEFT_CENTER,
                        tpl.app().name(),
                        regular_font(10.0),
                        pal.text_muted,
                    );

                    if resp
                        .on_hover_text(format!(
                            "{} uygulamasını '{}' şablonuyla hemen başlat",
                            tpl.app().name(),
                            tpl.label_tr()
                        ))
                        .clicked()
                    {
                        picked_tpl = Some(tpl);
                    }
                }
            });
            ui.add_space(tpl_gap);
        }
        if let Some(tpl) = picked_tpl {
            self.launch_quick_template(ctx, tpl);
        }

        ui.add_space(8.0);

        // 3. Birleşik Son Dosyalar Önizlemesi
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Son Dosyalar")
                    .font(bold_font(13.5))
                    .color(pal.text_primary),
            );
            if !self.recent_files.is_empty() {
                ui.label(
                    egui::RichText::new(format!("({})", self.recent_files.len()))
                        .font(regular_font(11.5))
                        .color(pal.text_muted),
                );
            }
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
        self.draw_recent_list(ui, ctx, pal, &top_recent);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_app_card(
        &self,
        ui: &mut Ui,
        pal: &ForgePalette,
        entry: &AppEntry,
        width: f32,
        height: f32,
        action_launch: &mut Option<AppId>,
        action_install: &mut Option<UpdateTarget>,
        action_open_dir: &mut Option<PathBuf>,
    ) -> Rect {
        let (brand, brand_bright) = match entry.id {
            AppId::AnvilGrid => (pal.grid_green, pal.grid_green_bright),
            AppId::AnvilWrite => (pal.write_blue, pal.write_blue_bright),
            AppId::AnvilPress => (pal.press_violet, pal.press_violet_bright),
        };

        // Sabit boyutlu kart kutusu: `scope_builder` üst yatay imleci ASLA bozmaz!
        let (card_rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let hovered = ui.rect_contains_pointer(card_rect);
        let fill = if hovered {
            if pal.dark {
                Color32::from_rgb(
                    pal.card_bg.r().saturating_add(6),
                    pal.card_bg.g().saturating_add(6),
                    pal.card_bg.b().saturating_add(7),
                )
            } else {
                Color32::from_rgb(252, 253, 255)
            }
        } else {
            pal.card_bg
        };
        let border_col = if entry.has_update() {
            pal.accent_bright
        } else if hovered && !entry.id.is_coming_soon() {
            brand_bright
        } else {
            pal.border
        };
        ui.painter()
            .rect_filled(card_rect, CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            card_rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, border_col),
            egui::StrokeKind::Inside,
        );

        let inner = card_rect.shrink(14.0);
        let header_h = 46.0_f32;
        let footer_h = 32.0_f32;

        // Üst blok: PNG simge + Ad + Alt başlık
        let header_rect = Rect::from_min_size(inner.min, Vec2::new(inner.width(), header_h));
        let icon_rect = Rect::from_min_size(header_rect.min, Vec2::splat(44.0));
        if let Some(tex) = self.app_textures.get(&entry.id) {
            ui.painter().image(
                tex.id(),
                icon_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let text_x = icon_rect.max.x + 10.0;
        let text_clip = ui.painter().with_clip_rect(Rect::from_min_max(
            Pos2::new(text_x, header_rect.min.y),
            Pos2::new(header_rect.max.x, header_rect.max.y),
        ));
        text_clip.text(
            Pos2::new(text_x, header_rect.min.y + 13.0),
            Align2::LEFT_CENTER,
            entry.id.name(),
            bold_font(15.0),
            pal.text_primary,
        );
        text_clip.text(
            Pos2::new(text_x, header_rect.min.y + 32.0),
            Align2::LEFT_CENTER,
            entry.id.tagline_tr(),
            regular_font(10.8),
            pal.text_muted,
        );

        // Orta blok: Durum rozeti + tam görünür açıklama (`scope_builder` üst imleci etkilemez!)
        let mid_rect = Rect::from_min_max(
            Pos2::new(inner.min.x, header_rect.max.y + 6.0),
            Pos2::new(inner.max.x, inner.max.y - footer_h - 6.0),
        );
        let mut mid_child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(mid_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        mid_child.set_clip_rect(mid_rect);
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
        paint_badge(&mut mid_child, &badge_text, badge_bg, badge_fg);
        mid_child.add_space(6.0);
        mid_child.add(
            egui::Label::new(
                egui::RichText::new(entry.id.description_tr())
                    .font(regular_font(11.0))
                    .color(pal.text_muted),
            )
            .wrap(),
        );

        // Alt sabit eylem şeridi (`new_child` üst imleci bozmaz!)
        let footer_rect = Rect::from_min_max(
            Pos2::new(inner.min.x, inner.max.y - footer_h),
            inner.max,
        );
        let mut foot_child = ui.new_child(egui::UiBuilder::new().max_rect(footer_rect));
        foot_child.set_clip_rect(footer_rect);
        foot_child.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if entry.id.is_coming_soon() {
                ui.add_enabled_ui(false, |ui| {
                    let _ = fluent_secondary_btn(ui, pal, "Yakında", 84.0);
                });
            } else if entry.busy_status.is_some() {
                ui.add_enabled_ui(false, |ui| {
                    let _ = fluent_secondary_btn(ui, pal, "İşleniyor...", 94.0);
                });
            } else if let Some(ref inst) = entry.installed {
                if fluent_primary_btn_colored(ui, brand, "Aç", 72.0).clicked() {
                    *action_launch = Some(entry.id);
                }
                if entry.has_update()
                    && fluent_primary_btn_colored(ui, pal.accent, "Güncelle", 80.0).clicked()
                {
                    *action_install = Some(UpdateTarget::App(entry.id));
                }
                if let Some(dir) = inst.exe_path.parent() {
                    let (fr, fresp) =
                        ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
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
            } else if fluent_primary_btn_colored(ui, brand, "Kur", 82.0).clicked() {
                *action_install = Some(UpdateTarget::App(entry.id));
            }
        });

        card_rect
    }

    fn draw_apps_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        let avail_w = ui.available_width().max(240.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Uygulama ve Sürüm Yöneticisi")
                    .font(bold_font(18.0))
                    .color(pal.text_primary),
            );
            ui.add_space(8.0);
            if fluent_secondary_btn(ui, pal, "Yenile (F5)", 94.0).clicked() {
                self.refresh_local_state();
                self.trigger_update_check(ctx);
            }
            let upd = self.total_update_count();
            if upd > 0 {
                let busy = self.is_any_install_busy();
                ui.add_enabled_ui(!busy, |ui| {
                    let lbl = if busy {
                        "Güncelleniyor...".to_string()
                    } else {
                        format!("Tümünü Güncelle ({})", upd)
                    };
                    if fluent_primary_btn_colored(ui, pal.accent, &lbl, 144.0).clicked() {
                        self.update_all_available(ctx);
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Kurulu uygulamaları otomatik algılar, GitHub Releases üzerinden kota sınırı olmadan kurar ve günceller.",
                )
                .font(regular_font(11.5))
                .color(pal.text_muted),
            )
            .wrap(),
        );
        ui.add_space(14.0);

        let snapshot: Vec<AppEntry> = self.apps.clone();
        let any_busy = self.is_any_install_busy();
        for entry in &snapshot {
            let (brand, _) = match entry.id {
                AppId::AnvilGrid => (pal.grid_green, pal.grid_green_bright),
                AppId::AnvilWrite => (pal.write_blue, pal.write_blue_bright),
                AppId::AnvilPress => (pal.press_violet, pal.press_violet_bright),
            };
            let card_resp = Frame::new()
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
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    let inner_w = (avail_w - 34.0).max(200.0);
                    ui.set_width(inner_w);

                    ui.horizontal(|ui| {
                        if let Some(tex) = self.app_textures.get(&entry.id) {
                            ui.image((tex.id(), Vec2::splat(48.0)));
                        }
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(entry.id.name())
                                        .font(bold_font(15.5))
                                        .color(pal.text_primary),
                                );
                                paint_badge(
                                    ui,
                                    &entry.status_badge_tr(),
                                    if entry.has_update() {
                                        pal.accent
                                    } else {
                                        pal.sidebar_bg
                                    },
                                    if entry.has_update() {
                                        Color32::WHITE
                                    } else {
                                        pal.text_primary
                                    },
                                );
                            });
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(entry.id.tagline_tr())
                                        .font(regular_font(11.2))
                                        .color(pal.text_muted),
                                )
                                .wrap(),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(entry.id.description_tr())
                                .font(regular_font(11.3))
                                .color(pal.text_muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);

                    let path_txt = match &entry.installed {
                        Some(inst) => format!("Kurulum yolu: {}", inst.exe_path.display()),
                        None if entry.id.is_coming_soon() => {
                            "Durum: Geliştirme planında".to_string()
                        }
                        None => {
                            "Kurulum yolu: Bulunamadı (GitHub Releases'tan tek tıkla kurulabilir)"
                                .to_string()
                        }
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(path_txt)
                                .font(regular_font(10.6))
                                .color(pal.text_muted),
                        )
                        .truncate(),
                    );

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        for ext in entry.id.supported_extensions() {
                            paint_badge(ui, &format!(".{}", ext), pal.sidebar_bg, pal.text_muted);
                        }
                    });

                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        if entry.id.is_coming_soon() {
                            ui.add_enabled_ui(false, |ui| {
                                let _ = fluent_secondary_btn(ui, pal, "Yakında", 86.0);
                            });
                        } else {
                            if entry.installed.is_some()
                                && fluent_primary_btn_colored(ui, brand, "Aç", 76.0).clicked()
                            {
                                self.launch_app_by_id(ctx, entry.id, None);
                            }
                            ui.add_enabled_ui(!any_busy && entry.busy_status.is_none(), |ui| {
                                if entry.has_update()
                                    && fluent_primary_btn_colored(ui, pal.accent, "Güncelle", 90.0)
                                        .clicked()
                                {
                                    self.start_install_or_update(ctx, UpdateTarget::App(entry.id));
                                } else if entry.installed.is_none()
                                    && fluent_primary_btn_colored(
                                        ui,
                                        brand,
                                        "GitHub'dan Kur",
                                        114.0,
                                    )
                                    .clicked()
                                {
                                    self.start_install_or_update(ctx, UpdateTarget::App(entry.id));
                                } else if entry.installed.is_some()
                                    && fluent_secondary_btn(ui, pal, "Onar / Yeniden Kur", 128.0)
                                        .clicked()
                                {
                                    self.start_install_or_update(ctx, UpdateTarget::App(entry.id));
                                }
                            });
                            if entry
                                .installed
                                .as_ref()
                                .and_then(|i| i.uninstaller_path.as_ref())
                                .is_some()
                            {
                                if self.confirm_uninstall == Some(entry.id) {
                                    ui.add_enabled_ui(!any_busy, |ui| {
                                        if fluent_primary_btn_colored(
                                            ui,
                                            pal.danger_red,
                                            "Kaldırmayı Onayla",
                                            124.0,
                                        )
                                        .clicked()
                                        {
                                            self.start_uninstall(ctx, entry.id);
                                        }
                                    });
                                    if fluent_secondary_btn(ui, pal, "İptal", 64.0).clicked() {
                                        self.confirm_uninstall = None;
                                    }
                                } else {
                                    ui.add_enabled_ui(!any_busy && entry.busy_status.is_none(), |ui| {
                                        let btn = egui::Button::new(
                                            egui::RichText::new("Kaldır")
                                                .font(regular_font(11.5))
                                                .color(pal.danger_red),
                                        )
                                        .fill(pal.input_bg)
                                        .stroke(Stroke::new(1.0_f32, pal.danger_red.gamma_multiply(0.55)))
                                        .corner_radius(CornerRadius::same(6))
                                        .min_size(Vec2::new(68.0, 28.0));
                                        let r = ui.add(btn);
                                        if r.hovered() {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if r.on_hover_text("Uygulamanın kaldırıcısını (unins000.exe) çalıştır")
                                            .clicked()
                                        {
                                            self.confirm_uninstall = Some(entry.id);
                                        }
                                    });
                                }
                            }
                            if fluent_secondary_btn(ui, pal, "Özel Yol Seç...", 110.0).clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .set_title(format!(
                                        "{} çalıştırılabilir dosyasını seçin",
                                        entry.id.name()
                                    ))
                                    .add_filter("Uygulama (*.exe)", &["exe"])
                                    .pick_file()
                                {
                                    self.settings.custom_app_paths.insert(entry.id, p);
                                    self.settings.save();
                                    self.refresh_local_state();
                                }
                            }
                            if self.settings.custom_app_paths.contains_key(&entry.id)
                                && fluent_secondary_btn(ui, pal, "Yolu Sıfırla", 88.0).clicked()
                            {
                                self.settings.custom_app_paths.remove(&entry.id);
                                self.settings.save();
                                self.refresh_local_state();
                            }
                            if let Some(ref inst) = entry.installed {
                                if let Some(dir) = inst.exe_path.parent() {
                                    if fluent_secondary_btn(ui, pal, "Klasörü Aç", 90.0).clicked() {
                                        if let Err(e) = open_folder(dir) {
                                            self.status_banner = Some((e, true));
                                        }
                                    }
                                }
                            }
                            if let Some(ref url) = entry.latest_html_url {
                                if fluent_secondary_btn(ui, pal, "Sürüm Notları", 100.0).clicked()
                                {
                                    if let Err(e) = open_external_url(url) {
                                        self.status_banner = Some((e, true));
                                    }
                                }
                            }
                        }
                    });
                });
            self.last_card_rects.push(card_resp.response.rect);
            ui.add_space(10.0);
        }
    }

    fn draw_recent_view(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Birleşik Son Dosyalar")
                    .font(bold_font(18.0))
                    .color(pal.text_primary),
            );
            ui.add_space(8.0);
            if fluent_secondary_btn(ui, pal, "Dosya Aç...", 94.0).clicked() {
                self.open_any_file_dialog(ctx);
            }
            if fluent_secondary_btn(ui, pal, "Yenile", 74.0).clicked() {
                self.refresh_local_state();
            }
            let missing_paths: Vec<PathBuf> = self
                .recent_files
                .iter()
                .filter(|e| !e.exists)
                .map(|e| e.path.clone())
                .collect();
            if !missing_paths.is_empty() {
                let lbl = format!("Eksikleri Temizle ({})", missing_paths.len());
                if fluent_secondary_btn(ui, pal, &lbl, 146.0).clicked() {
                    let removed = self.settings.hide_many_recent(&missing_paths);
                    remove_recent_from_app_files(&missing_paths);
                    self.refresh_local_state();
                    self.status_banner = Some((
                        format!("{} eksik dosya kaydı listeden temizlendi.", removed),
                        false,
                    ));
                }
            }
        });
        ui.add_space(10.0);

        let search_w = (ui.available_width() - 20.0).clamp(160.0, 260.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.recent_search)
                    .desired_width(search_w)
                    .hint_text("Dosya adı veya klasör ara..."),
            );
            for &flt in RecentFilter::ALL {
                let active = self.recent_filter == flt;
                let btn = egui::Button::new(
                    egui::RichText::new(flt.label_tr())
                        .font(if active {
                            bold_font(11.5)
                        } else {
                            regular_font(11.5)
                        })
                        .color(if active {
                            Color32::WHITE
                        } else {
                            pal.text_primary
                        }),
                )
                .fill(if active { pal.accent } else { pal.card_bg })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active { pal.accent } else { pal.border },
                ))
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
        self.draw_recent_list(ui, ctx, pal, &filtered);
    }

    fn draw_recent_list(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
        entries: &[RecentFileEntry],
    ) {
        let avail_w = ui.available_width().max(240.0);
        if entries.is_empty() {
            Frame::new()
                .fill(pal.card_bg)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width((avail_w - 36.0).max(200.0));
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Henüz son dosya bulunamadı.")
                                .font(bold_font(13.0))
                                .color(pal.text_primary),
                        );
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    "AnvilGrid veya AnvilWrite ile dosya açtığınızda ya da bu pencereye sürükleyip bıraktığınızda burada görünür.",
                                )
                                .font(regular_font(11.2))
                                .color(pal.text_muted),
                            )
                            .wrap(),
                        );
                    });
                });
            return;
        }

        let mut open_target: Option<PathBuf> = None;
        let mut pin_target: Option<PathBuf> = None;
        let mut reveal_target: Option<PathBuf> = None;
        let mut remove_target: Option<(PathBuf, String)> = None;

        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(6, 6))
            .show(ui, |ui| {
                let row_w = (avail_w - 14.0).max(220.0);
                ui.set_width(row_w);
                ui.spacing_mut().item_spacing.y = 2.0;

                for (idx, item) in entries.iter().enumerate() {
                    if idx > 0 {
                        let y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.cursor().min.x + 8.0, y),
                                Pos2::new(ui.cursor().min.x + row_w - 8.0, y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                    }

                    let row_h = 46.0_f32;
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::click());
                    self.last_recent_row_rects.push(row_rect);

                    let btn_sz = 26.0_f32;
                    let btn_gap = 4.0_f32;
                    let r_remove = Rect::from_center_size(
                        Pos2::new(row_rect.max.x - 18.0, row_rect.center().y),
                        Vec2::splat(btn_sz),
                    );
                    let r_folder = Rect::from_center_size(
                        Pos2::new(r_remove.min.x - btn_gap - btn_sz * 0.5, row_rect.center().y),
                        Vec2::splat(btn_sz),
                    );
                    let r_pin = Rect::from_center_size(
                        Pos2::new(r_folder.min.x - btn_gap - btn_sz * 0.5, row_rect.center().y),
                        Vec2::splat(btn_sz),
                    );
                    let show_size = row_w >= 490.0;
                    let controls_left = if show_size {
                        r_pin.min.x - 62.0
                    } else {
                        r_pin.min.x - 8.0
                    };

                    let remove_resp = ui.interact(
                        r_remove,
                        Id::new(("recent_remove", idx, &item.file_name)),
                        Sense::click(),
                    );
                    let folder_resp = ui.interact(
                        r_folder,
                        Id::new(("recent_folder", idx, &item.file_name)),
                        Sense::click(),
                    );
                    let pin_resp = ui.interact(
                        r_pin,
                        Id::new(("recent_pin", idx, &item.file_name)),
                        Sense::click(),
                    );

                    let row_hovered = row_resp.hovered()
                        || remove_resp.hovered()
                        || folder_resp.hovered()
                        || pin_resp.hovered();
                    if row_hovered {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(6), pal.btn_hover_bg);
                    }
                    if (row_resp.hovered() && item.exists)
                        || remove_resp.hovered()
                        || folder_resp.hovered()
                        || pin_resp.hovered()
                    {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }

                    let badge_col = match item.app {
                        AppId::AnvilGrid => pal.grid_green,
                        AppId::AnvilWrite => pal.write_blue,
                        AppId::AnvilPress => pal.press_violet,
                    };
                    let badge_r = Rect::from_center_size(
                        Pos2::new(row_rect.min.x + 31.0, row_rect.center().y),
                        Vec2::new(46.0, 21.0),
                    );
                    ui.painter()
                        .rect_filled(badge_r, CornerRadius::same(10), badge_col);
                    ui.painter().text(
                        badge_r.center(),
                        Align2::CENTER_CENTER,
                        item.app.short_badge(),
                        bold_font(10.2),
                        Color32::WHITE,
                    );

                    let text_left = badge_r.max.x + 10.0;
                    let text_right = controls_left.max(text_left + 40.0);
                    let text_clip = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(text_left, row_rect.min.y),
                        Pos2::new(text_right, row_rect.max.y),
                    ));
                    let max_name_chars = ((text_right - text_left) / 7.2).max(10.0) as usize;
                    let disp_name = truncate_ellipsis(&item.file_name, max_name_chars);
                    text_clip.text(
                        Pos2::new(text_left, row_rect.min.y + 15.0),
                        Align2::LEFT_CENTER,
                        disp_name,
                        bold_font(12.2),
                        if item.exists {
                            pal.text_primary
                        } else {
                            pal.text_muted
                        },
                    );
                    let sub_raw = if item.exists {
                        item.folder_display.clone()
                    } else {
                        format!("(Dosya bulunamadı) • {}", item.folder_display)
                    };
                    let max_sub_chars = ((text_right - text_left) / 6.0).max(12.0) as usize;
                    let disp_sub = truncate_ellipsis(&sub_raw, max_sub_chars);
                    text_clip.text(
                        Pos2::new(text_left, row_rect.min.y + 32.0),
                        Align2::LEFT_CENTER,
                        disp_sub,
                        regular_font(10.3),
                        pal.text_muted,
                    );

                    if show_size {
                        ui.painter().text(
                            Pos2::new(r_pin.min.x - 10.0, row_rect.center().y),
                            Align2::RIGHT_CENTER,
                            item.size_display(),
                            regular_font(10.5),
                            pal.text_muted,
                        );
                    }

                    if pin_resp.hovered() {
                        ui.painter()
                            .rect_filled(r_pin, CornerRadius::same(5), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_pin.shrink(5.0),
                        if item.pinned { Icon::PinFilled } else { Icon::Pin },
                        if item.pinned {
                            pal.accent_bright
                        } else {
                            pal.text_muted
                        },
                    );

                    if folder_resp.hovered() {
                        ui.painter()
                            .rect_filled(r_folder, CornerRadius::same(5), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_folder.shrink(5.0),
                        Icon::Folder,
                        pal.icon_stroke,
                    );

                    if remove_resp.hovered() {
                        let red_bg = if pal.dark {
                            Color32::from_rgba_unmultiplied(239, 68, 68, 42)
                        } else {
                            Color32::from_rgba_unmultiplied(220, 38, 38, 28)
                        };
                        ui.painter()
                            .rect_filled(r_remove, CornerRadius::same(5), red_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_remove.shrink(5.5),
                        Icon::Close,
                        if remove_resp.hovered() {
                            pal.danger_red
                        } else {
                            pal.text_muted
                        },
                    );

                    let pin_clicked = pin_resp
                        .on_hover_text(if item.pinned {
                            "Sabitlemeyi Kaldır"
                        } else {
                            "Üste Sabitle"
                        })
                        .clicked();
                    let folder_clicked = folder_resp.on_hover_text("Klasörde Göster").clicked();
                    let remove_clicked = remove_resp
                        .on_hover_text("Listeden Kaldır (dosya diskten silinmez)")
                        .clicked();

                    let row_tip = if item.exists {
                        format!(
                            "{}\n{} ile açmak için tıklayın",
                            item.path.display(),
                            item.app.name()
                        )
                    } else {
                        format!("{}\nBu dosya taşınmış veya silinmiş.", item.path.display())
                    };
                    if remove_clicked {
                        remove_target = Some((item.path.clone(), item.file_name.clone()));
                    } else if pin_clicked {
                        pin_target = Some(item.path.clone());
                    } else if folder_clicked {
                        reveal_target = Some(item.path.clone());
                    } else if row_resp.on_hover_text(row_tip).clicked() && item.exists {
                        open_target = Some(item.path.clone());
                    }
                }
            });

        if let Some((p, name)) = remove_target {
            self.settings.hide_recent(&p);
            remove_recent_from_app_files(std::slice::from_ref(&p));
            self.refresh_local_state();
            self.status_banner = Some((format!("'{}' son dosyalardan kaldırıldı.", name), false));
        }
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
        let avail_w = ui.available_width().max(240.0);
        ui.label(
            egui::RichText::new("Ayarlar ve Tema Eşitleme")
                .font(bold_font(18.0))
                .color(pal.text_primary),
        );
        ui.add_space(10.0);

        // 1. 5 Ortak Tema Kartı (geniş ekranda 2 sütun >= 760px, dar ekranda 1 sütun — sıfır kırpılma!)
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);
                ui.label(
                    egui::RichText::new(
                        "Arayüz Teması (Anvil Forge · AnvilGrid · AnvilWrite · AnvilPress)",
                    )
                    .font(bold_font(13.5))
                    .color(pal.text_primary),
                );
                ui.add_space(8.0);

                let cols = if inner_w >= 760.0 { 2 } else { 1 };
                let gap = 8.0_f32;
                let card_w = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();

                let mut picked_theme: Option<ThemeMode> = None;
                for chunk in ThemeMode::ALL.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &mode in chunk {
                            let selected = self.settings.theme == mode;
                            let prev = ForgePalette::for_mode(mode);
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(card_w, 50.0), Sense::click());
                            self.last_card_rects.push(rect);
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
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(8),
                                stroke,
                                egui::StrokeKind::Inside,
                            );

                            let mini = Rect::from_min_size(
                                Pos2::new(rect.min.x + 10.0, rect.center().y - 15.0),
                                Vec2::new(48.0, 30.0),
                            );
                            ui.painter()
                                .rect_filled(mini, CornerRadius::same(4), prev.canvas_bg);
                            let top_bar = Rect::from_min_size(mini.min, Vec2::new(48.0, 8.0));
                            ui.painter()
                                .rect_filled(top_bar, CornerRadius::same(2), prev.title_bg);
                            let side_bar = Rect::from_min_size(
                                Pos2::new(mini.min.x, mini.min.y + 8.0),
                                Vec2::new(12.0, 22.0),
                            );
                            ui.painter()
                                .rect_filled(side_bar, CornerRadius::ZERO, prev.sidebar_bg);
                            ui.painter().rect_stroke(
                                mini,
                                CornerRadius::same(4),
                                Stroke::new(1.0_f32, prev.border),
                                egui::StrokeKind::Inside,
                            );

                            let text_avail = (rect.max.x - (mini.max.x + 20.0)).max(60.0);
                            let max_desc = (text_avail / 5.9).max(16.0) as usize;
                            let desc_cut = truncate_ellipsis(mode.desc_tr(), max_desc);
                            let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                                Pos2::new(mini.max.x + 10.0, rect.min.y),
                                Pos2::new(rect.max.x - 8.0, rect.max.y),
                            ));
                            clip.text(
                                Pos2::new(mini.max.x + 12.0, rect.min.y + 16.0),
                                Align2::LEFT_CENTER,
                                mode.label_tr(),
                                bold_font(12.0),
                                pal.text_primary,
                            );
                            clip.text(
                                Pos2::new(mini.max.x + 12.0, rect.min.y + 34.0),
                                Align2::LEFT_CENTER,
                                desc_cut,
                                regular_font(10.2),
                                pal.text_muted,
                            );
                            if resp.on_hover_text(mode.desc_tr()).clicked() {
                                picked_theme = Some(mode);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }

                if let Some(m) = picked_theme {
                    self.set_theme(ctx, m);
                }

                ui.add_space(6.0);
                let cb_sync = ui.checkbox(
                    &mut self.settings.sync_theme_to_apps,
                    "Tema değişikliğini AnvilGrid, AnvilWrite ve AnvilPress ayarlarına otomatik eşitle",
                );
                if cb_sync.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if cb_sync.changed() {
                    self.settings.save();
                }
                ui.add_space(6.0);
                if fluent_secondary_btn(ui, pal, "Şimdi Tüm Uygulamalara Eşitle", 190.0).clicked()
                {
                    let ids = self.installed_app_ids();
                    let n = sync_theme_to_installed_apps(self.settings.theme, &ids);
                    self.status_banner = Some((
                        if n > 0 {
                            format!(
                                "'{}' teması {} uygulamaya eşitlendi.",
                                self.settings.theme.short_label_tr(),
                                n
                            )
                        } else {
                            "Eşitlenecek kurulu uygulama bulunamadı.".to_string()
                        },
                        n == 0,
                    ));
                }
            });

        ui.add_space(12.0);

        // 1b. Ortak Varsayılan Belge Yazı Tipi (Canlı Önizlemeli — AnvilWrite & AnvilGrid ile eşitlenir)
        crate::fonts::ensure_preview_fonts_loaded(ctx);
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);
                ui.label(
                    egui::RichText::new("Varsayılan Belge Yazı Tipi (AnvilWrite · AnvilGrid)")
                        .font(bold_font(13.5))
                        .color(pal.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Her seçenek kendi gerçek yazı tipinde önizlenir; seçiminizi AnvilWrite ve AnvilGrid'e tek tıkla eşitleyebilirsiniz.",
                    )
                    .font(regular_font(11.0))
                    .color(pal.text_muted),
                );
                ui.add_space(8.0);
                let mut font_changed = false;
                ui.horizontal_wrapped(|ui| {
                    let sel_fid =
                        crate::fonts::preview_font_id(ctx, &self.settings.default_font, 13.0);
                    egui::ComboBox::from_id_salt("forge_default_font_combo")
                        .width(210.0)
                        .selected_text(
                            egui::RichText::new(&self.settings.default_font).font(sel_fid),
                        )
                        .show_ui(ui, |ui| {
                            for &(fname, _) in crate::fonts::FORGE_DEFAULT_FONT_OPTIONS {
                                let fid = crate::fonts::preview_font_id(ctx, fname, 13.5);
                                if ui
                                    .selectable_value(
                                        &mut self.settings.default_font,
                                        fname.to_string(),
                                        egui::RichText::new(format!("{}  (AaBb)", fname))
                                            .font(fid),
                                    )
                                    .changed()
                                {
                                    font_changed = true;
                                }
                            }
                        });
                    if fluent_secondary_btn(ui, pal, "Uygulamalara Eşitle", 150.0).clicked() {
                        let ids = self.installed_app_ids();
                        let n = crate::settings::sync_default_font_to_installed_apps(
                            &self.settings.default_font,
                            &ids,
                        );
                        self.status_banner = Some((
                            if n > 0 {
                                format!(
                                    "'{}' yazı tipi {} uygulamaya eşitlendi.",
                                    self.settings.default_font, n
                                )
                            } else {
                                "Eşitlenecek kurulu uygulama bulunamadı.".to_string()
                            },
                            n == 0,
                        ));
                    }
                });
                if font_changed {
                    self.settings.save();
                }
                ui.add_space(8.0);
                let prev_fid = crate::fonts::preview_font_id(ctx, &self.settings.default_font, 15.0);
                Frame::new()
                    .fill(pal.input_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "Canlı Önizleme — {}",
                                self.settings.default_font
                            ))
                            .font(regular_font(10.0))
                            .color(pal.text_muted),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(
                                "AaBbCcÇçĞğİıÖöŞşÜü — Modern belge ve tablo tipografisi 0123456789",
                            )
                            .font(prev_fid)
                            .color(pal.text_primary),
                        );
                    });
            });

        ui.add_space(12.0);

        // 2. Genel Tercihler & Hakkında
        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);
                ui.label(
                    egui::RichText::new("Genel Tercihler ve Güncelleme")
                        .font(bold_font(13.5))
                        .color(pal.text_primary),
                );
                ui.add_space(6.0);
                let mut changed = false;
                let cb1 = ui.checkbox(
                    &mut self.settings.auto_check_updates,
                    "Başlangıçta tüm uygulamalar için GitHub Releases güncellemelerini denetle",
                );
                if cb1.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                changed |= cb1.changed();
                let cb2 = ui.checkbox(
                    &mut self.settings.minimize_on_launch,
                    "Bir uygulama başlatıldığında Anvil Forge'u simge durumuna küçült",
                );
                if cb2.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                changed |= cb2.changed();

                let mut autostart = self.settings.start_with_windows;
                let cb3 = ui.checkbox(
                    &mut autostart,
                    "Windows açılışında Anvil Forge'u otomatik başlat",
                );
                if cb3.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if cb3.changed() {
                    match win_tray::set_windows_autostart(autostart) {
                        Ok(()) => {
                            self.settings.start_with_windows = autostart;
                            changed = true;
                            self.status_banner = Some((
                                if autostart {
                                    "Windows açılışında otomatik başlatma etkinleştirildi."
                                        .to_string()
                                } else {
                                    "Windows açılışında otomatik başlatma kapatıldı.".to_string()
                                },
                                false,
                            ));
                        }
                        Err(e) => {
                            self.status_banner = Some((e, true));
                        }
                    }
                }

                let cb4 = ui.checkbox(
                    &mut self.settings.minimize_to_tray,
                    "Kapatıldığında sistem tepsisine küçült ve arka planda güncellemeleri denetle",
                );
                if cb4.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if cb4.changed() {
                    changed = true;
                    self.sync_tray_handle(ctx);
                    self.status_banner = Some((
                        if self.settings.minimize_to_tray {
                            "Sistem tepsisi modu açıldı (çıkış için tepsi simgesine sağ tıklayın)."
                                .to_string()
                        } else {
                            "Sistem tepsisi modu kapatıldı.".to_string()
                        },
                        false,
                    ));
                }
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
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!(
                            "Ayar dosyası: {}",
                            ForgeSettings::config_path().display()
                        ))
                        .font(regular_font(10.8))
                        .color(pal.text_muted),
                    )
                    .truncate(),
                );
                if let Some(ref busy_msg) = self.forge_busy {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!("Durum: {}", busy_msg))
                            .font(bold_font(11.5))
                            .color(pal.accent_bright),
                    );
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let check_busy = self.pending_release_checks > 0;
                    ui.add_enabled_ui(!check_busy, |ui| {
                        let lbl = if check_busy {
                            "Denetleniyor..."
                        } else {
                            "Güncellemeleri Denetle"
                        };
                        if fluent_secondary_btn(ui, pal, lbl, 156.0).clicked() {
                            self.trigger_update_check(ctx);
                        }
                    });
                    if self.forge_has_update() {
                        let busy = self.is_any_install_busy();
                        let ver = self
                            .forge_latest
                            .as_ref()
                            .map(|r| r.version.clone())
                            .unwrap_or_else(|| "yeni".to_string());
                        ui.add_enabled_ui(!busy, |ui| {
                            let lbl = if let Some(ref m) = self.forge_busy {
                                m.clone()
                            } else {
                                format!("Anvil Forge v{} Güncelle", ver)
                            };
                            if fluent_primary_btn_colored(ui, pal.accent, &lbl, 172.0).clicked() {
                                self.start_install_or_update(ctx, UpdateTarget::Forge);
                            }
                        });
                    }
                });
            });
    }

    fn draw_command_palette(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        #[derive(Clone)]
        enum CmdAction {
            Launch(AppId),
            Template(QuickTemplate),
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
                "AnvilPress — PDF Düzenleyici Başlat".to_string(),
                "Uygulama".to_string(),
                CmdAction::Launch(AppId::AnvilPress),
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
        for &tpl in QuickTemplate::ALL {
            items.push((
                format!("Şablon: {}", tpl.label_tr()),
                tpl.app().name().to_string(),
                CmdAction::Template(tpl),
            ));
        }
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

        let q = fold_turkish_search(self.command_query.trim());
        let filtered: Vec<(String, String, CmdAction)> = items
            .into_iter()
            .filter(|(t, c, _)| {
                q.is_empty()
                    || fold_turkish_search(t).contains(&q)
                    || fold_turkish_search(c).contains(&q)
            })
            .collect();

        let mut key_navigated = false;
        if !filtered.is_empty() {
            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                self.command_selected = (self.command_selected + 1) % filtered.len();
                key_navigated = true;
            } else if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                self.command_selected =
                    (self.command_selected + filtered.len() - 1) % filtered.len();
                key_navigated = true;
            }
            self.command_selected = self.command_selected.min(filtered.len() - 1);
        } else {
            self.command_selected = 0;
        }

        let pointer_moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO);

        let mut exec: Option<CmdAction> = None;
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            if let Some((_, _, act)) = filtered.get(self.command_selected) {
                exec = Some(act.clone());
            }
        }

        let modal_w = (ctx.screen_rect().width() - 48.0).clamp(320.0, 480.0);
        let mut open = true;
        egui::Window::new("Hızlı Başlatıcı (Ctrl+K)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 62.0))
            .show(ctx, |ui| {
                ui.set_width(modal_w);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.command_query)
                        .desired_width(modal_w)
                        .hint_text("Uygulama, tema veya son dosya yazın... (↑/↓, Enter, Esc)"),
                );
                resp.request_focus();
                ui.add_space(6.0);

                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 180.0).clamp(160.0, 300.0))
                    .show(ui, |ui| {
                        for (idx, (title, cat, act)) in filtered.iter().enumerate() {
                            let sel = idx == self.command_selected;
                            let (r, bresp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 30.0),
                                Sense::click(),
                            );
                            if bresp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                if pointer_moved {
                                    self.command_selected = idx;
                                }
                            }
                            if sel && key_navigated {
                                bresp.scroll_to_me(Some(egui::Align::Center));
                            }
                            if sel || bresp.hovered() {
                                ui.painter().rect_filled(
                                    r,
                                    CornerRadius::same(6),
                                    if sel { pal.btn_active_bg } else { pal.btn_hover_bg },
                                );
                            }
                            let clip = ui.painter().with_clip_rect(Rect::from_min_max(
                                Pos2::new(r.min.x + 8.0, r.min.y),
                                Pos2::new(r.max.x - 80.0, r.max.y),
                            ));
                            clip.text(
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
                CmdAction::Template(tpl) => self.launch_quick_template(ctx, tpl),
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
            Some(AppId::AnvilPress) => (pal.press_violet, "AnvilPress ile açmak için bırakın"),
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
        let box_w = (screen.width() - 48.0).clamp(260.0, 380.0);
        let box_r = Rect::from_center_size(screen.center(), Vec2::new(box_w, 88.0));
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
            bold_font(14.0),
            Color32::WHITE,
        );
    }
}

impl eframe::App for AnvilForgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_frame(ctx);
    }
}

pub fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 4 {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", cut)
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
    badge: Option<(String, Color32, Color32)>,
    icon_rail: bool,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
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

    if icon_rail {
        let icon_r = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
        paint_icon(
            ui.painter(),
            icon_r,
            icon,
            if selected {
                pal.accent_bright
            } else {
                pal.icon_stroke
            },
        );
        if let Some((_, bg, _)) = badge {
            ui.painter()
                .circle_filled(Pos2::new(rect.max.x - 8.0, rect.min.y + 9.0), 3.5, bg);
        }
        resp.on_hover_text(label)
    } else {
        let icon_r = Rect::from_min_size(
            Pos2::new(rect.min.x + 12.0, rect.center().y - 8.0),
            Vec2::splat(16.0),
        );
        paint_icon(
            ui.painter(),
            icon_r,
            icon,
            if selected {
                pal.accent_bright
            } else {
                pal.icon_stroke
            },
        );

        let text_max_x = if badge.is_some() {
            rect.max.x - 36.0
        } else {
            rect.max.x - 8.0
        };
        let clip = ui.painter().with_clip_rect(Rect::from_min_max(
            Pos2::new(icon_r.max.x + 8.0, rect.min.y),
            Pos2::new(text_max_x, rect.max.y),
        ));
        clip.text(
            Pos2::new(icon_r.max.x + 10.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected {
                bold_font(12.2)
            } else {
                regular_font(12.2)
            },
            pal.text_primary,
        );

        if let Some((txt, bg, fg)) = badge {
            let g = ui
                .painter()
                .layout_no_wrap(txt.clone(), bold_font(10.0), fg);
            let bw = (g.size().x + 10.0).max(18.0);
            let br = Rect::from_center_size(
                Pos2::new(rect.max.x - bw * 0.5 - 8.0, rect.center().y),
                Vec2::new(bw, 17.0),
            );
            ui.painter().rect_filled(br, CornerRadius::same(8), bg);
            ui.painter().text(
                br.center(),
                Align2::CENTER_CENTER,
                txt,
                bold_font(10.0),
                fg,
            );
        }
        resp
    }
}

fn load_png_texture_sized(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
    target_px: u32,
) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let target = target_px.max(16);
    let final_img = if w > target || h > target {
        image::imageops::resize(&img, target, target, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let (fw, fh) = final_img.dimensions();
    let cimg = ColorImage::from_rgba_unmultiplied([fw as usize, fh as usize], final_img.as_raw());
    Some(ctx.load_texture(name, cimg, TextureOptions::LINEAR))
}

fn read_rss_mb() -> f64 {
    memory_stats::memory_stats()
        .map(|m| m.physical_mem as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0)
}

/// Her hızlı şablon kartı için yüksek kontrastlı minyatür belge / tablo görsel önizlemesi çizer.
fn paint_template_mini_preview(
    painter: &egui::Painter,
    stage: Rect,
    tpl: QuickTemplate,
    accent: Color32,
) {
    let is_sheet = matches!(tpl, QuickTemplate::BudgetSheet | QuickTemplate::InvoiceSheet);
    let (pw, ph) = if is_sheet {
        ((stage.width() - 16.0).clamp(64.0, 118.0), stage.height() - 10.0)
    } else {
        let h = stage.height() - 8.0;
        ((h * 0.74).clamp(40.0, stage.width() - 14.0), h)
    };
    let paper = Rect::from_center_size(stage.center(), Vec2::new(pw, ph));
    let shadow = paper.translate(Vec2::new(1.5, 2.0));
    painter.rect_filled(
        shadow,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(0, 0, 0, 55),
    );
    painter.rect_filled(paper, CornerRadius::same(3), Color32::from_rgb(252, 253, 255));
    painter.rect_stroke(
        paper,
        CornerRadius::same(3),
        Stroke::new(0.8_f32, Color32::from_rgb(203, 213, 225)),
        egui::StrokeKind::Inside,
    );

    let ink = Color32::from_rgb(51, 65, 85);
    let muted = Color32::from_rgb(148, 163, 184);
    let faint = Color32::from_rgb(216, 224, 235);
    let line = |x0: f32, y: f32, x1: f32, h: f32, col: Color32| {
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(paper.min.x + paper.width() * x0, paper.min.y + paper.height() * y),
                Pos2::new(
                    paper.min.x + paper.width() * x1,
                    paper.min.y + paper.height() * y + h,
                ),
            ),
            CornerRadius::same(1),
            col,
        );
    };

    match tpl {
        QuickTemplate::AcademicArticle => {
            // Ortalanmış akademik başlık + özet bloğu + 2 sütunlu makale gövdesi
            line(0.18, 0.12, 0.82, 3.2, accent);
            line(0.30, 0.21, 0.70, 1.8, muted);
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(paper.min.x + paper.width() * 0.12, paper.min.y + paper.height() * 0.30),
                    Pos2::new(paper.min.x + paper.width() * 0.88, paper.min.y + paper.height() * 0.44),
                ),
                CornerRadius::same(1),
                Color32::from_rgb(236, 243, 255),
            );
            line(0.16, 0.34, 0.84, 1.5, muted);
            line(0.16, 0.39, 0.72, 1.5, muted);
            for row in 0..4 {
                let y = 0.52 + row as f32 * 0.10;
                line(0.12, y, 0.46, 1.6, if row == 0 { ink } else { muted });
                line(0.54, y, 0.88, 1.6, if row == 0 { ink } else { muted });
            }
        }
        QuickTemplate::ResumeCv => {
            // Sol koyu lacivert profil sütunu + sağ deneyim satırları
            let side_r = Rect::from_min_max(
                paper.min,
                Pos2::new(paper.min.x + paper.width() * 0.34, paper.max.y),
            );
            painter.rect_filled(
                side_r,
                CornerRadius {
                    nw: 3,
                    sw: 3,
                    ne: 0,
                    se: 0,
                },
                Color32::from_rgb(30, 48, 86),
            );
            painter.circle_filled(
                Pos2::new(side_r.center().x, paper.min.y + paper.height() * 0.24),
                (side_r.width() * 0.28).max(3.5),
                Color32::from_rgb(147, 197, 253),
            );
            line(0.06, 0.46, 0.28, 1.5, Color32::from_rgb(191, 219, 254));
            line(0.06, 0.56, 0.26, 1.4, Color32::from_rgb(148, 163, 184));
            line(0.06, 0.65, 0.24, 1.4, Color32::from_rgb(148, 163, 184));
            line(0.42, 0.14, 0.86, 3.2, ink);
            line(0.42, 0.25, 0.72, 1.6, accent);
            for row in 0..4 {
                let y = 0.40 + row as f32 * 0.13;
                line(0.42, y, 0.88, 1.6, if row % 2 == 0 { ink } else { muted });
            }
        }
        QuickTemplate::Petition => {
            // Resmi kurum başlığı + sağ tarih + girintili paragraflar + sağ alt imza
            line(0.24, 0.12, 0.76, 2.8, ink);
            line(0.62, 0.23, 0.88, 1.6, accent);
            line(0.18, 0.35, 0.86, 1.6, muted);
            line(0.12, 0.44, 0.88, 1.6, muted);
            line(0.12, 0.53, 0.82, 1.6, muted);
            line(0.18, 0.64, 0.80, 1.6, muted);
            line(0.58, 0.80, 0.86, 2.0, ink);
            line(0.64, 0.87, 0.82, 1.4, muted);
        }
        QuickTemplate::BudgetSheet => {
            // Yeşil başlık satırlı 4 sütunlu bütçe ızgarası + alt toplam vurgusu
            let hdr = Rect::from_min_max(
                Pos2::new(paper.min.x + 3.0, paper.min.y + 3.0),
                Pos2::new(paper.max.x - 3.0, paper.min.y + 12.0),
            );
            painter.rect_filled(hdr, CornerRadius::same(1), Color32::from_rgb(22, 132, 74));
            let rows = 4;
            let cols = 4;
            let top_y = hdr.max.y + 2.0;
            let bot_y = paper.max.y - 4.0;
            let rh = (bot_y - top_y) / rows as f32;
            let cw = (paper.width() - 6.0) / cols as f32;
            // Son satır yeşil toplam bandı
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(paper.min.x + 3.0, bot_y - rh),
                    Pos2::new(paper.max.x - 3.0, bot_y),
                ),
                0.0,
                Color32::from_rgb(220, 247, 232),
            );
            for r in 0..=rows {
                let y = top_y + r as f32 * rh;
                painter.line_segment(
                    [Pos2::new(paper.min.x + 3.0, y), Pos2::new(paper.max.x - 3.0, y)],
                    Stroke::new(0.7_f32, faint),
                );
            }
            for c in 0..=cols {
                let x = paper.min.x + 3.0 + c as f32 * cw;
                painter.line_segment(
                    [Pos2::new(x, top_y), Pos2::new(x, bot_y)],
                    Stroke::new(0.7_f32, faint),
                );
            }
            for r in 0..3 {
                let y = top_y + (r as f32 + 0.35) * rh;
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(paper.min.x + 6.0, y), Vec2::new(cw * 0.72, 2.0)),
                    0.0,
                    muted,
                );
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(paper.min.x + 6.0 + cw * 2.0, y),
                        Vec2::new(cw * 0.62, 2.0),
                    ),
                    0.0,
                    accent,
                );
            }
        }
        QuickTemplate::InvoiceSheet => {
            // Mavi fatura başlığı + kalem tablosu + sağ alt KDV/Genel Toplam kutusu
            let hdr = Rect::from_min_max(
                Pos2::new(paper.min.x + 3.0, paper.min.y + 3.0),
                Pos2::new(paper.max.x - 3.0, paper.min.y + 13.0),
            );
            painter.rect_filled(hdr, CornerRadius::same(1), Color32::from_rgb(24, 90, 189));
            let top_y = hdr.max.y + 3.0;
            for r in 0..3 {
                let y = top_y + r as f32 * 8.5;
                painter.line_segment(
                    [Pos2::new(paper.min.x + 4.0, y + 6.0), Pos2::new(paper.max.x - 4.0, y + 6.0)],
                    Stroke::new(0.7_f32, faint),
                );
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(paper.min.x + 6.0, y + 1.5), Vec2::new(paper.width() * 0.42, 2.2)),
                    0.0,
                    muted,
                );
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(paper.max.x - 24.0, y + 1.5), Vec2::new(16.0, 2.2)),
                    0.0,
                    ink,
                );
            }
            let tot_r = Rect::from_min_max(
                Pos2::new(paper.center().x, paper.max.y - 12.0),
                Pos2::new(paper.max.x - 4.0, paper.max.y - 4.0),
            );
            painter.rect_filled(tot_r, CornerRadius::same(1), Color32::from_rgb(219, 234, 254));
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(tot_r.min.x + 4.0, tot_r.center().y - 1.2), Vec2::new(tot_r.width() - 8.0, 2.4)),
                0.0,
                Color32::from_rgb(24, 90, 189),
            );
        }
    }
}
