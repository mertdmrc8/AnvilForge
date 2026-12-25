//! Sistem Sağlığı, Depolama Tanı Paneli ve Windows ile Başlat (`HKCU\...\Run`) yardımcıları.
//!
//! - 4 Anvil uygulamasının (`AnvilForge`, `AnvilGrid`, `AnvilWrite`, `AnvilPress`) kurulu
//!   ikili dosya boyutlarını hesaplar.
//! - Temizlenebilir geçici/önbellek klasörlerini (`%TEMP%\AnvilForge*`,
//!   `%LOCALAPPDATA%\AnvilForge\cache` vb.) güvenli derinlik sınırıyla tarar ve temizler.
//! - `HKCU\Software\RegisteredApplications` anahtarını salt-okunur sorgulayarak
//!   `AnvilGrid`, `AnvilWrite`, `AnvilPress` varsayılan uygulama kayıt durumunu bildirir.
//! - `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`AnvilForge`) başlangıç
//!   kaydını saf, test edilebilir biçimde üretir ve yönetir.

use std::fs;
use std::path::{Path, PathBuf};

use crate::catalog::{AppEntry, AppId};
use crate::default_apps::RegistryStringEntry;
use crate::settings::local_app_data_root;
use crate::win_tray;

pub const AUTOSTART_RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const AUTOSTART_VALUE_NAME: &str = "AnvilForge";

