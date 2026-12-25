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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::catalog::{normalize_path_key, AppId};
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
/// Otomatik profil geri dönüş noktası üst sınırı (en yeni 3 yedek tutulur).
pub const MAX_AUTO_RESTORE_POINTS: usize = 3;
/// Haftalık otomatik profil yedeği aralığı (7 gün).
pub const WEEKLY_BACKUP_INTERVAL_SECS: u64 = 7 * 86_400;
/// Alt klasör tarama derinlik üst sınırı.
const MAX_SCAN_DEPTH: usize = 4;

static BACKUP_SEQ: AtomicU64 = AtomicU64::new(1);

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

/// Profil geri yükleme sırasında yerel makinede korunacak ve arşivden asla alınmayacak Forge alanları.
#[derive(Clone, Debug, Default)]
pub struct PreservedForgeLocalSettings {
    pub custom_app_paths: HashMap<AppId, PathBuf>,
    pub start_with_windows: bool,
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
        "backups"
            | "cache"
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
    if let Ok(dir_meta) = fs::symlink_metadata(dir) {
        if is_symlink_or_reparse_point(&dir_meta) {
            return;
        }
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
        let Ok(sym_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_reparse_point(&sym_meta) {
            continue;
        }
        if sym_meta.is_dir() {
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
        if !sym_meta.is_file() {
            continue;
        }
        let sz = sym_meta.len();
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

/// Profil dışa aktarımı için süreç-içi benzersiz geçici dosya yolu üretir
/// (`AtomicU64` sayacı + `with_file_name`: eşzamanlı dışa aktarım ve uzantısız yollarda çakışma olmaz).
pub(crate) fn profile_export_temp_path(zip_path: &Path) -> PathBuf {
    let base_name = zip_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("anvil-profil.anvilprofile.zip");
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    zip_path.with_file_name(format!("{}.tmp.{}.{}", base_name, std::process::id(), seq))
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

    let tmp_path = profile_export_temp_path(zip_path);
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

        let finished = zip
            .finish()
            .map_err(|e| format!("Arşiv sonlandırılamadı: {}", e))?;
        finished
            .sync_all()
            .map_err(|e| format!("Arşiv diske eşitlenemedi: {}", e))?;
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
    let base = segment.split('.').next().unwrap_or(segment).trim_end();
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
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

fn write_temp_file_synced(tmp: &Path, data: &[u8]) -> Result<(), String> {
    let mut f = File::create(tmp)
        .map_err(|e| format!("Geçici geri yükleme dosyası oluşturulamadı: {}", e))?;
    if let Err(e) = f.write_all(data).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(tmp);
        return Err(format!("Geçici geri yükleme dosyası yazılamadı: {}", e));
    }
    Ok(())
}

#[cfg(windows)]
fn to_win32_wide_path(path: &Path) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let raw = path.to_string_lossy();
    let owned: String;
    let effective: &OsStr = if raw.starts_with(r"\\?\") {
        path.as_os_str()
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
            path.as_os_str()
        }
    } else {
        path.as_os_str()
    };
    effective
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn replace_file_atomic_impl(
    src: &Path,
    target: &Path,
    remove_src_on_err: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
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

        let src_w = to_win32_wide_path(src);
        let dst_w = to_win32_wide_path(target);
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

        if remove_src_on_err {
            let _ = fs::remove_file(src);
        }
        Err(format!("Win32 MoveFileExW hata kodu: {}", last_err))
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, target).map_err(|e| {
            if remove_src_on_err {
                let _ = fs::remove_file(src);
            }
            e.to_string()
        })
    }
}

fn replace_file_atomic(tmp: &Path, target: &Path) -> Result<(), String> {
    replace_file_atomic_impl(tmp, target, true)
}

pub(crate) fn restore_backup_atomic(bak: &Path, target: &Path) -> Result<(), String> {
    if replace_file_atomic_impl(bak, target, false).is_ok() {
        return Ok(());
    }
    fs::copy(bak, target)
        .map_err(|e| format!("Yedek geri kopyalanamadı ({}): {}", target.display(), e))?;
    if let Ok(f) = fs::OpenOptions::new().write(true).open(target) {
        f.sync_all()
            .map_err(|e| format!("Geri yüklenen dosya diske eşitlenemedi: {}", e))?;
    }
    let _ = fs::remove_file(bak);
    Ok(())
}

fn is_forge_settings_entry(app_id: &str, rel_path: &Path) -> bool {
    if !app_id.eq_ignore_ascii_case("AnvilForge") {
        return false;
    }
    let mut comps = rel_path.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(name)), None) => name.to_string_lossy().eq_ignore_ascii_case("settings.json"),
        _ => false,
    }
}

