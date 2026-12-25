//! Anvil Forge kalıcı ayarları (`%LOCALAPPDATA%\AnvilForge\settings.json`)
//! ve `AnvilGrid` / `AnvilWrite` ile atomik, alan-korumalı tema eşitleme.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::catalog::{normalize_path_key, AppId};
use crate::theme::ThemeMode;

static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

pub const MAX_RECENT_PALETTE_COMMANDS: usize = 5;
/// Ayar JSON dosyaları için güvenli okuma üst sınırı (4 MB).
pub const MAX_SETTINGS_JSON_BYTES: u64 = 4 * 1024 * 1024;

/// UTF-8 BOM (`\u{FEFF}`) önekini temizler (`serde_json` BOM'lu dosyalarda hata vermesin).
pub(crate) fn strip_utf8_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

fn is_symlink_or_reparse_point(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn read_json_file_safe(path: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Dosya bilgisi okunamadı ({}): {}", path.display(), e))?;
    if is_symlink_or_reparse_point(&meta) {
        return Err(format!(
            "Güvenlik ihlali: ayar dosyası sembolik bağlantı veya NTFS kavşağı içeriyor ({}).",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "Ayar yolu normal bir dosya değil ({}).",
            path.display()
        ));
    }
    if meta.len() > MAX_SETTINGS_JSON_BYTES {
        return Err(format!(
            "Ayar dosyası güvenli boyut sınırını (4 MB) aşıyor ({}).",
            path.display()
        ));
    }
    fs::read_to_string(path)
        .map_err(|e| format!("Okuma hatası ({}): {}", path.display(), e))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForgeSettings {
    pub theme: ThemeMode,
    pub default_font: String,
    pub sync_theme_to_apps: bool,
    pub auto_check_updates: bool,
    pub minimize_on_launch: bool,
    pub start_with_windows: bool,
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub auto_backup_before_update: bool,
    #[serde(default)]
    pub last_auto_backup_unix: u64,
    #[serde(default)]
    pub recent_palette_commands: Vec<String>,
    pub pinned_files: Vec<String>,
    #[serde(default)]
    pub pinned_folders: Vec<PathBuf>,
    pub hidden_recent_files: Vec<String>,
    pub custom_app_paths: HashMap<AppId, PathBuf>,
}

fn default_true() -> bool {
    true
}

impl Default for ForgeSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            default_font: "Calibri".to_string(),
            sync_theme_to_apps: true,
            auto_check_updates: true,
            minimize_on_launch: false,
            start_with_windows: false,
            minimize_to_tray: false,
            auto_backup_before_update: true,
            last_auto_backup_unix: 0,
            recent_palette_commands: Vec::new(),
            pinned_files: Vec::new(),
            pinned_folders: Vec::new(),
            hidden_recent_files: Vec::new(),
            custom_app_paths: HashMap::new(),
        }
    }
}

