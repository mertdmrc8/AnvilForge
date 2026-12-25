//! AnvilGrid ve AnvilWrite son kullanılan dosyalarını tek bir birleşik listede toplar,
//! Türkçe duyarlı tekilleştirme, sabitleme (pin) ve arama/filtreleme desteği sunar.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::catalog::{normalize_path_key, route_file_to_app, turkish_search_contains, AppId};
use crate::settings::{
    local_app_data_root, strip_utf8_bom, write_file_atomic, ForgeSettings, MAX_SETTINGS_JSON_BYTES,
};

fn read_recent_json_safe(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if is_symlink_or_reparse_point(&meta) || !meta.is_file() || meta.len() > MAX_SETTINGS_JSON_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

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
    if let Some(raw) = read_recent_json_safe(grid_recent_path) {
        if let Ok(paths) = serde_json::from_str::<Vec<PathBuf>>(strip_utf8_bom(&raw)) {
            for p in paths {
                let app = route_file_to_app(&p).unwrap_or(AppId::AnvilGrid);
                raw_entries.push((p, app));
            }
        }
    }

    // 3. AnvilWrite `settings.json` (`recent_files: Vec<String>`)
    if let Some(raw) = read_recent_json_safe(write_settings_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(strip_utf8_bom(&raw)) {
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
        if let Some(raw) = read_recent_json_safe(press_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(strip_utf8_bom(&raw)) {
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
        let size_bytes = meta.as_ref().filter(|m| m.is_file()).map(|m| m.len());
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
#[cfg(test)]
pub fn remove_recent_from_sources(
    grid_recent_path: &Path,
    write_settings_path: &Path,
    targets: &[PathBuf],
) {
    remove_recent_from_all_sources(grid_recent_path, write_settings_path, None, targets);
}

fn remove_recent_from_settings_object(settings_path: &Path, keys: &HashSet<String>) {
    if let Some(raw) = read_recent_json_safe(settings_path) {
        if let Ok(mut val) = serde_json::from_str::<serde_json::Value>(strip_utf8_bom(&raw)) {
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
                    let _ = write_file_atomic(settings_path, &json);
                }
            }
        }
    }
}

pub fn remove_recent_from_all_sources(
    grid_recent_path: &Path,
    write_settings_path: &Path,
    press_settings_path: Option<&Path>,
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

    if let Some(raw) = read_recent_json_safe(grid_recent_path) {
        if let Ok(mut paths) = serde_json::from_str::<Vec<PathBuf>>(strip_utf8_bom(&raw)) {
            let before = paths.len();
            paths.retain(|p| !keys.contains(&normalize_path_key(p)));
            if paths.len() != before {
                if let Ok(json) = serde_json::to_string_pretty(&paths) {
                    let _ = write_file_atomic(grid_recent_path, &json);
                }
            }
        }
    }

    remove_recent_from_settings_object(write_settings_path, &keys);
    if let Some(press_path) = press_settings_path {
        remove_recent_from_settings_object(press_path, &keys);
    }
}

pub fn remove_recent_from_app_files(targets: &[PathBuf]) {
    let root = local_app_data_root();
    let grid_recent = root.join("AnvilGrid").join("recent_files.json");
    let write_settings = root.join("AnvilWrite").join("settings.json");
    let press_settings = root.join("AnvilPress").join("settings.json");
    remove_recent_from_all_sources(&grid_recent, &write_settings, Some(&press_settings), targets);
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
    let trimmed = query.trim();
    entries
        .iter()
        .filter(|e| filter.matches(e))
        .filter(|e| {
            trimmed.is_empty()
                || turkish_search_contains(&e.file_name, trimmed)
                || turkish_search_contains(&e.folder_display, trimmed)
                || turkish_search_contains(e.app.name(), trimmed)
        })
        .collect()
}

/// Sabitlenen klasörler için taranan maksimum desteklenen dosya sınırı (düşük RAM ve anlık arama).
pub const MAX_PINNED_FOLDER_SCAN_FILES: usize = 200;
/// Büyük klasörlerde arayüz donmasını engellemek için BFS boyunca ziyaret edilen maksimum girdi sayısı.
pub const MAX_VISITED_ENTRIES: usize = 4_000;
/// Büyük klasörlerde BFS kuyruğuna alınabilecek maksimum alt klasör sayısı.
pub const MAX_SUBDIRS: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceFileEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub relative_dir: String,
    pub folder_root: PathBuf,
    pub folder_name: String,
    pub app: AppId,
    pub size_bytes: Option<u64>,
    pub modified_secs: Option<u64>,
}

impl WorkspaceFileEntry {
    pub fn size_display(&self) -> String {
        match self.size_bytes {
            Some(b) if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.0),
            Some(b) if b >= 1024 => format!("{:.0} KB", b as f64 / 1024.0),
            Some(b) => format!("{} B", b),
            None => "—".to_string(),
        }
    }
}

pub fn folder_display_name(folder: &Path) -> String {
    folder
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| folder.to_string_lossy().to_string())
}

