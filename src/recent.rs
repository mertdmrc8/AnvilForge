//! AnvilGrid ve AnvilWrite son kullanılan dosyalarını tek bir birleşik listede toplar,
//! Türkçe duyarlı tekilleştirme, sabitleme (pin) ve arama/filtreleme desteği sunar.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::catalog::{fold_turkish_search, normalize_path_key, route_file_to_app, AppId};
use crate::settings::{local_app_data_root, write_file_atomic, ForgeSettings};

#[derive(Clone, Debug)]
pub struct RecentFileEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub folder_display: String,
    pub app: AppId,
    pub pinned: bool,
    pub exists: bool,
    pub size_bytes: Option<u64>,
    pub modified_secs: Option<u64>,
}

impl RecentFileEntry {
    pub fn size_display(&self) -> String {
        match self.size_bytes {
            Some(b) if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.0),
            Some(b) if b >= 1024 => format!("{:.0} KB", b as f64 / 1024.0),
            Some(b) => format!("{} B", b),
            None => "—".to_string(),
        }
    }
}

pub fn collect_recent_files(settings: &ForgeSettings) -> Vec<RecentFileEntry> {
    let root = local_app_data_root();
    let grid_recent = root.join("AnvilGrid").join("recent_files.json");
    let write_settings = root.join("AnvilWrite").join("settings.json");
    let press_settings = root.join("AnvilPress").join("settings.json");
    collect_recent_files_from_all(&grid_recent, &write_settings, Some(&press_settings), settings)
}

#[allow(dead_code)]
pub fn collect_recent_files_from_sources(
    grid_recent_path: &Path,
    write_settings_path: &Path,
    settings: &ForgeSettings,
) -> Vec<RecentFileEntry> {
    collect_recent_files_from_all(grid_recent_path, write_settings_path, None, settings)
}

pub fn collect_recent_files_from_all(
    grid_recent_path: &Path,
    write_settings_path: &Path,
    press_settings_path: Option<&Path>,
    settings: &ForgeSettings,
) -> Vec<RecentFileEntry> {
    let mut raw_entries: Vec<(PathBuf, AppId)> = Vec::new();

    // 1. Önce sabitlenen dosyalar
    for pin_str in &settings.pinned_files {
        let p = PathBuf::from(pin_str);
        if let Some(app) = route_file_to_app(&p) {
            raw_entries.push((p, app));
        }
    }

    // 2. AnvilGrid `recent_files.json` (`Vec<PathBuf>`)
    if let Ok(raw) = fs::read_to_string(grid_recent_path) {
        if let Ok(paths) = serde_json::from_str::<Vec<PathBuf>>(&raw) {
            for p in paths {
                let app = route_file_to_app(&p).unwrap_or(AppId::AnvilGrid);
                raw_entries.push((p, app));
            }
        }
    }

    // 3. AnvilWrite `settings.json` (`recent_files: Vec<String>`)
    if let Ok(raw) = fs::read_to_string(write_settings_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(arr) = val.get("recent_files").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        let p = PathBuf::from(s);
                        let app = route_file_to_app(&p).unwrap_or(AppId::AnvilWrite);
                        raw_entries.push((p, app));
                    }
                }
            }
        }
    }

    // 4. AnvilPress `settings.json` (`recent_files: Vec<String>`)
    if let Some(press_path) = press_settings_path {
        if let Ok(raw) = fs::read_to_string(press_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(arr) = val.get("recent_files").and_then(|v| v.as_array()) {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            let p = PathBuf::from(s);
                            let app = route_file_to_app(&p).unwrap_or(AppId::AnvilPress);
                            raw_entries.push((p, app));
                        }
                    }
                }
            }
        }
    }

    // Türkçe Unicode + ayırıcı (`/` vs `\`) duyarlı tekilleştirme + gizlenenleri dışlama
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<RecentFileEntry> = Vec::new();
    for (path, app) in raw_entries {
        if settings.is_hidden_recent(&path) {
            continue;
        }
        let key = normalize_path_key(&path);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Adsız Dosya")
            .to_string();
        let folder_display = path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let meta = fs::metadata(&path).ok();
        let exists = meta.as_ref().map(|m| m.is_file()).unwrap_or(false);
        let size_bytes = meta.as_ref().map(|m| m.len());
        let modified_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let pinned = settings.is_pinned(&path);

        out.push(RecentFileEntry {
            path,
            file_name,
            folder_display,
            app,
            pinned,
            exists,
            size_bytes,
            modified_secs,
        });
    }

    out.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.exists.cmp(&a.exists))
            .then_with(|| b.modified_secs.cmp(&a.modified_secs))
    });
    out
}