pub fn local_app_data_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub(crate) fn write_file_atomic(target: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Klasör oluşturulamadı ({}): {}", parent.display(), e))?;
    }
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("settings.json");
    let tmp = target.with_file_name(format!("{}.tmp.{}.{}", base_name, std::process::id(), seq));

    {
        let mut f = fs::File::create(&tmp)
            .map_err(|e| format!("Geçici dosya oluşturulamadı ({}): {}", tmp.display(), e))?;
        if let Err(e) = f.write_all(content.as_bytes()).and_then(|_| f.sync_all()) {
            drop(f);
            let _ = fs::remove_file(&tmp);
            return Err(format!("Geçici dosya yazılamadı ({}): {}", tmp.display(), e));
        }
    }

    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::time::Duration;

        const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
        const ERROR_ACCESS_DENIED: u32 = 5;
        const ERROR_SHARING_VIOLATION: u32 = 32;

        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
            fn GetLastError() -> u32;
        }

        let to_wide_lp = |p: &Path| -> Vec<u16> {
            let raw = p.to_string_lossy();
            let owned: String;
            let eff: &OsStr = if raw.starts_with(r"\\?\") {
                p.as_os_str()
            } else if raw.chars().count() >= 240 {
                let norm = raw.replace('/', "\\");
                if let Some(rest) = norm.strip_prefix(r"\\") {
                    owned = format!(r"\\?\UNC\{}", rest);
                    OsStr::new(&owned)
                } else if norm.len() >= 3
                    && norm.as_bytes()[0].is_ascii_alphabetic()
                    && norm.as_bytes()[1] == b':'
                    && norm.as_bytes()[2] == b'\\'
                {
                    owned = format!(r"\\?\{}", norm);
                    OsStr::new(&owned)
                } else {
                    p.as_os_str()
                }
            } else {
                p.as_os_str()
            };
            eff.encode_wide().chain(std::iter::once(0)).collect()
        };

        let src_w = to_wide_lp(&tmp);
        let dst_w = to_wide_lp(target);
        const BACKOFF_MS: [u64; 3] = [25, 50, 75];

        let mut last_err = 0u32;
        for attempt in 0..4 {
            let ok = unsafe {
                MoveFileExW(
                    src_w.as_ptr(),
                    dst_w.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            last_err = unsafe { GetLastError() };
            if (last_err == ERROR_SHARING_VIOLATION || last_err == ERROR_ACCESS_DENIED)
                && attempt < BACKOFF_MS.len()
            {
                std::thread::sleep(Duration::from_millis(BACKOFF_MS[attempt]));
                continue;
            }
            break;
        }

        let _ = fs::remove_file(&tmp);
        Err(format!(
            "Atomik kayıt başarısız ({}): Win32 hata kodu {}",
            target.display(),
            last_err
        ))
    }

    #[cfg(not(windows))]
    {
        if let Err(rename_err) = fs::rename(&tmp, target) {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "Atomik kayıt başarısız ({}): {}",
                target.display(),
                rename_err
            ));
        }
        Ok(())
    }
}

impl ForgeSettings {
    pub fn config_path() -> PathBuf {
        local_app_data_root().join("AnvilForge").join("settings.json")
    }

    pub fn load() -> Self {
        Self::load_from_path(&Self::config_path())
    }