/// Önbellek tarama derinlik üst sınırı (döngüsel bağlantı / derin ağaç koruması).
const MAX_CACHE_SCAN_DEPTH: usize = 5;
/// Önbellek tarama sırasında ziyaret edilecek maksimum dosya/klasör sayısı (UI donması koruması).
const MAX_CACHE_SCAN_ENTRIES: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppFootprintEntry {
    pub name: String,
    pub app_id: Option<AppId>,
    pub installed: bool,
    pub exe_path: Option<PathBuf>,
    pub binary_bytes: u64,
    /// `Some(true)` = "Kayıtlı", `Some(false)` = "Kayıtlı Değil", `None` = AnvilForge (başlatıcı).
    pub registered_default_app: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheScanReport {
    pub file_count: usize,
    pub total_bytes: u64,
    pub scanned_roots: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheCleanReport {
    pub removed_files: usize,
    pub freed_bytes: u64,
    pub failed_entries: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemHealthReport {
    pub footprints: Vec<AppFootprintEntry>,
    pub total_installed_bytes: u64,
    pub cache_scan: CacheScanReport,
}

/// 4 Anvil uygulamasının (`AnvilForge`, `AnvilGrid`, `AnvilWrite`, `AnvilPress`)
/// ikili dosya boyutlarını ve `HKCU\Software\RegisteredApplications` kayıt durumunu toplar.
pub fn compute_app_footprints(apps: &[AppEntry]) -> Vec<AppFootprintEntry> {
    let forge_exe = std::env::current_exe().ok();
    compute_app_footprints_with_forge(forge_exe.as_deref(), apps, is_app_registered_in_hkcu)
}

/// Test edilebilir ayak izi hesaplayıcı (özel `AnvilForge` yolu ve kayıt sorgulayıcı kabul eder).
pub fn compute_app_footprints_with_forge<F>(
    forge_exe: Option<&Path>,
    apps: &[AppEntry],
    reg_checker: F,
) -> Vec<AppFootprintEntry>
where
    F: Fn(AppId) -> bool,
{
    let mut out = Vec::with_capacity(4);

    let forge_bytes = forge_exe
        .and_then(|p| fs::metadata(p).ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);
    out.push(AppFootprintEntry {
        name: "AnvilForge".to_string(),
        app_id: None,
        installed: forge_bytes > 0,
        exe_path: forge_exe.map(Path::to_path_buf),
        binary_bytes: forge_bytes,
        registered_default_app: None,
    });

    for &id in AppId::ALL {
        let inst_exe = apps
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.installed.as_ref())
            .map(|i| i.exe_path.clone());
        let bytes = inst_exe
            .as_deref()
            .and_then(|p| fs::metadata(p).ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0);
        out.push(AppFootprintEntry {
            name: id.name().to_string(),
            app_id: Some(id),
            installed: inst_exe.is_some(),
            exe_path: inst_exe,
            binary_bytes: bytes,
            registered_default_app: Some(reg_checker(id)),
        });
    }

    out
}

/// AnvilForge'un varsayılan temizlenebilir önbellek ve geçici dosya hedeflerini döndürür:
/// - `%LOCALAPPDATA%\AnvilForge\cache`
/// - `%TEMP%\AnvilForge_Downloads`
/// `%LOCALAPPDATA%\AnvilForge` kök klasörünün kendisi kesinlikle hariç tutulur (`settings.json` asla silinmez).
pub fn default_cleanable_targets() -> Vec<PathBuf> {
    let mut targets = Vec::new();
    let app_data_root = local_app_data_root().join("AnvilForge");
    let cache_dir = app_data_root.join("cache");
    let downloads_dir = std::env::temp_dir().join("AnvilForge_Downloads");

    for candidate in [cache_dir, downloads_dir] {
        if candidate != app_data_root
            && !is_protected_cache_entry(&candidate)
            && fs::symlink_metadata(&candidate)
                .map(|m| !is_symlink_or_reparse_point(&m))
                .unwrap_or(false)
            && !targets.contains(&candidate)
        {
            targets.push(candidate);
        }
    }
    targets
}

/// Önbellek temizleyicinin hiçbir koşulda dokunmaması gereken kullanıcı yedeklerini,
/// AutoRecover anlık görüntülerini ve yapılandırma dosyalarını korur.
pub(crate) fn is_protected_cache_entry(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "backups"
            | "backup"
            | "autorecover"
            | "auto_recover"
            | "recovery"
            | "restore_points"
            | "settings.json"
            | "recent_files.json"
            | "bridge_last_table.json"
    ) {
        return true;
    }
    lower.ends_with(".anvilprofile.zip")
        || lower.contains("autorecover")
        || lower.contains(".recovery.")
        || lower.ends_with(".bak")
}

/// Verilen klasör veya dosya yollarındaki temizlenebilir önbellek boyutunu ve dosya sayısını tarar.
pub fn scan_cleanable_cache_in(dirs: &[PathBuf]) -> CacheScanReport {
    let mut report = CacheScanReport {
        file_count: 0,
        total_bytes: 0,
        scanned_roots: dirs.to_vec(),
    };
    let mut visited = 0usize;
    for root in dirs {
        if visited >= MAX_CACHE_SCAN_ENTRIES {
            break;
        }
        scan_path_recursive(root, 0, &mut visited, &mut report);
    }
    report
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

fn scan_path_recursive(
    path: &Path,
    depth: usize,
    visited: &mut usize,
    report: &mut CacheScanReport,
) {
    if depth > MAX_CACHE_SCAN_DEPTH
        || *visited >= MAX_CACHE_SCAN_ENTRIES
        || is_protected_cache_entry(path)
    {
        return;
    }
    *visited += 1;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse_point(&meta) {
        return;
    }
    if meta.is_file() {
        report.file_count += 1;
        report.total_bytes = report.total_bytes.saturating_add(meta.len());
    } else if meta.is_dir() {
        let Ok(rd) = fs::read_dir(path) else {
            return;
        };
        for entry in rd.flatten() {
            if *visited >= MAX_CACHE_SCAN_ENTRIES {
                break;
            }
            scan_path_recursive(&entry.path(), depth + 1, visited, report);
        }
    }
}

/// Verilen geçici/önbellek yollarındaki dosyaları güvenli biçimde temizler (sembolik bağlantıları takip etmez).
pub fn clean_cache_in(dirs: &[PathBuf]) -> CacheCleanReport {
    let mut report = CacheCleanReport::default();
    for root in dirs {
        clean_path_recursive(root, 0, true, &mut report);
    }
    report
}

fn clean_path_recursive(
    path: &Path,
    depth: usize,
    is_root: bool,
    report: &mut CacheCleanReport,
) {
    if depth > MAX_CACHE_SCAN_DEPTH || is_protected_cache_entry(path) {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if is_symlink_or_reparse_point(&meta) {
        return;
    }
    if meta.is_file() {
        let sz = meta.len();
        match fs::remove_file(path) {
            Ok(()) => {
                report.removed_files += 1;
                report.freed_bytes = report.freed_bytes.saturating_add(sz);
            }
            Err(_) => {
                report.failed_entries += 1;
            }
        }
    } else if meta.is_dir() {
        if let Ok(rd) = fs::read_dir(path) {
            for entry in rd.flatten() {
                clean_path_recursive(&entry.path(), depth + 1, false, report);
            }
        }
        // Alt klasörleri ve geçici klasörleri (`AnvilForge_Downloads` vb.) boşaldıysa kaldır;
        // kalıcı `cache` kök klasörünü boş olarak koru.
        let keep_persistent_cache_root = is_root
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case("cache"))
                .unwrap_or(false);
        if !keep_persistent_cache_root {
            let _ = fs::remove_dir(path);
        }
    }
}

/// Canlı Sistem Sağlığı ve Depolama özetini hesaplar.
pub fn collect_system_health(apps: &[AppEntry]) -> SystemHealthReport {
    let footprints = compute_app_footprints(apps);
    let total_installed_bytes = footprints
        .iter()
        .map(|f| f.binary_bytes)
        .fold(0u64, u64::saturating_add);
    let cache_scan = if cfg!(test) {
        CacheScanReport::default()
    } else {
        scan_cleanable_cache_in(&default_cleanable_targets())
    };
    SystemHealthReport {
        footprints,
        total_installed_bytes,
        cache_scan,
    }
}

/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` altında `"AnvilForge"`
/// başlangıç kaydı için yazılacak saf, test edilebilir kayıt defteri girdisini üretir.
/// `< 260` karakterse `\\?\` önekini temizler, `/` → `\` normalize eder ve tırnak/kontrol karakterlerini ayıklar.
#[allow(dead_code)]
pub fn startup_registry_entry(exe_path: &Path) -> RegistryStringEntry {
    let clean_exe = crate::default_apps::normalize_registry_exe_path(exe_path).unwrap_or_else(|_| {
        exe_path
            .to_string_lossy()
            .replace('/', "\\")
            .chars()
            .filter(|c| *c != '"' && !c.is_control())
            .collect()
    });
    RegistryStringEntry {
        subkey: AUTOSTART_RUN_SUBKEY.to_string(),
        value_name: AUTOSTART_VALUE_NAME.to_string(),
        value_data: format!("\"{}\" --minimized", clean_exe),
    }
}

/// Başlangıç kayıt defteri girdisini sıkı doğrulamayla üretir (`"` veya kontrol karakteri içeren yolları reddeder).
#[cfg_attr(any(not(windows), test), allow(dead_code))]
pub fn validated_startup_registry_entry(exe_path: &Path) -> Result<RegistryStringEntry, String> {
    let clean_exe = crate::default_apps::normalize_registry_exe_path(exe_path)?;
    Ok(RegistryStringEntry {
        subkey: AUTOSTART_RUN_SUBKEY.to_string(),
        value_name: AUTOSTART_VALUE_NAME.to_string(),
        value_data: format!("\"{}\" --minimized", clean_exe),
    })
}

/// `HKCU\...\Run` kayıt defteri dizesinden (örn. `"C:\Program Files\AnvilForge\AnvilForge.exe" --minimized`)
/// hedef `.exe` yolunu ayrıştırır.
#[cfg_attr(any(not(windows), test), allow(dead_code))]
pub fn parse_autostart_exe_path(reg_value: &str) -> Option<PathBuf> {
    let trimmed = reg_value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let exe_str = if let Some(after_quote) = trimmed.strip_prefix('"') {
        let end_quote = after_quote.find('"')?;
        after_quote[..end_quote].trim()
    } else {
        trimmed.split_whitespace().next()?
    };
    if exe_str.is_empty() || exe_str.chars().any(char::is_control) {
        return None;
    }
    Some(PathBuf::from(exe_str))
}

/// Geçerli kullanıcı için Windows ile otomatik başlatmanın etkin olup olmadığını sorgular.
pub fn is_start_with_windows_enabled() -> bool {
    win_tray::is_windows_autostart_enabled()
}

/// Geçerli kullanıcı için Windows ile otomatik başlatmayı açar veya kapatır.
pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    win_tray::set_windows_autostart(enabled)
}

/// `HKCU\Software\RegisteredApplications` altında ilgili uygulamanın kayıtlı olup olmadığını
/// salt-okunur sorgular (kayıt defterini asla değiştirmez; tüm platformlarda güvenlidir).
pub fn is_app_registered_in_hkcu(app: AppId) -> bool {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        type Hkey = isize;
        const HKEY_CURRENT_USER: Hkey = -2147483647;
        const KEY_READ: u32 = 0x20019;
        const REG_SZ: u32 = 1;
        const REG_EXPAND_SZ: u32 = 2;

        #[link(name = "advapi32")]
        extern "system" {
            fn RegOpenKeyExW(
                hkey: Hkey,
                sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut Hkey,
            ) -> i32;
            fn RegQueryValueExW(
                hkey: Hkey,
                value_name: *const u16,
                reserved: *mut u32,
                val_type: *mut u32,
                data: *mut u8,
                cb_data: *mut u32,
            ) -> i32;
            fn RegCloseKey(hkey: Hkey) -> i32;
        }

        fn to_w(s: &str) -> Vec<u16> {
            OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        let wsub = to_w(r"Software\RegisteredApplications");
        let wval = to_w(app.name());
        unsafe {
            let mut hkey: Hkey = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, wsub.as_ptr(), 0, KEY_READ, &mut hkey) != 0
                || hkey == 0
            {
                return false;
            }
            let mut val_type: u32 = 0;
            let mut cb_data: u32 = 0;
            let rc = RegQueryValueExW(
                hkey,
                wval.as_ptr(),
                std::ptr::null_mut(),
                &mut val_type,
                std::ptr::null_mut(),
                &mut cb_data,
            );
            let _ = RegCloseKey(hkey);
            rc == 0 && (val_type == REG_SZ || val_type == REG_EXPAND_SZ) && cb_data > 2
        }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
}
