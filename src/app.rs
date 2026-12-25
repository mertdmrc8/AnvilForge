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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, ColorImage, CornerRadius, Frame, Id, Key, Margin, Order, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::bridge::{
    clear_grid_bridge, BridgeFileStamp, BridgeSessionState, GridBridgeSummary,
};
use crate::catalog::{
    detect_installed_app, fuzzy_match_score, is_newer_version, launch_app, launch_app_with_args,
    launch_app_with_template, normalize_path_key, open_external_url, open_folder,
    reveal_in_explorer, route_file_to_app, validate_custom_app_exe_path, AppEntry, AppId,
    InstalledInfo, QuickTemplate,
};
use crate::default_apps::{
    default_extensions_for_app, open_windows_default_apps_settings, register_app_as_default,
};
use crate::diagnostics::{
    clean_cache_in, collect_system_health, default_cleanable_targets,
    is_start_with_windows_enabled, set_start_with_windows, SystemHealthReport,
};
use crate::feedback::{
    build_feedback_markdown, build_github_issue_url, detect_os_label, FeedbackCategory,
    FeedbackDraft, FeedbackTargetApp, SystemDiagnosticSnapshot,
};
use crate::icons::{paint_icon, Icon};
use crate::preview::{inspect_file_preview, is_previewable_image_path, FilePreviewInfo};
use crate::profile_sync::{
    create_auto_restore_point, export_profile_zip, format_bytes_tr,
    import_profile_zip_with_preserved, list_restore_points, maybe_create_scheduled_restore_point,
    PreservedForgeLocalSettings, ProfileRoots, RestorePointEntry, WEEKLY_BACKUP_INTERVAL_SECS,
};
use crate::project_pack::{
    create_project_pack, PACK_DOCX_NAME, PACK_PDF_SUBDIR, PACK_XLSX_NAME,
};
use crate::recent::{
    collect_recent_files, filter_recent_entries, filter_workspace_entries, folder_display_name,
    remove_recent_from_app_files, scan_all_pinned_folders, scan_supported_files_in_folder,
    RecentFileEntry, RecentFilter, WorkspaceFileEntry, MAX_PINNED_FOLDER_SCAN_FILES,
};
use crate::settings::{sync_theme_to_installed_apps_detailed, ForgeSettings};
use crate::theme::{
    apply_forge_theme, bold_font, fluent_primary_btn_colored, fluent_secondary_btn,
    fluent_toggle_switch, paint_badge, paint_keycap, readable_on, regular_font, ForgePalette,
    ThemeMode,
};
use crate::updater::{
    build_offline_release_notes, check_all_releases_async, cleanup_old_binary,
    download_and_install_async, fetch_release_notes_async, parse_release_notes_markdown,
    start_batch_parallel_update, uninstall_app_async, BatchItemState, BatchUpdateState,
    ForgeBgEvent, ReleaseNoteBlock, ReleaseNotesData, RepoRelease, UpdateTarget, CURRENT_VERSION,
};
use crate::win_chrome;
use crate::win_tray::{self, SystemTrayHandle, TrayCommand, TrayRuntimeState};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteCategory {
    App,
    Template,
    RecentFile,
    PinnedFolderFile,
    PinnedFolder,
    Action,
    Nav,
    Theme,
}