    pub fn load_from_path(path: &Path) -> Self {
        if let Ok(raw) = read_json_file_safe(path) {
            let clean = strip_utf8_bom(&raw);
            if let Ok(mut parsed) = serde_json::from_str::<Self>(clean) {
                parsed.normalize_hidden_recent_files();
                return parsed;
            }
            if !clean.trim().is_empty() {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let base_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("settings.json");
                let mut bak_path =
                    path.with_file_name(format!("{}.corrupt.{}.bak", base_name, ts));
                if bak_path.exists() {
                    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
                    bak_path = path.with_file_name(format!(
                        "{}.corrupt.{}.{}.bak",
                        base_name, ts, seq
                    ));
                }
                if fs::rename(path, &bak_path).is_err() {
                    let _ = fs::copy(path, &bak_path);
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        let path = Self::config_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = write_file_atomic(&path, &json);
        }
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        let key = normalize_path_key(path);
        self.pinned_files
            .iter()
            .any(|p| normalize_path_key(Path::new(p)) == key)
    }

    pub fn toggle_pin(&mut self, path: &Path) -> bool {
        let key = normalize_path_key(path);
        if let Some(idx) = self
            .pinned_files
            .iter()
            .position(|p| normalize_path_key(Path::new(p)) == key)
        {
            self.pinned_files.remove(idx);
            self.save();
            false
        } else {
            self.pinned_files
                .insert(0, path.to_string_lossy().to_string());
            self.save();
            true
        }
    }

    pub fn normalize_hidden_recent_files(&mut self) {
        let mut seen = std::collections::HashSet::with_capacity(self.hidden_recent_files.len());
        let mut normalized = Vec::with_capacity(self.hidden_recent_files.len());
        for raw in self.hidden_recent_files.drain(..) {
            let key = normalize_path_key(Path::new(&raw));
            if !key.is_empty() && seen.insert(key.clone()) {
                normalized.push(key);
            }
        }
        self.hidden_recent_files = normalized;
    }

    pub fn is_hidden_recent(&self, path: &Path) -> bool {
        let key = normalize_path_key(path);
        !key.is_empty()
            && self
                .hidden_recent_files
                .iter()
                .any(|h| normalize_path_key(Path::new(h)) == key)
    }

    pub fn hide_recent(&mut self, path: &Path) {
        let key = normalize_path_key(path);
        if key.is_empty() {
            return;
        }
        self.pinned_files
            .retain(|p| normalize_path_key(Path::new(p)) != key);
        if !self
            .hidden_recent_files
            .iter()
            .any(|h| normalize_path_key(Path::new(h)) == key)
        {
            self.hidden_recent_files.push(key);
        }
        self.save();
    }

    pub fn hide_many_recent(&mut self, paths: &[PathBuf]) -> usize {
        let mut count = 0usize;
        for path in paths {
            let key = normalize_path_key(path);
            if key.is_empty() {
                continue;
            }
            self.pinned_files
                .retain(|p| normalize_path_key(Path::new(p)) != key);
            if !self
                .hidden_recent_files
                .iter()
                .any(|h| normalize_path_key(Path::new(h)) == key)
            {
                self.hidden_recent_files.push(key);
                count += 1;
            }
        }
        if count > 0 {
            self.save();
        }
        count
    }

    pub fn unhide_recent(&mut self, path: &Path) {
        let key = normalize_path_key(path);
        if key.is_empty() {
            return;
        }
        let before = self.hidden_recent_files.len();
        self.hidden_recent_files
            .retain(|h| normalize_path_key(Path::new(h)) != key);
        if self.hidden_recent_files.len() != before {
            self.save();
        }
    }

    pub fn is_folder_pinned(&self, folder: &Path) -> bool {
        let key = normalize_path_key(folder);
        !key.is_empty()
            && self
                .pinned_folders
                .iter()
                .any(|p| normalize_path_key(p) == key)
    }

    pub fn pin_folder(&mut self, folder: PathBuf) -> bool {
        let key = normalize_path_key(&folder);
        if key.is_empty() || self.is_folder_pinned(&folder) {
            return false;
        }
        self.pinned_folders.push(folder);
        self.save();
        true
    }

    pub fn unpin_folder(&mut self, folder: &Path) -> bool {
        let key = normalize_path_key(folder);
        let before = self.pinned_folders.len();
        self.pinned_folders
            .retain(|p| normalize_path_key(p) != key);
        if self.pinned_folders.len() != before {
            self.save();
            true
        } else {
            false
        }
    }

    pub fn record_recent_palette_command(&mut self, key: String) {
        let clean = key.trim().to_string();
        if clean.is_empty() {
            return;
        }
        self.recent_palette_commands.retain(|k| k != &clean);
        self.recent_palette_commands.insert(0, clean);
        self.recent_palette_commands
            .truncate(MAX_RECENT_PALETTE_COMMANDS);
        self.save();
    }
}

/// Bir hedef uygulamanın `settings.json` dosyasında YALNIZCA `"theme"` anahtarını atomik olarak günceller;
/// UTF-8 BOM'lu veya biçimli JSON dosyalarındaki tüm kardeş alanları (`saved_cell_styles`,
/// `pinned_qat_actions`, `quick_wheel_*` vb.) birebir korur ve bozuk/kilitli/sembolik dosyaları asla ezmez.
pub fn patch_theme_in_json_file(settings_path: &Path, theme: ThemeMode) -> Result<(), String> {
    patch_string_key_in_json_file(settings_path, "theme", theme.serde_name())
}

/// Seçili varsayılan yazı tipini `AnvilWrite` (`default_font`) ve `AnvilGrid` (`default_font_name`)
/// ayar dosyalarına atomik ve alan-korumalı olarak eşitler.
pub fn sync_default_font_to_installed_apps(font_name: &str, installed_ids: &[AppId]) -> usize {
    let root = local_app_data_root();
    let mut synced = 0usize;
    for (id, key) in [
        (AppId::AnvilWrite, "default_font"),
        (AppId::AnvilGrid, "default_font_name"),
    ] {
        let dir = root.join(id.name());
        if !installed_ids.contains(&id) && !dir.exists() {
            continue;
        }
        let path = dir.join("settings.json");
        if patch_string_key_in_json_file(&path, key, font_name).is_ok() {
            synced += 1;
        }
    }
    synced
}

fn patch_string_key_in_json_file(
    settings_path: &Path,
    key: &str,
    value: &str,
) -> Result<(), String> {
    if let Some(parent) = settings_path.parent() {
        if let Ok(pmeta) = fs::symlink_metadata(parent) {
            if is_symlink_or_reparse_point(&pmeta) {
                return Err(format!(
                    "Güvenlik ihlali: ayar klasörü sembolik bağlantı içeriyor ({}).",
                    parent.display()
                ));
            }
        }
    }
    let mut val = if settings_path.exists() {
        let raw = read_json_file_safe(settings_path)?;
        let clean = strip_utf8_bom(&raw);
        if clean.trim().is_empty() {
            serde_json::json!({})
        } else {
            match serde_json::from_str::<serde_json::Value>(clean) {
                Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(map),
                Ok(_) => {
                    return Err(format!(
                        "Ayar dosyası JSON nesnesi değil, veri kaybını önlemek için atlandı: {}",
                        settings_path.display()
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "Ayar dosyası ayrıştırılamadı (koruma amaçlı üzerine yazılmadı): {}",
                        e
                    ));
                }
            }
        }
    } else {
        serde_json::json!({})
    };
    if let Some(obj) = val.as_object_mut() {
        obj.insert(key.to_string(), serde_json::Value::String(value.to_string()));
    }
    let serialized = serde_json::to_string_pretty(&val)
        .map_err(|e| format!("JSON serileştirme hatası: {}", e))?;
    write_file_atomic(settings_path, &serialized)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeSyncReport {
    pub synced: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

/// Seçili temayı kurulu veya veri klasörü mevcut olan `AnvilGrid`, `AnvilWrite` ve `AnvilPress`
/// uygulamalarına eşitler; başarılı ve başarısız uygulama sayılarını ayrıntılı olarak döndürür.
pub fn sync_theme_to_installed_apps_detailed(
    theme: ThemeMode,
    installed_ids: &[AppId],
) -> ThemeSyncReport {
    sync_theme_to_installed_apps_in(&local_app_data_root(), theme, installed_ids)
}

pub fn sync_theme_to_installed_apps_in(
    root: &Path,
    theme: ThemeMode,
    installed_ids: &[AppId],
) -> ThemeSyncReport {
    let mut report = ThemeSyncReport::default();
    for id in [AppId::AnvilGrid, AppId::AnvilWrite, AppId::AnvilPress] {
        let dir = root.join(id.name());
        let is_installed = installed_ids.contains(&id);
        if !is_installed && !dir.exists() {
            continue;
        }
        let path = dir.join("settings.json");
        match patch_theme_in_json_file(&path, theme) {
            Ok(()) => report.synced += 1,
            Err(e) => {
                report.failed += 1;
                if report.first_error.is_none() {
                    report.first_error = Some(format!("{}: {}", id.name(), e));
                }
            }
        }
    }
    report
}

/// Seçili temayı kurulu veya veri klasörü mevcut olan `AnvilGrid`, `AnvilWrite` ve `AnvilPress` uygulamalarına eşitler.
#[allow(dead_code)]
pub fn sync_theme_to_installed_apps(theme: ThemeMode, installed_ids: &[AppId]) -> usize {
    sync_theme_to_installed_apps_detailed(theme, installed_ids).synced
}