/// Seçilen yolları `AnvilGrid/recent_files.json` ve `AnvilWrite/settings.json` son dosyalar listelerinden
/// diğer tüm ayarları koruyarak atomik olarak kaldırır (diskteki asıl dosyaya DOKUNMAZ!).
pub fn remove_recent_from_sources(
    grid_recent_path: &Path,
    write_settings_path: &Path,
    targets: &[PathBuf],
) {
    let keys: HashSet<String> = targets
        .iter()
        .map(|p| normalize_path_key(p))
        .filter(|k| !k.is_empty())
        .collect();
    if keys.is_empty() {
        return;
    }

    if let Ok(raw) = fs::read_to_string(grid_recent_path) {
        if let Ok(mut paths) = serde_json::from_str::<Vec<PathBuf>>(&raw) {
            let before = paths.len();
            paths.retain(|p| !keys.contains(&normalize_path_key(p)));
            if paths.len() != before {
                if let Ok(json) = serde_json::to_string_pretty(&paths) {
                    let _ = write_file_atomic(grid_recent_path, &json);
                }
            }
        }
    }

    if let Ok(raw) = fs::read_to_string(write_settings_path) {
        if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) {
            let mut changed = false;
            if let Some(arr) = val.get_mut("recent_files").and_then(|v| v.as_array_mut()) {
                let before = arr.len();
                arr.retain(|item| {
                    item.as_str()
                        .map(|s| !keys.contains(&normalize_path_key(Path::new(s))))
                        .unwrap_or(true)
                });
                changed = arr.len() != before;
            }
            if changed {
                if let Ok(json) = serde_json::to_string_pretty(&val) {
                    let _ = write_file_atomic(write_settings_path, &json);
                }
            }
        }
    }
}

pub fn remove_recent_from_app_files(targets: &[PathBuf]) {
    let root = local_app_data_root();
    let grid_recent = root.join("AnvilGrid").join("recent_files.json");
    let write_settings = root.join("AnvilWrite").join("settings.json");
    let press_settings = root.join("AnvilPress").join("settings.json");
    remove_recent_from_sources(&grid_recent, &write_settings, targets);
    remove_recent_from_sources(&grid_recent, &press_settings, targets);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecentFilter {
    All,
    Grid,
    Write,
    Press,
    Pinned,
}

impl RecentFilter {
    pub const ALL: &'static [RecentFilter] = &[
        RecentFilter::All,
        RecentFilter::Grid,
        RecentFilter::Write,
        RecentFilter::Press,
        RecentFilter::Pinned,
    ];

    pub fn label_tr(self) -> &'static str {
        match self {
            Self::All => "Tümü",
            Self::Grid => "AnvilGrid",
            Self::Write => "AnvilWrite",
            Self::Press => "AnvilPress",
            Self::Pinned => "Sabitlenenler",
        }
    }

    pub fn matches(self, entry: &RecentFileEntry) -> bool {
        match self {
            Self::All => true,
            Self::Grid => entry.app == AppId::AnvilGrid,
            Self::Write => entry.app == AppId::AnvilWrite,
            Self::Press => entry.app == AppId::AnvilPress,
            Self::Pinned => entry.pinned,
        }
    }
}

pub fn filter_recent_entries<'a>(
    entries: &'a [RecentFileEntry],
    filter: RecentFilter,
    query: &str,
) -> Vec<&'a RecentFileEntry> {
    let q = fold_turkish_search(query.trim());
    entries
        .iter()
        .filter(|e| filter.matches(e))
        .filter(|e| {
            q.is_empty()
                || fold_turkish_search(&e.file_name).contains(&q)
                || fold_turkish_search(&e.folder_display).contains(&q)
                || fold_turkish_search(e.app.name()).contains(&q)
        })
        .collect()
}