/// `AnvilForge/settings.json` içeriğini diske HİÇ yazmadan bellekte temizler:
/// güvenilmeyen `custom_app_paths` ve `start_with_windows` alanlarını yerel değerlerle değiştirir.
fn sanitize_forge_settings_json_in_memory(
    raw_bytes: &[u8],
    existing_target_path: &Path,
    preserved: Option<&PreservedForgeLocalSettings>,
) -> Result<Vec<u8>, String> {
    let clean_bytes = raw_bytes
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(raw_bytes);
    let mut val: serde_json::Value = serde_json::from_slice(clean_bytes).map_err(|e| {
        format!(
            "Güvenlik/bütünlük ihlali: AnvilForge/settings.json ayrıştırılamadı: {}",
            e
        )
    })?;
    let Some(obj) = val.as_object_mut() else {
        return Err(
            "Güvenlik/bütünlük ihlali: AnvilForge/settings.json geçerli bir JSON nesnesi değil."
                .to_string(),
        );
    };

    if let Some(pres) = preserved {
        let paths_val = serde_json::to_value(&pres.custom_app_paths)
            .map_err(|e| format!("Yerel uygulama yolları serileştirilemedi: {}", e))?;
        obj.insert("custom_app_paths".to_string(), paths_val);
        obj.insert(
            "start_with_windows".to_string(),
            serde_json::Value::Bool(pres.start_with_windows),
        );
        return serde_json::to_vec_pretty(&val)
            .map_err(|e| format!("AnvilForge/settings.json serileştirilemedi: {}", e));
    }

    // `preserved` verilmemişse bile arşivden gelen güvenilmeyen `custom_app_paths` /
    // `start_with_windows` alanlarının diske yazılmasını kesinlikle engelle!
    let has_sensitive_incoming =
        obj.contains_key("custom_app_paths") || obj.contains_key("start_with_windows");
    let local_existing = fs::read_to_string(existing_target_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(crate::settings::strip_utf8_bom(&s)).ok())
        .and_then(|v| v.as_object().cloned());
    let local_custom_paths = local_existing
        .as_ref()
        .and_then(|m| m.get("custom_app_paths").cloned())
        .filter(|v| v.is_object());
    let local_autostart = local_existing
        .as_ref()
        .and_then(|m| m.get("start_with_windows").and_then(|v| v.as_bool()));

    if has_sensitive_incoming || local_custom_paths.is_some() || local_autostart.is_some() {
        obj.insert(
            "custom_app_paths".to_string(),
            local_custom_paths.unwrap_or_else(|| serde_json::json!({})),
        );
        obj.insert(
            "start_with_windows".to_string(),
            serde_json::Value::Bool(local_autostart.unwrap_or(false)),
        );
        return serde_json::to_vec_pretty(&val)
            .map_err(|e| format!("AnvilForge/settings.json serileştirilemedi: {}", e));
    }

    Ok(raw_bytes.to_vec())
}

fn create_dir_all_tracked(dir: &Path, created_dirs: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut missing = Vec::new();
    let mut cur = dir.to_path_buf();
    while !cur.exists() {
        missing.push(cur.clone());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur || parent.as_os_str().is_empty() {
            break;
        }
        cur = parent.to_path_buf();
    }
    for d in missing.into_iter().rev() {
        fs::create_dir(&d)?;
        created_dirs.push(d);
    }
    Ok(())
}

