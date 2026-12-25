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

        let src_w: Vec<u16> = tmp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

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
                && attempt < 3
            {
                std::thread::sleep(Duration::from_millis(25));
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
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut parsed) = serde_json::from_str::<Self>(&raw) {
                parsed.normalize_hidden_recent_files();
                return parsed;
            }
            if !raw.trim().is_empty() {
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
/// bozuk/kilitli bir mevcut dosyayı asla sessizce boşaltıp kullanıcı ayarlarını silmez.
pub fn patch_theme_in_json_file(settings_path: &Path, theme: ThemeMode) -> Result<(), String> {
    let mut val = if settings_path.exists() {
        let raw = fs::read_to_string(settings_path)
            .map_err(|e| format!("Okuma hatası ({}): {}", settings_path.display(), e))?;
        if raw.trim().is_empty() {
            serde_json::json!({})
        } else {
            match serde_json::from_str::<serde_json::Value>(&raw) {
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
        obj.insert(
            "theme".to_string(),
            serde_json::Value::String(theme.serde_name().to_string()),
        );
    }

    let serialized = serde_json::to_string_pretty(&val)
        .map_err(|e| format!("JSON serileştirme hatası: {}", e))?;
    write_file_atomic(settings_path, &serialized)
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
    let mut val = if settings_path.exists() {
        let raw = fs::read_to_string(settings_path)
            .map_err(|e| format!("Okuma hatası ({}): {}", settings_path.display(), e))?;
        if raw.trim().is_empty() {
            serde_json::json!({})
        } else {
            match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(map),
                _ => return Err("Ayar dosyası geçerli JSON nesnesi değil.".to_string()),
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

/// Seçili temayı kurulu veya veri klasörü mevcut olan `AnvilGrid`, `AnvilWrite` ve `AnvilPress` uygulamalarına eşitler.
pub fn sync_theme_to_installed_apps(theme: ThemeMode, installed_ids: &[AppId]) -> usize {
    let root = local_app_data_root();
    let mut synced = 0usize;
    for id in [AppId::AnvilGrid, AppId::AnvilWrite, AppId::AnvilPress] {
        let dir = root.join(id.name());
        let is_installed = installed_ids.contains(&id);
        if !is_installed && !dir.exists() {
            continue;
        }
        let path = dir.join("settings.json");
        if patch_theme_in_json_file(&path, theme).is_ok() {
            synced += 1;
        }
    }
    synced
}