impl PaletteCategory {
    pub fn badge_tr(self) -> &'static str {
        match self {
            Self::App => "Uygulama",
            Self::Template => "Şablon",
            Self::RecentFile => "Son Dosya",
            Self::PinnedFolderFile | Self::PinnedFolder => "Klasör",
            Self::Action => "Eylem",
            Self::Nav => "Sekme",
            Self::Theme => "Tema",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteAction {
    Launch(AppId),
    Template(QuickTemplate),
    OpenFile(PathBuf),
    OpenWorkspace(PathBuf),
    Nav(NavTab),
    Theme(ThemeMode),
    CheckUpdates,
    UpdateAll,
    OpenFeedback,
    NewProjectPack,
}

impl PaletteAction {
    pub fn command_key(&self) -> String {
        match self {
            Self::Launch(id) => format!("launch:{}", id.name()),
            Self::Template(tpl) => format!("template:{}", tpl.cli_slug()),
            Self::OpenFile(p) => format!("file:{}", normalize_path_key(p)),
            Self::OpenWorkspace(p) => format!("ws:{}", normalize_path_key(p)),
            Self::Nav(tab) => format!("nav:{:?}", tab),
            Self::Theme(m) => format!("theme:{}", m.serde_name()),
            Self::CheckUpdates => "action:check_updates".to_string(),
            Self::UpdateAll => "action:update_all".to_string(),
            Self::OpenFeedback => "action:feedback".to_string(),
            Self::NewProjectPack => "action:new_project_pack".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DroppedItemKind {
    Folder(PathBuf),
    SupportedFile { path: PathBuf, app: AppId },
}

struct LocalRefreshSnapshot {
    installed: Vec<(AppId, Option<InstalledInfo>)>,
    recent_files: Vec<RecentFileEntry>,
    pinned_folder_index: Vec<WorkspaceFileEntry>,
    active_ws: Option<(PathBuf, bool, Vec<WorkspaceFileEntry>)>,
    system_health: SystemHealthReport,
}

#[derive(Clone, Debug)]
pub struct PaletteEntry {
    pub title: String,
    pub subtitle: String,
    pub category: PaletteCategory,
    pub action: PaletteAction,
    pub is_recent_command: bool,
}

pub struct AnvilForgeApp {
    pub settings: ForgeSettings,
    pub active_tab: NavTab,
    pub apps: Vec<AppEntry>,
    pub recent_files: Vec<RecentFileEntry>,
    pub recent_filter: RecentFilter,
    pub recent_search: String,

    pub active_workspace_folder: Option<PathBuf>,
    pub workspace_folder_exists: bool,
    pub workspace_files: Vec<WorkspaceFileEntry>,
    pub workspace_search: String,
    pub workspace_app_filter: Option<AppId>,
    pub pinned_folder_index: Vec<WorkspaceFileEntry>,
    pinned_folders_dirty: bool,
    last_pinned_scan: Option<Instant>,

    pub forge_latest: Option<RepoRelease>,
    pub forge_busy: Option<String>,
    pub pending_release_checks: usize,
    pub check_generation: u64,
    pub check_had_error: bool,
    pub update_queue: VecDeque<UpdateTarget>,
    pub batch_update: BatchUpdateState,
    pub status_banner: Option<(String, bool)>,
    pub confirm_uninstall: Option<AppId>,

    pub command_palette_open: bool,
    pub command_query: String,
    pub command_selected: usize,

    #[allow(dead_code)]
    pub grid_bridge: Option<GridBridgeSummary>,
    #[allow(dead_code)]
    pub anvilgrid_running: bool,
    #[allow(dead_code)]
    bridge_file_stamp: Option<BridgeFileStamp>,
    #[allow(dead_code)]
    last_bridge_poll: Instant,
    pub profile_sync_status: Option<(String, bool)>,
    pub default_apps_status: Option<(String, bool)>,
    pub feedback_draft: FeedbackDraft,
    os_info_cached: String,

    pub selected_preview_path: Option<PathBuf>,
    pub selected_preview_info: Option<FilePreviewInfo>,
    pub preview_drawer_open: bool,
    preview_loading: bool,
    preview_request_id: u64,
    preview_tx: Sender<(u64, FilePreviewInfo)>,
    preview_rx: Receiver<(u64, FilePreviewInfo)>,

    /// UI iş parçacığını kilitlemeden yerel uygulama/son dosya/klasör/önbellek yenileme kanalı
    refresh_gen: u64,
    refresh_tx: Sender<(u64, LocalRefreshSnapshot)>,
    refresh_rx: Receiver<(u64, LocalRefreshSnapshot)>,

    /// Çalışma Alanı "Yeni Proje Paketi" modal durumu
    pub project_pack_open: bool,
    pub project_pack_name: String,
    pub project_pack_overwrite: bool,
    pub project_pack_error: Option<String>,

    /// Uygulama İçi Sürüm Notları çekmecesi durumu
    pub release_notes_open: bool,
    pub release_notes_loading: bool,
    pub release_notes_target: Option<UpdateTarget>,
    pub release_notes_data: Option<ReleaseNotesData>,
    release_notes_generation: u64,

    /// Otomatik Profil Geri Dönüş Noktaları (son 3 yedek)
    pub restore_points: Vec<RestorePointEntry>,

    /// Sürükle-Bırak Akıllı Eylem Kapsülü
    pub drop_action_pill: Option<DroppedItemKind>,

    pub system_health: SystemHealthReport,
    pub cache_clean_status: Option<(String, bool)>,

    pub ram_mb: f64,
    last_ram_poll: Instant,
    applied_theme: Option<ThemeMode>,

    bg_tx: Sender<ForgeBgEvent>,
    bg_rx: Receiver<ForgeBgEvent>,

    tray_tx: Sender<TrayCommand>,
    tray_rx: Receiver<TrayCommand>,
    tray_runtime: Arc<Mutex<TrayRuntimeState>>,
    tray_handle: Option<SystemTrayHandle>,
    pub allow_quit_from_tray: bool,
    pub hidden_in_tray: bool,
    pending_start_minimized: bool,
    start_minimized_frames: u8,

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
    pub last_workspace_row_rects: Vec<Rect>,
    #[allow(dead_code)]
    pub last_banner_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_batch_strip_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_update_banner_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_palette_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_palette_item_count: usize,
    #[allow(dead_code)]
    pub last_scroll_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_bridge_card_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_bridge_preview_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_bridge_clear_btn_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_bridge_status_badge_text: Option<String>,
    #[allow(dead_code)]
    pub last_profile_card_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_default_apps_card_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_feedback_modal_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_sidebar_feedback_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_preview_drawer_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_release_notes_drawer_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_project_pack_modal_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_drop_pill_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_restore_points_count: usize,
    #[allow(dead_code)]
    pub last_system_health_card_rect: Option<Rect>,
    #[allow(dead_code)]
    pub last_shortcut_launch_target: Option<AppId>,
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
            settings.start_with_windows = is_start_with_windows_enabled();
        }
        apply_forge_theme(ctx, settings.theme);

        let (bg_tx, bg_rx) = mpsc::channel();
        let (tray_tx, tray_rx) = mpsc::channel();
        let (preview_tx, preview_rx) = mpsc::channel();
        let (refresh_tx, refresh_rx) = mpsc::channel();
        let tray_runtime = Arc::new(Mutex::new(TrayRuntimeState {
            tray_enabled: settings.minimize_to_tray,
            hidden_in_tray: false,
            auto_check_updates: settings.auto_check_updates,
            ..Default::default()
        }));
        let tray_handle = if !cfg!(test) && settings.minimize_to_tray {
            Some(SystemTrayHandle::start(
                tray_tx.clone(),
                ctx.clone(),
                Arc::clone(&tray_runtime),
            ))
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
            active_workspace_folder: None,
            workspace_folder_exists: false,
            workspace_files: Vec::new(),
            workspace_search: String::new(),
            workspace_app_filter: None,
            pinned_folder_index: Vec::new(),
            pinned_folders_dirty: true,
            last_pinned_scan: None,
            forge_latest: None,
            forge_busy: None,
            pending_release_checks: 0,
            check_generation: 0,
            check_had_error: false,
            update_queue: VecDeque::new(),
            batch_update: BatchUpdateState::default(),
            status_banner: None,
            confirm_uninstall: None,
            command_palette_open: false,
            command_query: String::new(),
            command_selected: 0,
            grid_bridge: None,
            anvilgrid_running: false,
            bridge_file_stamp: None,
            last_bridge_poll: Instant::now(),
            profile_sync_status: None,
            default_apps_status: None,
            feedback_draft: FeedbackDraft::default(),
            os_info_cached: detect_os_label(),
            selected_preview_path: None,
            selected_preview_info: None,
            preview_drawer_open: false,
            preview_loading: false,
            preview_request_id: 0,
            preview_tx,
            preview_rx,
            refresh_gen: 0,
            refresh_tx,
            refresh_rx,
            project_pack_open: false,
            project_pack_name: "Yeni Proje".to_string(),
            project_pack_overwrite: false,
            project_pack_error: None,
            release_notes_open: false,
            release_notes_loading: false,
            release_notes_target: None,
            release_notes_data: None,
            release_notes_generation: 0,
            restore_points: Vec::new(),
            drop_action_pill: None,
            system_health: SystemHealthReport::default(),
            cache_clean_status: None,
            ram_mb: read_rss_mb(),
            last_ram_poll: Instant::now(),
            applied_theme: None,
            bg_tx,
            bg_rx,
            tray_tx,
            tray_rx,
            tray_runtime,
            tray_handle,
            allow_quit_from_tray: false,
            hidden_in_tray: false,
            pending_start_minimized: start_minimized && !cfg!(test),
            start_minimized_frames: 0,
            forge_tex: None,
            app_textures: HashMap::new(),
            last_icon_ppp: 0.0,
            last_top_bar_bounds: (0.0, 1140.0),
            last_sidebar_width: 200.0,
            last_card_rects: Vec::new(),
            last_recent_row_rects: Vec::new(),
            last_workspace_row_rects: Vec::new(),
            last_banner_rect: None,
            last_batch_strip_rect: None,
            last_update_banner_rect: None,
            last_palette_rect: None,
            last_palette_item_count: 0,
            last_scroll_rect: None,
            last_bridge_card_rect: None,
            last_bridge_preview_rect: None,
            last_bridge_clear_btn_rect: None,
            last_bridge_status_badge_text: None,
            last_profile_card_rect: None,
            last_default_apps_card_rect: None,
            last_feedback_modal_rect: None,
            last_sidebar_feedback_rect: None,
            last_preview_drawer_rect: None,
            last_release_notes_drawer_rect: None,
            last_project_pack_modal_rect: None,
            last_drop_pill_rect: None,
            last_restore_points_count: 0,
            last_system_health_card_rect: None,
            last_shortcut_launch_target: None,
        };
        if cfg!(test) {
            app.refresh_local_state();
        } else {
            app.refresh_local_state_async(ctx);
            app.restore_points = list_restore_points();
            if app.settings.auto_backup_before_update {
                let now_unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                if let Some(Ok(_)) = maybe_create_scheduled_restore_point(
                    &ProfileRoots::system(),
                    app.settings.last_auto_backup_unix,
                    now_unix,
                    WEEKLY_BACKUP_INTERVAL_SECS,
                ) {
                    app.settings.last_auto_backup_unix = now_unix;
                    app.settings.save();
                    app.restore_points = list_restore_points();
                }
            }
            if app.settings.auto_check_updates {
                app.trigger_update_check(ctx);
            }
        }
        app
    }

    fn sync_tray_runtime_state(&self) {
        if let Ok(mut rt) = self.tray_runtime.lock() {
            rt.exe_paths.clear();
            rt.installed_versions.clear();
            for entry in &self.apps {
                if let Some(ref inst) = entry.installed {
                    rt.exe_paths.insert(entry.id, inst.exe_path.clone());
                    rt.installed_versions.insert(entry.id, inst.version.clone());
                }
            }
            let mut tray_pinned: Vec<(PathBuf, AppId)> = self
                .recent_files
                .iter()
                .filter(|f| f.pinned && f.exists)
                .take(win_tray::MAX_TRAY_PINNED_FILES)
                .map(|f| (f.path.clone(), f.app))
                .collect();
            if tray_pinned.len() < win_tray::MAX_TRAY_PINNED_FILES {
                for raw in &self.settings.pinned_files {
                    if tray_pinned.len() >= win_tray::MAX_TRAY_PINNED_FILES {
                        break;
                    }
                    let p = PathBuf::from(raw);
                    let key = normalize_path_key(&p);
                    if tray_pinned.iter().any(|(ep, _)| normalize_path_key(ep) == key) {
                        continue;
                    }
                    if p.is_file() {
                        if let Some(app) = route_file_to_app(&p) {
                            tray_pinned.push((p, app));
                        }
                    }
                }
            }
            rt.pinned_files = tray_pinned;
            rt.tray_enabled = self.settings.minimize_to_tray;
            rt.hidden_in_tray = self.hidden_in_tray;
            rt.auto_check_updates = self.settings.auto_check_updates;
        }
    }

    fn sync_tray_handle(&mut self, ctx: &egui::Context) {
        if cfg!(test) {
            self.sync_tray_runtime_state();
            return;
        }
        if self.settings.minimize_to_tray {
            self.sync_tray_runtime_state();
            if self.tray_handle.is_none() {
                self.tray_handle = Some(SystemTrayHandle::start(
                    self.tray_tx.clone(),
                    ctx.clone(),
                    Arc::clone(&self.tray_runtime),
                ));
            }
        } else {
            self.tray_handle = None;
            self.hidden_in_tray = false;
            self.sync_tray_runtime_state();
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
            self.active_workspace_folder = None;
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
        self.batch_update.is_running()
            || self.forge_busy.is_some()
            || self.apps.iter().any(|a| a.busy_status.is_some())
    }

    pub fn is_target_install_busy(&self, target: UpdateTarget) -> bool {
        if self.batch_update.is_running()
            && self
                .batch_update
                .items
                .iter()
                .any(|i| i.target == target && !i.state.is_terminal())
        {
            return true;
        }
        match target {
            UpdateTarget::Forge => self.forge_busy.is_some(),
            UpdateTarget::App(id) => self
                .app_entry(id)
                .map(|a| a.busy_status.is_some())
                .unwrap_or(false),
        }
    }

    pub fn installed_app_ids(&self) -> Vec<AppId> {
        self.apps
            .iter()
            .filter(|a| a.installed.is_some())
            .map(|a| a.id)
            .collect()
    }

    pub fn refresh_pinned_folders_index(&mut self) {
        self.pinned_folder_index =
            scan_all_pinned_folders(&self.settings.pinned_folders, MAX_PINNED_FOLDER_SCAN_FILES);
        self.pinned_folders_dirty = false;
        self.last_pinned_scan = Some(Instant::now());
        if let Some(ref folder) = self.active_workspace_folder {
            if self.settings.is_folder_pinned(folder) {
                self.workspace_folder_exists = folder.is_dir();
                self.workspace_files =
                    scan_supported_files_in_folder(folder, MAX_PINNED_FOLDER_SCAN_FILES);
            } else {
                self.active_workspace_folder = None;
                self.workspace_folder_exists = false;
                self.workspace_files.clear();
            }
        }
    }

    fn ensure_pinned_folders_index_fresh(&mut self, ctx: &egui::Context) {
        let stale = self
            .last_pinned_scan
            .map(|t| t.elapsed().as_secs() >= 30)
            .unwrap_or(true);
        if self.pinned_folders_dirty || stale {
            if cfg!(test) {
                self.refresh_pinned_folders_index();
            } else {
                self.refresh_local_state_async(ctx);
            }
        }
    }

    pub fn pin_folder(&mut self, folder: PathBuf) -> bool {
        if !self.settings.pin_folder(folder.clone()) {
            return false;
        }
        self.refresh_pinned_folders_index();
        self.status_banner = Some((
            format!("'{}' klasörü sabitlendi.", folder_display_name(&folder)),
            false,
        ));
        true
    }

    pub fn unpin_folder(&mut self, folder: &Path) -> bool {
        let name = folder_display_name(folder);
        if !self.settings.unpin_folder(folder) {
            return false;
        }
        if self
            .active_workspace_folder
            .as_ref()
            .map(|p| normalize_path_key(p) == normalize_path_key(folder))
            .unwrap_or(false)
        {
            self.active_workspace_folder = None;
            self.workspace_files.clear();
        }
        self.refresh_pinned_folders_index();
        self.status_banner = Some((format!("'{}' klasör sabitlemesi kaldırıldı.", name), false));
        true
    }

    pub fn open_workspace_folder(&mut self, folder: PathBuf) {
        self.drop_action_pill = None;
        self.workspace_folder_exists = folder.is_dir();
        self.workspace_files =
            scan_supported_files_in_folder(&folder, MAX_PINNED_FOLDER_SCAN_FILES);
        self.workspace_search.clear();
        self.workspace_app_filter = None;
        self.active_workspace_folder = Some(folder);
    }

    pub fn pin_folder_dialog(&mut self) {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Çalışma Klasörü Sabitle")
            .pick_folder()
        {
            let added = self.pin_folder(folder.clone());
            self.open_workspace_folder(folder);
            if !added {
                self.status_banner = Some(("Bu klasör zaten sabitlenmiş.".to_string(), false));
            }
        }
    }

    /// Yerel uygulama taraması, son dosyalar, sabit klasör indeksi ve depolama sağlığını
    /// UI iş parçacığını kilitlemeden arka planda yeniler (`cfg!(test)` ortamında senkron çalışır).
    pub fn refresh_local_state_async(&mut self, ctx: &egui::Context) {
        if cfg!(test) {
            self.refresh_local_state();
            return;
        }
        self.refresh_gen = self.refresh_gen.wrapping_add(1);
        let gen = self.refresh_gen;
        self.pinned_folders_dirty = false;
        self.last_pinned_scan = Some(Instant::now());
        let settings_clone = self.settings.clone();
        let active_ws = self.active_workspace_folder.clone();
        let mut apps_snapshot = self.apps.clone();
        let tx = self.refresh_tx.clone();
        let ctx_c = ctx.clone();

        std::thread::spawn(move || {
            let mut installed = Vec::with_capacity(apps_snapshot.len());
            for entry in &mut apps_snapshot {
                let info = detect_installed_app(entry.id, &settings_clone.custom_app_paths);
                entry.installed = info.clone();
                installed.push((entry.id, info));
            }
            let recent_files = collect_recent_files(&settings_clone);
            let pinned_folder_index = scan_all_pinned_folders(
                &settings_clone.pinned_folders,
                MAX_PINNED_FOLDER_SCAN_FILES,
            );
            let active_ws_res = active_ws.and_then(|folder| {
                if settings_clone.is_folder_pinned(&folder) {
                    let exists = folder.is_dir();
                    let files = scan_supported_files_in_folder(&folder, MAX_PINNED_FOLDER_SCAN_FILES);
                    Some((folder, exists, files))
                } else {
                    None
                }
            });
            let system_health = collect_system_health(&apps_snapshot);
            let _ = tx.send((
                gen,
                LocalRefreshSnapshot {
                    installed,
                    recent_files,
                    pinned_folder_index,
                    active_ws: active_ws_res,
                    system_health,
                },
            ));
            ctx_c.request_repaint();
        });
    }

    pub fn refresh_local_state(&mut self) {
        for entry in &mut self.apps {
            entry.installed = detect_installed_app(entry.id, &self.settings.custom_app_paths);
        }
        self.recent_files = collect_recent_files(&self.settings);
        self.refresh_pinned_folders_index();
        self.prune_stale_palette_commands();
        self.system_health = collect_system_health(&self.apps);
        self.sync_tray_runtime_state();
    }

    pub fn prune_stale_palette_commands(&mut self) {
        if self.settings.recent_palette_commands.is_empty() {
            return;
        }
        let valid_files: std::collections::HashSet<String> = self
            .recent_files
            .iter()
            .filter(|f| f.exists)
            .map(|f| normalize_path_key(&f.path))
            .chain(
                self.pinned_folder_index
                    .iter()
                    .map(|wf| normalize_path_key(&wf.path)),
            )
            .collect();
        let valid_folders: std::collections::HashSet<String> = self
            .settings
            .pinned_folders
            .iter()
            .map(|f| normalize_path_key(f))
            .collect();

        let before = self.settings.recent_palette_commands.len();
        self.settings.recent_palette_commands.retain(|key| {
            if let Some(fkey) = key.strip_prefix("file:") {
                valid_files.contains(fkey)
            } else if let Some(wkey) = key.strip_prefix("ws:") {
                valid_folders.contains(wkey)
            } else {
                true
            }
        });
        if self.settings.recent_palette_commands.len() != before {
            self.settings.save();
        }
    }

    #[allow(dead_code)]
    pub fn bridge_session_state(&self) -> BridgeSessionState {
        BridgeSessionState::from_anvilgrid_running(self.anvilgrid_running)
    }

    #[allow(dead_code)]
    pub fn clear_ecosystem_bridge(&mut self) {
        let result = if cfg!(test) {
            Ok(self.grid_bridge.is_some())
        } else {
            clear_grid_bridge()
        };
        match result {
            Ok(_) => {
                self.grid_bridge = None;
                self.bridge_file_stamp = None;
                self.status_banner = Some((
                    "Ekosistem köprüsü anlık görüntüsü temizlendi.".to_string(),
                    false,
                ));
            }
            Err(e) => {
                self.status_banner = Some((e, true));
            }
        }
    }

    pub fn select_file_for_preview(&mut self, path: PathBuf) {
        self.preview_request_id = self.preview_request_id.wrapping_add(1);
        let info = inspect_file_preview(&path);
        self.selected_preview_path = Some(path);
        self.selected_preview_info = Some(info);
        self.preview_loading = false;
        self.preview_drawer_open = true;
    }

    pub fn select_file_for_preview_async(&mut self, ctx: &egui::Context, path: PathBuf) {
        if cfg!(test) {
            self.select_file_for_preview(path);
            return;
        }
        self.preview_request_id = self.preview_request_id.wrapping_add(1);
        let req_id = self.preview_request_id;
        self.selected_preview_path = Some(path.clone());
        self.selected_preview_info = None;
        self.preview_loading = true;
        self.preview_drawer_open = true;
        let tx = self.preview_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let info = inspect_file_preview(&path);
            let _ = tx.send((req_id, info));
            ctx_c.request_repaint();
        });
    }

    pub fn clear_file_preview(&mut self) {
        self.preview_request_id = self.preview_request_id.wrapping_add(1);
        self.selected_preview_path = None;
        self.selected_preview_info = None;
        self.preview_loading = false;
        self.preview_drawer_open = false;
    }

    pub fn launch_anvilpress_quick_convert(&mut self, ctx: &egui::Context, path: &Path) {
        if !path.is_file() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dosya");
            self.status_banner = Some((
                format!(
                    "Dosya bulunamadı: {} (Taşınmış veya silinmiş olabilir).",
                    name
                ),
                true,
            ));
            return;
        }
        let exe = self
            .app_entry(AppId::AnvilPress)
            .and_then(|a| a.installed.as_ref().map(|i| i.exe_path.clone()));
        let Some(exe_path) = exe else {
            self.status_banner = Some((
                "AnvilPress kurulu değil — Uygulamalar sekmesinden tek tıkla kurabilirsiniz."
                    .to_string(),
                true,
            ));
            self.active_workspace_folder = None;
            self.active_tab = NavTab::Apps;
            return;
        };

        let args = [std::ffi::OsStr::new("--quick-convert"), path.as_os_str()];
        match launch_app_with_args(&exe_path, &args) {
            Ok(()) => {
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("dosya");
                self.status_banner = Some((
                    format!("AnvilPress Çarkı ile dönüştürme başlatıldı: {}", fname),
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

    pub fn clean_temp_cache_now(&mut self) {
        if self.is_any_install_busy() {
            let msg =
                "Kurulum veya güncelleme sürerken geçici önbellek temizlenemez; bitmesini bekleyin."
                    .to_string();
            self.cache_clean_status = Some((msg.clone(), true));
            self.status_banner = Some((msg, true));
            return;
        }
        let targets = default_cleanable_targets();
        let report = clean_cache_in(&targets);
        self.system_health = collect_system_health(&self.apps);
        let msg = if report.removed_files > 0 {
            format!(
                "{} geçici dosya temizlendi ({} alan açıldı).",
                report.removed_files,
                format_bytes_tr(report.freed_bytes)
            )
        } else if report.failed_entries > 0 {
            format!(
                "Bazı geçici dosyalar kullanımda olduğu için silinemedi ({} öğe).",
                report.failed_entries
            )
        } else {
            "Temizlenecek geçici önbellek dosyası bulunmadı.".to_string()
        };
        let is_err = report.removed_files == 0 && report.failed_entries > 0;
        self.cache_clean_status = Some((msg.clone(), is_err));
        self.status_banner = Some((msg, is_err));
    }

    fn should_show_preview_drawer(&self) -> bool {
        self.preview_drawer_open
            && (self.selected_preview_info.is_some() || self.preview_loading)
            && (self.active_workspace_folder.is_some()
                || matches!(self.active_tab, NavTab::Recent | NavTab::Home))
    }

    pub fn open_feedback_modal(&mut self, target: FeedbackTargetApp) {
        self.feedback_draft.open = true;
        self.feedback_draft.target_app = target;
        self.feedback_draft.inline_notice = None;
        self.command_palette_open = false;
    }

    pub fn collect_system_diagnostics(&self) -> SystemDiagnosticSnapshot {
        let app_ver = |id: AppId| -> String {
            match self.app_entry(id).and_then(|e| e.installed.as_ref()) {
                Some(inst) => match inst.version.as_deref() {
                    Some(v) => format!("v{}", v),
                    None => "Kurulu (sürüm bilinmiyor)".to_string(),
                },
                None => "Kurulu değil".to_string(),
            }
        };
        SystemDiagnosticSnapshot {
            forge_version: CURRENT_VERSION.to_string(),
            grid_version: app_ver(AppId::AnvilGrid),
            write_version: app_ver(AppId::AnvilWrite),
            press_version: app_ver(AppId::AnvilPress),
            os_info: self.os_info_cached.clone(),
            ram_mb: self.ram_mb.round().max(0.0) as u64,
            active_theme: self.settings.theme.label_tr().to_string(),
            gpu_multisampling: 0,
        }
    }

    pub fn export_profile_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Anvil Profilini Dışa Aktar")
            .set_file_name("anvil-profil.anvilprofile.zip")
            .add_filter("Anvil Profil Arşivi (*.anvilprofile.zip)", &["zip"])
            .save_file()
        {
            match export_profile_zip(&path) {
                Ok(rep) => {
                    let msg = format!(
                        "Dışa aktarıldı · {} uygulama · {} dosya ({})",
                        rep.apps_included.len(),
                        rep.files_count,
                        format_bytes_tr(rep.total_bytes),
                    );
                    self.profile_sync_status = Some((msg.clone(), false));
                    self.status_banner = Some((
                        format!("Profil arşivi kaydedildi: {} ({})", path.display(), msg),
                        false,
                    ));
                }
                Err(e) => {
                    self.profile_sync_status = Some((e.clone(), true));
                    self.status_banner = Some((e, true));
                }
            }
        }
    }

    pub fn import_profile_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Anvil Profilinden Geri Yükle")
            .add_filter("Anvil Profil Arşivi (*.anvilprofile.zip, *.zip)", &["zip"])
            .pick_file()
        {
            let preserved = PreservedForgeLocalSettings {
                custom_app_paths: self.settings.custom_app_paths.clone(),
                start_with_windows: is_start_with_windows_enabled(),
            };
            match import_profile_zip_with_preserved(&path, Some(&preserved)) {
                Ok(rep) => {
                    // `AnvilForge/settings.json` 2. aşamada bellekte temizlendiği için güvenilmeyen
                    // `custom_app_paths` diske hiç yazılmadan yerel değerlerle korundu.
                    let mut restored = ForgeSettings::load();
                    restored.custom_app_paths = preserved.custom_app_paths;
                    restored.start_with_windows = preserved.start_with_windows;
                    self.settings = restored;
                    apply_forge_theme(ctx, self.settings.theme);
                    self.applied_theme = Some(self.settings.theme);
                    self.sync_tray_handle(ctx);
                    self.refresh_local_state();
                    let msg = format!(
                        "Geri yüklendi · {} uygulama · {} dosya ({})",
                        rep.apps_included.len(),
                        rep.files_count,
                        format_bytes_tr(rep.total_bytes),
                    );
                    self.profile_sync_status = Some((msg.clone(), false));
                    self.status_banner = Some((
                        format!("Profil başarıyla geri yüklendi ({}).", msg),
                        false,
                    ));
                }
                Err(e) => {
                    self.profile_sync_status = Some((e.clone(), true));
                    self.status_banner = Some((e, true));
                }
            }
        }
    }

    pub fn register_single_default_app(&mut self, id: AppId) {
        let exe = self
            .app_entry(id)
            .and_then(|e| e.installed.as_ref().map(|i| i.exe_path.clone()));
        let Some(exe_path) = exe else {
            let msg = format!(
                "{} kurulu değil — önce Uygulamalar sekmesinden kurun.",
                id.name()
            );
            self.default_apps_status = Some((msg.clone(), true));
            self.status_banner = Some((msg, true));
            return;
        };
        match register_app_as_default(id, &exe_path) {
            Ok(ext_cnt) => {
                self.system_health = collect_system_health(&self.apps);
                let open_res = open_windows_default_apps_settings();
                let msg = match open_res {
                    Ok(()) => format!(
                        "{} kaydedildi ({} dosya türü) · Windows Varsayılan Uygulamalar açıldı",
                        id.name(),
                        ext_cnt
                    ),
                    Err(e) => format!(
                        "{} kaydedildi ({} dosya türü) · {}",
                        id.name(),
                        ext_cnt,
                        e
                    ),
                };
                self.default_apps_status = Some((msg.clone(), false));
                self.status_banner = Some((msg, false));
            }
            Err(e) => {
                self.default_apps_status = Some((e.clone(), true));
                self.status_banner = Some((e, true));
            }
        }
    }

    pub fn register_all_default_apps(&mut self) {
        let installed: Vec<(AppId, PathBuf)> = self
            .apps
            .iter()
            .filter_map(|a| a.installed.as_ref().map(|i| (a.id, i.exe_path.clone())))
            .collect();
        if installed.is_empty() {
            let msg = "Kaydedilecek kurulu Anvil uygulaması bulunamadı.".to_string();
            self.default_apps_status = Some((msg.clone(), true));
            self.status_banner = Some((msg, true));
            return;
        }
        let mut total_apps = 0usize;
        let mut total_exts = 0usize;
        let mut first_err: Option<String> = None;
        for (id, exe) in installed {
            match register_app_as_default(id, &exe) {
                Ok(n) => {
                    total_apps += 1;
                    total_exts += n;
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if total_apps == 0 {
            let err = first_err.unwrap_or_else(|| "Kayıt işlemi başarısız oldu.".to_string());
            self.default_apps_status = Some((err.clone(), true));
            self.status_banner = Some((err, true));
            return;
        }
        self.system_health = collect_system_health(&self.apps);
        let open_res = open_windows_default_apps_settings();
        let msg = match (open_res, first_err) {
            (Ok(()), None) => format!(
                "{} uygulama ({} uzantı) kaydedildi · Windows Ayarları açıldı",
                total_apps, total_exts
            ),
            (Ok(()), Some(e)) => format!(
                "{} uygulama kaydedildi ({} uzantı), kısmi uyarı: {}",
                total_apps, total_exts, e
            ),
            (Err(e), _) => format!(
                "{} uygulama ({} uzantı) kaydedildi · {}",
                total_apps, total_exts, e
            ),
        };
        self.default_apps_status = Some((msg.clone(), false));
        self.status_banner = Some((msg, false));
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
            let rep = sync_theme_to_installed_apps_detailed(mode, &ids);
            let (msg, is_err) = if rep.failed > 0 && rep.synced > 0 {
                (
                    format!(
                        "Tema '{}' olarak güncellendi ({} eşitlendi, {} hata: {}).",
                        mode.short_label_tr(),
                        rep.synced,
                        rep.failed,
                        rep.first_error.as_deref().unwrap_or("yazma hatası")
                    ),
                    true,
                )
            } else if rep.failed > 0 {
                (
                    format!(
                        "Tema '{}' olarak güncellendi ancak eşitleme başarısız oldu ({}).",
                        mode.short_label_tr(),
                        rep.first_error.as_deref().unwrap_or("yazma hatası")
                    ),
                    true,
                )
            } else if rep.synced > 0 {
                (
                    format!(
                        "Tema '{}' olarak güncellendi ({} uygulamaya eşitlendi).",
                        mode.short_label_tr(),
                        rep.synced
                    ),
                    false,
                )
            } else {
                (
                    format!("Tema '{}' olarak güncellendi.", mode.short_label_tr()),
                    false,
                )
            };
            self.status_banner = Some((msg, is_err));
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

    /// Kurulu olup yeni GitHub sürümü bulunan tüm uygulamaları döndürür.
    pub fn outdated_apps(&self) -> Vec<AppId> {
        self.apps
            .iter()
            .filter(|a| a.has_update())
            .map(|a| a.id)
            .collect()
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
            self.active_workspace_folder = None;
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
                    "Desteklenmeyen dosya türü: {} (Desteklenenler: .xlsx, .xls, .csv, .ods, .docx, .odt, .rtf, .md, .txt, .awdoc, .pdf)",
                    name
                ),
                true,
            ));
            return;
        };
        if !path.is_file() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dosya");
            self.status_banner = Some((
                format!(
                    "Dosya bulunamadı: {} (Taşınmış veya silinmiş olabilir).",
                    name
                ),
                true,
            ));
            return;
        }
        self.settings.unhide_recent(path);
        self.launch_app_by_id(ctx, target_app, Some(path));
    }

    pub fn open_any_file_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Anvil ile Dosya Aç")
            .add_filter(
                "Desteklenen Belgeler, Tablolar ve PDF",
                &[
                    "xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods", "docx", "odt", "awdoc",
                    "rtf", "md", "markdown", "txt", "pdf",
                ],
            )
            .add_filter("PDF Belgesi (*.pdf)", &["pdf"])
            .add_filter(
                "Elektronik Tablo (*.xlsx, *.csv, *.ods)",
                &["xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods"],
            )
            .add_filter(
                "Belge (*.docx, *.odt, *.rtf, *.md, *.txt, *.awdoc)",
                &["docx", "odt", "awdoc", "rtf", "md", "markdown", "txt"],
            )
            .pick_file()
        {
            self.open_file_routed(ctx, &path);
        }
    }

    pub fn start_install_or_update(&mut self, ctx: &egui::Context, target: UpdateTarget) {
        // Aynı hedef zaten kuruluyorsa yinelenen kurulumu engelle
        if self.is_target_install_busy(target) {
            self.status_banner = Some((
                format!("{} kurulumu zaten devam ediyor.", target.display_name()),
                false,
            ));
            return;
        }
        // Eşzamanlı UAC / geçici dosya çakışmasını önle: başka bir kurulum sürüyorsa kuyruğa ekle!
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
        if !cfg!(test) && self.settings.auto_backup_before_update {
            self.create_auto_restore_point_now("preupdate", true);
        }
        download_and_install_async(target, url, self.bg_tx.clone(), ctx.clone());
    }

    pub fn cancel_batch_update(&mut self) {
        if self.batch_update.is_running() && self.batch_update.request_cancel() {
            self.status_banner = Some((
                "Toplu güncelleme iptal ediliyor — etkin indirmeler durdurulacak, kalan kurulumlar atlanacak."
                    .to_string(),
                false,
            ));
        }
    }

    pub fn retry_failed_batch_updates(&mut self, ctx: &egui::Context) {
        if self.is_any_install_busy() {
            self.status_banner = Some((
                "Devam eden bir güncelleme veya kurulum işlemi var; bitmesini bekleyin.".to_string(),
                true,
            ));
            return;
        }
        let targets = self.batch_update.failed_or_cancelled_targets();
        if targets.is_empty() {
            self.status_banner = Some((
                "Yeniden denenecek başarısız veya iptal edilmiş güncelleme yok.".to_string(),
                false,
            ));
            return;
        }
        self.start_batch_for_targets(ctx, targets);
    }

    pub fn update_all_available(&mut self, ctx: &egui::Context) {
        if self.is_any_install_busy() {
            self.status_banner = Some((
                "Devam eden bir güncelleme veya kurulum işlemi var; bitmesini bekleyin.".to_string(),
                true,
            ));
            return;
        }

        let mut all_targets: Vec<UpdateTarget> = self
            .outdated_apps()
            .into_iter()
            .filter(|&id| {
                self.app_entry(id)
                    .map(|a| a.busy_status.is_none())
                    .unwrap_or(false)
            })
            .map(UpdateTarget::App)
            .collect();
        // Anvil Forge kendini en sona koyar (çünkü kendi güncellemesi uygulamayı kapatır!)
        if self.forge_has_update() && self.forge_busy.is_none() {
            all_targets.push(UpdateTarget::Forge);
        }
        if all_targets.is_empty() {
            self.status_banner = Some(("Güncellenecek uygulama bulunamadı.".to_string(), false));
            return;
        }
        self.start_batch_for_targets(ctx, all_targets);
    }

    fn start_batch_for_targets(&mut self, ctx: &egui::Context, all_targets: Vec<UpdateTarget>) {
        self.batch_update.start(all_targets.iter().copied());
        let mut download_jobs: Vec<(UpdateTarget, String)> = Vec::new();
        for target in all_targets {
            let dl_url = match target {
                UpdateTarget::Forge => self
                    .forge_latest
                    .as_ref()
                    .filter(|r| r.is_setup_installer)
                    .and_then(|r| r.download_url.clone()),
                UpdateTarget::App(id) => self
                    .app_entry(id)
                    .filter(|e| e.latest_is_setup)
                    .and_then(|e| e.latest_download_url.clone()),
            };
            if let Some(url) = dl_url {
                match target {
                    UpdateTarget::Forge => {
                        self.forge_busy = Some("İndiriliyor %0...".to_string());
                    }
                    UpdateTarget::App(id) => {
                        if let Some(e) = self.app_entry_mut(id) {
                            e.busy_status = Some("İndiriliyor %0...".to_string());
                        }
                    }
                }
                self.batch_update
                    .set_state(target, BatchItemState::Downloading { pct: 0 });
                download_jobs.push((target, url));
            } else {
                self.batch_update.set_state(
                    target,
                    BatchItemState::Error(
                        "Otomatik kurulum paketi (Setup.exe) bu sürümde bulunamadı.".to_string(),
                    ),
                );
            }
        }

        if download_jobs.is_empty() {
            self.batch_update.active = false;
            self.batch_update.finished = true;
            self.batch_update.cancel_flag = None;
            self.status_banner = Some((
                "Otomatik indirilebilir kurulum paketi bulunamadı.".to_string(),
                true,
            ));
            return;
        }

        let job_count = download_jobs.len();
        self.status_banner = Some((
            format!(
                "{} uygulama paralel olarak indiriliyor; indirme bitince kurulumlar sırayla başlatılacak.",
                job_count
            ),
            false,
        ));
        if !cfg!(test) {
            if self.settings.auto_backup_before_update {
                self.create_auto_restore_point_now("preupdate", true);
            }
            let cancel_flag = self
                .batch_update
                .cancel_flag
                .clone()
                .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
            start_batch_parallel_update(download_jobs, cancel_flag, self.bg_tx.clone(), ctx.clone());
        }
    }

    #[cfg(test)]
    pub fn send_test_bg_event(&self, ev: ForgeBgEvent) {
        let _ = self.bg_tx.send(ev);
    }

    #[cfg(test)]
    pub fn send_test_tray_cmd(&self, cmd: TrayCommand) {
        let _ = self.tray_tx.send(cmd);
    }

    #[cfg(test)]
    pub fn set_test_pending_start_minimized(&mut self, val: bool) {
        self.pending_start_minimized = val;
        self.start_minimized_frames = 0;
    }

    #[cfg(test)]
    pub fn is_pending_start_minimized(&self) -> bool {
        self.pending_start_minimized
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        while let Ok((gen, snap)) = self.refresh_rx.try_recv() {
            if gen == self.refresh_gen {
                for (id, info) in snap.installed {
                    if let Some(entry) = self.app_entry_mut(id) {
                        entry.installed = info;
                    }
                }
                self.recent_files = snap.recent_files;
                self.pinned_folder_index = snap.pinned_folder_index;
                if let Some((folder, exists, files)) = snap.active_ws {
                    if self
                        .active_workspace_folder
                        .as_deref()
                        .map(|f| normalize_path_key(f) == normalize_path_key(&folder))
                        .unwrap_or(false)
                    {
                        self.workspace_folder_exists = exists;
                        self.workspace_files = files;
                    }
                }
                self.system_health = snap.system_health;
                self.prune_stale_palette_commands();
                self.sync_tray_runtime_state();
            }
        }

        while let Ok((req_id, info)) = self.preview_rx.try_recv() {
            if req_id == self.preview_request_id && self.preview_drawer_open {
                self.selected_preview_info = Some(info);
                self.preview_loading = false;
            }
        }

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
                    self.refresh_local_state_async(ctx);
                    self.status_banner = Some((
                        format!("{} kurulumu tamamlandı.", target.display_name()),
                        false,
                    ));
                    if is_self_update {
                        self.update_queue.clear();
                        self.allow_quit_from_tray = true;
                        self.hidden_in_tray = false;
                        self.sync_tray_runtime_state();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        launch_next_queued = true;
                    }
                }
                ForgeBgEvent::UninstallFinished { id } => {
                    if let Some(e) = self.app_entry_mut(id) {
                        e.busy_status = None;
                    }
                    self.refresh_local_state_async(ctx);
                    self.status_banner = Some((
                        format!("{} kaldırma işlemi tamamlandı.", id.name()),
                        false,
                    ));
                    launch_next_queued = true;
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
                ForgeBgEvent::BatchItemUpdate { target, state } => {
                    let busy_txt = if state.is_terminal() {
                        None
                    } else {
                        Some(state.status_label_tr())
                    };
                    match target {
                        UpdateTarget::Forge => self.forge_busy = busy_txt,
                        UpdateTarget::App(id) => {
                            if let Some(e) = self.app_entry_mut(id) {
                                e.busy_status = busy_txt;
                            }
                        }
                    }
                    self.batch_update.set_state(target, state);
                }
                ForgeBgEvent::BatchFinished {
                    updated_count,
                    error_count,
                    has_self_update,
                } => {
                    self.batch_update.active = false;
                    self.batch_update.finished = true;
                    self.batch_update.cancel_flag = None;
                    self.forge_busy = None;
                    for entry in &mut self.apps {
                        entry.busy_status = None;
                    }
                    self.refresh_local_state_async(ctx);
                    let item_error_count = self
                        .batch_update
                        .items
                        .iter()
                        .filter(|i| matches!(i.state, BatchItemState::Error(_)))
                        .count();
                    let cancelled_count = self
                        .batch_update
                        .items
                        .iter()
                        .filter(|i| matches!(i.state, BatchItemState::Cancelled))
                        .count();
                    let total_errors = item_error_count.max(error_count);
                    let msg = if total_errors == 0 && cancelled_count == 0 {
                        format!(
                            "Toplu güncelleme tamamlandı: {} uygulama başarıyla güncellendi.",
                            updated_count
                        )
                    } else if cancelled_count > 0 && total_errors == 0 {
                        format!(
                            "Toplu güncelleme iptal edildi: {} güncellendi, {} iptal edildi.",
                            updated_count, cancelled_count
                        )
                    } else if cancelled_count > 0 {
                        format!(
                            "Toplu güncelleme sonlandı: {} güncellendi, {} hata, {} iptal edildi.",
                            updated_count, total_errors, cancelled_count
                        )
                    } else {
                        format!(
                            "Toplu güncelleme tamamlandı: {} güncellendi, {} hata oluştu.",
                            updated_count, total_errors
                        )
                    };
                    self.status_banner = Some((msg, total_errors > 0));
                    if has_self_update && total_errors == 0 {
                        self.update_queue.clear();
                        self.allow_quit_from_tray = true;
                        self.hidden_in_tray = false;
                        self.sync_tray_runtime_state();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        launch_next_queued = true;
                    }
                }
                ForgeBgEvent::ReleaseNotesLoaded { generation, notes } => {
                    if generation == self.release_notes_generation
                        && self.release_notes_open
                        && self.release_notes_target == Some(notes.target)
                    {
                        self.release_notes_data = Some(notes);
                        self.release_notes_loading = false;
                    }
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
                            "AnvilForge — Güncelleme Hazır",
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
        // Önce bekleyen tepsi komutlarını işle ki `ShowWindow`/`Quit` ile gelen uyandırma isteği
        // `--minimized` açılış gizleme gecikmesiyle yarışıp pencereyi yeniden gizlemesin!
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCommand::ShowWindow => {
                    self.pending_start_minimized = false;
                    self.hidden_in_tray = false;
                    self.sync_tray_runtime_state();
                    win_tray::show_and_focus_main_window();
                }
                TrayCommand::LaunchedFromTray { app, result } => match result {
                    Ok(()) => {
                        self.status_banner = Some((format!("{} başlatıldı.", app.name()), false));
                    }
                    Err(err) => {
                        self.refresh_local_state_async(ctx);
                        self.status_banner = Some((err, true));
                    }
                },
                TrayCommand::ReleasesCheckedFromTray { results } => {
                    let mut had_err = false;
                    for (target, res) in results {
                        match (target, res) {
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
                                had_err = true;
                                self.status_banner = Some((
                                    format!("{} denetlenemedi: {}", target.display_name(), err),
                                    true,
                                ));
                            }
                        }
                    }
                    if !had_err {
                        let upd = self.total_update_count();
                        if upd == 0 {
                            self.status_banner =
                                Some(("Tüm uygulamalar güncel.".to_string(), false));
                        } else {
                            self.status_banner =
                                Some((format!("{} yeni güncelleme bulundu.", upd), false));
                        }
                    }
                }
                TrayCommand::Quit => {
                    self.pending_start_minimized = false;
                    self.allow_quit_from_tray = true;
                    self.hidden_in_tray = false;
                    self.sync_tray_runtime_state();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }

        if self.pending_start_minimized {
            const MAX_DEFER_FRAMES: u8 = 60;
            if self.settings.minimize_to_tray {
                // `eframe 0.31` 1. kare sonrasında `set_visible(true)` çağırdığı için
                // gizlemeyi pencere gerçekten görünür (`IsWindowVisible != 0`) olana dek ertele.
                if win_tray::try_hide_main_window_if_visible() {
                    self.pending_start_minimized = false;
                    self.hidden_in_tray = true;
                    self.sync_tray_runtime_state();
                } else if self.start_minimized_frames >= MAX_DEFER_FRAMES {
                    self.pending_start_minimized = false;
                } else {
                    self.start_minimized_frames = self.start_minimized_frames.saturating_add(1);
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            } else if win_tray::is_main_window_visible()
                || self.start_minimized_frames >= MAX_DEFER_FRAMES
            {
                self.pending_start_minimized = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            } else {
                self.start_minimized_frames = self.start_minimized_frames.saturating_add(1);
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && self.settings.minimize_to_tray
            && !self.allow_quit_from_tray
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hidden_in_tray = true;
            self.sync_tray_runtime_state();
            win_tray::hide_main_window();
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        let ppp = ctx.pixels_per_point().clamp(1.0, 3.0);
        if (ppp - self.last_icon_ppp).abs() > 0.05 {
            self.forge_tex = None;
            self.app_textures.clear();
            self.last_icon_ppp = ppp;
        }
        let title_px = (22.0 * ppp).round().clamp(22.0, 66.0) as u32;
        let card_px = (48.0 * ppp).round().clamp(48.0, 144.0) as u32;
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
        let ctrl = ctx.input(|i| (i.modifiers.ctrl || i.modifiers.command) && !i.modifiers.alt);
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.drop_action_pill.is_some() {
                self.drop_action_pill = None;
            } else if self.project_pack_open {
                self.project_pack_open = false;
                self.project_pack_overwrite = false;
                self.project_pack_error = None;
            } else if self.feedback_draft.open {
                self.feedback_draft.open = false;
            } else if self.command_palette_open {
                self.command_palette_open = false;
            } else if self.confirm_uninstall.is_some() {
                self.confirm_uninstall = None;
            } else if self.should_show_release_notes_drawer() {
                self.release_notes_open = false;
            } else if self.should_show_preview_drawer() {
                self.preview_drawer_open = false;
            } else if self.active_workspace_folder.is_some() && !self.workspace_search.is_empty() {
                self.workspace_search.clear();
            } else if !self.recent_search.is_empty() {
                self.recent_search.clear();
            } else if !self.workspace_search.is_empty() {
                self.workspace_search.clear();
            } else if self.status_banner.is_some() {
                self.status_banner = None;
            }
        }
        let modal_open =
            self.feedback_draft.open || self.project_pack_open || self.drop_action_pill.is_some();
        if ctrl && !modal_open && ctx.input(|i| i.key_pressed(Key::K)) {
            self.command_palette_open = !self.command_palette_open;
            self.command_query.clear();
            self.command_selected = 0;
            if self.command_palette_open {
                self.ensure_pinned_folders_index_fresh(ctx);
            }
        }
        if ctrl
            && !modal_open
            && !self.command_palette_open
            && ctx.input(|i| i.key_pressed(Key::Comma))
        {
            self.active_workspace_folder = None;
            self.active_tab = NavTab::Settings;
        }
        if ctrl
            && !ctx.wants_keyboard_input()
            && !self.command_palette_open
            && !modal_open
        {
            if ctx.input(|i| i.key_pressed(Key::Num1)) {
                self.last_shortcut_launch_target = Some(AppId::AnvilGrid);
                self.launch_app_by_id(ctx, AppId::AnvilGrid, None);
            } else if ctx.input(|i| i.key_pressed(Key::Num2)) {
                self.last_shortcut_launch_target = Some(AppId::AnvilWrite);
                self.launch_app_by_id(ctx, AppId::AnvilWrite, None);
            } else if ctx.input(|i| i.key_pressed(Key::Num3)) {
                self.last_shortcut_launch_target = Some(AppId::AnvilPress);
                self.launch_app_by_id(ctx, AppId::AnvilPress, None);
            }
        }
        if !modal_open
            && !self.command_palette_open
            && ctx.input(|i| i.key_pressed(Key::F5))
        {
            self.refresh_local_state_async(ctx);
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
        self.last_workspace_row_rects.clear();
        self.last_banner_rect = None;
        self.last_batch_strip_rect = None;
        self.last_update_banner_rect = None;
        self.last_palette_rect = None;
        self.last_palette_item_count = 0;
        self.last_scroll_rect = None;
        self.last_bridge_card_rect = None;
        self.last_bridge_preview_rect = None;
        self.last_bridge_clear_btn_rect = None;
        self.last_bridge_status_badge_text = None;
        self.last_profile_card_rect = None;
        self.last_default_apps_card_rect = None;
        self.last_feedback_modal_rect = None;
        self.last_sidebar_feedback_rect = None;
        self.last_preview_drawer_rect = None;
        self.last_release_notes_drawer_rect = None;
        self.last_project_pack_modal_rect = None;
        self.last_drop_pill_rect = None;
        self.last_restore_points_count = self.restore_points.len();
        self.last_system_health_card_rect = None;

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
            self.handle_dropped_paths(ctx, dropped);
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

        // 2b. Sağ Yan Çekmece (Uygulama İçi Sürüm Notları veya Akıllı Dosya Önizleme — >= 980px)
        if self.should_show_release_notes_drawer() && screen_w >= 980.0 {
            self.draw_right_release_notes_drawer(ctx, &pal);
        } else if self.should_show_preview_drawer() && screen_w >= 980.0 {
            self.draw_right_preview_drawer(ctx, &pal);
        }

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

                let scroll_id = if let Some(ref ws) = self.active_workspace_folder {
                    ("anvilforge_ws_scroll", normalize_path_key(ws))
                } else {
                    ("anvilforge_tab_scroll", format!("{:?}", self.active_tab))
                };
                let scroll_out = egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // Kayan dikey kaydırma çubuğunun sağdaki butonları kapatmaması için 12px sağ boşluk
                        let safe_w = (ui.available_width() - 12.0).max(240.0);
                        ui.set_max_width(safe_w);
                        if let Some(ws_folder) = self.active_workspace_folder.clone() {
                            self.draw_workspace_view(ui, ctx, &pal, &ws_folder);
                        } else {
                            match self.active_tab {
                                NavTab::Home => self.draw_home_view(ui, ctx, &pal),
                                NavTab::Apps => self.draw_apps_view(ui, ctx, &pal),
                                NavTab::Recent => self.draw_recent_view(ui, ctx, &pal),
                                NavTab::Settings => self.draw_settings_view(ui, ctx, &pal),
                            }
                        }
                    });
                self.last_scroll_rect = Some(scroll_out.inner_rect);
            });

        // 4. Hızlı Komut Paleti (`Ctrl+K`)
        if self.command_palette_open {
            self.draw_command_palette(ctx, &pal);
        }

        // 4b. Merkezi Sorun Bildir / Geri Bildirim Modalı
        if self.feedback_draft.open {
            self.draw_feedback_modal(ctx, &pal);
        }

        // 4c. Çalışma Alanı "Yeni Proje Paketi" Modalı
        if self.project_pack_open {
            self.draw_project_pack_modal(ctx, &pal);
        }

        // 4d. Sürükle-Bırak Akıllı Eylem Kapsülü
        if self.drop_action_pill.is_some() {
            self.draw_drop_action_pill(ctx, &pal);
        }

        // 5. Dosya sürükleme bırakma katmanı
        self.draw_drop_overlay(ctx, &pal);

        // 6. Çerçevesiz pencerede 8 yönlü kenar yeniden boyutlandırma
        win_chrome::handle_borderless_window_resize(ctx);
    }

    fn draw_top_bar(&mut self, ctx: &egui::Context, pal: &ForgePalette, screen_w: f32) {
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let top_icon_col = pal.icon_stroke;
        let top_hover_icon_col = pal.icon_hover();
        let top_text_col = pal.text_primary;
        let top_muted_col = pal.text_muted;

        egui::TopBottomPanel::top("anvilforge_top_bar")
            .exact_height(36.0)
            .frame(
                Frame::new()
                    .fill(pal.title_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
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
                            egui::RichText::new("AnvilForge")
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
                            (240.0, "Uygulama veya dosya ara...")
                        } else {
                            (148.0, "Ara...")
                        };
                        let (sr, sresp) =
                            ui.allocate_exact_size(Vec2::new(search_w, 24.0), Sense::click());
                        if sresp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let search_bg = if sresp.hovered() {
                            pal.btn_hover_bg
                        } else {
                            pal.input_bg
                        };
                        let search_border = if sresp.hovered() {
                            pal.active_pill_border()
                        } else {
                            pal.border
                        };
                        ui.painter()
                            .rect_filled(sr, CornerRadius::same(12), search_bg);
                        ui.painter().rect_stroke(
                            sr,
                            CornerRadius::same(12),
                            Stroke::new(1.0_f32, search_border),
                            egui::StrokeKind::Inside,
                        );
                        let icon_r = Rect::from_min_size(
                            Pos2::new(sr.min.x + 9.0, sr.center().y - 6.0),
                            Vec2::splat(12.0),
                        );
                        paint_icon(
                            ui.painter(),
                            icon_r,
                            Icon::Search,
                            if sresp.hovered() {
                                top_hover_icon_col
                            } else {
                                top_icon_col
                            },
                        );
                        let clip = ui.painter().with_clip_rect(
                            Rect::from_min_max(
                                Pos2::new(icon_r.max.x + 5.0, sr.min.y),
                                Pos2::new(sr.max.x - 44.0, sr.max.y),
                            )
                            .intersect(ui.clip_rect()),
                        );
                        clip.text(
                            Pos2::new(icon_r.max.x + 6.0, sr.center().y),
                            Align2::LEFT_CENTER,
                            placeholder,
                            regular_font(11.0),
                            top_muted_col,
                        );
                        ui.painter().text(
                            Pos2::new(sr.max.x - 9.0, sr.center().y),
                            Align2::RIGHT_CENTER,
                            "Ctrl+K",
                            regular_font(9.8),
                            top_muted_col,
                        );
                        if sresp.clicked() {
                            self.command_palette_open = true;
                            self.command_query.clear();
                            self.command_selected = 0;
                            self.ensure_pinned_folders_index_fresh(ctx);
                        }
                    }

                    let left_end_x = ui.cursor().min.x;
                    let mut right_min_x = ui.max_rect().max.x;

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ctrls_r = win_chrome::draw_window_control_buttons(
                            ui,
                            ctx,
                            top_icon_col,
                            top_hover_icon_col,
                            pal.btn_hover_bg,
                            is_maximized,
                        );
                        right_min_x = right_min_x.min(ctrls_r.min.x);

                        ui.add_space(4.0);
                        let (sep_r, _) =
                            ui.allocate_exact_size(Vec2::new(1.0, 16.0), Sense::hover());
                        ui.painter().rect_filled(sep_r, 0.0, pal.border);
                        ui.add_space(4.0);
                        right_min_x = right_min_x.min(sep_r.min.x - 4.0);

                        let theme_icon = if self.settings.theme.is_dark() {
                            Icon::ThemeSun
                        } else {
                            Icon::ThemeMoon
                        };
                        let r_th = top_bar_icon_btn(
                            ui,
                            pal,
                            theme_icon,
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
                            pal,
                            Icon::Refresh,
                            "Uygulamaları ve güncellemeleri yenile (F5)",
                        );
                        right_min_x = right_min_x.min(r_ref.rect.min.x);
                        if r_ref.clicked() {
                            self.refresh_local_state_async(ctx);
                            self.trigger_update_check(ctx);
                        }

                        let r_fb = top_bar_icon_btn(
                            ui,
                            pal,
                            Icon::Bug,
                            "Sorun Bildir / Geri Bildirim",
                        );
                        right_min_x = right_min_x.min(r_fb.rect.min.x);
                        if r_fb.clicked() {
                            self.open_feedback_modal(FeedbackTargetApp::AnvilForge);
                        }

                        if screen_w < 700.0 && right_min_x - left_end_x >= 38.0 {
                            let r_s = top_bar_icon_btn(
                                ui,
                                pal,
                                Icon::Search,
                                "Hızlı Arama (Ctrl+K)",
                            );
                            right_min_x = right_min_x.min(r_s.rect.min.x);
                            if r_s.clicked() {
                                self.command_palette_open = true;
                                self.command_query.clear();
                                self.command_selected = 0;
                                self.ensure_pinned_folders_index_fresh(ctx);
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
                                    .color(readable_on(pal.accent)),
                            )
                            .fill(pal.accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(11));
                            let r = ui.add(btn);
                            right_min_x = right_min_x.min(r.rect.min.x);
                            if r.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if r.clicked() {
                                self.active_workspace_folder = None;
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
        let mut pin_dialog_requested = false;
        let mut open_ws_target: Option<PathBuf> = None;
        let mut unpin_ws_target: Option<PathBuf> = None;
        let mut open_feedback_requested = false;

        egui::SidePanel::left("anvilforge_sidebar")
            .exact_width(width)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(pal.sidebar_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::symmetric(pad_x, 12)),
            )
            .show(ctx, |ui| {
                let panel_bottom_y = ui.max_rect().max.y;
                let footer_reserve = if icon_rail { 72.0 } else { 98.0 };

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let upd_cnt = self.pending_app_update_count();
                    let recent_cnt = self.recent_files.len();

                    for &tab in NavTab::ALL {
                        let selected =
                            self.active_workspace_folder.is_none() && self.active_tab == tab;
                        let badge = match tab {
                            NavTab::Apps if upd_cnt > 0 => {
                                Some((upd_cnt.to_string(), pal.accent, readable_on(pal.accent)))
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
                            self.drop_action_pill = None;
                            self.active_workspace_folder = None;
                            self.active_tab = tab;
                        }
                    }

                    // Sabitlenen Klasörler (Çalışma Alanları) bölümü
                    ui.add_space(6.0);
                    let div_y = ui.cursor().min.y;
                    ui.painter().line_segment(
                        [
                            Pos2::new(ui.cursor().min.x + 2.0, div_y),
                            Pos2::new(ui.cursor().min.x + ui.available_width() - 2.0, div_y),
                        ],
                        Stroke::new(1.0_f32, pal.divider),
                    );
                    ui.add_space(8.0);

                    let active_ws_key = self
                        .active_workspace_folder
                        .as_deref()
                        .map(normalize_path_key);
                    let folders_snapshot: Vec<PathBuf> = self.settings.pinned_folders.clone();

                    if icon_rail {
                        let (add_r, add_resp) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                        if add_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter()
                                .rect_filled(add_r, CornerRadius::same(7), pal.btn_hover_bg);
                        }
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(add_r.center(), Vec2::splat(14.0)),
                            Icon::Plus,
                            if add_resp.hovered() {
                                pal.icon_hover()
                            } else {
                                pal.icon_stroke
                            },
                        );
                        if add_resp.on_hover_text("Klasör Sabitle...").clicked() {
                            pin_dialog_requested = true;
                        }

                        let avail_list_h = (panel_bottom_y - ui.cursor().min.y - footer_reserve).max(0.0);
                        if avail_list_h >= 30.0 && !folders_snapshot.is_empty() {
                            egui::ScrollArea::vertical()
                                .id_salt("sidebar_pinned_rail")
                                .max_height(avail_list_h)
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    for folder in &folders_snapshot {
                                        let is_sel = active_ws_key
                                            .as_deref()
                                            .map(|k| k == normalize_path_key(folder))
                                            .unwrap_or(false);
                                        let (r, resp) = ui.allocate_exact_size(
                                            Vec2::new(ui.available_width(), 30.0),
                                            Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if is_sel {
                                            ui.painter().rect_filled(
                                                r,
                                                CornerRadius::same(8),
                                                pal.active_pill_fill(),
                                            );
                                            ui.painter().rect_stroke(
                                                r,
                                                CornerRadius::same(8),
                                                Stroke::new(1.0_f32, pal.active_pill_border()),
                                                egui::StrokeKind::Inside,
                                            );
                                        } else if resp.hovered() {
                                            ui.painter().rect_filled(
                                                r,
                                                CornerRadius::same(8),
                                                pal.btn_hover_bg,
                                            );
                                        }
                                        paint_icon(
                                            ui.painter(),
                                            Rect::from_center_size(r.center(), Vec2::splat(16.0)),
                                            Icon::Folder,
                                            if is_sel {
                                                pal.accent_text()
                                            } else if resp.hovered() {
                                                pal.icon_hover()
                                            } else {
                                                pal.icon_stroke
                                            },
                                        );
                                        if resp
                                            .on_hover_text(format!(
                                                "{}\n{}",
                                                folder_display_name(folder),
                                                folder.display()
                                            ))
                                            .clicked()
                                        {
                                            open_ws_target = Some(folder.clone());
                                        }
                                    }
                                });
                        }
                    } else {
                        let header_w = ui.available_width();
                        let (hdr_r, _) =
                            ui.allocate_exact_size(Vec2::new(header_w, 22.0), Sense::hover());
                        let add_btn_r = Rect::from_center_size(
                            Pos2::new(hdr_r.max.x - 11.0, hdr_r.center().y),
                            Vec2::splat(20.0),
                        );
                        let hdr_clip = ui.painter().with_clip_rect(
                            Rect::from_min_max(
                                hdr_r.min,
                                Pos2::new(add_btn_r.min.x - 4.0, hdr_r.max.y),
                            )
                            .intersect(ui.clip_rect()),
                        );
                        hdr_clip.text(
                            Pos2::new(hdr_r.min.x + 4.0, hdr_r.center().y),
                            Align2::LEFT_CENTER,
                            "Sabitlenen Klasörler",
                            bold_font(10.5),
                            pal.text_muted,
                        );
                        let add_resp = ui.interact(
                            add_btn_r,
                            Id::new("sidebar_pin_folder_plus"),
                            Sense::click(),
                        );
                        if add_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                add_btn_r,
                                CornerRadius::same(5),
                                pal.btn_hover_bg,
                            );
                        }
                        paint_icon(
                            ui.painter(),
                            add_btn_r.shrink(4.0),
                            Icon::Plus,
                            if add_resp.hovered() {
                                pal.accent_bright
                            } else {
                                pal.icon_stroke
                            },
                        );
                        if add_resp.on_hover_text("Çalışma klasörü sabitle").clicked() {
                            pin_dialog_requested = true;
                        }

                        let avail_list_h = (panel_bottom_y - ui.cursor().min.y - footer_reserve).max(0.0);
                        if avail_list_h >= 24.0 {
                            if folders_snapshot.is_empty() {
                                let (empty_r, empty_resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Sense::click(),
                                );
                                if empty_resp.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    ui.painter().rect_filled(
                                        empty_r,
                                        CornerRadius::same(6),
                                        pal.btn_hover_bg,
                                    );
                                }
                                ui.painter().text(
                                    Pos2::new(empty_r.min.x + 6.0, empty_r.center().y),
                                    Align2::LEFT_CENTER,
                                    "+ Klasör ekle...",
                                    regular_font(11.0),
                                    pal.text_muted,
                                );
                                if empty_resp.clicked() {
                                    pin_dialog_requested = true;
                                }
                            } else {
                                egui::ScrollArea::vertical()
                                    .id_salt("sidebar_pinned_folders")
                                    .max_height(avail_list_h)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        for (idx, folder) in folders_snapshot.iter().enumerate() {
                                            let is_sel = active_ws_key
                                                .as_deref()
                                                .map(|k| k == normalize_path_key(folder))
                                                .unwrap_or(false);
                                            let row_w = ui.available_width();
                                            let (row_r, row_resp) = ui.allocate_exact_size(
                                                Vec2::new(row_w, 30.0),
                                                Sense::click(),
                                            );
                                            let unpin_r = Rect::from_center_size(
                                                Pos2::new(row_r.max.x - 13.0, row_r.center().y),
                                                Vec2::splat(20.0),
                                            );
                                            let unpin_resp = ui.interact(
                                                unpin_r,
                                                Id::new(("sidebar_unpin_folder", idx, folder)),
                                                Sense::click(),
                                            );
                                            let hovered = row_resp.hovered() || unpin_resp.hovered();
                                            if hovered {
                                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                            }
                                            if is_sel {
                                                ui.painter().rect_filled(
                                                    row_r,
                                                    CornerRadius::same(8),
                                                    pal.active_pill_fill(),
                                                );
                                                ui.painter().rect_stroke(
                                                    row_r,
                                                    CornerRadius::same(8),
                                                    Stroke::new(1.0_f32, pal.active_pill_border()),
                                                    egui::StrokeKind::Inside,
                                                );
                                            } else if hovered {
                                                ui.painter().rect_filled(
                                                    row_r,
                                                    CornerRadius::same(8),
                                                    pal.btn_hover_bg,
                                                );
                                            }
                                            let icon_r = Rect::from_min_size(
                                                Pos2::new(row_r.min.x + 10.0, row_r.center().y - 7.0),
                                                Vec2::splat(14.0),
                                            );
                                            paint_icon(
                                                ui.painter(),
                                                icon_r,
                                                Icon::Folder,
                                                if is_sel {
                                                    pal.accent_text()
                                                } else if hovered {
                                                    pal.icon_hover()
                                                } else {
                                                    pal.icon_stroke
                                                },
                                            );
                                            let text_right = if hovered {
                                                unpin_r.min.x - 4.0
                                            } else {
                                                row_r.max.x - 6.0
                                            };
                                            let name = folder_display_name(folder);
                                            let max_c =
                                                ((text_right - (icon_r.max.x + 7.0)) / 6.6).max(6.0)
                                                    as usize;
                                            let disp = truncate_ellipsis(&name, max_c);
                                            let clip = ui.painter().with_clip_rect(
                                                Rect::from_min_max(
                                                    Pos2::new(icon_r.max.x + 6.0, row_r.min.y),
                                                    Pos2::new(text_right, row_r.max.y),
                                                )
                                                .intersect(ui.clip_rect()),
                                            );
                                            clip.text(
                                                Pos2::new(icon_r.max.x + 7.0, row_r.center().y),
                                                Align2::LEFT_CENTER,
                                                disp,
                                                if is_sel {
                                                    bold_font(11.5)
                                                } else {
                                                    regular_font(11.5)
                                                },
                                                if is_sel {
                                                    pal.accent_text()
                                                } else {
                                                    pal.text_primary
                                                },
                                            );

                                            if hovered {
                                                if unpin_resp.hovered() {
                                                    let red_bg = if pal.dark {
                                                        Color32::from_rgba_unmultiplied(239, 68, 68, 42)
                                                    } else {
                                                        Color32::from_rgba_unmultiplied(220, 38, 38, 28)
                                                    };
                                                    ui.painter().rect_filled(
                                                        unpin_r,
                                                        CornerRadius::same(4),
                                                        red_bg,
                                                    );
                                                }
                                                paint_icon(
                                                    ui.painter(),
                                                    unpin_r.shrink(5.0),
                                                    Icon::Close,
                                                    if unpin_resp.hovered() {
                                                        pal.danger_red
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                );
                                            }

                                            let unpin_clicked = unpin_resp
                                                .on_hover_text("Sabitlemeyi kaldır")
                                                .clicked();
                                            let row_clicked = row_resp
                                                .on_hover_text(folder.display().to_string())
                                                .clicked();
                                            if unpin_clicked {
                                                unpin_ws_target = Some(folder.clone());
                                            } else if row_clicked {
                                                open_ws_target = Some(folder.clone());
                                            }
                                        }
                                    });
                            }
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
                            "AnvilForge v{}\nRAM: {:.0} MB\nTema: {}",
                            CURRENT_VERSION,
                            self.ram_mb,
                            self.settings.theme.short_label_tr()
                        ));

                        ui.add_space(6.0);
                        let (fb_r, fb_resp) =
                            ui.allocate_exact_size(Vec2::new(42.0, 28.0), Sense::click());
                        self.last_sidebar_feedback_rect = Some(fb_r);
                        if fb_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.painter().rect_filled(
                            fb_r,
                            CornerRadius::same(6),
                            if fb_resp.hovered() {
                                pal.btn_hover_bg
                            } else {
                                pal.card_bg
                            },
                        );
                        ui.painter().rect_stroke(
                            fb_r,
                            CornerRadius::same(6),
                            Stroke::new(
                                1.0_f32,
                                if fb_resp.hovered() {
                                    pal.accent_bright
                                } else {
                                    pal.border
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(fb_r.center(), Vec2::splat(15.0)),
                            Icon::Bug,
                            if fb_resp.hovered() {
                                pal.accent_bright
                            } else {
                                pal.icon_stroke
                            },
                        );
                        if fb_resp
                            .on_hover_text("Sorun Bildir / Geri Bildirim")
                            .clicked()
                        {
                            open_feedback_requested = true;
                        }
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
                        let clip = ui
                            .painter()
                            .with_clip_rect(r.shrink2(Vec2::new(8.0, 2.0)).intersect(ui.clip_rect()));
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

                        ui.add_space(6.0);
                        let (fb_r, fb_resp) =
                            ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
                        self.last_sidebar_feedback_rect = Some(fb_r);
                        if fb_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.painter().rect_filled(
                            fb_r,
                            CornerRadius::same(7),
                            if fb_resp.hovered() {
                                pal.btn_hover_bg
                            } else {
                                pal.card_bg
                            },
                        );
                        ui.painter().rect_stroke(
                            fb_r,
                            CornerRadius::same(7),
                            Stroke::new(
                                1.0_f32,
                                if fb_resp.hovered() {
                                    pal.accent_bright
                                } else {
                                    pal.border
                                },
                            ),
                            egui::StrokeKind::Inside,
                        );
                        let ic_r = Rect::from_min_size(
                            Pos2::new(fb_r.min.x + 10.0, fb_r.center().y - 7.5),
                            Vec2::splat(15.0),
                        );
                        paint_icon(
                            ui.painter(),
                            ic_r,
                            Icon::Feedback,
                            if fb_resp.hovered() {
                                pal.accent_bright
                            } else {
                                pal.icon_stroke
                            },
                        );
                        let fb_clip = ui.painter().with_clip_rect(
                            Rect::from_min_max(
                                Pos2::new(ic_r.max.x + 6.0, fb_r.min.y),
                                Pos2::new(fb_r.max.x - 8.0, fb_r.max.y),
                            )
                            .intersect(ui.clip_rect()),
                        );
                        fb_clip.text(
                            Pos2::new(ic_r.max.x + 8.0, fb_r.center().y),
                            Align2::LEFT_CENTER,
                            "Sorun Bildir",
                            bold_font(11.3),
                            pal.text_primary,
                        );
                        if fb_resp
                            .on_hover_text("Hata bildirimi veya özellik önerisi gönder")
                            .clicked()
                        {
                            open_feedback_requested = true;
                        }
                    }
                });
            });

        if open_feedback_requested {
            self.open_feedback_modal(FeedbackTargetApp::AnvilForge);
        }
        if pin_dialog_requested {
            self.pin_folder_dialog();
        }
        if let Some(f) = unpin_ws_target {
            self.unpin_folder(&f);
        } else if let Some(f) = open_ws_target {
            self.open_workspace_folder(f);
        }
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
                        egui::RichText::new("AnvilForge")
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
                        pal.success_text(),
                    );
                    if upd_cnt > 0 {
                        paint_badge(
                            ui,
                            &format!("{} Güncelleme Hazır", upd_cnt),
                            pal.accent,
                            readable_on(pal.accent),
                        );
                    } else {
                        paint_badge(ui, "Güncel", pal.input_bg, pal.text_muted);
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
                });
            });

        // 1b. Toplu Güncelleme İlerleme Şeridi veya Yüksek Kontrastlı Güncelleme Bandı
        if self.batch_update.active || !self.batch_update.items.is_empty() {
            ui.add_space(10.0);
            self.draw_batch_update_strip(ui, ctx, pal);
        } else if upd_cnt > 0 {
            ui.add_space(10.0);
            self.draw_home_update_banner(ui, ctx, pal, upd_cnt);
        }

        ui.add_space(14.0);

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
        let card_h: f32 = if cols == 1 { 192.0 } else { 204.0 };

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

        ui.add_space(10.0);

        // 2. Görsel Önizlemeli Hızlı Şablonlar Galerisi (duyarlı 5 / 3 / 2 sütun!)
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
                        .rect_filled(r, CornerRadius::same(10), fill);
                    ui.painter().rect_stroke(
                        r,
                        CornerRadius::same(10),
                        Stroke::new(if hov { 1.2_f32 } else { 1.0_f32 }, if hov { brand } else { pal.border }),
                        egui::StrokeKind::Inside,
                    );

                    let stage_r = Rect::from_min_max(
                        Pos2::new(r.min.x + 8.0, r.min.y + 8.0),
                        Pos2::new(r.max.x - 8.0, r.min.y + 74.0),
                    );
                    ui.painter()
                        .rect_filled(stage_r, CornerRadius::same(6), pal.input_bg);
                    ui.painter().rect_stroke(
                        stage_r,
                        CornerRadius::same(6),
                        Stroke::new(1.0_f32, pal.divider),
                        egui::StrokeKind::Inside,
                    );
                    paint_template_mini_preview(ui.painter(), stage_r, tpl, brand);

                    let clip = ui.painter().with_clip_rect(
                        Rect::from_min_max(
                            Pos2::new(r.min.x + 8.0, stage_r.max.y + 4.0),
                            Pos2::new(r.max.x - 8.0, r.max.y - 6.0),
                        )
                        .intersect(ui.clip_rect()),
                    );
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
                            .color(pal.accent_text()),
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
        if self.should_show_preview_drawer() && ctx.screen_rect().width() < 980.0 {
            self.draw_inline_preview_card(ui, ctx, pal);
            ui.add_space(8.0);
        }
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
        // İnce üst-kenar uygulama vurgu çizgisi (kart içi Bento göstergesi)
        let top_accent = Rect::from_min_max(
            Pos2::new(card_rect.min.x + 14.0, card_rect.min.y + 1.0),
            Pos2::new(card_rect.max.x - 14.0, card_rect.min.y + 3.0),
        );
        ui.painter().rect_filled(
            top_accent,
            CornerRadius::same(1),
            if hovered {
                brand
            } else {
                Color32::from_rgba_unmultiplied(brand.r(), brand.g(), brand.b(), 165)
            },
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
        let hint_txt = entry.id.shortcut_hint();
        let hint_font = bold_font(9.6);
        let hint_galley = ui
            .painter()
            .layout_no_wrap(hint_txt.to_string(), hint_font.clone(), pal.text_muted);
        let hint_w = (hint_galley.size().x + 10.0).max(40.0);
        let hint_rect = Rect::from_min_size(
            Pos2::new(header_rect.max.x - hint_w, header_rect.min.y + 4.0),
            Vec2::new(hint_w, 18.0),
        );
        ui.painter()
            .rect_filled(hint_rect, CornerRadius::same(5), pal.sidebar_bg);
        ui.painter().rect_stroke(
            hint_rect,
            CornerRadius::same(5),
            Stroke::new(1.0_f32, pal.border),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            hint_rect.center(),
            Align2::CENTER_CENTER,
            hint_txt,
            hint_font,
            pal.text_muted,
        );

        let parent_clip = ui.clip_rect();
        let title_clip = ui.painter().with_clip_rect(
            Rect::from_min_max(
                Pos2::new(text_x, header_rect.min.y),
                Pos2::new((hint_rect.min.x - 6.0).max(text_x + 40.0), header_rect.min.y + 24.0),
            )
            .intersect(parent_clip),
        );
        title_clip.text(
            Pos2::new(text_x, header_rect.min.y + 13.0),
            Align2::LEFT_CENTER,
            entry.id.name(),
            bold_font(15.0),
            pal.text_primary,
        );
        let sub_avail_w = (header_rect.max.x - text_x).max(40.0);
        let sub_font = regular_font(10.8);
        let mut max_sub_chars = (sub_avail_w / 6.2).floor().max(8.0) as usize;
        let mut tagline_disp = truncate_ellipsis(entry.id.tagline_tr(), max_sub_chars);
        while max_sub_chars > 4
            && ui
                .painter()
                .layout_no_wrap(tagline_disp.clone(), sub_font.clone(), pal.text_muted)
                .size()
                .x
                > sub_avail_w
        {
            max_sub_chars -= 1;
            tagline_disp = truncate_ellipsis(entry.id.tagline_tr(), max_sub_chars);
        }
        let sub_clip = ui.painter().with_clip_rect(
            Rect::from_min_max(
                Pos2::new(text_x, header_rect.min.y + 22.0),
                Pos2::new(header_rect.max.x, header_rect.max.y),
            )
            .intersect(parent_clip),
        );
        sub_clip.text(
            Pos2::new(text_x, header_rect.min.y + 32.0),
            Align2::LEFT_CENTER,
            tagline_disp,
            sub_font,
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
        mid_child.set_clip_rect(mid_rect.intersect(parent_clip));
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
            (pal.accent, readable_on(pal.accent))
        } else if entry.installed.is_some() {
            (
                if pal.dark {
                    Color32::from_rgba_unmultiplied(16, 185, 129, 36)
                } else {
                    Color32::from_rgb(228, 246, 235)
                },
                pal.success_text(),
            )
        } else {
            (pal.input_bg, pal.text_muted)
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
        foot_child.set_clip_rect(footer_rect.intersect(parent_clip));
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
                            .rect_filled(fr, CornerRadius::same(7), pal.btn_hover_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        fr.shrink(7.0),
                        Icon::Folder,
                        if fresp.hovered() {
                            pal.icon_hover()
                        } else {
                            pal.icon_stroke
                        },
                    );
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
        if self.batch_update.active || !self.batch_update.items.is_empty() {
            ui.add_space(10.0);
            self.draw_batch_update_strip(ui, ctx, pal);
        }
        if self.should_show_release_notes_drawer() && ctx.screen_rect().width() < 980.0 {
            ui.add_space(10.0);
            self.draw_inline_release_notes_card(ui, ctx, pal);
        }
        ui.add_space(12.0);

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
                                        pal.input_bg
                                    },
                                    if entry.has_update() {
                                        readable_on(pal.accent)
                                    } else {
                                        pal.text_primary
                                    },
                                );
                                paint_keycap(ui, pal, entry.id.shortcut_hint());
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
                            paint_badge(ui, &format!(".{}", ext), pal.input_bg, pal.text_muted);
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
                                                .color(pal.danger_text()),
                                        )
                                        .fill(pal.input_bg)
                                        .stroke(Stroke::new(1.0_f32, pal.danger_red.gamma_multiply(0.55)))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::new(68.0, 30.0));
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
                                    match validate_custom_app_exe_path(entry.id, &p) {
                                        Ok(valid) => {
                                            self.settings.custom_app_paths.insert(entry.id, valid);
                                            self.settings.save();
                                            self.refresh_local_state();
                                            self.status_banner = Some((
                                                format!("{} özel yolu güncellendi.", entry.id.name()),
                                                false,
                                            ));
                                        }
                                        Err(e) => {
                                            self.status_banner = Some((e, true));
                                        }
                                    }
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
                            if fluent_secondary_btn(ui, pal, "Sürüm Notları", 108.0).clicked() {
                                self.open_release_notes_drawer(ctx, UpdateTarget::App(entry.id));
                            }
                        }
                    });
                });
            let card_r = card_resp.response.rect;
            let top_accent = Rect::from_min_max(
                Pos2::new(card_r.min.x + 14.0, card_r.min.y + 1.0),
                Pos2::new(card_r.max.x - 14.0, card_r.min.y + 3.0),
            );
            ui.painter().rect_filled(
                top_accent,
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(brand.r(), brand.g(), brand.b(), 175),
            );
            self.last_card_rects.push(card_r);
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
                            readable_on(pal.accent)
                        } else {
                            pal.text_primary
                        }),
                )
                .fill(if active { pal.accent } else { pal.input_bg })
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
        if self.should_show_preview_drawer() && ctx.screen_rect().width() < 980.0 {
            self.draw_inline_preview_card(ui, ctx, pal);
            ui.add_space(10.0);
        }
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
                                    "AnvilGrid, AnvilWrite veya AnvilPress ile dosya açtığınızda ya da bu pencereye sürükleyip bıraktığınızda burada görünür.",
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

        let mut preview_target: Option<PathBuf> = None;
        let mut open_target: Option<PathBuf> = None;
        let mut pin_target: Option<PathBuf> = None;
        let mut reveal_target: Option<PathBuf> = None;
        let mut remove_target: Option<(PathBuf, String)> = None;
        let selected_key = if self.preview_drawer_open {
            self.selected_preview_path
                .as_deref()
                .map(normalize_path_key)
        } else {
            None
        };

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

                    let is_selected = selected_key
                        .as_deref()
                        .map(|k| k == normalize_path_key(&item.path))
                        .unwrap_or(false);
                    let row_hovered = row_resp.hovered()
                        || remove_resp.hovered()
                        || folder_resp.hovered()
                        || pin_resp.hovered();
                    if is_selected {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(8),
                            pal.active_pill_fill(),
                        );
                        ui.painter().rect_stroke(
                            row_rect,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, pal.active_pill_border()),
                            egui::StrokeKind::Inside,
                        );
                    } else if row_hovered {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(8), pal.btn_hover_bg);
                    }
                    if row_resp.hovered()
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
                        readable_on(badge_col),
                    );

                    let text_left = badge_r.max.x + 10.0;
                    let text_right = controls_left.max(text_left + 40.0);
                    let text_clip = ui.painter().with_clip_rect(
                        Rect::from_min_max(
                            Pos2::new(text_left, row_rect.min.y),
                            Pos2::new(text_right, row_rect.max.y),
                        )
                        .intersect(ui.clip_rect()),
                    );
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
                            .rect_filled(r_pin, CornerRadius::same(6), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_pin.shrink(5.0),
                        if item.pinned { Icon::PinFilled } else { Icon::Pin },
                        if item.pinned {
                            pal.accent
                        } else if pin_resp.hovered() {
                            pal.icon_hover()
                        } else {
                            pal.icon_stroke
                        },
                    );

                    if folder_resp.hovered() {
                        ui.painter()
                            .rect_filled(r_folder, CornerRadius::same(6), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_folder.shrink(5.0),
                        Icon::Folder,
                        if folder_resp.hovered() {
                            pal.icon_hover()
                        } else {
                            pal.icon_stroke
                        },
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
                            "{}\nÖnizlemek için tıklayın · {} ile açmak için çift tıklayın",
                            item.path.display(),
                            item.app.name()
                        )
                    } else {
                        format!(
                            "{}\nBu dosya taşınmış veya silinmiş (ayrıntı için tıklayın).",
                            item.path.display()
                        )
                    };
                    let row_with_tip = row_resp.on_hover_text(row_tip);
                    if remove_clicked {
                        remove_target = Some((item.path.clone(), item.file_name.clone()));
                    } else if pin_clicked {
                        pin_target = Some(item.path.clone());
                    } else if folder_clicked {
                        reveal_target = Some(item.path.clone());
                    } else if row_with_tip.double_clicked() && item.exists {
                        open_target = Some(item.path.clone());
                    } else if row_with_tip.clicked() {
                        preview_target = Some(item.path.clone());
                    }
                }
            });

        if let Some((p, name)) = remove_target {
            if self
                .selected_preview_path
                .as_deref()
                .map(|sp| normalize_path_key(sp) == normalize_path_key(&p))
                .unwrap_or(false)
            {
                self.clear_file_preview();
            }
            self.settings.hide_recent(&p);
            remove_recent_from_app_files(std::slice::from_ref(&p));
            self.refresh_local_state();
            self.status_banner = Some((format!("'{}' son dosyalardan kaldırıldı.", name), false));
        }
        if let Some(p) = open_target {
            self.open_file_routed(ctx, &p);
        } else if let Some(p) = preview_target {
            self.select_file_for_preview_async(ctx, p);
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
        if self.should_show_release_notes_drawer() && ctx.screen_rect().width() < 980.0 {
            ui.add_space(8.0);
            self.draw_inline_release_notes_card(ui, ctx, pal);
        }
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
                        "Arayüz Teması (AnvilForge · AnvilGrid · AnvilWrite · AnvilPress)",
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
                                pal.active_pill_fill()
                            } else if resp.hovered() {
                                pal.btn_hover_bg
                            } else {
                                pal.input_bg
                            };
                            let stroke = if selected {
                                Stroke::new(1.2_f32, pal.active_pill_border())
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
                            let clip = ui.painter().with_clip_rect(
                                Rect::from_min_max(
                                    Pos2::new(mini.max.x + 10.0, rect.min.y),
                                    Pos2::new(rect.max.x - 8.0, rect.max.y),
                                )
                                .intersect(ui.clip_rect()),
                            );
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
                    let rep = sync_theme_to_installed_apps_detailed(self.settings.theme, &ids);
                    let (msg, is_err) = if rep.failed > 0 && rep.synced > 0 {
                        (
                            format!(
                                "'{}' teması {} uygulamaya eşitlendi, {} uygulamada hata oluştu ({}).",
                                self.settings.theme.short_label_tr(),
                                rep.synced,
                                rep.failed,
                                rep.first_error.as_deref().unwrap_or("yazma hatası")
                            ),
                            true,
                        )
                    } else if rep.failed > 0 {
                        (
                            format!(
                                "Tema eşitleme başarısız oldu ({}).",
                                rep.first_error.as_deref().unwrap_or("yazma hatası")
                            ),
                            true,
                        )
                    } else if rep.synced > 0 {
                        (
                            format!(
                                "'{}' teması {} uygulamaya eşitlendi.",
                                self.settings.theme.short_label_tr(),
                                rep.synced
                            ),
                            false,
                        )
                    } else {
                        ("Eşitlenecek kurulu uygulama bulunamadı.".to_string(), true)
                    };
                    self.status_banner = Some((msg, is_err));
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

        // 1c. Profil Yedekleme & Ayar Senkronizasyonu (.anvilprofile.zip) + Otomatik Geri Dönüş Noktaları
        let mut do_export_profile = false;
        let mut do_import_profile = false;
        let mut do_create_checkpoint = false;
        let mut do_restore_checkpoint: Option<PathBuf> = None;
        let restore_snapshot: Vec<RestorePointEntry> = self.restore_points.clone();
        let profile_card_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);
                ui.horizontal_wrapped(|ui| {
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    paint_icon(ui.painter(), ic_r.shrink(2.0), Icon::Backup, pal.accent_bright);
                    ui.label(
                        egui::RichText::new("Profil Yedekleme & Senkronizasyon")
                            .font(bold_font(13.5))
                            .color(pal.text_primary),
                    );
                    if let Some((ref status_txt, is_err)) = self.profile_sync_status {
                        let (bg, fg) = if is_err {
                            (
                                if pal.dark {
                                    Color32::from_rgb(72, 24, 28)
                                } else {
                                    Color32::from_rgb(254, 226, 226)
                                },
                                pal.danger_text(),
                            )
                        } else {
                            (
                                if pal.dark {
                                    Color32::from_rgb(24, 52, 38)
                                } else {
                                    Color32::from_rgb(228, 246, 235)
                                },
                                pal.success_text(),
                            )
                        };
                        paint_badge(ui, status_txt, bg, fg);
                    } else {
                        paint_badge(
                            ui,
                            "AnvilForge · Grid · Write · Press",
                            pal.sidebar_bg,
                            pal.text_muted,
                        );
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "4 Anvil uygulamasının ayarlarını, özel sözlüklerini, parçacıklarını ve damgalarını tek bir .anvilprofile.zip arşivine yedekleyin veya anında geri yükleyin.",
                        )
                        .font(regular_font(11.0))
                        .color(pal.text_muted),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if fluent_primary_btn_colored(
                        ui,
                        pal.accent,
                        "Profili Dışa Aktar (.anvilprofile.zip)",
                        236.0,
                    )
                    .clicked()
                    {
                        do_export_profile = true;
                    }
                    if fluent_secondary_btn(ui, pal, "Profilden Geri Yükle", 160.0).clicked() {
                        do_import_profile = true;
                    }
                    if fluent_secondary_btn(ui, pal, "Anlık Geri Dönüş Noktası", 172.0).clicked() {
                        do_create_checkpoint = true;
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                let sw_auto = fluent_toggle_switch(
                    ui,
                    pal,
                    &mut self.settings.auto_backup_before_update,
                    "Güncelleme öncesi ve haftalık otomatik profil geri dönüş noktası sakla (son 3)",
                );
                if sw_auto.changed() {
                    self.settings.save();
                }

                ui.add_space(8.0);
                if restore_snapshot.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "Henüz otomatik geri dönüş noktası yok (%LOCALAPPDATA%\\AnvilForge\\backups).",
                        )
                        .font(regular_font(10.6))
                        .color(pal.text_muted),
                    );
                } else {
                    for rp in &restore_snapshot {
                        Frame::new()
                            .fill(pal.input_bg)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 22.0).max(180.0));
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                    paint_badge(
                                        ui,
                                        &rp.reason_label_tr,
                                        if pal.dark {
                                            Color32::from_rgb(26, 48, 82)
                                        } else {
                                            Color32::from_rgb(219, 234, 254)
                                        },
                                        pal.info_text(),
                                    );
                                    ui.label(
                                        egui::RichText::new(rp.formatted_time_tr())
                                            .font(bold_font(11.0))
                                            .color(pal.text_primary),
                                    );
                                    paint_badge(
                                        ui,
                                        &format_bytes_tr(rp.size_bytes),
                                        pal.sidebar_bg,
                                        pal.text_muted,
                                    );
                                    if fluent_secondary_btn(ui, pal, "Geri Yükle", 88.0).clicked() {
                                        do_restore_checkpoint = Some(rp.path.clone());
                                    }
                                });
                            });
                        ui.add_space(4.0);
                    }
                }
            });
        self.last_profile_card_rect = Some(profile_card_resp.response.rect);
        if do_export_profile {
            self.export_profile_dialog();
        } else if do_import_profile {
            self.import_profile_dialog(ctx);
        } else if do_create_checkpoint {
            self.create_auto_restore_point_now("manual", false);
        } else if let Some(rp_path) = do_restore_checkpoint {
            self.restore_from_restore_point(ctx, &rp_path);
        }

        ui.add_space(12.0);

        // 1d. Varsayılan Programlar (HKCU dosya ilişkilendirme + Windows Ayarları)
        let mut reg_single: Option<AppId> = None;
        let mut reg_all = false;
        let default_apps_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);
                ui.horizontal_wrapped(|ui| {
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    paint_icon(ui.painter(), ic_r.shrink(2.0), Icon::Apps, pal.accent_bright);
                    ui.label(
                        egui::RichText::new("Varsayılan Programlar")
                            .font(bold_font(13.5))
                            .color(pal.text_primary),
                    );
                    if let Some((ref status_txt, is_err)) = self.default_apps_status {
                        let (bg, fg) = if is_err {
                            (
                                if pal.dark {
                                    Color32::from_rgb(72, 24, 28)
                                } else {
                                    Color32::from_rgb(254, 226, 226)
                                },
                                pal.danger_text(),
                            )
                        } else {
                            (
                                if pal.dark {
                                    Color32::from_rgb(24, 52, 38)
                                } else {
                                    Color32::from_rgb(228, 246, 235)
                                },
                                pal.success_text(),
                            )
                        };
                        paint_badge(ui, status_txt, bg, fg);
                    } else {
                        paint_badge(ui, "HKCU · Yönetici İzni Gerekmez", pal.sidebar_bg, pal.text_muted);
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Kurulu Anvil uygulamalarını Windows dosya türlerine güvenli kullanıcı kaydı (HKCU) olarak tanımlar ve onay için Windows Varsayılan Uygulamalar sayfasını açar.",
                        )
                        .font(regular_font(11.0))
                        .color(pal.text_muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                // Uygulama başına desteklenen uzantı özeti
                let app_rows = [
                    (AppId::AnvilGrid, "AnvilGrid Varsayılan Yap", pal.grid_green),
                    (AppId::AnvilWrite, "AnvilWrite Varsayılan Yap", pal.write_blue),
                    (AppId::AnvilPress, "AnvilPress Varsayılan Yap", pal.press_violet),
                ];
                for &(id, _, brand) in &app_rows {
                    let is_inst = self
                        .app_entry(id)
                        .map(|e| e.installed.is_some())
                        .unwrap_or(false);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(5.0, 3.0);
                        paint_badge(ui, id.name(), brand, readable_on(brand));
                        for ext in default_extensions_for_app(id) {
                            paint_badge(ui, ext, pal.input_bg, pal.text_muted);
                        }
                        if !is_inst {
                            ui.label(
                                egui::RichText::new("(Kurulu değil)")
                                    .font(regular_font(10.2))
                                    .color(pal.text_muted),
                            );
                        }
                    });
                    ui.add_space(3.0);
                }

                ui.add_space(7.0);
                let any_installed = self.apps.iter().any(|a| a.installed.is_some());
                ui.add_enabled_ui(any_installed, |ui| {
                    if fluent_primary_btn_colored(
                        ui,
                        pal.accent,
                        "Tümünü Kaydet & Windows Ayarlarını Aç",
                        252.0_f32.min(inner_w),
                    )
                    .clicked()
                    {
                        reg_all = true;
                    }
                });
                ui.add_space(6.0);
                let btn_cols: usize = if inner_w >= 600.0 {
                    3
                } else if inner_w >= 400.0 {
                    2
                } else {
                    1
                };
                let btn_gap = 8.0_f32;
                let btn_w = ((inner_w - btn_gap * (btn_cols as f32 - 1.0)) / btn_cols as f32)
                    .floor()
                    .max(140.0);
                for chunk in app_rows.chunks(btn_cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = btn_gap;
                        for &(id, lbl, _) in chunk {
                            let is_inst = self
                                .app_entry(id)
                                .map(|e| e.installed.is_some())
                                .unwrap_or(false);
                            ui.add_enabled_ui(is_inst, |ui| {
                                if fluent_secondary_btn(ui, pal, lbl, btn_w).clicked() {
                                    reg_single = Some(id);
                                }
                            });
                        }
                    });
                    ui.add_space(4.0);
                }
            });
        self.last_default_apps_card_rect = Some(default_apps_resp.response.rect);
        if reg_all {
            self.register_all_default_apps();
        } else if let Some(id) = reg_single {
            self.register_single_default_app(id);
        }

        ui.add_space(12.0);

        // 1e. Sistem Sağlığı & Depolama Tanı Paneli (RAM, kurulu ayak izi, HKCU kayıt durumu ve tek tık önbellek temizliği)
        self.draw_system_health_card(ui, pal, avail_w);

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
                if cb1.changed() {
                    changed = true;
                    self.sync_tray_runtime_state();
                }
                let cb2 = ui.checkbox(
                    &mut self.settings.minimize_on_launch,
                    "Bir uygulama başlatıldığında AnvilForge'u simge durumuna küçült",
                );
                if cb2.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                changed |= cb2.changed();

                ui.add_space(4.0);
                let mut autostart = self.settings.start_with_windows;
                let sw_autostart = fluent_toggle_switch(
                    ui,
                    pal,
                    &mut autostart,
                    "Windows ile başlat (oturum açıldığında AnvilForge otomatik başlar)",
                );
                if sw_autostart.changed() {
                    match set_start_with_windows(autostart) {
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
                ui.add_space(4.0);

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
                    egui::RichText::new(format!("AnvilForge v{}", CURRENT_VERSION))
                        .font(bold_font(13.0))
                        .color(pal.accent_text()),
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
                            .color(pal.accent_text()),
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
                                format!("AnvilForge v{} Güncelle", ver)
                            };
                            if fluent_primary_btn_colored(ui, pal.accent, &lbl, 172.0).clicked() {
                                self.start_install_or_update(ctx, UpdateTarget::Forge);
                            }
                        });
                    }
                    if fluent_secondary_btn(ui, pal, "Sürüm Notları", 112.0).clicked() {
                        self.open_release_notes_drawer(ctx, UpdateTarget::Forge);
                    }
                    if fluent_secondary_btn(ui, pal, "Sorun Bildir", 116.0).clicked() {
                        self.open_feedback_modal(FeedbackTargetApp::AnvilForge);
                    }
                });
            });
    }

    fn draw_home_update_banner(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
        upd_cnt: usize,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let (bg, border) = if pal.dark {
            (Color32::from_rgb(48, 28, 16), pal.accent_bright)
        } else {
            (Color32::from_rgb(255, 244, 236), pal.accent)
        };
        let mut names: Vec<String> = self
            .apps
            .iter()
            .filter(|a| a.has_update())
            .map(|a| {
                format!(
                    "{} v{}",
                    a.id.name(),
                    a.latest_version.as_deref().unwrap_or("yeni")
                )
            })
            .collect();
        if self.forge_has_update() {
            let v = self
                .forge_latest
                .as_ref()
                .map(|r| r.version.as_str())
                .unwrap_or("yeni");
            names.push(format!("AnvilForge v{}", v));
        }
        let summary = if names.is_empty() {
            format!("{} yeni güncelleme indirmeye hazır.", upd_cnt)
        } else {
            format!("Güncelleme hazır: {}", names.join(" · "))
        };
        let busy = self.is_any_install_busy();
        let mut trigger_update_all = false;

        let resp = Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.2_f32, border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                let inner_w = (avail_w - 30.0).max(200.0);
                ui.set_width(inner_w);
                let btn_lbl = if busy {
                    "Güncelleniyor...".to_string()
                } else {
                    format!("Tümünü Güncelle ({})", upd_cnt)
                };
                if inner_w < 560.0 {
                    let narrow_text_w = (inner_w - 26.0 - 10.0).max(140.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                            ui.painter().circle_filled(ic_r.center(), 13.0, pal.accent);
                            paint_icon(
                                ui.painter(),
                                Rect::from_center_size(ic_r.center(), Vec2::splat(13.0)),
                                Icon::Download,
                                readable_on(pal.accent),
                            );
                            ui.allocate_ui_with_layout(
                                Vec2::new(narrow_text_w, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.set_min_width(narrow_text_w);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!(
                                                "{} Uygulama Güncellemesi Hazır",
                                                upd_cnt
                                            ))
                                            .font(bold_font(12.5))
                                            .color(pal.text_primary),
                                        )
                                        .wrap(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&summary)
                                                .font(regular_font(10.8))
                                                .color(pal.text_muted),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        });
                        ui.add_enabled_ui(!busy, |ui| {
                            if fluent_primary_btn_colored(
                                ui,
                                pal.accent,
                                &btn_lbl,
                                156.0_f32.min(inner_w),
                            )
                            .clicked()
                            {
                                trigger_update_all = true;
                            }
                        });
                    });
                } else {
                    let btn_w = 156.0_f32;
                    let text_w = (inner_w - 26.0 - 10.0 - btn_w - 10.0).max(160.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                        ui.painter().circle_filled(ic_r.center(), 13.0, pal.accent);
                        paint_icon(
                            ui.painter(),
                            Rect::from_center_size(ic_r.center(), Vec2::splat(13.0)),
                            Icon::Download,
                            readable_on(pal.accent),
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_min_width(text_w);
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} Uygulama Güncellemesi Hazır",
                                        upd_cnt
                                    ))
                                    .font(bold_font(12.5))
                                    .color(pal.text_primary),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&summary)
                                            .font(regular_font(10.8))
                                            .color(pal.text_muted),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        ui.add_enabled_ui(!busy, |ui| {
                            if fluent_primary_btn_colored(ui, pal.accent, &btn_lbl, btn_w).clicked()
                            {
                                trigger_update_all = true;
                            }
                        });
                    });
                }
            });
        self.last_update_banner_rect = Some(resp.response.rect);
        if trigger_update_all {
            self.update_all_available(ctx);
        }
    }

    fn draw_batch_update_strip(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let pct = self.batch_update.overall_progress();
        let pct_i = (pct * 100.0).round() as u32;
        let done_cnt = self.batch_update.completed_count();
        let total_cnt = self.batch_update.items.len();
        let finished = self.batch_update.finished;
        let cancel_requested = self.batch_update.is_cancel_requested();
        let has_retryable = finished && !self.batch_update.failed_or_cancelled_targets().is_empty();
        let items_snapshot = self.batch_update.items.clone();
        let mut dismiss_clicked = false;
        let mut cancel_clicked = false;
        let mut retry_clicked = false;

        let frame_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(
                1.2_f32,
                if finished && !has_retryable {
                    pal.grid_green_bright
                } else {
                    pal.accent_bright
                },
            ))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                let inner_w = (avail_w - 30.0).max(200.0);
                ui.set_width(inner_w);

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    paint_icon(
                        ui.painter(),
                        ic_r.shrink(2.0),
                        if finished && !has_retryable {
                            Icon::Check
                        } else {
                            Icon::Download
                        },
                        if finished && !has_retryable {
                            pal.grid_green_bright
                        } else {
                            pal.accent_bright
                        },
                    );
                    let title = if finished {
                        format!("Toplu Güncelleme Tamamlandı ({}/{})", done_cnt, total_cnt)
                    } else if cancel_requested {
                        format!("Toplu Güncelleme İptal Ediliyor ({}/{})...", done_cnt, total_cnt)
                    } else {
                        format!(
                            "Toplu Güncelleme Sürüyor — {}/{} (%{} tamamlandı)",
                            done_cnt, total_cnt, pct_i
                        )
                    };
                    ui.label(
                        egui::RichText::new(title)
                            .font(bold_font(12.2))
                            .color(pal.text_primary),
                    );
                    if finished {
                        if has_retryable
                            && fluent_secondary_btn(ui, pal, "Hatalıları Yeniden Dene", 156.0)
                                .clicked()
                        {
                            retry_clicked = true;
                        }
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                        if cresp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter()
                                .rect_filled(cr, CornerRadius::same(5), pal.btn_hover_bg);
                        }
                        paint_icon(ui.painter(), cr.shrink(5.0), Icon::Close, pal.text_muted);
                        if cresp.on_hover_text("Özet şeridini kapat").clicked() {
                            dismiss_clicked = true;
                        }
                    } else {
                        ui.add_enabled_ui(!cancel_requested, |ui| {
                            let lbl = if cancel_requested {
                                "İptal ediliyor..."
                            } else {
                                "İptal Et"
                            };
                            if fluent_secondary_btn(ui, pal, lbl, 78.0).clicked() {
                                cancel_clicked = true;
                            }
                        });
                    }
                });

                ui.add_space(6.0);
                let (bar_r, _) = ui.allocate_exact_size(Vec2::new(inner_w, 6.0), Sense::hover());
                ui.painter()
                    .rect_filled(bar_r, CornerRadius::same(3), pal.divider);
                let fill_w = (bar_r.width() * pct).clamp(0.0, bar_r.width());
                if fill_w > 0.5 {
                    let fill_r = Rect::from_min_size(bar_r.min, Vec2::new(fill_w, bar_r.height()));
                    ui.painter().rect_filled(
                        fill_r,
                        CornerRadius::same(3),
                        if finished && !has_retryable {
                            pal.grid_green_bright
                        } else {
                            pal.accent
                        },
                    );
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                    for item in &items_snapshot {
                        let (pill_bg, pill_fg, tooltip) = match &item.state {
                            BatchItemState::Queued
                            | BatchItemState::ReadyToInstall
                            | BatchItemState::Cancelled => (pal.sidebar_bg, pal.text_muted, None),
                            BatchItemState::Downloading { .. } => (
                                if pal.dark {
                                    Color32::from_rgb(28, 44, 72)
                                } else {
                                    Color32::from_rgb(219, 234, 254)
                                },
                                pal.info_text(),
                                None,
                            ),
                            BatchItemState::Installing => {
                                (pal.accent, readable_on(pal.accent), None)
                            }
                            BatchItemState::Updated => (
                                if pal.dark {
                                    Color32::from_rgb(22, 54, 38)
                                } else {
                                    Color32::from_rgb(220, 252, 231)
                                },
                                pal.success_text(),
                                None,
                            ),
                            BatchItemState::Error(err) => (
                                if pal.dark {
                                    Color32::from_rgb(72, 24, 28)
                                } else {
                                    Color32::from_rgb(254, 226, 226)
                                },
                                pal.danger_text(),
                                Some(err.as_str()),
                            ),
                        };
                        let label = format!(
                            "{} · {}",
                            item.target.display_name(),
                            item.state.status_label_tr()
                        );
                        let pr = paint_badge(ui, &label, pill_bg, pill_fg);
                        if let Some(err_txt) = tooltip {
                            ui.interact(
                                pr,
                                Id::new(("batch_pill_err", item.target.display_name())),
                                Sense::hover(),
                            )
                            .on_hover_text(err_txt);
                        }
                    }
                });
            });
        self.last_batch_strip_rect = Some(frame_resp.response.rect);
        if dismiss_clicked {
            self.batch_update.clear();
        } else if cancel_clicked {
            self.cancel_batch_update();
        } else if retry_clicked {
            self.retry_failed_batch_updates(ctx);
        }
    }

    fn draw_workspace_view(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
        folder: &Path,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let folder_name = folder_display_name(folder);
        let folder_exists = self.workspace_folder_exists;
        let mut do_unpin = false;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            paint_icon(ui.painter(), ic_r.shrink(2.0), Icon::Folder, pal.accent_bright);
            ui.label(
                egui::RichText::new(&folder_name)
                    .font(bold_font(18.0))
                    .color(pal.text_primary),
            );
            paint_badge(
                ui,
                &format!("{} Dosya", self.workspace_files.len()),
                pal.sidebar_bg,
                pal.text_primary,
            );
            if folder_exists
                && fluent_primary_btn_colored(ui, pal.accent, "+ Yeni Proje Paketi", 142.0).clicked()
            {
                self.project_pack_open = true;
                self.project_pack_overwrite = false;
                self.project_pack_error = None;
            }
            if fluent_secondary_btn(ui, pal, "Yenile", 74.0).clicked() {
                self.workspace_folder_exists = folder.is_dir();
                self.workspace_files =
                    scan_supported_files_in_folder(folder, MAX_PINNED_FOLDER_SCAN_FILES);
                self.refresh_pinned_folders_index();
            }
            if folder_exists && fluent_secondary_btn(ui, pal, "Gezginde Aç", 104.0).clicked() {
                if let Err(e) = open_folder(folder) {
                    self.status_banner = Some((e, true));
                }
            }
            if fluent_secondary_btn(ui, pal, "Sabitlemeyi Kaldır", 128.0).clicked() {
                do_unpin = true;
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(folder.display().to_string())
                    .font(regular_font(11.0))
                    .color(pal.text_muted),
            )
            .truncate(),
        );
        ui.add_space(10.0);

        if do_unpin {
            self.unpin_folder(folder);
            return;
        }

        if !folder_exists {
            Frame::new()
                .fill(pal.card_bg)
                .stroke(Stroke::new(1.0_f32, pal.danger_red))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width((avail_w - 36.0).max(200.0));
                    ui.label(
                        egui::RichText::new("Bu klasör diskte bulunamadı.")
                            .font(bold_font(13.0))
                            .color(pal.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "Klasör taşınmış veya silinmiş olabilir. Yukarıdaki düğmeyle sabitlemeyi kaldırabilirsiniz.",
                        )
                        .font(regular_font(11.2))
                        .color(pal.text_muted),
                    );
                });
            return;
        }

        let search_w = (avail_w - 20.0).clamp(160.0, 260.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.workspace_search)
                    .desired_width(search_w)
                    .hint_text("Klasör içinde dosya ara..."),
            );
            let filters: &[(Option<AppId>, &str)] = &[
                (None, "Tümü"),
                (Some(AppId::AnvilGrid), "AnvilGrid"),
                (Some(AppId::AnvilWrite), "AnvilWrite"),
                (Some(AppId::AnvilPress), "AnvilPress"),
            ];
            for &(flt, lbl) in filters {
                let active = self.workspace_app_filter == flt;
                let btn = egui::Button::new(
                    egui::RichText::new(lbl)
                        .font(if active {
                            bold_font(11.5)
                        } else {
                            regular_font(11.5)
                        })
                        .color(if active {
                            readable_on(pal.accent)
                        } else {
                            pal.text_primary
                        }),
                )
                .fill(if active { pal.accent } else { pal.input_bg })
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
                    self.workspace_app_filter = flt;
                }
            }
        });
        ui.add_space(10.0);

        let filtered: Vec<WorkspaceFileEntry> = filter_workspace_entries(
            &self.workspace_files,
            self.workspace_app_filter,
            &self.workspace_search,
        )
        .into_iter()
        .cloned()
        .collect();

        if self.should_show_preview_drawer() && ctx.screen_rect().width() < 980.0 {
            self.draw_inline_preview_card(ui, ctx, pal);
            ui.add_space(10.0);
        }

        if filtered.is_empty() {
            Frame::new()
                .fill(pal.card_bg)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width((avail_w - 36.0).max(200.0));
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("Bu klasörde desteklenen belge bulunamadı.")
                                .font(bold_font(13.0))
                                .color(pal.text_primary),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(
                                "Desteklenen türler: .xlsx, .xls, .csv, .ods, .docx, .odt, .rtf, .md, .txt, .awdoc, .pdf",
                            )
                            .font(regular_font(11.0))
                            .color(pal.text_muted),
                        );
                    });
                });
            return;
        }

        let mut preview_target: Option<PathBuf> = None;
        let mut open_target: Option<PathBuf> = None;
        let mut pin_target: Option<PathBuf> = None;
        let mut reveal_target: Option<PathBuf> = None;
        let selected_key = if self.preview_drawer_open {
            self.selected_preview_path
                .as_deref()
                .map(normalize_path_key)
        } else {
            None
        };

        Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(6, 6))
            .show(ui, |ui| {
                let row_w = (avail_w - 14.0).max(220.0);
                ui.set_width(row_w);
                ui.spacing_mut().item_spacing.y = 2.0;

                for (idx, item) in filtered.iter().enumerate() {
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
                    self.last_workspace_row_rects.push(row_rect);

                    let btn_sz = 26.0_f32;
                    let btn_gap = 4.0_f32;
                    let r_folder = Rect::from_center_size(
                        Pos2::new(row_rect.max.x - 18.0, row_rect.center().y),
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

                    let folder_resp = ui.interact(
                        r_folder,
                        Id::new(("ws_folder", idx, &item.file_name)),
                        Sense::click(),
                    );
                    let pin_resp = ui.interact(
                        r_pin,
                        Id::new(("ws_pin", idx, &item.file_name)),
                        Sense::click(),
                    );
                    let is_pinned_file = self.settings.is_pinned(&item.path);

                    let is_selected = selected_key
                        .as_deref()
                        .map(|k| k == normalize_path_key(&item.path))
                        .unwrap_or(false);
                    let row_hovered =
                        row_resp.hovered() || folder_resp.hovered() || pin_resp.hovered();
                    if is_selected {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::same(8),
                            pal.active_pill_fill(),
                        );
                        ui.painter().rect_stroke(
                            row_rect,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, pal.active_pill_border()),
                            egui::StrokeKind::Inside,
                        );
                    } else if row_hovered {
                        ui.painter()
                            .rect_filled(row_rect, CornerRadius::same(8), pal.btn_hover_bg);
                    }
                    if row_hovered {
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
                        readable_on(badge_col),
                    );

                    let text_left = badge_r.max.x + 10.0;
                    let text_right = controls_left.max(text_left + 40.0);
                    let text_clip = ui.painter().with_clip_rect(
                        Rect::from_min_max(
                            Pos2::new(text_left, row_rect.min.y),
                            Pos2::new(text_right, row_rect.max.y),
                        )
                        .intersect(ui.clip_rect()),
                    );
                    let max_name_chars = ((text_right - text_left) / 7.2).max(10.0) as usize;
                    let disp_name = truncate_ellipsis(&item.file_name, max_name_chars);
                    text_clip.text(
                        Pos2::new(text_left, row_rect.min.y + 15.0),
                        Align2::LEFT_CENTER,
                        disp_name,
                        bold_font(12.2),
                        pal.text_primary,
                    );
                    let sub_raw = if item.relative_dir.is_empty() {
                        format!("{} ile açılır", item.app.name())
                    } else {
                        format!("{} · {}", item.relative_dir, item.app.name())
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
                            .rect_filled(r_pin, CornerRadius::same(6), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_pin.shrink(5.0),
                        if is_pinned_file {
                            Icon::PinFilled
                        } else {
                            Icon::Pin
                        },
                        if is_pinned_file {
                            pal.accent
                        } else if pin_resp.hovered() {
                            pal.icon_hover()
                        } else {
                            pal.icon_stroke
                        },
                    );

                    if folder_resp.hovered() {
                        ui.painter()
                            .rect_filled(r_folder, CornerRadius::same(6), pal.card_bg);
                    }
                    paint_icon(
                        ui.painter(),
                        r_folder.shrink(5.0),
                        Icon::Folder,
                        if folder_resp.hovered() {
                            pal.icon_hover()
                        } else {
                            pal.icon_stroke
                        },
                    );

                    let pin_clicked = pin_resp
                        .on_hover_text(if is_pinned_file {
                            "Son dosyalardan sabitlemeyi kaldır"
                        } else {
                            "Son dosyalara sabitle"
                        })
                        .clicked();
                    let folder_clicked = folder_resp.on_hover_text("Klasörde Göster").clicked();
                    let row_tip = format!(
                        "{}\nÖnizlemek için tıklayın · {} ile açmak için çift tıklayın",
                        item.path.display(),
                        item.app.name()
                    );
                    let row_with_tip = row_resp.on_hover_text(row_tip);
                    if pin_clicked {
                        pin_target = Some(item.path.clone());
                    } else if folder_clicked {
                        reveal_target = Some(item.path.clone());
                    } else if row_with_tip.double_clicked() {
                        open_target = Some(item.path.clone());
                    } else if row_with_tip.clicked() {
                        preview_target = Some(item.path.clone());
                    }
                }
            });

        if let Some(p) = open_target {
            self.open_file_routed(ctx, &p);
        } else if let Some(p) = preview_target {
            self.select_file_for_preview_async(ctx, p);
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

    /// Global `Ctrl+K` Komut Paleti sonuçlarını 4 ana kategoride (Uygulama, Şablon, Son Dosya, Klasör)
    /// Türkçe duyarlı alt-dize, bulanık (fuzzy) puanlama ve son 5 eylem önceliği ile toplar.
    pub fn collect_palette_entries(&self, query: &str) -> Vec<PaletteEntry> {
        let mut all: Vec<PaletteEntry> = Vec::new();
        let recent_rank = |act: &PaletteAction| -> Option<usize> {
            let key = act.command_key();
            self.settings
                .recent_palette_commands
                .iter()
                .position(|k| k == &key)
        };
        let push_entry = |list: &mut Vec<PaletteEntry>,
                          title: String,
                          subtitle: String,
                          category: PaletteCategory,
                          action: PaletteAction| {
            let is_recent_command = recent_rank(&action).is_some();
            list.push(PaletteEntry {
                title,
                subtitle,
                category,
                action,
                is_recent_command,
            });
        };

        // 1. Uygulamalar
        for &id in AppId::ALL {
            push_entry(
                &mut all,
                format!("{} — {}", id.name(), id.tagline_tr()),
                format!("Uygulamayı başlat · {}", id.shortcut_hint()),
                PaletteCategory::App,
                PaletteAction::Launch(id),
            );
        }

        // Toplu güncelleme eylemi (yalnızca güncelleme varsa)
        let upd_cnt = self.total_update_count();
        if upd_cnt > 0 {
            push_entry(
                &mut all,
                format!("Tümünü Güncelle ({})", upd_cnt),
                "Paralel indir ve sırayla kur".to_string(),
                PaletteCategory::Action,
                PaletteAction::UpdateAll,
            );
        }

        // 2. Hızlı Şablonlar
        for &tpl in QuickTemplate::ALL {
            push_entry(
                &mut all,
                tpl.label_tr().to_string(),
                format!("{} şablonu", tpl.app().name()),
                PaletteCategory::Template,
                PaletteAction::Template(tpl),
            );
        }

        // 3. Son Belgeler
        let mut seen_paths: std::collections::HashSet<String> = std::collections::HashSet::new();
        for r in self.recent_files.iter().filter(|f| f.exists).take(30) {
            seen_paths.insert(normalize_path_key(&r.path));
            push_entry(
                &mut all,
                r.file_name.clone(),
                format!("{} · {}", r.app.name(), r.folder_display),
                PaletteCategory::RecentFile,
                PaletteAction::OpenFile(r.path.clone()),
            );
        }

        // 4. Sabitlenen Klasörler ve Sabitlenen Klasör Dosyaları (<= 200 dosya sınırı)
        for folder in &self.settings.pinned_folders {
            push_entry(
                &mut all,
                folder_display_name(folder),
                format!("Çalışma klasörünü aç · {}", folder.display()),
                PaletteCategory::PinnedFolder,
                PaletteAction::OpenWorkspace(folder.clone()),
            );
        }
        for wf in self
            .pinned_folder_index
            .iter()
            .take(MAX_PINNED_FOLDER_SCAN_FILES)
        {
            let key = normalize_path_key(&wf.path);
            if seen_paths.contains(&key) {
                continue;
            }
            let sub = if wf.relative_dir.is_empty() {
                format!("{} · {}", wf.folder_name, wf.app.name())
            } else {
                format!("{}\\{} · {}", wf.folder_name, wf.relative_dir, wf.app.name())
            };
            push_entry(
                &mut all,
                wf.file_name.clone(),
                sub,
                PaletteCategory::PinnedFolderFile,
                PaletteAction::OpenFile(wf.path.clone()),
            );
        }

        // 5. Hızlı Eylemler, Sekmeler ve Temalar
        if self.active_workspace_folder.is_some() || !self.settings.pinned_folders.is_empty() {
            push_entry(
                &mut all,
                "Yeni Proje Paketi Oluştur".to_string(),
                "Bütçe.xlsx + Rapor.docx + PDF Arşiv/ çalışma iskeleti".to_string(),
                PaletteCategory::Action,
                PaletteAction::NewProjectPack,
            );
        }
        push_entry(
            &mut all,
            "Güncellemeleri Denetle (Tümü)".to_string(),
            "Kısayol: F5".to_string(),
            PaletteCategory::Action,
            PaletteAction::CheckUpdates,
        );
        push_entry(
            &mut all,
            "Sorun Bildir / Geri Bildirim".to_string(),
            "AnvilForge, AnvilGrid, AnvilWrite ve AnvilPress için merkezi bildirim".to_string(),
            PaletteCategory::Action,
            PaletteAction::OpenFeedback,
        );
        for &tab in NavTab::ALL {
            push_entry(
                &mut all,
                tab.label_tr().to_string(),
                "Sekmeye git".to_string(),
                PaletteCategory::Nav,
                PaletteAction::Nav(tab),
            );
        }
        for &m in ThemeMode::ALL {
            push_entry(
                &mut all,
                format!("Tema: {}", m.label_tr()),
                m.desc_tr().to_string(),
                PaletteCategory::Theme,
                PaletteAction::Theme(m),
            );
        }

        let trimmed = query.trim();
        if trimmed.is_empty() {
            // Son çalıştırılan 5 eylemi en üste (en yenisi ilk sırada olacak şekilde) taşı
            let mut recent_hits: Vec<(usize, PaletteEntry)> = Vec::new();
            let mut rest: Vec<PaletteEntry> = Vec::new();
            for entry in all {
                if let Some(rank) = recent_rank(&entry.action) {
                    recent_hits.push((rank, entry));
                } else {
                    rest.push(entry);
                }
            }
            recent_hits.sort_by_key(|(rank, _)| *rank);
            let mut ordered: Vec<PaletteEntry> =
                recent_hits.into_iter().map(|(_, e)| e).collect();
            ordered.extend(rest);
            return ordered.into_iter().take(48).collect();
        }

        let mut scored: Vec<(i32, usize, PaletteEntry)> = Vec::new();
        for (idx, entry) in all.into_iter().enumerate() {
            let best_score = [
                fuzzy_match_score(&entry.title, trimmed).map(|s| s + 120),
                fuzzy_match_score(&entry.subtitle, trimmed),
                fuzzy_match_score(entry.category.badge_tr(), trimmed).map(|s| s - 80),
            ]
            .into_iter()
            .flatten()
            .max();
            if let Some(sc) = best_score {
                let recency_bonus = if let Some(rank) = recent_rank(&entry.action) {
                    (25 - (rank as i32 * 4)).max(5)
                } else {
                    0
                };
                scored.push((sc + recency_bonus, idx, entry));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().take(50).map(|(_, _, e)| e).collect()
    }

    fn draw_command_palette(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let filtered = self.collect_palette_entries(&self.command_query);
        self.last_palette_item_count = filtered.len();

        // Ok tuşları ve Enter'ı TextEdit çizilmeden önce tüket ki giriş alanına sızmasın.
        let arrow_down = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
        let arrow_up = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp));
        let enter_pressed = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));

        let mut key_navigated = false;
        if !filtered.is_empty() {
            if arrow_down {
                self.command_selected = (self.command_selected + 1) % filtered.len();
                key_navigated = true;
            } else if arrow_up {
                self.command_selected =
                    (self.command_selected + filtered.len() - 1) % filtered.len();
                key_navigated = true;
            }
            self.command_selected = self.command_selected.min(filtered.len() - 1);
        } else {
            self.command_selected = 0;
        }

        let pointer_moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO);

        let mut exec: Option<PaletteAction> = None;
        if enter_pressed {
            if let Some(entry) = filtered.get(self.command_selected) {
                exec = Some(entry.action.clone());
            }
        }

        let screen = ctx.screen_rect();
        // Yarı saydam arka plan perdesi (dışarı tıklanınca kapatır)
        let mut close_backdrop = false;
        egui::Area::new(Id::new("anvilforge_cmd_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(10, 14, 22, if pal.dark { 150 } else { 95 }),
                );
                if bg_resp.clicked() {
                    close_backdrop = true;
                }
            });

        let modal_w = (screen.width() - 40.0).clamp(320.0, 560.0);
        let list_max_h = (screen.height() - 190.0).clamp(150.0, 340.0);
        let modal_pos = Pos2::new((screen.center().x - modal_w * 0.5).max(16.0), 54.0);

        let area_resp = egui::Area::new(Id::new("anvilforge_cmd_modal"))
            .order(Order::Foreground)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.2_f32, pal.accent_bright))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        let inner_w = (modal_w - 24.0).max(260.0);
                        ui.set_width(inner_w);

                        // Üst arama satırı
                        ui.horizontal(|ui| {
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            paint_icon(
                                ui.painter(),
                                ic_r.shrink(2.0),
                                Icon::Search,
                                pal.accent_bright,
                            );
                            let input_w = (inner_w - 68.0).max(160.0);
                            let input_id = Id::new("anvilforge_cmd_search_input");
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.command_query)
                                    .id(input_id)
                                    .desired_width(input_w)
                                    .hint_text(
                                        "Uygulama, şablon, son dosya veya klasör dosyası ara...",
                                    ),
                            );
                            if resp.changed() {
                                self.command_selected = 0;
                            }
                            if !resp.has_focus() {
                                resp.request_focus();
                            } else {
                                ctx.memory_mut(|m| {
                                    m.set_focus_lock_filter(
                                        input_id,
                                        egui::EventFilter {
                                            horizontal_arrows: true,
                                            vertical_arrows: true,
                                            tab: false,
                                            escape: false,
                                        },
                                    );
                                });
                            }
                            paint_badge(ui, "ESC", pal.sidebar_bg, pal.text_muted);
                        });

                        ui.add_space(8.0);
                        let div_y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.cursor().min.x, div_y),
                                Pos2::new(ui.cursor().min.x + inner_w, div_y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .id_salt("anvilforge_cmd_results")
                            .max_height(list_max_h)
                            .show(ui, |ui| {
                                let row_w = (inner_w - 12.0).max(220.0);
                                ui.set_width(row_w);
                                ui.spacing_mut().item_spacing.y = 2.0;

                                for (idx, entry) in filtered.iter().enumerate() {
                                    let sel = idx == self.command_selected;
                                    let (r, bresp) = ui.allocate_exact_size(
                                        Vec2::new(row_w, 40.0),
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
                                    if sel {
                                        ui.painter().rect_filled(
                                            r,
                                            CornerRadius::same(8),
                                            pal.active_pill_fill(),
                                        );
                                        ui.painter().rect_stroke(
                                            r,
                                            CornerRadius::same(8),
                                            Stroke::new(1.0_f32, pal.active_pill_border()),
                                            egui::StrokeKind::Inside,
                                        );
                                    } else if bresp.hovered() {
                                        ui.painter().rect_filled(
                                            r,
                                            CornerRadius::same(8),
                                            pal.btn_hover_bg,
                                        );
                                    }

                                    // Sağda kategori rozeti hapı
                                    let badge_txt = entry.category.badge_tr();
                                    let (badge_bg, badge_fg) = match entry.category {
                                        PaletteCategory::App => (pal.accent, readable_on(pal.accent)),
                                        PaletteCategory::Template => (
                                            if pal.dark {
                                                Color32::from_rgb(26, 48, 82)
                                            } else {
                                                Color32::from_rgb(219, 234, 254)
                                            },
                                            pal.info_text(),
                                        ),
                                        PaletteCategory::RecentFile => (
                                            if pal.dark {
                                                Color32::from_rgb(24, 52, 38)
                                            } else {
                                                Color32::from_rgb(220, 252, 231)
                                            },
                                            pal.success_text(),
                                        ),
                                        PaletteCategory::PinnedFolder
                                        | PaletteCategory::PinnedFolderFile => (
                                            if pal.dark {
                                                Color32::from_rgb(56, 36, 18)
                                            } else {
                                                Color32::from_rgb(254, 243, 199)
                                            },
                                            if pal.dark {
                                                pal.accent_bright
                                            } else {
                                                Color32::from_rgb(146, 64, 14)
                                            },
                                        ),
                                        _ => (pal.sidebar_bg, pal.text_muted),
                                    };
                                    let bg_galley = ui.painter().layout_no_wrap(
                                        badge_txt.to_string(),
                                        bold_font(9.8),
                                        badge_fg,
                                    );
                                    let bw = (bg_galley.size().x + 14.0).max(54.0);
                                    let br = Rect::from_center_size(
                                        Pos2::new(r.max.x - bw * 0.5 - 8.0, r.center().y),
                                        Vec2::new(bw, 20.0),
                                    );
                                    ui.painter().rect_filled(br, CornerRadius::same(10), badge_bg);
                                    ui.painter().text(
                                        br.center(),
                                        Align2::CENTER_CENTER,
                                        badge_txt,
                                        bold_font(9.8),
                                        badge_fg,
                                    );

                                    let mut right_limit = br.min.x;
                                    if entry.is_recent_command {
                                        let rc_lbl = "Son";
                                        let rc_font = bold_font(9.2);
                                        let rc_w = 30.0_f32;
                                        let rc_r = Rect::from_center_size(
                                            Pos2::new(right_limit - 5.0 - rc_w * 0.5, r.center().y),
                                            Vec2::new(rc_w, 18.0),
                                        );
                                        ui.painter().rect_filled(
                                            rc_r,
                                            CornerRadius::same(9),
                                            pal.active_pill_fill(),
                                        );
                                        ui.painter().rect_stroke(
                                            rc_r,
                                            CornerRadius::same(9),
                                            Stroke::new(1.0_f32, pal.active_pill_border()),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            rc_r.center(),
                                            Align2::CENTER_CENTER,
                                            rc_lbl,
                                            rc_font,
                                            pal.accent_text(),
                                        );
                                        right_limit = rc_r.min.x;
                                    }
                                    if let PaletteAction::Launch(app_id) = entry.action {
                                        let hk = app_id.shortcut_hint();
                                        let hk_font = bold_font(9.4);
                                        let hk_galley = ui.painter().layout_no_wrap(
                                            hk.to_string(),
                                            hk_font.clone(),
                                            pal.text_muted,
                                        );
                                        let hk_w = (hk_galley.size().x + 10.0).max(40.0);
                                        let hk_r = Rect::from_center_size(
                                            Pos2::new(right_limit - 6.0 - hk_w * 0.5, r.center().y),
                                            Vec2::new(hk_w, 19.0),
                                        );
                                        ui.painter().rect_filled(
                                            hk_r,
                                            CornerRadius::same(5),
                                            pal.sidebar_bg,
                                        );
                                        ui.painter().rect_stroke(
                                            hk_r,
                                            CornerRadius::same(5),
                                            Stroke::new(1.0_f32, pal.border),
                                            egui::StrokeKind::Inside,
                                        );
                                        ui.painter().text(
                                            hk_r.center(),
                                            Align2::CENTER_CENTER,
                                            hk,
                                            hk_font,
                                            pal.text_muted,
                                        );
                                        right_limit = hk_r.min.x;
                                    }

                                    let text_left = r.min.x + 12.0;
                                    let text_right = (right_limit - 10.0).max(text_left + 40.0);
                                    let clip = ui.painter().with_clip_rect(
                                        Rect::from_min_max(
                                            Pos2::new(text_left, r.min.y),
                                            Pos2::new(text_right, r.max.y),
                                        )
                                        .intersect(ui.clip_rect()),
                                    );
                                    let max_t = ((text_right - text_left) / 7.0).max(12.0) as usize;
                                    let max_s = ((text_right - text_left) / 5.8).max(14.0) as usize;
                                    clip.text(
                                        Pos2::new(text_left, r.min.y + 13.5),
                                        Align2::LEFT_CENTER,
                                        truncate_ellipsis(&entry.title, max_t),
                                        if sel {
                                            bold_font(12.0)
                                        } else {
                                            regular_font(12.0)
                                        },
                                        pal.text_primary,
                                    );
                                    clip.text(
                                        Pos2::new(text_left, r.min.y + 29.0),
                                        Align2::LEFT_CENTER,
                                        truncate_ellipsis(&entry.subtitle, max_s),
                                        regular_font(10.0),
                                        pal.text_muted,
                                    );

                                    if bresp.clicked() {
                                        exec = Some(entry.action.clone());
                                    }
                                }

                                if filtered.is_empty() {
                                    ui.add_space(12.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            egui::RichText::new("Eşleşen sonuç bulunamadı.")
                                                .font(regular_font(11.8))
                                                .color(pal.text_muted),
                                        );
                                    });
                                    ui.add_space(12.0);
                                }
                            });

                        ui.add_space(6.0);
                        let foot_y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.cursor().min.x, foot_y),
                                Pos2::new(ui.cursor().min.x + inner_w, foot_y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            let foot_hint = if inner_w >= 430.0 {
                                "↑↓ Gezin  ·  Enter Aç  ·  Ctrl+1/2/3 Başlat  ·  Esc Kapat"
                            } else {
                                "↑↓ Gezin · Enter · Ctrl+1/2/3 · Esc"
                            };
                            ui.label(
                                egui::RichText::new(foot_hint)
                                    .font(regular_font(10.2))
                                    .color(pal.text_muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!("{} sonuç", filtered.len()))
                                            .font(regular_font(10.2))
                                            .color(pal.text_muted),
                                    );
                                },
                            );
                        });
                    });
            });

        self.last_palette_rect = Some(area_resp.response.rect);

        if close_backdrop {
            self.command_palette_open = false;
        }
        if let Some(act) = exec {
            self.execute_palette_action(ctx, act);
        }
    }

    pub fn execute_palette_action(&mut self, ctx: &egui::Context, act: PaletteAction) {
        self.command_palette_open = false;
        self.settings
            .record_recent_palette_command(act.command_key());
        match act {
            PaletteAction::Launch(id) => self.launch_app_by_id(ctx, id, None),
            PaletteAction::Template(tpl) => self.launch_quick_template(ctx, tpl),
            PaletteAction::OpenFile(p) => self.open_file_routed(ctx, &p),
            PaletteAction::OpenWorkspace(dir) => self.open_workspace_folder(dir),
            PaletteAction::Nav(tab) => {
                self.active_workspace_folder = None;
                self.active_tab = tab;
            }
            PaletteAction::Theme(m) => self.set_theme(ctx, m),
            PaletteAction::CheckUpdates => self.trigger_update_check(ctx),
            PaletteAction::UpdateAll => self.update_all_available(ctx),
            PaletteAction::OpenFeedback => {
                self.open_feedback_modal(FeedbackTargetApp::AnvilForge);
            }
            PaletteAction::NewProjectPack => {
                if self.active_workspace_folder.is_none() {
                    if let Some(first) = self.settings.pinned_folders.first().cloned() {
                        self.open_workspace_folder(first);
                    }
                }
                if self.active_workspace_folder.is_some() {
                    self.project_pack_open = true;
                    self.project_pack_overwrite = false;
                    self.project_pack_error = None;
                } else {
                    self.status_banner = Some((
                        "Önce sol menüden bir çalışma klasörü sabitleyin.".to_string(),
                        true,
                    ));
                }
            }
        }
    }

    /// Geniş pencerelerde (`>= 980px`) sağ tarafta açılan Akıllı Dosya Önizleme Çekmecesi.
    fn draw_right_preview_drawer(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let panel_resp = egui::SidePanel::right("anvilforge_preview_drawer")
            .resizable(false)
            .exact_width(310.0)
            .frame(
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("anvilforge_preview_drawer_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let safe_w = (ui.available_width() - 6.0).max(200.0);
                        ui.set_max_width(safe_w);
                        self.draw_preview_drawer_body(ui, ctx, pal, false);
                    });
            });
        self.last_preview_drawer_rect = Some(panel_resp.response.rect);
    }

    /// Dar pencerelerde (`< 980px`) sıfır çakışmayla gösterilen kompakt satır-içi Önizleme Kartı.
    fn draw_inline_preview_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let card_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.2_f32, pal.accent_bright))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                let inner_w = (avail_w - 30.0).max(200.0);
                ui.set_width(inner_w);
                self.draw_preview_drawer_body(ui, ctx, pal, true);
            });
        self.last_preview_drawer_rect = Some(card_resp.response.rect);
    }

    fn draw_preview_drawer_body(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
        compact: bool,
    ) {
        let Some(info) = self.selected_preview_info.clone() else {
            if self.preview_loading {
                let mut close_clicked = false;
                ui.horizontal(|ui| {
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_icon(ui.painter(), ic_r.shrink(1.0), Icon::Preview, pal.accent_bright);
                    ui.label(
                        egui::RichText::new("Önizleme Paneli")
                            .font(bold_font(12.5))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                        if cresp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter()
                                .rect_filled(cr, CornerRadius::same(5), pal.btn_hover_bg);
                        }
                        paint_icon(ui.painter(), cr.shrink(5.5), Icon::Close, pal.text_muted);
                        if cresp.on_hover_text("Önizlemeyi kapat (Esc)").clicked() {
                            close_clicked = true;
                        }
                    });
                });
                ui.add_space(10.0);
                if let Some(ref p) = self.selected_preview_path {
                    let fname = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Dosya");
                    ui.label(
                        egui::RichText::new(fname)
                            .font(bold_font(13.0))
                            .color(pal.text_primary),
                    );
                    ui.add_space(4.0);
                }
                ui.label(
                    egui::RichText::new("Dosya önizlemesi arka planda hazırlanıyor...")
                        .font(regular_font(11.0))
                        .color(pal.text_muted),
                );
                if close_clicked {
                    self.clear_file_preview();
                }
            }
            return;
        };

        let avail_w = ui.available_width().max(180.0);
        let brand = match info.target_app {
            Some(AppId::AnvilGrid) => pal.grid_green,
            Some(AppId::AnvilWrite) => pal.write_blue,
            Some(AppId::AnvilPress) => pal.press_violet,
            None => pal.accent,
        };

        // Üst başlık: Önizleme Paneli etiketi + Kapat düğmesi
        let mut close_clicked = false;
        ui.horizontal(|ui| {
            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            paint_icon(ui.painter(), ic_r.shrink(1.0), Icon::Preview, pal.accent_bright);
            ui.label(
                egui::RichText::new("Önizleme Paneli")
                    .font(bold_font(12.5))
                    .color(pal.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                if cresp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    ui.painter()
                        .rect_filled(cr, CornerRadius::same(5), pal.btn_hover_bg);
                }
                paint_icon(ui.painter(), cr.shrink(5.5), Icon::Close, pal.text_muted);
                if cresp.on_hover_text("Önizlemeyi kapat (Esc)").clicked() {
                    close_clicked = true;
                }
            });
        });

        ui.add_space(6.0);
        let name_max_chars = ((avail_w / 7.6).max(16.0)) as usize;
        ui.label(
            egui::RichText::new(truncate_ellipsis(&info.file_name, name_max_chars))
                .font(bold_font(14.0))
                .color(pal.text_primary),
        );
        let folder_str = info
            .path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "{} · {}",
                    info.modified_label,
                    format_bytes_tr(info.size_bytes)
                ))
                .font(regular_font(10.5))
                .color(pal.text_muted),
            )
            .truncate(),
        );
        if !folder_str.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(folder_str)
                        .font(regular_font(10.0))
                        .color(pal.text_muted),
                )
                .truncate(),
            );
        }

        // Özet rozetleri
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
            if let Some(app) = info.target_app {
                paint_badge(ui, app.name(), brand, readable_on(brand));
            }
            for badge in &info.summary_badges {
                paint_badge(ui, badge, pal.input_bg, pal.text_primary);
            }
        });

        // İçerik alıntısı kutusu
        ui.add_space(8.0);
        let max_lines = if compact { 5 } else { 8 };
        Frame::new()
            .fill(pal.input_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width((avail_w - 22.0).max(160.0));
                if info.excerpt_lines.is_empty() {
                    ui.label(
                        egui::RichText::new("Bu dosya için önizleme satırı bulunamadı.")
                            .font(regular_font(10.8))
                            .color(pal.text_muted),
                    );
                } else {
                    for (idx, line) in info.excerpt_lines.iter().take(max_lines).enumerate() {
                        if idx > 0 {
                            ui.add_space(2.0);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(line)
                                    .font(regular_font(10.8))
                                    .color(pal.text_primary),
                            )
                            .wrap(),
                        );
                    }
                }
            });

        // 4 Hızlı Eylem Düğmesi
        ui.add_space(10.0);
        let file_exists = info.file_exists;
        let mut act_open = false;
        let mut act_reveal = false;
        let mut act_convert = false;
        let mut act_copy = false;

        if compact {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.add_enabled_ui(file_exists && info.target_app.is_some(), |ui| {
                    if fluent_primary_btn_colored(ui, brand, "Uygulamada Aç", 118.0).clicked() {
                        act_open = true;
                    }
                });
                if fluent_secondary_btn(ui, pal, "Klasörde Göster", 116.0).clicked() {
                    act_reveal = true;
                }
                ui.add_enabled_ui(file_exists, |ui| {
                    if fluent_primary_btn_colored(
                        ui,
                        pal.press_violet,
                        "AnvilPress Çarkıyla Dönüştür",
                        186.0_f32.min(avail_w),
                    )
                    .clicked()
                    {
                        act_convert = true;
                    }
                });
                if fluent_secondary_btn(ui, pal, "Yolu Kopyala", 104.0).clicked() {
                    act_copy = true;
                }
            });
        } else {
            let full_btn_w = (avail_w - 2.0).max(180.0);
            ui.add_enabled_ui(file_exists && info.target_app.is_some(), |ui| {
                if fluent_primary_btn_colored(ui, brand, "Uygulamada Aç", full_btn_w).clicked() {
                    act_open = true;
                }
            });
            ui.add_space(5.0);
            ui.add_enabled_ui(file_exists, |ui| {
                if fluent_primary_btn_colored(
                    ui,
                    pal.press_violet,
                    "AnvilPress Çarkıyla Dönüştür",
                    full_btn_w,
                )
                .clicked()
                {
                    act_convert = true;
                }
            });
            ui.add_space(5.0);
            let half_w = ((full_btn_w - 6.0) * 0.5).floor().max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if fluent_secondary_btn(ui, pal, "Klasörde Göster", half_w).clicked() {
                    act_reveal = true;
                }
                if fluent_secondary_btn(ui, pal, "Yolu Kopyala", half_w).clicked() {
                    act_copy = true;
                }
            });
        }

        if close_clicked {
            self.preview_drawer_open = false;
        } else if act_open {
            self.open_file_routed(ctx, &info.path);
        } else if act_reveal {
            if let Err(e) = reveal_in_explorer(&info.path) {
                self.status_banner = Some((e, true));
            }
        } else if act_convert {
            self.launch_anvilpress_quick_convert(ctx, &info.path);
        } else if act_copy {
            ctx.copy_text(info.path.to_string_lossy().to_string());
            self.status_banner = Some((
                format!("Dosya yolu panoya kopyalandı: {}", info.file_name),
                false,
            ));
        }
    }

    /// Ayarlar → Sistem & Depolama kartı (canlı RAM, 4 uygulama ayak izi, HKCU kayıt rozetleri ve tek tık önbellek temizliği).
    fn draw_system_health_card(&mut self, ui: &mut Ui, pal: &ForgePalette, avail_w: f32) {
        let mut do_clean_cache = false;
        let mut do_rescan = false;

        let card_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                let inner_w = (avail_w - 34.0).max(200.0);
                ui.set_width(inner_w);

                // Kart başlığı + canlı RAM & toplam kurulu boyut hapları
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    paint_icon(ui.painter(), ic_r.shrink(2.0), Icon::Storage, pal.accent_bright);
                    ui.label(
                        egui::RichText::new("Sistem & Depolama")
                            .font(bold_font(13.5))
                            .color(pal.text_primary),
                    );
                    paint_badge(
                        ui,
                        &format!("RAM: {:.1} MB", self.ram_mb),
                        pal.sidebar_bg,
                        pal.text_primary,
                    );
                    paint_badge(
                        ui,
                        &format!(
                            "Toplam İkili: {}",
                            format_bytes_tr(self.system_health.total_installed_bytes)
                        ),
                        pal.sidebar_bg,
                        pal.text_muted,
                    );
                });

                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "4 Anvil uygulamasının kurulu disk ayak izini, Windows varsayılan uygulama (HKCU) kayıt durumunu ve temizlenebilir geçici önbelleği görüntüler.",
                        )
                        .font(regular_font(11.0))
                        .color(pal.text_muted),
                    )
                    .wrap(),
                );

                ui.add_space(10.0);

                // 4 Uygulama Ayak İzi & Kayıt Durumu Hapları
                let ok_bg = if pal.dark {
                    Color32::from_rgb(24, 52, 38)
                } else {
                    Color32::from_rgb(228, 246, 235)
                };
                let ok_fg = pal.success_text();

                let cols: usize = if inner_w >= 680.0 { 2 } else { 1 };
                let gap = 8.0_f32;
                let pill_w = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
                let footprints = self.system_health.footprints.clone();
                for chunk in footprints.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for fp in chunk {
                            let brand = match fp.app_id {
                                Some(AppId::AnvilGrid) => pal.grid_green,
                                Some(AppId::AnvilWrite) => pal.write_blue,
                                Some(AppId::AnvilPress) => pal.press_violet,
                                None => pal.accent,
                            };
                            Frame::new()
                                .fill(pal.input_bg)
                                .stroke(Stroke::new(1.0_f32, pal.border))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width((pill_w - 22.0).max(160.0));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                                        paint_badge(ui, &fp.name, brand, readable_on(brand));
                                        let size_lbl = if fp.installed && fp.binary_bytes > 0 {
                                            format_bytes_tr(fp.binary_bytes)
                                        } else {
                                            "Kurulu Değil".to_string()
                                        };
                                        paint_badge(ui, &size_lbl, pal.sidebar_bg, pal.text_primary);
                                        if let Some(is_reg) = fp.registered_default_app {
                                            if is_reg {
                                                paint_badge(ui, "Kayıtlı", ok_bg, ok_fg);
                                            } else {
                                                paint_badge(
                                                    ui,
                                                    "Kayıtlı Değil",
                                                    pal.sidebar_bg,
                                                    pal.text_muted,
                                                );
                                            }
                                        } else {
                                            paint_badge(
                                                ui,
                                                "Başlatıcı",
                                                pal.sidebar_bg,
                                                pal.text_muted,
                                            );
                                        }
                                    });
                                });
                        }
                    });
                    ui.add_space(6.0);
                }

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(8.0);

                // Temizlenebilir Önbellek Satırı
                let cache_bytes = self.system_health.cache_scan.total_bytes;
                let cache_files = self.system_health.cache_scan.file_count;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    let (tr_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_icon(ui.painter(), tr_r.shrink(1.0), Icon::Trash, pal.text_muted);
                    ui.label(
                        egui::RichText::new(format!(
                            "Temizlenebilir Geçici Önbellek: {} ({} dosya)",
                            format_bytes_tr(cache_bytes),
                            cache_files
                        ))
                        .font(bold_font(11.8))
                        .color(pal.text_primary),
                    );
                    if let Some((ref status_txt, is_err)) = self.cache_clean_status {
                        let (bg, fg) = if is_err {
                            (
                                if pal.dark {
                                    Color32::from_rgb(72, 24, 28)
                                } else {
                                    Color32::from_rgb(254, 226, 226)
                                },
                                pal.danger_text(),
                            )
                        } else {
                            (ok_bg, ok_fg)
                        };
                        paint_badge(ui, status_txt, bg, fg);
                    }
                });
                ui.add_space(8.0);
                let install_busy = self.is_any_install_busy();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.add_enabled_ui(!install_busy, |ui| {
                        let btn = fluent_primary_btn_colored(
                            ui,
                            pal.accent,
                            "Geçici Önbelleği Temizle",
                            182.0_f32.min(inner_w),
                        );
                        let btn = if install_busy {
                            btn.on_disabled_hover_text(
                                "Kurulum veya güncelleme sürerken geçici önbellek temizlenemez.",
                            )
                        } else {
                            btn
                        };
                        if btn.clicked() {
                            do_clean_cache = true;
                        }
                    });
                    if fluent_secondary_btn(ui, pal, "Yeniden Tara", 104.0).clicked() {
                        do_rescan = true;
                    }
                });
            });

        self.last_system_health_card_rect = Some(card_resp.response.rect);

        if do_clean_cache {
            self.clean_temp_cache_now();
        } else if do_rescan {
            self.system_health = collect_system_health(&self.apps);
            self.cache_clean_status = Some(("Depolama ve önbellek taraması güncellendi.".into(), false));
        }
    }

    #[allow(dead_code)]
    fn draw_ecosystem_bridge_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let bridge_snapshot = self.grid_bridge.clone();
        let has_snapshot = bridge_snapshot.is_some();
        let session_state = self.bridge_session_state();
        let is_live = has_snapshot && session_state.is_live();

        // Canlı oturum: yeşil vurgu; önceki oturum anlık görüntüsü: yumuşak kehribar vurgu
        let (amber_border, amber_badge_bg, amber_badge_fg) = if pal.dark {
            (
                Color32::from_rgb(204, 148, 52),
                Color32::from_rgb(56, 42, 18),
                Color32::from_rgb(251, 191, 74),
            )
        } else {
            (
                Color32::from_rgb(196, 132, 32),
                Color32::from_rgb(254, 243, 214),
                Color32::from_rgb(146, 82, 10),
            )
        };
        let (live_badge_bg, live_badge_fg) = if pal.dark {
            (Color32::from_rgb(24, 52, 38), pal.success_text())
        } else {
            (Color32::from_rgb(228, 246, 235), pal.success_text())
        };

        let border_col = if is_live {
            pal.grid_green_bright
        } else if has_snapshot {
            amber_border
        } else {
            pal.border
        };
        let icon_col = if is_live {
            pal.grid_green_bright
        } else if has_snapshot {
            amber_badge_fg
        } else {
            pal.accent_bright
        };

        let mut launch_write = false;
        let mut launch_press = false;
        let mut open_source: Option<PathBuf> = None;
        let mut clear_bridge = false;
        let mut preview_rect_out: Option<Rect> = None;
        let mut clear_btn_rect_out: Option<Rect> = None;
        let mut status_badge_out: Option<String> = None;

        let card_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(
                if has_snapshot { 1.2_f32 } else { 1.0_f32 },
                border_col,
            ))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 11))
            .show(ui, |ui| {
                let inner_w = (avail_w - 30.0).max(200.0);
                ui.set_width(inner_w);

                // Üst başlık + ekosistem akış hapları + canlı/anlık görüntü durum rozeti
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                    let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_icon(ui.painter(), ic_r.shrink(1.0), Icon::Bridge, icon_col);
                    ui.label(
                        egui::RichText::new("Ekosistem Köprüsü")
                            .font(bold_font(12.8))
                            .color(pal.text_primary),
                    );
                    paint_badge(ui, "AnvilGrid", pal.grid_green, readable_on(pal.grid_green));
                    ui.label(
                        egui::RichText::new("→")
                            .font(bold_font(11.0))
                            .color(pal.text_muted),
                    );
                    paint_badge(ui, "AnvilWrite", pal.write_blue, readable_on(pal.write_blue));
                    ui.label(
                        egui::RichText::new("→")
                            .font(bold_font(11.0))
                            .color(pal.text_muted),
                    );
                    paint_badge(
                        ui,
                        "AnvilPress",
                        pal.press_violet,
                        readable_on(pal.press_violet),
                    );

                    if has_snapshot {
                        let badge_label = session_state.badge_label_tr();
                        let (bg, fg) = if is_live {
                            (live_badge_bg, live_badge_fg)
                        } else {
                            (amber_badge_bg, amber_badge_fg)
                        };
                        paint_badge(ui, badge_label, bg, fg);
                        status_badge_out = Some(badge_label.to_string());
                    }
                });

                ui.add_space(6.0);

                if let Some(ref br) = bridge_snapshot {
                    // Canlı oturum vs önceki oturum açıklaması
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(session_state.description_tr())
                                .font(regular_font(10.8))
                                .color(if is_live {
                                    pal.text_muted
                                } else {
                                    amber_badge_fg
                                }),
                        )
                        .wrap(),
                    );
                    ui.add_space(5.0);

                    // 1. Kaynak dosya adı, 2. Sayfa & hücre aralığı + boyut, 3. Kayıt zamanı
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        let src_lbl = ui.label(
                            egui::RichText::new(truncate_ellipsis(&br.source_file_name, 38))
                                .font(bold_font(11.5))
                                .color(pal.text_primary),
                        );
                        if let Some(ref sp) = br.source_path {
                            src_lbl.on_hover_text(sp.display().to_string());
                        }
                        let qrange = br.qualified_range();
                        if !qrange.is_empty() {
                            paint_badge(ui, &qrange, pal.sidebar_bg, pal.accent_text());
                        }
                        if br.row_count > 0 || br.col_count > 0 {
                            paint_badge(
                                ui,
                                &format!("{} (satır × sütun)", br.dimensions_tr()),
                                pal.sidebar_bg,
                                pal.text_primary,
                            );
                        }
                        if let Some(ts) = br.formatted_updated_at() {
                            paint_badge(
                                ui,
                                &format!("Kayıt: {}", ts),
                                pal.sidebar_bg,
                                pal.text_muted,
                            );
                        }
                    });

                    // 4. Kompakt değer önizleme şeridi (ilk en fazla 3 satır × 3 sütun)
                    if !br.preview_rows.is_empty() {
                        ui.add_space(6.0);
                        let vis_cols = br.preview_col_count().max(1);
                        let prev_resp = Frame::new()
                            .fill(pal.input_bg)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(8, 6))
                            .show(ui, |ui| {
                                let table_w = (inner_w - 18.0).max(160.0);
                                ui.set_width(table_w);

                                let cap = if br.row_count > br.preview_rows.len()
                                    || br.col_count > vis_cols
                                {
                                    format!(
                                        "Değer Önizlemesi (ilk {} × {} / toplam {})",
                                        br.preview_rows.len(),
                                        vis_cols,
                                        br.dimensions_tr()
                                    )
                                } else {
                                    format!(
                                        "Değer Önizlemesi ({} × {})",
                                        br.preview_rows.len(),
                                        vis_cols
                                    )
                                };
                                ui.label(
                                    egui::RichText::new(cap)
                                        .font(bold_font(10.0))
                                        .color(pal.text_muted),
                                );
                                ui.add_space(3.0);

                                let row_h = 20.0_f32;
                                let total_h = row_h * br.preview_rows.len() as f32;
                                let (grid_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(table_w, total_h),
                                    Sense::hover(),
                                );
                                let col_w = (grid_rect.width() / vis_cols as f32).max(40.0);
                                let max_chars = ((col_w - 10.0) / 6.2).floor().max(4.0) as usize;
                                let painter = ui.painter();

                                for (r_idx, row) in br.preview_rows.iter().enumerate() {
                                    let y0 = grid_rect.min.y + r_idx as f32 * row_h;
                                    let row_rect = Rect::from_min_size(
                                        Pos2::new(grid_rect.min.x, y0),
                                        Vec2::new(grid_rect.width(), row_h),
                                    );
                                    let row_bg = if r_idx == 0 {
                                        pal.card_bg
                                    } else if r_idx % 2 == 1 {
                                        pal.input_bg
                                    } else {
                                        pal.sidebar_bg
                                    };
                                    painter.rect_filled(row_rect, CornerRadius::ZERO, row_bg);

                                    for c_idx in 0..vis_cols {
                                        let x0 = grid_rect.min.x + c_idx as f32 * col_w;
                                        let w = if c_idx + 1 == vis_cols {
                                            (grid_rect.max.x - x0).max(1.0)
                                        } else {
                                            col_w
                                        };
                                        let cell_rect = Rect::from_min_size(
                                            Pos2::new(x0, y0),
                                            Vec2::new(w, row_h),
                                        );
                                        let val = row
                                            .get(c_idx)
                                            .map(String::as_str)
                                            .unwrap_or("");
                                        let disp = if val.is_empty() {
                                            "—".to_string()
                                        } else {
                                            truncate_ellipsis(val, max_chars)
                                        };
                                        let font = if r_idx == 0 {
                                            bold_font(10.2)
                                        } else {
                                            regular_font(10.2)
                                        };
                                        let text_col = if val.is_empty() {
                                            pal.text_muted
                                        } else {
                                            pal.text_primary
                                        };
                                        let clip = cell_rect
                                            .shrink2(Vec2::new(5.0, 1.0))
                                            .intersect(painter.clip_rect());
                                        painter.with_clip_rect(clip).text(
                                            Pos2::new(clip.min.x, cell_rect.center().y),
                                            Align2::LEFT_CENTER,
                                            disp,
                                            font,
                                            text_col,
                                        );

                                        if c_idx > 0 {
                                            painter.line_segment(
                                                [
                                                    Pos2::new(x0, y0),
                                                    Pos2::new(x0, y0 + row_h),
                                                ],
                                                Stroke::new(1.0_f32, pal.divider),
                                            );
                                        }
                                    }

                                    if r_idx > 0 {
                                        painter.line_segment(
                                            [
                                                Pos2::new(grid_rect.min.x, y0),
                                                Pos2::new(grid_rect.max.x, y0),
                                            ],
                                            Stroke::new(1.0_f32, pal.divider),
                                        );
                                    }
                                }
                                painter.rect_stroke(
                                    grid_rect,
                                    CornerRadius::same(4),
                                    Stroke::new(1.0_f32, pal.divider),
                                    egui::StrokeKind::Inside,
                                );
                            });
                        preview_rect_out = Some(prev_resp.response.rect);
                    }
                } else {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "AnvilGrid'de kopyaladığınız tablo aralığı burada özetlenir; tek tıkla AnvilWrite'a yapıştırıp AnvilPress'te PDF'e dönüştürebilirsiniz.",
                            )
                            .font(regular_font(11.0))
                            .color(pal.text_muted),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    if fluent_primary_btn_colored(ui, pal.write_blue, "AnvilWrite'ı Aç", 124.0)
                        .clicked()
                    {
                        launch_write = true;
                    }
                    if fluent_primary_btn_colored(
                        ui,
                        pal.press_violet,
                        "AnvilPress'te PDF Dönüştür",
                        182.0,
                    )
                    .clicked()
                    {
                        launch_press = true;
                    }
                    if let Some(ref br) = bridge_snapshot {
                        if br.source_exists() {
                            if let Some(ref sp) = br.source_path {
                                if fluent_secondary_btn(ui, pal, "Kaynak Tabloyu Aç", 132.0)
                                    .clicked()
                                {
                                    open_source = Some(sp.clone());
                                }
                            }
                        }

                        // 5. Tek tıkla "Köprüyü Temizle" düğmesi (ikon + etiket, PointingHand)
                        let clear_lbl = "Köprüyü Temizle";
                        let font = regular_font(12.0);
                        let galley = ui.painter().layout_no_wrap(
                            clear_lbl.to_string(),
                            font.clone(),
                            pal.text_primary,
                        );
                        let btn_w = (galley.size().x + 38.0).max(128.0);
                        let (btn_r, btn_resp) =
                            ui.allocate_exact_size(Vec2::new(btn_w, 30.0), Sense::click());
                        if btn_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let fill = if btn_resp.hovered() {
                            pal.btn_hover_bg
                        } else {
                            pal.input_bg
                        };
                        let stroke_col = if btn_resp.hovered() {
                            pal.danger_text()
                        } else {
                            pal.border
                        };
                        let fg_col = if btn_resp.hovered() {
                            pal.danger_text()
                        } else {
                            pal.text_primary
                        };
                        ui.painter()
                            .rect_filled(btn_r, CornerRadius::same(8), fill);
                        ui.painter().rect_stroke(
                            btn_r,
                            CornerRadius::same(8),
                            Stroke::new(1.0_f32, stroke_col),
                            egui::StrokeKind::Inside,
                        );
                        let ic_rect = Rect::from_center_size(
                            Pos2::new(btn_r.min.x + 15.0, btn_r.center().y),
                            Vec2::splat(13.0),
                        );
                        paint_icon(ui.painter(), ic_rect, Icon::Trash, fg_col);
                        ui.painter().text(
                            Pos2::new(btn_r.min.x + 26.0, btn_r.center().y),
                            Align2::LEFT_CENTER,
                            clear_lbl,
                            font,
                            fg_col,
                        );
                        clear_btn_rect_out = Some(btn_r);
                        if btn_resp
                            .on_hover_text(
                                "Kayıtlı köprü tablosu anlık görüntüsünü (bridge_last_table.json) temizler",
                            )
                            .clicked()
                        {
                            clear_bridge = true;
                        }
                    }
                });
            });

        self.last_bridge_card_rect = Some(card_resp.response.rect);
        self.last_bridge_preview_rect = preview_rect_out;
        self.last_bridge_clear_btn_rect = clear_btn_rect_out;
        self.last_bridge_status_badge_text = status_badge_out;

        if clear_bridge {
            self.clear_ecosystem_bridge();
        } else if launch_write {
            self.launch_app_by_id(ctx, AppId::AnvilWrite, None);
        } else if launch_press {
            self.launch_app_by_id(ctx, AppId::AnvilPress, None);
        } else if let Some(src) = open_source {
            self.open_file_routed(ctx, &src);
        }
    }

    fn draw_feedback_modal(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let screen = ctx.screen_rect();
        let mut close_requested = false;
        let mut action_open_github = false;
        let mut action_copy_md = false;
        let mut action_save_md = false;

        // Yarı saydam arka plan perdesi
        egui::Area::new(Id::new("anvilforge_feedback_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(10, 14, 22, if pal.dark { 165 } else { 105 }),
                );
                if bg_resp.clicked() {
                    close_requested = true;
                }
            });

        let modal_w = (screen.width() - 36.0).clamp(340.0, 580.0);
        let body_max_h = (screen.height() - 160.0).clamp(180.0, 400.0);
        let top_y = if screen.height() < 600.0 { 16.0 } else { 42.0 };
        let modal_pos = Pos2::new((screen.center().x - modal_w * 0.5).max(16.0), top_y);

        let diag = self.collect_system_diagnostics();

        let area_resp = egui::Area::new(Id::new("anvilforge_feedback_modal"))
            .order(Order::Foreground)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.2_f32, pal.accent_bright))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        let inner_w = (modal_w - 28.0).max(280.0);
                        ui.set_width(inner_w);

                        // Başlık satırı
                        ui.horizontal(|ui| {
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            paint_icon(
                                ui.painter(),
                                ic_r.shrink(1.5),
                                Icon::Bug,
                                pal.accent_bright,
                            );
                            ui.label(
                                egui::RichText::new("Sorun Bildir / Geri Bildirim")
                                    .font(bold_font(15.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (cr, cresp) = ui
                                        .allocate_exact_size(Vec2::splat(24.0), Sense::click());
                                    if cresp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        ui.painter().rect_filled(
                                            cr,
                                            CornerRadius::same(5),
                                            pal.btn_hover_bg,
                                        );
                                    }
                                    paint_icon(
                                        ui.painter(),
                                        cr.shrink(5.5),
                                        Icon::Close,
                                        pal.text_muted,
                                    );
                                    if cresp.on_hover_text("Kapat (Esc)").clicked() {
                                        close_requested = true;
                                    }
                                },
                            );
                        });

                        ui.add_space(6.0);
                        let div_y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.cursor().min.x, div_y),
                                Pos2::new(ui.cursor().min.x + inner_w, div_y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                        ui.add_space(8.0);

                        egui::ScrollArea::vertical()
                            .id_salt("anvilforge_feedback_scroll")
                            .max_height(body_max_h)
                            .show(ui, |ui| {
                                let form_w = (inner_w - 10.0).max(240.0);
                                ui.set_width(form_w);

                                // 1. Hedef Uygulama Seçici Pills
                                ui.label(
                                    egui::RichText::new("Hedef Uygulama")
                                        .font(bold_font(11.5))
                                        .color(pal.text_primary),
                                );
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    for &app_opt in FeedbackTargetApp::ALL {
                                        let active = self.feedback_draft.target_app == app_opt;
                                        let app_col = match app_opt {
                                            FeedbackTargetApp::AnvilForge => pal.accent,
                                            FeedbackTargetApp::AnvilGrid => pal.grid_green,
                                            FeedbackTargetApp::AnvilWrite => pal.write_blue,
                                            FeedbackTargetApp::AnvilPress => pal.press_violet,
                                        };
                                        let btn = egui::Button::new(
                                            egui::RichText::new(app_opt.name())
                                                .font(if active {
                                                    bold_font(11.5)
                                                } else {
                                                    regular_font(11.5)
                                                })
                                                .color(if active {
                                                    readable_on(app_col)
                                                } else {
                                                    pal.text_primary
                                                }),
                                        )
                                        .fill(if active { app_col } else { pal.input_bg })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if active { app_col } else { pal.border },
                                        ))
                                        .corner_radius(CornerRadius::same(14));
                                        let r = ui.add(btn);
                                        if r.hovered() {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        if r.clicked() {
                                            self.feedback_draft.target_app = app_opt;
                                        }
                                    }
                                });

                                ui.add_space(8.0);

                                // 2. Kategori Seçici Pills
                                ui.label(
                                    egui::RichText::new("Kategori")
                                        .font(bold_font(11.5))
                                        .color(pal.text_primary),
                                );
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                    for &cat in FeedbackCategory::ALL {
                                        let active = self.feedback_draft.category == cat;
                                        let btn = egui::Button::new(
                                            egui::RichText::new(cat.label_tr())
                                                .font(if active {
                                                    bold_font(11.2)
                                                } else {
                                                    regular_font(11.2)
                                                })
                                                .color(if active {
                                                    readable_on(pal.accent)
                                                } else {
                                                    pal.text_primary
                                                }),
                                        )
                                        .fill(if active { pal.accent } else { pal.input_bg })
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
                                            self.feedback_draft.category = cat;
                                        }
                                    }
                                });

                                ui.add_space(8.0);

                                // 3. Başlık
                                ui.label(
                                    egui::RichText::new("Başlık")
                                        .font(bold_font(11.5))
                                        .color(pal.text_primary),
                                );
                                ui.add_space(3.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.feedback_draft.title)
                                        .desired_width(form_w)
                                        .hint_text("Kısa ve açıklayıcı bir özet yazın..."),
                                );

                                ui.add_space(8.0);

                                // 4. Açıklama / Adımlar
                                ui.label(
                                    egui::RichText::new("Açıklama / Adımlar")
                                        .font(bold_font(11.5))
                                        .color(pal.text_primary),
                                );
                                ui.add_space(3.0);
                                let rows = if screen.height() < 600.0 { 3 } else { 5 };
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.feedback_draft.description)
                                        .desired_width(form_w)
                                        .desired_rows(rows)
                                        .hint_text(
                                            "Karşılaştığınız durumu, adımları veya önerinizi detaylıca yazın...",
                                        ),
                                );

                                ui.add_space(8.0);

                                // 5. Sistem & Sürüm Bilgileri Onay Kutusu
                                let cb = ui.checkbox(
                                    &mut self.feedback_draft.include_system_info,
                                    "Tüm Anvil sürüm & sistem bilgilerini ekle",
                                );
                                if cb.hovered() {
                                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if self.feedback_draft.include_system_info {
                                    ui.add_space(4.0);
                                    Frame::new()
                                        .fill(pal.input_bg)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(9, 6))
                                        .show(ui, |ui| {
                                            ui.set_width((form_w - 20.0).max(200.0));
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(format!(
                                                        "AnvilForge v{} · Grid: {} · Write: {} · Press: {}\n{} · RAM: {} MB · Tema: {} · multisampling={}",
                                                        diag.forge_version,
                                                        diag.grid_version,
                                                        diag.write_version,
                                                        diag.press_version,
                                                        diag.os_info,
                                                        diag.ram_mb,
                                                        diag.active_theme,
                                                        diag.gpu_multisampling,
                                                    ))
                                                    .font(regular_font(10.0))
                                                    .color(pal.text_muted),
                                                )
                                                .wrap(),
                                            );
                                        });
                                }

                                if let Some((ref notice, is_err)) =
                                    self.feedback_draft.inline_notice
                                {
                                    ui.add_space(8.0);
                                    let (nbg, nfg) = if is_err {
                                        (
                                            if pal.dark {
                                                Color32::from_rgb(72, 24, 28)
                                            } else {
                                                Color32::from_rgb(254, 226, 226)
                                            },
                                            pal.danger_text(),
                                        )
                                    } else {
                                        (
                                            if pal.dark {
                                                Color32::from_rgb(24, 52, 38)
                                            } else {
                                                Color32::from_rgb(228, 246, 235)
                                            },
                                            pal.success_text(),
                                        )
                                    };
                                    Frame::new()
                                        .fill(nbg)
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(9, 5))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(notice)
                                                    .font(bold_font(11.0))
                                                    .color(nfg),
                                            );
                                        });
                                }
                            });

                        ui.add_space(8.0);
                        let foot_y = ui.cursor().min.y;
                        ui.painter().line_segment(
                            [
                                Pos2::new(ui.cursor().min.x, foot_y),
                                Pos2::new(ui.cursor().min.x + inner_w, foot_y),
                            ],
                            Stroke::new(1.0_f32, pal.divider),
                        );
                        ui.add_space(8.0);

                        // 3 Eylem Düğmesi
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            if fluent_primary_btn_colored(
                                ui,
                                pal.accent,
                                "GitHub'da Sorun Aç",
                                146.0,
                            )
                            .clicked()
                            {
                                action_open_github = true;
                            }
                            if fluent_secondary_btn(ui, pal, "Raporu Kopyala", 122.0).clicked() {
                                action_copy_md = true;
                            }
                            if fluent_secondary_btn(ui, pal, "Dosyaya Kaydet (.md)", 148.0)
                                .clicked()
                            {
                                action_save_md = true;
                            }
                        });
                    });
            });

        self.last_feedback_modal_rect = Some(area_resp.response.rect);

        if action_open_github {
            let url = build_github_issue_url(&self.feedback_draft, Some(&diag));
            match open_external_url(&url) {
                Ok(()) => {
                    let msg = format!(
                        "{} GitHub sorun sayfası tarayıcıda açıldı.",
                        self.feedback_draft.target_app.name()
                    );
                    self.feedback_draft.inline_notice = Some((msg.clone(), false));
                    self.status_banner = Some((msg, false));
                }
                Err(e) => {
                    self.feedback_draft.inline_notice = Some((e.clone(), true));
                    self.status_banner = Some((e, true));
                }
            }
        } else if action_copy_md {
            let md = build_feedback_markdown(&self.feedback_draft, Some(&diag));
            ctx.copy_text(md);
            let msg = "Markdown geri bildirim raporu panoya kopyalandı.".to_string();
            self.feedback_draft.inline_notice = Some((msg.clone(), false));
            self.status_banner = Some((msg, false));
        } else if action_save_md {
            let md = build_feedback_markdown(&self.feedback_draft, Some(&diag));
            let default_name = format!(
                "{}-geri-bildirim.md",
                self.feedback_draft.target_app.name().to_ascii_lowercase()
            );
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Geri Bildirim Raporunu Kaydet")
                .set_file_name(default_name)
                .add_filter("Markdown Belgesi (*.md)", &["md"])
                .save_file()
            {
                match std::fs::write(&path, md) {
                    Ok(()) => {
                        let msg = format!("Rapor kaydedildi: {}", path.display());
                        self.feedback_draft.inline_notice = Some((msg.clone(), false));
                        self.status_banner = Some((msg, false));
                    }
                    Err(e) => {
                        let msg = format!("Rapor dosyası yazılamadı: {}", e);
                        self.feedback_draft.inline_notice = Some((msg.clone(), true));
                        self.status_banner = Some((msg, true));
                    }
                }
            }
        }

        if close_requested {
            self.feedback_draft.open = false;
        }
    }

    fn draw_drop_overlay(&self, ctx: &egui::Context, pal: &ForgePalette) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let first_path = hovered.first().and_then(|f| f.path.as_deref());
        let is_dir = first_path.map(Path::is_dir).unwrap_or(false);
        let is_img = first_path.map(is_previewable_image_path).unwrap_or(false);
        let target = first_path.and_then(route_file_to_app);
        let (box_bg, label) = if is_dir {
            (pal.accent, "Çalışma alanı olarak sabitlemek veya açmak için bırakın")
        } else if is_img {
            (pal.press_violet, "Görsel · Çözünürlük önizlemesi ve dönüştürme için bırakın")
        } else {
            match target {
                Some(AppId::AnvilGrid) => (pal.grid_green, "AnvilGrid · Aç, dönüştür veya önizle"),
                Some(AppId::AnvilWrite) => (pal.write_blue, "AnvilWrite · Aç, dönüştür veya önizle"),
                Some(AppId::AnvilPress) => (pal.press_violet, "AnvilPress · Aç, dönüştür veya önizle"),
                None => (pal.accent, "Dosyayı veya klasörü buraya bırakın"),
            }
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
        let box_w = (screen.width() - 48.0).clamp(260.0, 420.0);
        let box_r = Rect::from_center_size(screen.center(), Vec2::new(box_w, 88.0));
        let fg = readable_on(box_bg);
        painter.rect_filled(box_r, CornerRadius::same(12), box_bg);
        painter.rect_stroke(
            box_r,
            CornerRadius::same(12),
            Stroke::new(1.5_f32, fg),
            egui::StrokeKind::Inside,
        );
        painter.text(
            box_r.center(),
            Align2::CENTER_CENTER,
            label,
            bold_font(13.5),
            fg,
        );
    }

    pub fn handle_dropped_paths(&mut self, ctx: &egui::Context, dropped: Vec<PathBuf>) {
        if dropped.is_empty() {
            return;
        }
        if dropped.len() == 1 {
            let p = dropped.into_iter().next().unwrap_or_default();
            if p.is_dir() {
                self.drop_action_pill = Some(DroppedItemKind::Folder(p));
                return;
            }
            if p.is_file() {
                if let Some(app) = route_file_to_app(&p) {
                    self.drop_action_pill = Some(DroppedItemKind::SupportedFile { path: p, app });
                    return;
                }
                if is_previewable_image_path(&p) {
                    if self.active_workspace_folder.is_none()
                        && !matches!(self.active_tab, NavTab::Home | NavTab::Recent)
                    {
                        self.active_tab = NavTab::Home;
                    }
                    self.select_file_for_preview_async(ctx, p);
                    return;
                }
            }
            self.open_file_routed(ctx, &p);
            return;
        }

        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        for p in dropped {
            if p.is_dir() {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }

        if files.is_empty() {
            if let Some(first_dir) = dirs.into_iter().next() {
                self.drop_action_pill = Some(DroppedItemKind::Folder(first_dir));
            }
            return;
        }

        let total_files = files.len();
        let mut opened_files = 0usize;
        let mut skipped_files = 0usize;
        for p in files.into_iter().take(5) {
            if p.is_file() && route_file_to_app(&p).is_some() {
                self.open_file_routed(ctx, &p);
                opened_files += 1;
            } else {
                skipped_files += 1;
            }
        }

        let skipped_dirs = dirs.len();
        if opened_files == 0 && (skipped_files > 0 || skipped_dirs > 0) {
            self.status_banner = Some((
                "Bırakılan öğeler arasında açılabilir desteklenen belge bulunamadı.".to_string(),
                true,
            ));
        } else if total_files > 5 || skipped_dirs > 0 || skipped_files > 0 {
            let mut notes: Vec<String> = vec![format!("{} dosya işlendi", opened_files)];
            if total_files > 5 {
                notes.push(format!(
                    "güvenlik için toplam {} dosyadan ilk 5'i alındı",
                    total_files
                ));
            }
            if skipped_dirs > 0 {
                notes.push(format!(
                    "{} klasör atlandı (tek tek bırakarak sabitleyebilirsiniz)",
                    skipped_dirs
                ));
            }
            if skipped_files > 0 {
                notes.push(format!(
                    "{} desteklenmeyen/eksik dosya atlandı",
                    skipped_files
                ));
            }
            self.status_banner = Some((notes.join(" · "), false));
        }
    }

    pub fn should_show_release_notes_drawer(&self) -> bool {
        self.release_notes_open
            && (self.release_notes_data.is_some() || self.release_notes_loading)
            && self.active_workspace_folder.is_none()
            && matches!(self.active_tab, NavTab::Apps | NavTab::Settings)
    }

    pub fn open_release_notes_drawer(&mut self, ctx: &egui::Context, target: UpdateTarget) {
        self.release_notes_generation = self.release_notes_generation.wrapping_add(1);
        let gen = self.release_notes_generation;
        self.release_notes_target = Some(target);
        self.release_notes_open = true;

        let (fallback_ver, fallback_url) = match target {
            UpdateTarget::Forge => (
                self.forge_latest
                    .as_ref()
                    .map(|r| r.version.clone())
                    .or_else(|| Some(CURRENT_VERSION.to_string())),
                self.forge_latest.as_ref().map(|r| r.html_url.clone()),
            ),
            UpdateTarget::App(id) => self
                .app_entry(id)
                .map(|e| (e.latest_version.clone(), e.latest_html_url.clone()))
                .unwrap_or((None, None)),
        };

        if cfg!(test) {
            self.release_notes_data = Some(build_offline_release_notes(
                target,
                fallback_ver.as_deref(),
                fallback_url.as_deref(),
                "test ortamı",
            ));
            self.release_notes_loading = false;
            return;
        }

        self.release_notes_loading = true;
        self.release_notes_data = None;
        fetch_release_notes_async(
            gen,
            target,
            fallback_ver,
            fallback_url,
            self.bg_tx.clone(),
            ctx.clone(),
        );
    }

    fn draw_right_release_notes_drawer(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let panel_resp = egui::SidePanel::right("anvilforge_release_notes_drawer")
            .resizable(false)
            .exact_width(330.0)
            .frame(
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("anvilforge_release_notes_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let safe_w = (ui.available_width() - 8.0).max(200.0);
                        ui.set_max_width(safe_w);
                        self.draw_release_notes_body(ui, ctx, pal);
                    });
            });
        self.last_release_notes_drawer_rect = Some(panel_resp.response.rect);
    }

    fn draw_inline_release_notes_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        pal: &ForgePalette,
    ) {
        let avail_w = ui.available_width().max(240.0);
        let card_resp = Frame::new()
            .fill(pal.card_bg)
            .stroke(Stroke::new(1.2_f32, pal.accent_bright))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                let inner_w = (avail_w - 30.0).max(200.0);
                ui.set_width(inner_w);
                self.draw_release_notes_body(ui, ctx, pal);
            });
        self.last_release_notes_drawer_rect = Some(card_resp.response.rect);
    }

    fn draw_release_notes_body(&mut self, ui: &mut Ui, ctx: &egui::Context, pal: &ForgePalette) {
        let Some(target) = self.release_notes_target else {
            return;
        };
        let avail_w = ui.available_width().max(180.0);
        let brand = match target {
            UpdateTarget::Forge => pal.accent,
            UpdateTarget::App(AppId::AnvilGrid) => pal.grid_green,
            UpdateTarget::App(AppId::AnvilWrite) => pal.write_blue,
            UpdateTarget::App(AppId::AnvilPress) => pal.press_violet,
        };

        let mut close_clicked = false;
        let mut refresh_clicked = false;
        let mut install_clicked = false;
        let mut open_browser_url: Option<String> = None;

        ui.horizontal(|ui| {
            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            paint_icon(ui.painter(), ic_r.shrink(1.0), Icon::ReleaseNotes, brand);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("{} · Sürüm Notları", target.display_name()))
                        .font(bold_font(12.8))
                        .color(pal.text_primary),
                )
                .truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                if cresp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    ui.painter()
                        .rect_filled(cr, CornerRadius::same(5), pal.btn_hover_bg);
                }
                paint_icon(ui.painter(), cr.shrink(5.5), Icon::Close, pal.text_muted);
                if cresp.on_hover_text("Sürüm notlarını kapat (Esc)").clicked() {
                    close_clicked = true;
                }
            });
        });

        ui.add_space(6.0);
        let installed_ver = match target {
            UpdateTarget::Forge => Some(CURRENT_VERSION.to_string()),
            UpdateTarget::App(id) => self
                .app_entry(id)
                .and_then(|e| e.installed.as_ref())
                .and_then(|i| i.version.clone()),
        };

        if self.release_notes_loading {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("GitHub Releases değişiklik günlüğü yükleniyor...")
                    .font(regular_font(11.2))
                    .color(pal.text_muted),
            );
        } else if let Some(notes) = self.release_notes_data.clone() {
            // Sürüm karşılaştırma şeridi
            let has_upd = match installed_ver.as_deref() {
                Some(cur) => is_newer_version(cur, &notes.latest_version),
                None => false,
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                let cur_lbl = match installed_ver.as_deref() {
                    Some(v) => format!("Kurulu: v{}", v),
                    None => "Kurulu Değil".to_string(),
                };
                paint_badge(ui, &cur_lbl, pal.sidebar_bg, pal.text_primary);
                ui.label(
                    egui::RichText::new("→")
                        .font(bold_font(11.0))
                        .color(pal.text_muted),
                );
                paint_badge(ui, &notes.tag_name, brand, readable_on(brand));
                if has_upd {
                    paint_badge(ui, "Güncelleme Hazır", pal.accent, readable_on(pal.accent));
                } else if installed_ver.is_some() && !notes.is_offline_fallback {
                    let ok_bg = if pal.dark {
                        Color32::from_rgb(24, 52, 38)
                    } else {
                        Color32::from_rgb(228, 246, 235)
                    };
                    paint_badge(ui, "Güncel", ok_bg, pal.success_text());
                }
                if notes.is_offline_fallback {
                    paint_badge(ui, "Çevrimdışı Özet", pal.input_bg, pal.text_muted);
                }
            });

            if let Some(ref pub_dt) = notes.published_at {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("Yayın tarihi: {}", pub_dt))
                        .font(regular_font(10.3))
                        .color(pal.text_muted),
                );
            }

            ui.add_space(8.0);
            let blocks = parse_release_notes_markdown(&notes.body_markdown);
            Frame::new()
                .fill(pal.input_bg)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width((avail_w - 22.0).max(160.0));
                    for block in &blocks {
                        match block {
                            ReleaseNoteBlock::Heading { level, text } => {
                                ui.add_space(4.0);
                                let sz = match level {
                                    1 => 13.0,
                                    2 => 12.0,
                                    _ => 11.3,
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(text)
                                            .font(bold_font(sz))
                                            .color(pal.accent_text()),
                                    )
                                    .wrap(),
                                );
                            }
                            ReleaseNoteBlock::Bullet(text) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("• {}", text))
                                            .font(regular_font(10.8))
                                            .color(pal.text_primary),
                                    )
                                    .wrap(),
                                );
                            }
                            ReleaseNoteBlock::Paragraph(text) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(text)
                                            .font(regular_font(10.8))
                                            .color(pal.text_muted),
                                    )
                                    .wrap(),
                                );
                            }
                            ReleaseNoteBlock::Divider => {
                                ui.add_space(3.0);
                                ui.separator();
                                ui.add_space(3.0);
                            }
                        }
                    }
                });

            ui.add_space(10.0);
            let can_install = has_upd
                || matches!(target, UpdateTarget::App(id) if self.app_entry(id).and_then(|e| e.installed.as_ref()).is_none());
            let busy = self.is_any_install_busy();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                if can_install {
                    ui.add_enabled_ui(!busy, |ui| {
                        let lbl = if has_upd { "Güncelle" } else { "Kur" };
                        if fluent_primary_btn_colored(ui, brand, lbl, 90.0).clicked() {
                            install_clicked = true;
                        }
                    });
                }
                if fluent_secondary_btn(ui, pal, "Yenile", 74.0).clicked() {
                    refresh_clicked = true;
                }
                if fluent_secondary_btn(ui, pal, "Tarayıcıda Aç", 104.0).clicked() {
                    open_browser_url = Some(notes.html_url.clone());
                }
            });
        }

        if close_clicked {
            self.release_notes_open = false;
        } else if refresh_clicked {
            self.open_release_notes_drawer(ctx, target);
        } else if install_clicked {
            self.start_install_or_update(ctx, target);
        } else if let Some(url) = open_browser_url {
            if let Err(e) = open_external_url(&url) {
                self.status_banner = Some((e, true));
            }
        }
    }

    pub fn create_auto_restore_point_now(&mut self, reason_slug: &str, silent: bool) {
        if cfg!(test) {
            return;
        }
        match create_auto_restore_point(reason_slug) {
            Ok(entry) => {
                self.restore_points = list_restore_points();
                self.settings.last_auto_backup_unix = entry.created_unix;
                self.settings.save();
                if !silent {
                    let msg = format!(
                        "Geri dönüş noktası oluşturuldu: {} ({})",
                        entry.reason_label_tr,
                        format_bytes_tr(entry.size_bytes)
                    );
                    self.profile_sync_status = Some((msg.clone(), false));
                    self.status_banner = Some((msg, false));
                }
            }
            Err(e) => {
                if !silent {
                    self.profile_sync_status = Some((e.clone(), true));
                    self.status_banner = Some((e, true));
                }
            }
        }
    }

    pub fn restore_from_restore_point(&mut self, ctx: &egui::Context, archive_path: &Path) {
        self.restore_from_restore_point_in(ctx, archive_path, &ProfileRoots::system());
    }

    pub fn restore_from_restore_point_in(
        &mut self,
        ctx: &egui::Context,
        archive_path: &Path,
        roots: &ProfileRoots,
    ) {
        let preserved = PreservedForgeLocalSettings {
            custom_app_paths: self.settings.custom_app_paths.clone(),
            start_with_windows: is_start_with_windows_enabled(),
        };
        match crate::profile_sync::import_profile_zip_into_with_preserved(
            archive_path,
            roots,
            Some(&preserved),
        ) {
            Ok(rep) => {
                let settings_path = roots
                    .local_app_data
                    .join("AnvilForge")
                    .join("settings.json");
                let mut restored = ForgeSettings::load_from_path(&settings_path);
                restored.custom_app_paths = preserved.custom_app_paths;
                restored.start_with_windows = preserved.start_with_windows;
                self.settings = restored;
                self.drop_action_pill = None;
                self.project_pack_open = false;
                apply_forge_theme(ctx, self.settings.theme);
                self.applied_theme = Some(self.settings.theme);
                self.sync_tray_handle(ctx);
                self.refresh_local_state();
                self.restore_points = crate::profile_sync::list_restore_points_in(roots);
                let msg = format!(
                    "Geri dönüş noktasından yüklendi · {} uygulama · {} dosya",
                    rep.apps_included.len(),
                    rep.files_count
                );
                self.profile_sync_status = Some((msg.clone(), false));
                self.status_banner = Some((msg, false));
            }
            Err(e) => {
                self.profile_sync_status = Some((e.clone(), true));
                self.status_banner = Some((e, true));
            }
        }
    }

    fn draw_project_pack_modal(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let Some(ws_root) = self.active_workspace_folder.clone() else {
            self.project_pack_open = false;
            return;
        };
        let screen = ctx.screen_rect();
        let mut close_req = false;
        let mut create_req = false;

        egui::Area::new(Id::new("anvilforge_pack_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(10, 14, 22, if pal.dark { 155 } else { 95 }),
                );
                if bg_resp.clicked() {
                    close_req = true;
                }
            });

        let modal_w = (screen.width() - 32.0).clamp(280.0, 480.0);
        let modal_x = (screen.center().x - modal_w * 0.5)
            .clamp(screen.min.x + 12.0, (screen.max.x - modal_w - 12.0).max(screen.min.x + 12.0));
        let modal_y = (screen.min.y + 82.0)
            .clamp(screen.min.y + 16.0, (screen.max.y - 310.0).max(screen.min.y + 16.0));
        let modal_pos = Pos2::new(modal_x, modal_y);
        let area_resp = egui::Area::new(Id::new("anvilforge_pack_modal"))
            .order(Order::Foreground)
            .fixed_pos(modal_pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.2_f32, pal.accent_bright))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        let inner_w = (modal_w - 32.0).max(260.0);
                        ui.set_width(inner_w);

                        ui.horizontal(|ui| {
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            paint_icon(
                                ui.painter(),
                                ic_r.shrink(1.5),
                                Icon::Package,
                                pal.accent_bright,
                            );
                            ui.label(
                                egui::RichText::new("Yeni Proje Paketi Oluştur")
                                    .font(bold_font(15.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (cr, cresp) = ui
                                        .allocate_exact_size(Vec2::splat(24.0), Sense::click());
                                    if cresp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        ui.painter().rect_filled(
                                            cr,
                                            CornerRadius::same(5),
                                            pal.btn_hover_bg,
                                        );
                                    }
                                    paint_icon(
                                        ui.painter(),
                                        cr.shrink(5.5),
                                        Icon::Close,
                                        pal.text_muted,
                                    );
                                    if cresp.on_hover_text("Kapat (Esc)").clicked() {
                                        close_req = true;
                                    }
                                },
                            );
                        });

                        ui.add_space(6.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("Hedef konum: {}", ws_root.display()))
                                    .font(regular_font(10.5))
                                    .color(pal.text_muted),
                            )
                            .truncate(),
                        );

                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new("Proje Klasörü Adı")
                                .font(bold_font(11.5))
                                .color(pal.text_primary),
                        );
                        ui.add_space(4.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.project_pack_name)
                                .desired_width(inner_w)
                                .hint_text("Örn: 2026_Q1_Proje"),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            create_req = true;
                        }

                        ui.add_space(8.0);
                        let preview_name = if self.project_pack_name.trim().is_empty() {
                            "Yeni Proje"
                        } else {
                            self.project_pack_name.trim()
                        };
                        Frame::new()
                            .fill(pal.input_bg)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width((inner_w - 22.0).max(200.0));
                                ui.label(
                                    egui::RichText::new("Oluşturulacak Proje İskeleti:")
                                        .font(bold_font(10.5))
                                        .color(pal.text_muted),
                                );
                                ui.add_space(3.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "• {}/{}\n• {}/{}\n• {}/{}/",
                                        preview_name,
                                        PACK_XLSX_NAME,
                                        preview_name,
                                        PACK_DOCX_NAME,
                                        preview_name,
                                        PACK_PDF_SUBDIR
                                    ))
                                    .font(regular_font(10.8))
                                    .color(pal.text_primary),
                                );
                            });

                        ui.add_space(8.0);
                        let cb_ov = ui.checkbox(
                            &mut self.project_pack_overwrite,
                            "Aynı adlı mevcut dosyaların üzerine yaz",
                        );
                        if cb_ov.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }

                        if let Some(ref err) = self.project_pack_error {
                            ui.add_space(6.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(err)
                                        .font(bold_font(10.8))
                                        .color(pal.danger_text()),
                                )
                                .wrap(),
                            );
                        }

                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            if fluent_primary_btn_colored(ui, pal.accent, "Paketi Oluştur", 136.0)
                                .clicked()
                            {
                                create_req = true;
                            }
                            if fluent_secondary_btn(ui, pal, "İptal", 76.0).clicked() {
                                close_req = true;
                            }
                        });
                    });
            });
        self.last_project_pack_modal_rect = Some(area_resp.response.rect);

        if create_req {
            match create_project_pack(&ws_root, &self.project_pack_name, self.project_pack_overwrite)
            {
                Ok(rep) => {
                    self.project_pack_open = false;
                    self.project_pack_overwrite = false;
                    self.project_pack_error = None;
                    self.refresh_pinned_folders_index();
                    self.select_file_for_preview_async(ctx, rep.docx_path.clone());
                    self.status_banner = Some((
                        format!(
                            "'{}' proje paketi oluşturuldu ({}, {}, {}/).",
                            rep.project_name, PACK_XLSX_NAME, PACK_DOCX_NAME, PACK_PDF_SUBDIR
                        ),
                        false,
                    ));
                }
                Err(e) => {
                    self.project_pack_error = Some(e);
                }
            }
        } else if close_req {
            self.project_pack_open = false;
            self.project_pack_overwrite = false;
            self.project_pack_error = None;
        }
    }

    fn draw_drop_action_pill(&mut self, ctx: &egui::Context, pal: &ForgePalette) {
        let Some(item) = self.drop_action_pill.clone() else {
            return;
        };
        let screen = ctx.screen_rect();
        let mut close_req = false;
        let mut act_pin_ws: Option<PathBuf> = None;
        let mut act_open_dir: Option<PathBuf> = None;
        let mut act_open_file: Option<PathBuf> = None;
        let mut act_convert: Option<PathBuf> = None;
        let mut act_preview: Option<PathBuf> = None;

        egui::Area::new(Id::new("anvilforge_drop_pill_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (bg_r, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    bg_r,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(10, 14, 22, if pal.dark { 145 } else { 88 }),
                );
                if bg_resp.clicked() {
                    close_req = true;
                }
            });

        let pill_w = (screen.width() - 32.0).clamp(260.0, 500.0);
        let pill_x = (screen.center().x - pill_w * 0.5)
            .clamp(screen.min.x + 12.0, (screen.max.x - pill_w - 12.0).max(screen.min.x + 12.0));
        let pill_y = (screen.center().y - 84.0)
            .clamp(screen.min.y + 44.0, (screen.max.y - 190.0).max(screen.min.y + 44.0));
        let pill_pos = Pos2::new(pill_x, pill_y);

        let area_resp = egui::Area::new(Id::new("anvilforge_drop_action_pill"))
            .order(Order::Foreground)
            .fixed_pos(pill_pos)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(pal.card_bg)
                    .stroke(Stroke::new(1.3_f32, pal.accent_bright))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(15))
                    .show(ui, |ui| {
                        let inner_w = (pill_w - 30.0).max(240.0);
                        ui.set_width(inner_w);

                        let (icon, title, path_display, accent_col) = match &item {
                            DroppedItemKind::Folder(dir) => (
                                Icon::Folder,
                                folder_display_name(dir),
                                dir.display().to_string(),
                                pal.accent,
                            ),
                            DroppedItemKind::SupportedFile { path, app } => {
                                let name = path
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("Dosya")
                                    .to_string();
                                let col = match app {
                                    AppId::AnvilGrid => pal.grid_green,
                                    AppId::AnvilWrite => pal.write_blue,
                                    AppId::AnvilPress => pal.press_violet,
                                };
                                (Icon::Preview, name, path.display().to_string(), col)
                            }
                        };

                        ui.horizontal(|ui| {
                            let (ic_r, _) =
                                ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                            paint_icon(ui.painter(), ic_r.shrink(1.5), icon, accent_col);
                            ui.label(
                                egui::RichText::new(truncate_ellipsis(&title, 38))
                                    .font(bold_font(14.0))
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (cr, cresp) = ui
                                        .allocate_exact_size(Vec2::splat(24.0), Sense::click());
                                    if cresp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        ui.painter().rect_filled(
                                            cr,
                                            CornerRadius::same(5),
                                            pal.btn_hover_bg,
                                        );
                                    }
                                    paint_icon(
                                        ui.painter(),
                                        cr.shrink(5.5),
                                        Icon::Close,
                                        pal.text_muted,
                                    );
                                    if cresp.on_hover_text("Kapat (Esc)").clicked() {
                                        close_req = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(3.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(path_display)
                                    .font(regular_font(10.5))
                                    .color(pal.text_muted),
                            )
                            .truncate(),
                        );

                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                            match &item {
                                DroppedItemKind::Folder(dir) => {
                                    if fluent_primary_btn_colored(
                                        ui,
                                        pal.accent,
                                        "Çalışma Alanı Olarak Sabitle",
                                        196.0,
                                    )
                                    .clicked()
                                    {
                                        act_pin_ws = Some(dir.clone());
                                    }
                                    if fluent_secondary_btn(ui, pal, "Klasörü Aç", 104.0).clicked()
                                    {
                                        act_open_dir = Some(dir.clone());
                                    }
                                }
                                DroppedItemKind::SupportedFile { path, app } => {
                                    let open_lbl = format!("Uygulamada Aç ({})", app.name());
                                    if fluent_primary_btn_colored(ui, accent_col, &open_lbl, 168.0)
                                        .clicked()
                                    {
                                        act_open_file = Some(path.clone());
                                    }
                                    if fluent_primary_btn_colored(
                                        ui,
                                        pal.press_violet,
                                        "AnvilPress Çarkıyla Dönüştür",
                                        196.0,
                                    )
                                    .clicked()
                                    {
                                        act_convert = Some(path.clone());
                                    }
                                    if fluent_secondary_btn(ui, pal, "Önizle", 82.0).clicked() {
                                        act_preview = Some(path.clone());
                                    }
                                }
                            }
                        });
                    });
            });
        self.last_drop_pill_rect = Some(area_resp.response.rect);

        if let Some(dir) = act_pin_ws {
            self.drop_action_pill = None;
            let _ = self.pin_folder(dir.clone());
            self.open_workspace_folder(dir);
        } else if let Some(dir) = act_open_dir {
            self.drop_action_pill = None;
            if let Err(e) = open_folder(&dir) {
                self.status_banner = Some((e, true));
            }
        } else if let Some(p) = act_open_file {
            self.drop_action_pill = None;
            self.open_file_routed(ctx, &p);
        } else if let Some(p) = act_convert {
            self.drop_action_pill = None;
            self.launch_anvilpress_quick_convert(ctx, &p);
        } else if let Some(p) = act_preview {
            self.drop_action_pill = None;
            if !matches!(self.active_tab, NavTab::Home | NavTab::Recent)
                && self.active_workspace_folder.is_none()
            {
                self.active_tab = NavTab::Recent;
            }
            self.select_file_for_preview_async(ctx, p);
        } else if close_req {
            self.drop_action_pill = None;
        }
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
    pal: &ForgePalette,
    icon: Icon,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.btn_hover_bg);
    }
    let ic_col = if resp.hovered() {
        pal.icon_hover()
    } else {
        pal.icon_stroke
    };
    paint_icon(ui.painter(), rect.shrink(6.0), icon, ic_col);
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
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.active_pill_fill());
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, pal.active_pill_border()),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.btn_hover_bg);
    }

    let ic_col = if selected {
        pal.accent_text()
    } else if hovered {
        pal.icon_hover()
    } else {
        pal.icon_stroke
    };

    if icon_rail {
        let icon_r = Rect::from_center_size(rect.center(), Vec2::splat(17.0));
        paint_icon(ui.painter(), icon_r, icon, ic_col);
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
        paint_icon(ui.painter(), icon_r, icon, ic_col);

        let text_max_x = if badge.is_some() {
            rect.max.x - 36.0
        } else {
            rect.max.x - 8.0
        };
        let clip = ui.painter().with_clip_rect(
            Rect::from_min_max(
                Pos2::new(icon_r.max.x + 8.0, rect.min.y),
                Pos2::new(text_max_x, rect.max.y),
            )
            .intersect(ui.clip_rect()),
        );
        clip.text(
            Pos2::new(icon_r.max.x + 10.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected {
                bold_font(12.2)
            } else {
                regular_font(12.2)
            },
            if selected {
                pal.accent_text()
            } else {
                pal.text_primary
            },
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