enum RollbackEntry {
    RestoreFromBackup { target: PathBuf, backup: PathBuf },
    RemoveCreatedFile { target: PathBuf },
}

fn rollback_stage3(applied: Vec<RollbackEntry>, created_dirs: Vec<PathBuf>) {
    for entry in applied.into_iter().rev() {
        match entry {
            RollbackEntry::RestoreFromBackup { target, backup } => {
                let _ = restore_backup_atomic(&backup, &target);
            }
            RollbackEntry::RemoveCreatedFile { target } => {
                let _ = fs::remove_file(&target);
            }
        }
    }
    for d in created_dirs.into_iter().rev() {
        let _ = fs::remove_dir(&d);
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
#[allow(dead_code)]
pub fn import_profile_zip(zip_path: &Path) -> Result<ProfileSyncReport, String> {
    import_profile_zip_with_preserved(zip_path, None)
}

/// Sistem `%LOCALAPPDATA%` ve `%APPDATA%` köklerine `.anvilprofile.zip` arşivini yerel
/// `custom_app_paths` ve `start_with_windows` değerlerini bellek-içi koruyarak geri yükler.
pub fn import_profile_zip_with_preserved(
    zip_path: &Path,
    preserved: Option<&PreservedForgeLocalSettings>,
) -> Result<ProfileSyncReport, String> {
    import_profile_zip_into_with_preserved(zip_path, &ProfileRoots::system(), preserved)
}

/// Bir `.anvilprofile.zip` arşivini tüm girdileri çift aşamalı yol geçişi, uzantı beyaz listesi,
/// sembolik bağlantı, çakışma/önek kontrolü ve bellek-içi boyut doğrulamasından geçirdikten sonra
/// belirtilen `roots` kök klasörlerine güvenli ve işlemsel (transactional) biçimde geri yükler.
#[allow(dead_code)]
pub fn import_profile_zip_into(
    zip_path: &Path,
    roots: &ProfileRoots,
) -> Result<ProfileSyncReport, String> {
    import_profile_zip_into_with_preserved(zip_path, roots, None)
}

/// Test edilebilir, yerel ayar korumalı ve tam işlemsel (rollback destekli) profil geri yükleyici.
pub fn import_profile_zip_into_with_preserved(
    zip_path: &Path,
    roots: &ProfileRoots,
    preserved: Option<&PreservedForgeLocalSettings>,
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
        let parsed: ProfileManifest = serde_json::from_str(crate::settings::strip_utf8_bom(&buf))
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
    // TÜM girdileri bellekte aç, gerçek sıkıştırma sonrası boyut sınırlarını, büyük/küçük harf
    // duyarsız yinelenen hedef yolları, dosya/klasör önek çakışmalarını ve hedef klasörlerdeki
    // sembolik bağlantı / NTFS kavşaklarını doğrula; `AnvilForge/settings.json` dosyasını bellekte temizle!
    struct VerifiedWrite {
        app_id: String,
        target_path: PathBuf,
        data: Vec<u8>,
    }

    let mut actual_total_bytes: u64 = 0;
    let mut verified_writes: Vec<VerifiedWrite> = Vec::with_capacity(staged.len());
    let mut seen_target_keys: HashSet<String> = HashSet::with_capacity(staged.len());
    let mut ancestor_dir_keys: HashSet<String> = HashSet::new();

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

        let target_key = normalize_path_key(&target_path);
        if !seen_target_keys.insert(target_key.clone()) {
            return Err(format!(
                "Güvenlik ihlali: büyük/küçük harf duyarsız yinelenen hedef dosya yolu reddedildi ('{}').",
                item.archive_key
            ));
        }
        if ancestor_dir_keys.contains(&target_key) {
            return Err(format!(
                "Güvenlik ihlali: dosya ve klasör yolu çakışması içeren arşiv reddedildi ('{}').",
                item.archive_key
            ));
        }
        let mut cur_parent = target_path.parent();
        while let Some(p) = cur_parent {
            let p_key = normalize_path_key(p);
            if seen_target_keys.contains(&p_key) {
                return Err(format!(
                    "Güvenlik ihlali: dosya ve klasör yolu çakışması içeren arşiv reddedildi ('{}').",
                    item.archive_key
                ));
            }
            ancestor_dir_keys.insert(p_key);
            if p == app_root || p == target_base {
                break;
            }
            cur_parent = p.parent();
        }

        if is_forge_settings_entry(&item.app_id, &item.rel_path) {
            data = sanitize_forge_settings_json_in_memory(&data, &target_path, preserved)?;
            if (data.len() as u64) > MAX_PROFILE_FILE_BYTES {
                return Err(
                    "Temizlenen AnvilForge/settings.json dosyası 4 MB sınırını aştı.".to_string(),
                );
            }
        }

        verified_writes.push(VerifiedWrite {
            app_id: item.app_id.clone(),
            target_path,
            data,
        });
    }

    // 3. Aşama (İşlemsel / Transactional Yazma): Her mevcut hedefi önce kardeş `.restore.bak`
    // dosyasına yedekle, temp dosyaya `sync_all()` + `MoveFileExW` ile atomik yaz; herhangi bir
    // adım başarısız olursa tüm değişiklikleri geri al ve geçici/yedek dosyaları temizle!
    let mut apps_set: BTreeSet<String> = BTreeSet::new();
    let mut applied: Vec<RollbackEntry> = Vec::with_capacity(verified_writes.len());
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    let pid = std::process::id();

    for (write_idx, vw) in verified_writes.iter().enumerate() {
        if let Some(parent) = vw.target_path.parent() {
            if let Err(e) = create_dir_all_tracked(parent, &mut created_dirs) {
                rollback_stage3(applied, created_dirs);
                return Err(format!(
                    "Klasör oluşturulamadı ({}): {}",
                    parent.display(),
                    e
                ));
            }
        }

        let fname = vw
            .target_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("profile");
        let tmp = vw
            .target_path
            .with_file_name(format!("{}.restore.tmp.{}.{}", fname, pid, write_idx));

        let backup_opt = match fs::symlink_metadata(&vw.target_path) {
            Ok(meta) => {
                if !meta.is_file() {
                    rollback_stage3(applied, created_dirs);
                    return Err(format!(
                        "Ayar dosyası geri yüklenemedi ({}): hedef konumda bir klasör veya özel dosya var.",
                        vw.target_path.display()
                    ));
                }
                let bak = vw
                    .target_path
                    .with_file_name(format!("{}.restore.bak.{}.{}", fname, pid, write_idx));
                if let Err(e) = fs::copy(&vw.target_path, &bak) {
                    let _ = fs::remove_file(&bak);
                    rollback_stage3(applied, created_dirs);
                    return Err(format!(
                        "Mevcut ayar dosyası yedeklenemedi ({}): {}",
                        vw.target_path.display(),
                        e
                    ));
                }
                Some(bak)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                rollback_stage3(applied, created_dirs);
                return Err(format!(
                    "Hedef dosya durumu okunamadı ({}): {}",
                    vw.target_path.display(),
                    e
                ));
            }
        };

        if let Err(e) = write_temp_file_synced(&tmp, &vw.data) {
            if let Some(ref bak) = backup_opt {
                let _ = fs::remove_file(bak);
            }
            rollback_stage3(applied, created_dirs);
            return Err(e);
        }

        if let Err(e) = replace_file_atomic(&tmp, &vw.target_path) {
            if let Some(ref bak) = backup_opt {
                let _ = fs::remove_file(bak);
            }
            rollback_stage3(applied, created_dirs);
            return Err(format!(
                "Ayar dosyası geri yüklenemedi ({}): {}",
                vw.target_path.display(),
                e
            ));
        }

        if let Some(bak) = backup_opt {
            applied.push(RollbackEntry::RestoreFromBackup {
                target: vw.target_path.clone(),
                backup: bak,
            });
        } else {
            applied.push(RollbackEntry::RemoveCreatedFile {
                target: vw.target_path.clone(),
            });
        }
        apps_set.insert(vw.app_id.clone());
    }

    // Tüm yazmalar başarıyla tamamlandı: artık geri alma yedeklerini güvenle temizle.
    for entry in applied {
        if let RollbackEntry::RestoreFromBackup { backup, .. } = entry {
            let _ = fs::remove_file(&backup);
        }
    }

    Ok(ProfileSyncReport {
        apps_included: apps_set.into_iter().collect(),
        files_count: verified_writes.len(),
        total_bytes: actual_total_bytes,
        archive_path: zip_path.to_path_buf(),
    })
}

/// `%LOCALAPPDATA%\AnvilForge\backups\` altındaki otomatik geri dönüş noktası girdisi.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePointEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub reason_slug: String,
    pub reason_label_tr: String,
    pub created_unix: u64,
    pub size_bytes: u64,
}

