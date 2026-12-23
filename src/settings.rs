//! Anvil Forge kalıcı ayarları (`%LOCALAPPDATA%\AnvilForge\settings.json`)
//! ve `AnvilGrid` / `AnvilWrite` ile güvenli JSON alan-korumalı tema eşitleme.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::catalog::AppId;
use crate::theme::ThemeMode;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForgeSettings {
    pub theme: ThemeMode,
    pub sync_theme_to_apps: bool,
    pub auto_check_updates: bool,
    pub minimize_on_launch: bool,
    pub pinned_files: Vec<String>,
    pub custom_app_paths: HashMap<AppId, PathBuf>,
}

impl Default for ForgeSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            sync_theme_to_apps: true,
            auto_check_updates: true,
            minimize_on_launch: false,
            pinned_files: Vec::new(),
            custom_app_paths: HashMap::new(),
        }
    }
}

pub fn local_app_data_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

impl ForgeSettings {
    pub fn config_path() -> PathBuf {
        local_app_data_root().join("AnvilForge").join("settings.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        let target = path.to_string_lossy();
        self.pinned_files
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&target))
    }

    pub fn toggle_pin(&mut self, path: &Path) -> bool {
        let target = path.to_string_lossy().to_string();
        if let Some(idx) = self
            .pinned_files
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&target))
        {
            self.pinned_files.remove(idx);
            self.save();
            false
        } else {
            self.pinned_files.insert(0, target);
            self.save();
            true
        }
    }
}

/// Bir hedef uygulamanın `settings.json` dosyasında YALNIZCA `"theme"` anahtarını günceller;
/// mevcut tüm diğer kullanıcı ayarlarını (yazı tipi, son dosyalar, otomatik kurtarma vb.) birebir korur.
pub fn patch_theme_in_json_file(settings_path: &Path, theme: ThemeMode) -> Result<(), String> {
    let mut val = if settings_path.exists() {
        let raw = fs::read_to_string(settings_path)
            .map_err(|e| format!("Okuma hatası ({}): {}", settings_path.display(), e))?;
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(map),
            _ => serde_json::json!({}),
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

    if let Some(parent) = settings_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Klasör oluşturulamadı ({}): {}", parent.display(), e))?;
    }
    let serialized = serde_json::to_string_pretty(&val)
        .map_err(|e| format!("JSON serileştirme hatası: {}", e))?;
    fs::write(settings_path, serialized)
        .map_err(|e| format!("Yazma hatası ({}): {}", settings_path.display(), e))?;
    Ok(())
}

/// Seçili temayı `AnvilGrid` ve `AnvilWrite` ayar dosyalarına eşitler.
pub fn sync_theme_to_all_apps(theme: ThemeMode) -> usize {
    let root = local_app_data_root();
    let targets = [
        root.join("AnvilGrid").join("settings.json"),
        root.join("AnvilWrite").join("settings.json"),
    ];
    let mut synced = 0usize;
    for path in &targets {
        if patch_theme_in_json_file(path, theme).is_ok() {
            synced += 1;
        }
    }
    synced
}
