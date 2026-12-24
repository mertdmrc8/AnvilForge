//! Anvil ekosistemi profil yedekleme ve ayar senkronizasyonu (`.anvilprofile.zip`).
//!
//! - 4 Anvil uygulamasının (`AnvilForge`, `AnvilGrid`, `AnvilWrite`, `AnvilPress`)
//!   `%LOCALAPPDATA%` ve `%APPDATA%` altındaki ayar, sözlük, parçacık ve damga dosyalarını
//!   güvenli boyut sınırlarıyla tek bir `.anvilprofile.zip` arşivinde toplar.
//! - İçe aktarma sırasında her ZIP girdisini yol geçişi (Zip-Slip: `..`, mutlak yol,
//!   sürücü öneki, bilinmeyen kök klasör) ve boyut aşımına karşı çift aşamalı doğrular.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::settings::local_app_data_root;
use crate::updater::CURRENT_VERSION;

pub const PROFILE_FORMAT_VERSION: u32 = 1;
pub const PROFILE_APP_IDS: &[&str] = &["AnvilForge", "AnvilGrid", "AnvilWrite", "AnvilPress"];

/// Tek bir yapılandırma/damga dosyası için güvenli üst sınır (4 MB).
pub const MAX_PROFILE_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Tüm profil arşivi için güvenli toplam üst sınır (48 MB).
pub const MAX_PROFILE_TOTAL_BYTES: u64 = 48 * 1024 * 1024;
/// Arşiv başına izin verilen maksimum dosya sayısı.
pub const MAX_PROFILE_FILES: usize = 400;
/// Alt klasör tarama derinlik üst sınırı.
const MAX_SCAN_DEPTH: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRoots {
    pub local_app_data: PathBuf,
    pub roaming_app_data: Option<PathBuf>,
}

impl ProfileRoots {
    pub fn system() -> Self {
        let local = local_app_data_root();
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|r| r != &local);
        Self {
            local_app_data: local,
            roaming_app_data: roaming,
        }
    }

    #[allow(dead_code)]
    pub fn new(local_app_data: PathBuf, roaming_app_data: Option<PathBuf>) -> Self {
        Self {
            local_app_data,
            roaming_app_data,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileSyncReport {
    pub apps_included: Vec<String>,
    pub files_count: usize,
    pub total_bytes: u64,
    pub archive_path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileManifestFile {
    pub archive_path: String,
    pub app: String,
    pub relative_path: String,
    pub scope: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileManifest {
    pub format_version: u32,
    pub forge_version: String,
    pub created_at_unix: u64,
    pub apps: Vec<String>,
    pub files: Vec<ProfileManifestFile>,
}

pub fn format_bytes_tr(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    } else {
        format!("{} B", bytes)
    }
}

fn is_allowed_app_id(app: &str) -> bool {
    PROFILE_APP_IDS.contains(&app)
}

fn should_skip_dir_name(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache"
            | "caches"
            | "temp"
            | "tmp"
            | "logs"
            | "log"
            | "crash"
            | "crashes"
            | "crashdumps"
            | "downloads"
            | "updates"
            | "update"
            | "installers"
            | "webview"
            | "ebwebview"
            | "gpucache"
            | "shader_cache"
            | "shadercache"
            | "code cache"
            | "dawncache"
    )
}

fn should_include_profile_file(path: &Path, size_bytes: u64) -> bool {
    if size_bytes > MAX_PROFILE_FILE_BYTES {
        return false;
    }
    let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower_name = fname.to_ascii_lowercase();
    if lower_name.starts_with('.')
        || lower_name.contains(".tmp.")
        || lower_name == "bridge_last_table.json"
        || lower_name.ends_with(".lock")
    {
        return false;
    }
    let Some(ext) = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    else {
        return false;
    };
    matches!(
        ext.as_str(),
        "json"
            | "toml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "conf"
            | "txt"
            | "dic"
            | "aff"
            | "dict"
            | "ron"
            | "xml"
            | "csv"
            | "md"
            | "png"
            | "svg"
            | "jpg"
            | "jpeg"
            | "webp"
    )
}

struct CollectedFile {
    app: String,
    scope: &'static str,
    rel_posix: String,
    archive_path: String,
    disk_path: PathBuf,
    size_bytes: u64,
}

fn collect_dir_files(
    app: &str,
    scope: &'static str,
    app_root: &Path,
    dir: &Path,
    depth: usize,
    seen_archive_paths: &mut HashSet<String>,
    total_bytes: &mut u64,
    out: &mut Vec<CollectedFile>,
) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_PROFILE_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<fs::DirEntry> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        if out.len() >= MAX_PROFILE_FILES {
            break;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            let dname = entry.file_name();
            let dstr = dname.to_string_lossy();
            if !should_skip_dir_name(&dstr) {
                collect_dir_files(
                    app,
                    scope,
                    app_root,
                    &path,
                    depth + 1,
                    seen_archive_paths,
                    total_bytes,
                    out,
                );
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let sz = meta.len();
        if !should_include_profile_file(&path, sz) {
            continue;
        }
        if total_bytes.saturating_add(sz) > MAX_PROFILE_TOTAL_BYTES {
            continue;
        }
        let Ok(rel) = path.strip_prefix(app_root) else {
            continue;
        };
        let mut parts: Vec<String> = Vec::new();
        let mut valid_rel = true;
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => {
                    let s = seg.to_string_lossy();
                    if s.is_empty() || s.contains(':') || s.contains('\0') {
                        valid_rel = false;
                        break;
                    }
                    parts.push(s.to_string());
                }
                _ => {
                    valid_rel = false;
                    break;
                }
            }
        }
        if !valid_rel || parts.is_empty() {
            continue;
        }
        let rel_posix = parts.join("/");
        let archive_path = format!("{}/{}", app, rel_posix);
        if !seen_archive_paths.insert(archive_path.to_ascii_lowercase()) {
            continue;
        }
        *total_bytes = total_bytes.saturating_add(sz);
        out.push(CollectedFile {
            app: app.to_string(),
            scope,
            rel_posix,
            archive_path,
            disk_path: path,
            size_bytes: sz,
        });
    }
}