impl RestorePointEntry {
    pub fn formatted_time_tr(&self) -> String {
        if self.created_unix > 0 {
            crate::bridge::format_bridge_timestamp(&self.created_unix.to_string())
        } else {
            "Bilinmiyor".to_string()
        }
    }
}

pub fn auto_backups_dir(roots: &ProfileRoots) -> PathBuf {
    roots.local_app_data.join("AnvilForge").join("backups")
}

fn reason_label_for_slug(slug: &str) -> &'static str {
    match slug {
        "preupdate" => "Güncelleme Öncesi",
        "scheduled" => "Haftalık Otomatik",
        "manual" => "Anlık Nokta",
        _ => "Geri Dönüş Noktası",
    }
}

fn sanitize_reason_slug(slug: &str) -> &'static str {
    match slug.trim().to_ascii_lowercase().as_str() {
        "preupdate" => "preupdate",
        "scheduled" => "scheduled",
        "manual" => "manual",
        _ => "checkpoint",
    }
}

fn parse_restore_point_filename(fname: &str) -> Option<(u64, u64, String)> {
    let stem = fname.strip_suffix(".anvilprofile.zip")?;
    let rest = stem.strip_prefix("anvil-checkpoint-")?;
    let mut parts = rest.splitn(3, '-');
    let ts = parts.next()?.parse::<u64>().ok()?;
    let seq = parts.next()?.parse::<u64>().ok()?;
    let slug = parts.next().unwrap_or("checkpoint").to_string();
    Some((ts, seq, slug))
}