fn should_skip_subdir(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    matches!(
        name.to_ascii_lowercase().as_str(),
        "node_modules" | "target" | "__pycache__" | "$recycle.bin" | "system volume information"
    )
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

/// Sabitlenen bir klasördeki desteklenen belgeleri/tabloları/PDF'leri sığ BFS (derinlik <= 2) ile tarar.
/// Maksimum `max_files`, `MAX_VISITED_ENTRIES` ve `MAX_SUBDIRS` sınırlarına ulaşınca durarak anlık yanıt
/// ve düşük RAM garanti eder.
pub fn scan_supported_files_in_folder(folder: &Path, max_files: usize) -> Vec<WorkspaceFileEntry> {
    scan_supported_files_in_folder_with_caps(folder, max_files, MAX_VISITED_ENTRIES, MAX_SUBDIRS)
}

pub(crate) fn scan_supported_files_in_folder_with_caps(
    folder: &Path,
    max_files: usize,
    max_visited_entries: usize,
    max_subdirs: usize,
) -> Vec<WorkspaceFileEntry> {
    if max_files == 0 || max_visited_entries == 0 || !folder.is_dir() {
        return Vec::new();
    }
    let root_name = folder_display_name(folder);
    let mut out: Vec<WorkspaceFileEntry> = Vec::new();
    let mut queue: std::collections::VecDeque<(PathBuf, usize)> = std::collections::VecDeque::new();
    queue.push_back((folder.to_path_buf(), 0));
    let mut visited_entries: usize = 0;
    let mut queued_subdirs: usize = 0;

    while let Some((dir, depth)) = queue.pop_front() {
        if out.len() >= max_files || visited_entries >= max_visited_entries {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs: Vec<PathBuf> = Vec::new();
        for entry in read_dir.flatten() {
            if out.len() >= max_files || visited_entries >= max_visited_entries {
                break;
            }
            visited_entries += 1;
            let path = entry.path();
            let Ok(sym_meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse_point(&sym_meta) {
                continue;
            }
            if sym_meta.is_dir() {
                if depth < 2 && queued_subdirs < max_subdirs {
                    let dname = entry.file_name();
                    let dname_str = dname.to_string_lossy();
                    if !should_skip_subdir(&dname_str) {
                        subdirs.push(path);
                        queued_subdirs += 1;
                    }
                }
                continue;
            }
            if !sym_meta.is_file() {
                continue;
            }
            let Some(app) = route_file_to_app(&path) else {
                continue;
            };
            let file_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Adsız Dosya")
                .to_string();
            let relative_dir = path
                .parent()
                .and_then(|p| p.strip_prefix(folder).ok())
                .map(|rel| rel.to_string_lossy().to_string())
                .unwrap_or_default();
            let size_bytes = Some(sym_meta.len());
            let modified_secs = sym_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());

            out.push(WorkspaceFileEntry {
                path,
                file_name,
                relative_dir,
                folder_root: folder.to_path_buf(),
                folder_name: root_name.clone(),
                app,
                size_bytes,
                modified_secs,
            });
        }
        for sd in subdirs {
            queue.push_back((sd, depth + 1));
        }
    }

    out.sort_by(|a, b| {
        b.modified_secs
            .cmp(&a.modified_secs)
            .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
    });
    out
}

/// Tüm sabitlenen klasörlerdeki desteklenen dosyaları tekilleştirerek toplar (toplam <= `max_total`).
pub fn scan_all_pinned_folders(
    folders: &[PathBuf],
    max_total: usize,
) -> Vec<WorkspaceFileEntry> {
    if max_total == 0 || folders.is_empty() {
        return Vec::new();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut all: Vec<WorkspaceFileEntry> = Vec::new();
    for folder in folders {
        if all.len() >= max_total {
            break;
        }
        let remaining = max_total - all.len();
        for item in scan_supported_files_in_folder(folder, remaining) {
            let key = normalize_path_key(&item.path);
            if !key.is_empty() && seen.insert(key) {
                all.push(item);
                if all.len() >= max_total {
                    break;
                }
            }
        }
    }
    all
}

pub fn filter_workspace_entries<'a>(
    entries: &'a [WorkspaceFileEntry],
    app_filter: Option<AppId>,
    query: &str,
) -> Vec<&'a WorkspaceFileEntry> {
    let trimmed = query.trim();
    entries
        .iter()
        .filter(|e| app_filter.map(|a| e.app == a).unwrap_or(true))
        .filter(|e| {
            trimmed.is_empty()
                || turkish_search_contains(&e.file_name, trimmed)
                || turkish_search_contains(&e.relative_dir, trimmed)
                || turkish_search_contains(&e.folder_name, trimmed)
                || turkish_search_contains(e.app.name(), trimmed)
        })
        .collect()
}