/// Sistem `%LOCALAPPDATA%` ve `%APPDATA%` klasörlerindeki tüm Anvil profillerini `.anvilprofile.zip` olarak dışa aktarır.
pub fn export_profile_zip(zip_path: &Path) -> Result<ProfileSyncReport, String> {
    export_profile_zip_from(zip_path, &ProfileRoots::system())
}

/// Belirli kök klasörlerden (test edilebilir) tüm Anvil profillerini `.anvilprofile.zip` olarak dışa aktarır.
pub fn export_profile_zip_from(
    zip_path: &Path,
    roots: &ProfileRoots,
) -> Result<ProfileSyncReport, String> {
    let mut files: Vec<CollectedFile> = Vec::new();
    let mut seen_archive_paths: HashSet<String> = HashSet::new();
    let mut total_bytes: u64 = 0;

    for &app in PROFILE_APP_IDS {
        let local_dir = roots.local_app_data.join(app);
        if local_dir.is_dir() {
            collect_dir_files(
                app,
                "local",
                &local_dir,
                &local_dir,
                0,
                &mut seen_archive_paths,
                &mut total_bytes,
                &mut files,
            );
        }
        if let Some(ref roaming_root) = roots.roaming_app_data {
            if roaming_root != &roots.local_app_data {
                let roaming_dir = roaming_root.join(app);
                if roaming_dir.is_dir() {
                    collect_dir_files(
                        app,
                        "roaming",
                        &roaming_dir,
                        &roaming_dir,
                        0,
                        &mut seen_archive_paths,
                        &mut total_bytes,
                        &mut files,
                    );
                }
            }
        }
    }

    if files.is_empty() {
        return Err("Dışa aktarılacak Anvil ayar veya profil dosyası bulunamadı.".to_string());
    }

    if let Some(parent) = zip_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Hedef klasör oluşturulamadı: {}", e))?;
        }
    }

    let mut apps_set: BTreeSet<String> = BTreeSet::new();
    let mut manifest_files: Vec<ProfileManifestFile> = Vec::with_capacity(files.len());
    for f in &files {
        apps_set.insert(f.app.clone());
        manifest_files.push(ProfileManifestFile {
            archive_path: f.archive_path.clone(),
            app: f.app.clone(),
            relative_path: f.rel_posix.clone(),
            scope: f.scope.to_string(),
            size_bytes: f.size_bytes,
        });
    }
    let apps_included: Vec<String> = apps_set.into_iter().collect();

    let manifest = ProfileManifest {
        format_version: PROFILE_FORMAT_VERSION,
        forge_version: CURRENT_VERSION.to_string(),
        created_at_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        apps: apps_included.clone(),
        files: manifest_files,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Manifest JSON oluşturulamadı: {}", e))?;

    let tmp_path = zip_path.with_extension(format!("zip.tmp.{}", std::process::id()));
    let write_res = (|| -> Result<(), String> {
        let out_file = File::create(&tmp_path)
            .map_err(|e| format!("Arşiv dosyası oluşturulamadı: {}", e))?;
        let mut zip = ZipWriter::new(out_file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.start_file("manifest.json", opts)
            .map_err(|e| format!("manifest.json arşive eklenemedi: {}", e))?;
        zip.write_all(manifest_json.as_bytes())
            .map_err(|e| format!("manifest.json yazılamadı: {}", e))?;

        for f in &files {
            let bytes = fs::read(&f.disk_path)
                .map_err(|e| format!("Okuma hatası ({}): {}", f.disk_path.display(), e))?;
            zip.start_file(&f.archive_path, opts)
                .map_err(|e| format!("Arşiv girdisi oluşturulamadı ({}): {}", f.archive_path, e))?;
            zip.write_all(&bytes)
                .map_err(|e| format!("Arşive yazılamadı ({}): {}", f.archive_path, e))?;
        }

        zip.finish()
            .map_err(|e| format!("Arşiv sonlandırılamadı: {}", e))?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Err(e) = replace_file_atomic(&tmp_path, zip_path) {
        return Err(format!(
            "Profil arşivi hedefe taşınamadı ({}): {}",
            zip_path.display(),
            e
        ));
    }

    Ok(ProfileSyncReport {
        apps_included,
        files_count: files.len(),
        total_bytes,
        archive_path: zip_path.to_path_buf(),
    })
}

fn is_windows_reserved_device_name(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or(segment);
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_path_segment_win32(seg: &str, raw_name: &str) -> Result<(), String> {
    if seg.is_empty() || seg == "." || seg == ".." {
        return Err(format!(
            "Güvenlik ihlali: yol geçişi ('..') içeren arşiv girdisi reddedildi ('{}').",
            raw_name
        ));
    }
    if seg.ends_with('.') || seg.ends_with(' ') {
        return Err(format!(
            "Güvenlik ihlali: nokta veya boşluk ile biten yol bileşeni reddedildi ('{}').",
            raw_name
        ));
    }
    if seg.chars().any(|c| {
        (c as u32) < 0x20 || matches!(c, '<' | '>' | '"' | '|' | '?' | '*')
    }) {
        return Err(format!(
            "Güvenlik ihlali: geçersiz Win32 karakteri içeren arşiv girdisi reddedildi ('{}').",
            raw_name
        ));
    }
    if is_windows_reserved_device_name(seg) {
        return Err(format!(
            "Güvenlik ihlali: Windows ayrılmış aygıt adı içeren arşiv girdisi reddedildi ('{}').",
            raw_name
        ));
    }
    Ok(())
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

fn verify_no_symlink_or_junction_under_root(
    app_root: &Path,
    rel_path: &Path,
) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(app_root) {
        if is_symlink_or_reparse_point(&meta) {
            return Err(format!(
                "Güvenlik ihlali: hedef uygulama kökü sembolik bağlantı/kavşak içeriyor ('{}').",
                app_root.display()
            ));
        }
    }
    let mut cur = app_root.to_path_buf();
    for comp in rel_path.components() {
        cur.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            if is_symlink_or_reparse_point(&meta) {
                return Err(format!(
                    "Güvenlik ihlali: hedef yolda sembolik bağlantı veya NTFS kavşağı tespit edildi ('{}').",
                    cur.display()
                ));
            }
        }
    }
    Ok(())
}

fn replace_file_atomic(tmp: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;

        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }

        let src: Vec<u16> = tmp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let ok = unsafe {
            MoveFileExW(
                src.as_ptr(),
                dst.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            let err = std::io::Error::last_os_error();
            let _ = fs::remove_file(tmp);
            Err(err.to_string())
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(tmp, target).map_err(|e| {
            let _ = fs::remove_file(tmp);
            e.to_string()
        })
    }
}

/// Bir ZIP girdisi adını yol geçişi (`..`, mutlak yol, sürücü öneki, bilinmeyen uygulama kökü,
/// Windows ayrılmış aygıt adları ve geçersiz Win32 karakterleri) saldırılarına karşı sıkı biçimde doğrular.
/// - `manifest.json` için `Ok(None)` döner.
/// - Geçerli `<AppId>/<relative_path>` için `Ok(Some((app_id, rel_path)))` döner.
pub fn validate_archive_entry_path(raw_name: &str) -> Result<Option<(String, PathBuf)>, String> {
    if raw_name.is_empty() || raw_name.contains('\0') {
        return Err("Geçersiz veya boş arşiv girdisi algılandı.".to_string());
    }
    if raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(format!(
            "Güvenlik ihlali: mutlak yol içeren arşiv girdisi reddedildi ('{}').",
            raw_name
        ));
    }
    if raw_name.contains(':') {
        return Err(format!(
            "Güvenlik ihlali: sürücü öneki içeren arşiv girdisi reddedildi ('{}').",
            raw_name
        ));
    }

    let normalized = raw_name.replace('\\', "/");
    let trimmed = normalized.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Geçersiz klasör girdisi algılandı.".to_string());
    }

    let segments: Vec<&str> = trimmed.split('/').collect();
    for seg in &segments {
        validate_path_segment_win32(seg, raw_name)?;
    }

    // `std::path::Path` bileşen doğrulamasıyla ikinci savunma katmanı
    let as_path = Path::new(trimmed);
    for comp in as_path.components() {
        match comp {
            Component::Normal(_) => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) | Component::CurDir => {
                return Err(format!(
                    "Güvenlik ihlali: güvensiz yol bileşeni reddedildi ('{}').",
                    raw_name
                ));
            }
        }
    }

    if trimmed == "manifest.json" {
        return Ok(None);
    }

    let app_id = segments[0];
    if !is_allowed_app_id(app_id) {
        return Err(format!(
            "Güvenlik ihlali: tanınmayan uygulama kökü reddedildi ('{}').",
            raw_name
        ));
    }

    if segments.len() < 2 {
        return Err(format!(
            "Geçersiz arşiv yolu (dosya adı eksik): '{}'",
            raw_name
        ));
    }

    let mut rel = PathBuf::new();
    for seg in &segments[1..] {
        rel.push(seg);
    }
    Ok(Some((app_id.to_string(), rel)))
}