fn is_valid_restore_archive(path: &Path, size_bytes: u64) -> bool {
    if size_bytes < 22 || size_bytes > MAX_PROFILE_TOTAL_BYTES {
        return false;
    }
    let Ok(f) = File::open(path) else {
        return false;
    };
    let Ok(archive) = ZipArchive::new(f) else {
        return false;
    };
    !archive.is_empty()
}

/// Sistem `%LOCALAPPDATA%\AnvilForge\backups\` konumundaki geri dönüş noktalarını en yeniden eskiye listeler.
pub fn list_restore_points() -> Vec<RestorePointEntry> {
    list_restore_points_in(&ProfileRoots::system())
}

/// Belirli `roots` altındaki geçerli otomatik geri dönüş noktalarını listeler (bozuk/0-bayt arşivleri atlar).
pub fn list_restore_points_in(roots: &ProfileRoots) -> Vec<RestorePointEntry> {
    let dir = auto_backups_dir(roots);
    let Ok(dir_meta) = fs::symlink_metadata(&dir) else {
        return Vec::new();
    };
    if is_symlink_or_reparse_point(&dir_meta) || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut scored: Vec<(u64, u128, u64, RestorePointEntry)> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
            continue;
        }
        let Some(fname) = path
            .file_name()
            .and_then(|s| s.to_str())
            .map(ToString::to_string)
        else {
            continue;
        };
        if !fname.ends_with(".anvilprofile.zip") {
            continue;
        }
        let size_bytes = meta.len();
        if !is_valid_restore_archive(&path, size_bytes) {
            continue;
        }
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mtime_secs = (mtime_nanos / 1_000_000_000) as u64;
        let (ts, seq, slug) = parse_restore_point_filename(&fname)
            .unwrap_or_else(|| (mtime_secs, 0, "checkpoint".to_string()));
        let label = reason_label_for_slug(&slug).to_string();
        scored.push((
            ts,
            mtime_nanos,
            seq,
            RestorePointEntry {
                path,
                file_name: fname,
                reason_slug: slug,
                reason_label_tr: label,
                created_unix: ts,
                size_bytes,
            },
        ));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.file_name.cmp(&a.3.file_name))
    });
    scored.into_iter().map(|(_, _, _, e)| e).collect()
}