/// Sistem `%LOCALAPPDATA%` ve `%APPDATA%` köklerine `.anvilprofile.zip` arşivini güvenli biçimde geri yükler.
pub fn import_profile_zip(zip_path: &Path) -> Result<ProfileSyncReport, String> {
    import_profile_zip_into(zip_path, &ProfileRoots::system())
}

/// Bir `.anvilprofile.zip` arşivini tüm girdileri çift aşamalı yol geçişi, uzantı beyaz listesi,
/// sembolik bağlantı ve bellek-içi boyut doğrulamasından geçirdikten sonra belirtilen `roots`
/// kök klasörlerine güvenli ve atomik biçimde geri yükler.
pub fn import_profile_zip_into(
    zip_path: &Path,
    roots: &ProfileRoots,
) -> Result<ProfileSyncReport, String> {
    let file = File::open(zip_path)
        .map_err(|e| format!("Profil arşivi açılamadı ({}): {}", zip_path.display(), e))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| format!("Geçersiz ZIP arşivi ({}): {}", zip_path.display(), e))?;

    if archive.len() == 0 {
        return Err("Profil arşivi boş.".to_string());
    }
    if archive.len() > MAX_PROFILE_FILES * 4 {
        return Err(format!(
            "Güvenlik sınırı aşıldı: arşivde izin verilenden fazla girdi var ({}).",
            archive.len()
        ));
    }

    // 1. Aşama: Tek bir dosya bile yazmadan TÜM girdileri yol geçişi, sembolik bağlantı,
    // uzantı beyaz listesi ve boyut sınırına göre doğrula!
    struct StagedEntry {
        index: usize,
        app_id: String,
        rel_path: PathBuf,
        archive_key: String,
    }

    let mut manifest_index: Option<usize> = None;
    let mut staged: Vec<StagedEntry> = Vec::new();
    let mut declared_total: u64 = 0;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("Arşiv girdisi okunamadı (#{}): {}", i, e))?;
        let raw_name = entry.name().to_string();

        if entry.is_symlink() {
            return Err(format!(
                "Güvenlik ihlali: sembolik bağlantı içeren arşiv girdisi reddedildi ('{}').",
                raw_name
            ));
        }

        // Klasör girdilerini de yol geçişi ve Win32 ad kurallarına karşı doğrula
        if entry.is_dir() {
            if raw_name.contains('\0')
                || raw_name.contains(':')
                || raw_name.starts_with('/')
                || raw_name.starts_with('\\')
            {
                return Err(format!(
                    "Güvenlik ihlali: güvensiz klasör girdisi reddedildi ('{}').",
                    raw_name
                ));
            }
            let normalized = raw_name.replace('\\', "/");
            let trimmed = normalized.trim_end_matches('/');
            if !trimmed.is_empty() {
                let segs: Vec<&str> = trimmed.split('/').collect();
                for seg in &segs {
                    validate_path_segment_win32(seg, &raw_name)?;
                }
                if !is_allowed_app_id(segs[0]) {
                    return Err(format!(
                        "Güvenlik ihlali: tanınmayan klasör kökü reddedildi ('{}').",
                        raw_name
                    ));
                }
            }
            continue;
        }

        // `zip` crate enclosed_name kontrolü + sıkı özel doğrulayıcı
        if entry.enclosed_name().is_none() {
            return Err(format!(
                "Güvenlik ihlali: dışa kaçan arşiv yolu reddedildi ('{}').",
                raw_name
            ));
        }

        let validated = validate_archive_entry_path(&raw_name)?;
        let sz = entry.size();
        if sz > MAX_PROFILE_FILE_BYTES {
            return Err(format!(
                "Güvenlik sınırı aşıldı: '{}' dosyası 4 MB sınırından büyük.",
                raw_name
            ));
        }
        declared_total = declared_total.saturating_add(sz);
        if declared_total > MAX_PROFILE_TOTAL_BYTES {
            return Err("Profil arşivi toplam boyut sınırını (48 MB) aşıyor.".to_string());
        }

        match validated {
            None => {
                manifest_index = Some(i);
            }
            Some((app_id, rel_path)) => {
                if !should_include_profile_file(&rel_path, sz) {
                    return Err(format!(
                        "Güvenlik ihlali: izin verilmeyen dosya türü veya adı reddedildi ('{}').",
                        raw_name
                    ));
                }
                if staged.len() >= MAX_PROFILE_FILES {
                    return Err("Profil arşivi maksimum dosya sayısını aşıyor.".to_string());
                }
                let archive_key = raw_name.replace('\\', "/").to_ascii_lowercase();
                staged.push(StagedEntry {
                    index: i,
                    app_id,
                    rel_path,
                    archive_key,
                });
            }
        }
    }

    if staged.is_empty() {
        return Err("Profil arşivinde geri yüklenecek uygulama ayarı bulunamadı.".to_string());
    }

    // Manifest varsa kapsam (local / roaming) haritasını ve format sürümünü oku
    let mut scope_map: HashMap<String, String> = HashMap::new();
    if let Some(m_idx) = manifest_index {
        let mf = archive
            .by_index(m_idx)
            .map_err(|e| format!("manifest.json okunamadı: {}", e))?;
        let mut buf = String::new();
        mf.take(MAX_PROFILE_FILE_BYTES + 1)
            .read_to_string(&mut buf)
            .map_err(|e| format!("manifest.json metin okuma hatası: {}", e))?;
        if (buf.len() as u64) > MAX_PROFILE_FILE_BYTES {
            return Err("manifest.json boyut sınırını (4 MB) aşıyor.".to_string());
        }
        let parsed: ProfileManifest = serde_json::from_str(&buf)
            .map_err(|e| format!("manifest.json ayrıştırılamadı: {}", e))?;
        if parsed.format_version != PROFILE_FORMAT_VERSION {
            return Err(format!(
                "Desteklenmeyen profil format sürümü: v{}",
                parsed.format_version
            ));
        }
        for f in parsed.files {
            scope_map.insert(f.archive_path.replace('\\', "/").to_ascii_lowercase(), f.scope);
        }
    }

    // 2. Aşama (Bellek-içi Tam Doğrulama): Tek bir dosya bile diske yazmadan ÖNCE
    // TÜM girdileri bellekte aç, gerçek sıkıştırma sonrası boyut sınırlarını ve
    // hedef klasörlerdeki sembolik bağlantı / NTFS kavşaklarını doğrula!
    struct VerifiedWrite {
        app_id: String,
        target_path: PathBuf,
        data: Vec<u8>,
    }

    let mut actual_total_bytes: u64 = 0;
    let mut verified_writes: Vec<VerifiedWrite> = Vec::with_capacity(staged.len());

    for item in &staged {
        let entry = archive
            .by_index(item.index)
            .map_err(|e| format!("Arşiv girdisi açılamadı: {}", e))?;
        let mut data: Vec<u8> = Vec::new();
        entry
            .take(MAX_PROFILE_FILE_BYTES + 1)
            .read_to_end(&mut data)
            .map_err(|e| format!("Arşiv akışı okunamadı: {}", e))?;
        if (data.len() as u64) > MAX_PROFILE_FILE_BYTES {
            return Err("Sıkıştırma bombası koruması: tekil dosya 4 MB sınırını aştı.".to_string());
        }
        actual_total_bytes = actual_total_bytes.saturating_add(data.len() as u64);
        if actual_total_bytes > MAX_PROFILE_TOTAL_BYTES {
            return Err(
                "Sıkıştırma bombası koruması: toplam boyut 48 MB sınırını aştı.".to_string(),
            );
        }

        let target_base = match scope_map.get(&item.archive_key).map(String::as_str) {
            Some("roaming") => roots
                .roaming_app_data
                .as_ref()
                .unwrap_or(&roots.local_app_data),
            _ => &roots.local_app_data,
        };
        let app_root = target_base.join(&item.app_id);
        verify_no_symlink_or_junction_under_root(&app_root, &item.rel_path)?;
        let target_path = app_root.join(&item.rel_path);

        verified_writes.push(VerifiedWrite {
            app_id: item.app_id.clone(),
            target_path,
            data,
        });
    }

    // 3. Aşama: Tüm girdiler doğrulandıktan sonra hedeflere atomik olarak yaz
    let mut apps_set: BTreeSet<String> = BTreeSet::new();
    for (write_idx, vw) in verified_writes.iter().enumerate() {
        if let Some(parent) = vw.target_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Klasör oluşturulamadı ({}): {}", parent.display(), e))?;
        }
        let fname = vw
            .target_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("profile");
        let tmp = vw.target_path.with_file_name(format!(
            "{}.restore.tmp.{}.{}",
            fname,
            std::process::id(),
            write_idx
        ));
        fs::write(&tmp, &vw.data)
            .map_err(|e| format!("Geçici geri yükleme dosyası yazılamadı: {}", e))?;
        if let Err(e) = replace_file_atomic(&tmp, &vw.target_path) {
            return Err(format!(
                "Ayar dosyası geri yüklenemedi ({}): {}",
                vw.target_path.display(),
                e
            ));
        }
        apps_set.insert(vw.app_id.clone());
    }

    Ok(ProfileSyncReport {
        apps_included: apps_set.into_iter().collect(),
        files_count: verified_writes.len(),
        total_bytes: actual_total_bytes,
        archive_path: zip_path.to_path_buf(),
    })
}