/// Sistem kökleri için yeni bir geri dönüş noktası oluşturur ve en fazla `MAX_AUTO_RESTORE_POINTS` (3) adet tutar.
pub fn create_auto_restore_point(reason_slug: &str) -> Result<RestorePointEntry, String> {
    create_auto_restore_point_in(&ProfileRoots::system(), reason_slug)
}

/// Test edilebilir geri dönüş noktası oluşturucu + otomatik budama (`<= MAX_AUTO_RESTORE_POINTS`).
pub fn create_auto_restore_point_in(
    roots: &ProfileRoots,
    reason_slug: &str,
) -> Result<RestorePointEntry, String> {
    let clean_slug = sanitize_reason_slug(reason_slug);
    let forge_root = roots.local_app_data.join("AnvilForge");
    verify_no_symlink_or_junction_under_root(&forge_root, Path::new("backups"))?;
    let backups_dir = auto_backups_dir(roots);
    fs::create_dir_all(&backups_dir)
        .map_err(|e| format!("Yedekleme klasörü oluşturulamadı: {}", e))?;

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = format!("anvil-checkpoint-{}-{}-{}.anvilprofile.zip", now_unix, seq, clean_slug);
    let archive_path = backups_dir.join(&fname);

    export_profile_zip_from(&archive_path, roots)?;
    let size_bytes = fs::metadata(&archive_path).map(|m| m.len()).unwrap_or(0);
    prune_restore_points_in(roots, MAX_AUTO_RESTORE_POINTS);

    Ok(RestorePointEntry {
        path: archive_path,
        file_name: fname,
        reason_slug: clean_slug.to_string(),
        reason_label_tr: reason_label_for_slug(clean_slug).to_string(),
        created_unix: now_unix,
        size_bytes,
    })
}

pub fn prune_restore_points_in(roots: &ProfileRoots, keep: usize) -> usize {
    let mut removed = 0usize;
    let dir = auto_backups_dir(roots);
    if let Ok(dir_meta) = fs::symlink_metadata(&dir) {
        if !is_symlink_or_reparse_point(&dir_meta) && dir_meta.is_dir() {
            if let Ok(rd) = fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
                        continue;
                    }
                    let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    // Bozuk veya yarım kalmış otomatik geri dönüş noktalarını temizle ki sağlam yedekleri itmesin!
                    if fname.starts_with("anvil-checkpoint-")
                        && fname.ends_with(".anvilprofile.zip")
                        && !is_valid_restore_archive(&path, meta.len())
                        && fs::remove_file(&path).is_ok()
                    {
                        removed += 1;
                    }
                }
            }
        }
    }

    let entries = list_restore_points_in(roots);
    for old in entries.into_iter().skip(keep) {
        if let Ok(meta) = fs::symlink_metadata(&old.path) {
            if !is_symlink_or_reparse_point(&meta)
                && meta.is_file()
                && fs::remove_file(&old.path).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

/// Son otomatik yedekten bu yana `interval_secs` geçtiyse zamanlanmış geri dönüş noktası oluşturur.
pub fn maybe_create_scheduled_restore_point(
    roots: &ProfileRoots,
    last_backup_unix: u64,
    now_unix: u64,
    interval_secs: u64,
) -> Option<Result<RestorePointEntry, String>> {
    if now_unix.saturating_sub(last_backup_unix) < interval_secs {
        return None;
    }
    Some(create_auto_restore_point_in(roots, "scheduled"))
}
