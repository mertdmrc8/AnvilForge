//! Anvil uygulama kataloğu, Windows Kayıt Defteri + klasör otomatik algılama,
//! akıllı dosya uzantısı yönlendiricisi ve güvenli Win32 başlatıcıları.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppId {
    AnvilGrid,
    AnvilWrite,
    AnvilPress,
}

impl AppId {
    pub const ALL: &'static [AppId] = &[AppId::AnvilGrid, AppId::AnvilWrite, AppId::AnvilPress];

    pub fn name(self) -> &'static str {
        match self {
            Self::AnvilGrid => "AnvilGrid",
            Self::AnvilWrite => "AnvilWrite",
            Self::AnvilPress => "AnvilPress",
        }
    }

    pub fn tagline_tr(self) -> &'static str {
        match self {
            Self::AnvilGrid => "Elektronik Tablo ve Veri Analizi",
            Self::AnvilWrite => "Kelime İşlemci ve Belge Düzenleyici",
            Self::AnvilPress => "PDF Görüntüleyici ve Belge Düzenleyici",
        }
    }

    pub fn description_tr(self) -> &'static str {
        match self {
            Self::AnvilGrid => {
                "1M+ satır desteği, çift dilli formül motoru, grafikler, özet tablo ve .xlsx/.csv uyumluluğu."
            }
            Self::AnvilWrite => {
                "Akademik makale, .docx/.pdf/.rtf desteği, canlı stiller, grafikler, denklemler ve şifreleme."
            }
            Self::AnvilPress => {
                "Saf Rust PDF görüntüleme, birleştirme, bölme, kırpma, çizimle imza, OCR, sıkıştırma ve dönüştürme."
            }
        }
    }

    pub fn exe_name(self) -> &'static str {
        match self {
            Self::AnvilGrid => "AnvilGrid.exe",
            Self::AnvilWrite => "AnvilWrite.exe",
            Self::AnvilPress => "AnvilPress.exe",
        }
    }

    pub fn github_repo(self) -> Option<&'static str> {
        match self {
            Self::AnvilGrid => Some("AnvilGrid"),
            Self::AnvilWrite => Some("AnvilWrite"),
            Self::AnvilPress => Some("AnvilPress"),
        }
    }

    pub fn inno_app_guid(self) -> Option<&'static str> {
        match self {
            Self::AnvilGrid => Some("{A4C7E912-3B58-4D1F-8E24-9C61A5F0B3D2}_is1"),
            Self::AnvilWrite => Some("{E8F3B421-9D6A-47B2-B104-6F82D7C3E915}_is1"),
            Self::AnvilPress => Some("{B7D4F208-6E31-4A9C-8C12-9A45E1F8D304}_is1"),
        }
    }

    pub fn is_coming_soon(self) -> bool {
        false
    }

    pub fn supported_extensions(self) -> &'static [&'static str] {
        match self {
            Self::AnvilGrid => &["xlsx", "xlsm", "xlsb", "xls", "csv", "tsv", "ods"],
            Self::AnvilWrite => &["docx", "odt", "awdoc", "rtf", "md", "markdown", "txt"],
            Self::AnvilPress => &["pdf"],
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::AnvilGrid => "Tablo",
            Self::AnvilWrite => "Belge",
            Self::AnvilPress => "PDF",
        }
    }

    pub fn shortcut_hint(self) -> &'static str {
        match self {
            Self::AnvilGrid => "Ctrl+1",
            Self::AnvilWrite => "Ctrl+2",
            Self::AnvilPress => "Ctrl+3",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledInfo {
    pub exe_path: PathBuf,
    pub version: Option<String>,
    pub is_custom_path: bool,
    pub uninstaller_path: Option<PathBuf>,
}

/// Ana Sayfa ve Komut Paleti için tek tıkla başlatılan hazır şablonlar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickTemplate {
    AcademicArticle,
    ResumeCv,
    Petition,
    BudgetSheet,
    InvoiceSheet,
}

impl QuickTemplate {
    pub const ALL: &'static [QuickTemplate] = &[
        QuickTemplate::AcademicArticle,
        QuickTemplate::ResumeCv,
        QuickTemplate::Petition,
        QuickTemplate::BudgetSheet,
        QuickTemplate::InvoiceSheet,
    ];

    pub fn app(self) -> AppId {
        match self {
            Self::AcademicArticle | Self::ResumeCv | Self::Petition => AppId::AnvilWrite,
            Self::BudgetSheet | Self::InvoiceSheet => AppId::AnvilGrid,
        }
    }

    pub fn cli_slug(self) -> &'static str {
        match self {
            Self::AcademicArticle => "academic",
            Self::ResumeCv => "cv",
            Self::Petition => "petition",
            Self::BudgetSheet => "budget",
            Self::InvoiceSheet => "invoice",
        }
    }

    pub fn label_tr(self) -> &'static str {
        match self {
            Self::AcademicArticle => "Akademik Makale",
            Self::ResumeCv => "Özgeçmiş (CV)",
            Self::Petition => "Resmi Dilekçe",
            Self::BudgetSheet => "Bütçe Tablosu",
            Self::InvoiceSheet => "Fatura / Teklif",
        }
    }
}

pub fn find_uninstaller_near(exe_path: &Path) -> Option<PathBuf> {
    let dir = exe_path.parent()?;
    let unins = dir.join("unins000.exe");
    if unins.is_file() {
        Some(unins)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub id: AppId,
    pub installed: Option<InstalledInfo>,
    pub latest_version: Option<String>,
    pub latest_download_url: Option<String>,
    pub latest_is_setup: bool,
    pub latest_html_url: Option<String>,
    pub busy_status: Option<String>,
}

impl AppEntry {
    pub fn new(id: AppId) -> Self {
        Self {
            id,
            installed: None,
            latest_version: None,
            latest_download_url: None,
            latest_is_setup: true,
            latest_html_url: None,
            busy_status: None,
        }
    }

    pub fn has_update(&self) -> bool {
        let (Some(inst), Some(latest)) = (&self.installed, &self.latest_version) else {
            return false;
        };
        let Some(inst_ver) = inst.version.as_deref() else {
            return false;
        };
        is_newer_version(inst_ver, latest)
    }

    pub fn status_badge_tr(&self) -> String {
        if self.id.is_coming_soon() {
            return "Yakında".to_string();
        }
        if let Some(ref msg) = self.busy_status {
            return msg.clone();
        }
        match (&self.installed, &self.latest_version) {
            (Some(inst), Some(latest)) if self.has_update() => {
                format!(
                    "v{} → v{}",
                    inst.version.as_deref().unwrap_or("?"),
                    latest
                )
            }
            (Some(inst), _) => match &inst.version {
                Some(v) => format!("v{} • Kurulu", v),
                None if inst.is_custom_path => "Özel Yol • Kurulu".to_string(),
                None => "Kurulu".to_string(),
            },
            (None, Some(latest)) => format!("Kurulu Değil • v{}", latest),
            (None, None) => "Kurulu Değil".to_string(),
        }
    }
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let cur_clean = current.trim().trim_start_matches('v');
    let lat_clean = latest.trim().trim_start_matches('v');
    match (Version::parse(cur_clean), Version::parse(lat_clean)) {
        (Ok(c), Ok(l)) => l > c,
        _ => false,
    }
}

/// Türkçe duyarlı küçük harf + noktalı İ/I katlama (arama & eşleştirme için).
pub fn fold_turkish_search(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'İ' => out.push('i'),
            'I' => out.push('ı'),
            '\u{0307}' => {} // Birleşik nokta artığını temizle
            other => {
                for lc in other.to_lowercase() {
                    if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
    out
}

/// Türkçe aksan/nokta toleranslı ASCII katlama (`İ/I/ı -> i`, `ş/Ş -> s`, `ğ/Ğ -> g`,
/// `ç/Ç -> c`, `ö/Ö -> o`, `ü/Ü -> u`): klavyede aksansız yazılan sorguların
/// (`butce`, `sirket`, `calisma`, `ogrenci`, `isik`) Türkçe dosya adlarıyla eşleşmesini sağlar.
pub fn fold_turkish_ascii_search(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in fold_turkish_search(s).chars() {
        match ch {
            'ı' => out.push('i'),
            'ş' => out.push('s'),
            'ğ' => out.push('g'),
            'ç' => out.push('c'),
            'ö' => out.push('o'),
            'ü' => out.push('u'),
            other => out.push(other),
        }
    }
    out
}

/// Hem birebir Türkçe hem de aksansız ASCII arama eşleşmesini denetler.
pub fn turkish_search_contains(haystack: &str, query: &str) -> bool {
    let q_trim = query.trim();
    if q_trim.is_empty() {
        return true;
    }
    let q_tr = fold_turkish_search(q_trim);
    if fold_turkish_search(haystack).contains(&q_tr) {
        return true;
    }
    let q_ascii = fold_turkish_ascii_search(q_trim);
    !q_ascii.is_empty() && fold_turkish_ascii_search(haystack).contains(&q_ascii)
}

fn score_folded_match(h: &str, q: &str) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    if h == q {
        return Some(1000);
    }
    if h.starts_with(q) {
        return Some(820 - (h.chars().count().min(200) as i32));
    }
    if let Some(byte_pos) = h.find(q) {
        let char_pos = h[..byte_pos].chars().count().min(200) as i32;
        let boundary_bonus = if byte_pos == 0 {
            40
        } else {
            let prev = h[..byte_pos].chars().last().unwrap_or(' ');
            if matches!(prev, ' ' | '_' | '-' | '/' | '\\' | '.' | '·' | '—') {
                35
            } else {
                0
            }
        };
        return Some(560 + boundary_bonus - char_pos);
    }

    // Sıralı karakter (fuzzy subsequence) eşleşmesi
    let q_chars: Vec<char> = q.chars().collect();
    let h_chars: Vec<char> = h.chars().collect();
    if q_chars.len() > h_chars.len() {
        return None;
    }
    let mut qi = 0usize;
    let mut score = 120_i32;
    let mut prev_match_idx: Option<usize> = None;
    for (hi, &hc) in h_chars.iter().enumerate() {
        if hc == q_chars[qi] {
            if let Some(prev) = prev_match_idx {
                if hi == prev + 1 {
                    score += 18;
                } else {
                    score -= ((hi - prev).min(12) as i32) * 2;
                }
            }
            if hi == 0
                || matches!(
                    h_chars[hi - 1],
                    ' ' | '_' | '-' | '/' | '\\' | '.' | '·' | '—'
                )
            {
                score += 22;
            }
            prev_match_idx = Some(hi);
            qi += 1;
            if qi == q_chars.len() {
                return Some(score.max(1));
            }
        }
    }
    None
}

/// Türkçe duyarlı alt-dize ve bulanık (fuzzy) eşleştirme puanlayıcısı.
/// Önce birebir Türkçe karakter eşleşmesini dener; eşleşme yoksa aksan toleranslı
/// (`İ/I/ı->i`, `ş->s`, `ğ->g`, `ç->c`, `ö->o`, `ü->u`) eşleştirmeye düşer.
pub fn fuzzy_match_score(haystack: &str, query: &str) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    let q_tr = fold_turkish_search(trimmed);
    let h_tr = fold_turkish_search(haystack);
    if let Some(sc) = score_folded_match(&h_tr, &q_tr) {
        return Some(sc);
    }
    let q_ascii = fold_turkish_ascii_search(trimmed);
    let h_ascii = fold_turkish_ascii_search(haystack);
    score_folded_match(&h_ascii, &q_ascii).map(|sc| (sc - 15).max(1))
}

/// Windows NTFS değişmez (invariant) dosya yolu tekilleştirme anahtarı:
/// `/` → `\` dönüştürür, `\\?\` önekini temizler, sondaki `\` ayırıcıyı (sürücü kökü `C:\` hariç)
/// kırpar ve ASCII `a..=z` → `A..=Z` dahil 1:1 değişmez büyük harf katlaması uygular
/// (Türkçe `'ı'` U+0131 ve `'İ'` U+0130 karakterlerini ASCII `'I'`/`'i'` karakterlerinden ayrı tutar).
pub fn normalize_path_key(path: &Path) -> String {
    let mut raw = path.to_string_lossy().replace('/', "\\");
    if raw.len() >= 8 && raw.as_bytes()[..8].eq_ignore_ascii_case(br"\\?\UNC\") {
        raw = format!(r"\\{}", &raw[8..]);
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        raw = rest.to_string();
    }

    let had_trailing_sep = raw.ends_with('\\');
    let trimmed = raw.trim_end_matches('\\');
    let normalized = if trimmed.is_empty() {
        if had_trailing_sep {
            "\\".to_string()
        } else {
            String::new()
        }
    } else if had_trailing_sep
        && trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        format!("{}\\", trimmed)
    } else {
        trimmed.to_string()
    };

    let mut out = String::with_capacity(normalized.len());
    for ch in normalized.chars() {
        match ch {
            'a'..='z' => out.push(ch.to_ascii_uppercase()),
            '\u{0130}' | '\u{0131}' => out.push(ch),
            other => {
                let mut up = other.to_uppercase();
                if let (Some(c1), None) = (up.next(), up.next()) {
                    out.push(c1);
                } else {
                    out.push(other);
                }
            }
        }
    }
    out
}

/// Dosya uzantısına göre hangi Anvil uygulamasının açacağını belirler.
pub fn route_file_to_app(path: &Path) -> Option<AppId> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "xlsx" | "xlsm" | "xlsb" | "xls" | "csv" | "tsv" | "ods" => Some(AppId::AnvilGrid),
        "docx" | "odt" | "awdoc" | "rtf" | "md" | "markdown" | "txt" => Some(AppId::AnvilWrite),
        "pdf" => Some(AppId::AnvilPress),
        _ => None,
    }
}

/// Harici URL güvenlik doğrulaması (yalnızca `http://` ve `https://`, kontrol/boşluk karakteri yasak).
pub fn validate_external_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Geçersiz bağlantı: boşluk veya kontrol karakteri içeremez.".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("Yalnızca http:// ve https:// bağlantıları açılabilir.".to_string());
    }
    Ok(trimmed.to_string())
}

fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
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

/// Kullanıcı tarafından seçilen özel uygulama `.exe` yolunu doğrular:
/// var olan normal bir `.exe` dosyası olmalı, sembolik bağlantı/kavşak veya geçersiz tırnak/kontrol
/// karakteri içermemelidir.
pub fn validate_custom_app_exe_path(id: AppId, path: &Path) -> Result<PathBuf, String> {
    let _norm = crate::default_apps::normalize_registry_exe_path(path)?;
    let meta = std::fs::symlink_metadata(path).map_err(|_| {
        format!(
            "{} için seçilen dosya bulunamadı: {}",
            id.name(),
            path.display()
        )
    })?;
    if is_symlink_or_reparse_point(&meta) {
        return Err(format!(
            "Güvenlik ihlali: {} özel yolu sembolik bağlantı veya NTFS kavşağı olamaz.",
            id.name()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "{} özel yolu geçerli bir dosya değil: {}",
            id.name(),
            path.display()
        ));
    }
    let is_exe = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe {
        return Err(format!(
            "{} özel yolu bir .exe çalıştırılabilir dosyası olmalıdır.",
            id.name()
        ));
    }
    Ok(path.to_path_buf())
}

/// Belirli bir uygulamanın kurulu `.exe` yolunu ve sürümünü algılar.
pub fn detect_installed_app(
    id: AppId,
    custom_paths: &HashMap<AppId, PathBuf>,
) -> Option<InstalledInfo> {
    if id.is_coming_soon() {
        return None;
    }

    let reg_info = read_inno_registry_info(id);

    // 1. Kullanıcının özel belirlediği yol (kayıt defteri sürümü yalnızca aynı exe ise eşleştirilir!)
    if let Some(custom) = custom_paths.get(&id) {
        if validate_custom_app_exe_path(id, custom).is_ok() {
            let matching_ver = reg_info.as_ref().and_then(|(rdir, rver)| {
                let reg_exe = rdir.join(id.exe_name());
                if normalize_path_key(&reg_exe) == normalize_path_key(custom) {
                    rver.clone()
                } else {
                    None
                }
            });
            let uninstaller_path = find_uninstaller_near(custom);
            return Some(InstalledInfo {
                exe_path: custom.clone(),
                version: matching_ver,
                is_custom_path: true,
                uninstaller_path,
            });
        }
    }

    // 2. Windows Inno Setup Uninstall Kayıt Defteri (en güvenilir sürüm + yol kaynağı)
    if let Some((reg_dir, reg_ver)) = reg_info.clone() {
        let exe = reg_dir.join(id.exe_name());
        if exe.is_file() {
            let uninstaller_path = find_uninstaller_near(&exe);
            return Some(InstalledInfo {
                exe_path: exe,
                version: reg_ver,
                is_custom_path: false,
                uninstaller_path,
            });
        }
    }

    // 3. Standart kurulum klasörleri & taşınabilir / geliştirme yedekleri
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join(id.name()).join(id.exe_name()));
    }
    if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(pf86).join(id.name()).join(id.exe_name()));
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let lab = PathBuf::from(la);
        candidates.push(lab.join("Programs").join(id.name()).join(id.exe_name()));
        candidates.push(lab.join(id.name()).join(id.exe_name()));
    }
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            candidates.push(dir.join(id.exe_name()));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(id.name()).join(id.exe_name()));
                if let Some(root) = parent.parent() {
                    candidates.push(
                        root.join(id.name())
                            .join("target")
                            .join("release")
                            .join(id.exe_name()),
                    );
                }
            }
        }
    }

    for cand in candidates {
        if cand.is_file() {
            let uninstaller_path = find_uninstaller_near(&cand);
            return Some(InstalledInfo {
                exe_path: cand,
                version: None,
                is_custom_path: false,
                uninstaller_path,
            });
        }
    }
    None
}

/// Uygulamayı isteğe bağlı dosya argümanıyla başlatır.
pub fn launch_app(exe_path: &Path, file_arg: Option<&Path>) -> Result<(), String> {
    if !exe_path.is_file() {
        return Err(format!("Uygulama bulunamadı: {}", exe_path.display()));
    }
    let mut cmd = Command::new(exe_path);
    if let Some(dir) = exe_path.parent() {
        cmd.current_dir(dir);
    }
    if let Some(file) = file_arg {
        cmd.arg(file);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Uygulama başlatılamadı: {}", e))
}

/// Uygulamayı hazır şablon argümanıyla (`--template=<slug>`) başlatır.
pub fn launch_app_with_template(exe_path: &Path, slug: &str) -> Result<(), String> {
    if !exe_path.is_file() {
        return Err(format!("Uygulama bulunamadı: {}", exe_path.display()));
    }
    let mut cmd = Command::new(exe_path);
    if let Some(dir) = exe_path.parent() {
        cmd.current_dir(dir);
    }
    cmd.arg(format!("--template={}", slug));
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Şablon başlatılamadı: {}", e))
}

/// Uygulamayı özel komut satırı argümanlarıyla başlatır (örn. `AnvilPress.exe --quick-convert <path>`).
pub fn launch_app_with_args<S: AsRef<std::ffi::OsStr>>(
    exe_path: &Path,
    args: &[S],
) -> Result<(), String> {
    if !exe_path.is_file() {
        return Err(format!("Uygulama bulunamadı: {}", exe_path.display()));
    }
    let mut cmd = Command::new(exe_path);
    if let Some(dir) = exe_path.parent() {
        cmd.current_dir(dir);
    }
    for a in args {
        cmd.arg(a);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Uygulama başlatılamadı: {}", e))
}

#[cfg(windows)]
fn normalize_win32_shell_path(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('/', "\\");
    if s.len() >= 8 && s.as_bytes()[..8].eq_ignore_ascii_case(br"\\?\UNC\") {
        let stripped = format!(r"\\{}", &s[8..]);
        if stripped.chars().count() < 260 {
            s = stripped;
        }
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        if rest.chars().count() < 260 {
            s = rest.to_string();
        }
    }
    let had_trailing_sep = s.ends_with('\\');
    let trimmed = s.trim_end_matches('\\');
    if trimmed.is_empty() {
        if had_trailing_sep {
            "\\".to_string()
        } else {
            String::new()
        }
    } else if had_trailing_sep
        && trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        format!("{}\\", trimmed)
    } else {
        trimmed.to_string()
    }
}

/// Dosyayı Windows Gezgini'nde seçili olarak gösterir (virgül/boşluk/eğik çizgi güvenli Win32 PIDL API).
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::{c_void, OsStr};
        use std::os::windows::ffi::OsStrExt;

        if path.is_file() {
            const COINIT_APARTMENTTHREADED: u32 = 0x2;
            const S_OK: i32 = 0;
            const S_FALSE: i32 = 1;

            #[link(name = "ole32")]
            extern "system" {
                fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
                fn CoUninitialize();
            }

            #[link(name = "shell32")]
            extern "system" {
                fn ILCreateFromPathW(psz_path: *const u16) -> *mut c_void;
                fn ILFree(pidl: *mut c_void);
                fn SHOpenFolderAndSelectItems(
                    pidl_folder: *const c_void,
                    cidl: u32,
                    apidl: *const *const c_void,
                    dw_flags: u32,
                ) -> i32;
            }

            let norm = normalize_win32_shell_path(path);
            let wide: Vec<u16> = OsStr::new(&norm)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();

            unsafe {
                let hr_co = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
                let need_uninit = hr_co == S_OK || hr_co == S_FALSE;
                let pidl = ILCreateFromPathW(wide.as_ptr());
                let res = if !pidl.is_null() {
                    let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
                    ILFree(pidl);
                    if hr >= 0 {
                        Ok(())
                    } else {
                        Err(format!("Gezgin açılamadı (HRESULT: 0x{:08X})", hr as u32))
                    }
                } else {
                    Err(format!(
                        "Dosya yolu Gezgin için çözümlenemedi: {}",
                        path.display()
                    ))
                };
                if need_uninit {
                    CoUninitialize();
                }
                res
            }
        } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
            open_folder(parent)
        } else if path.is_dir() {
            open_folder(path)
        } else {
            Err(format!("Klasör bulunamadı: {}", path.display()))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

/// Bir klasörü Windows Gezgini'nde doğrudan Win32 `ShellExecuteW("open", ...)` ile açar.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("Klasör mevcut değil: {}", dir.display()));
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        let norm = normalize_win32_shell_path(dir);
        let op: Vec<u16> = OsStr::new("open")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let target: Vec<u16> = OsStr::new(&norm)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let res = unsafe {
            ShellExecuteW(
                0,
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            )
        };
        if res > 32 {
            Ok(())
        } else {
            Err(format!("Klasör açılamadı (Win32 hata kodu: {})", res))
        }
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Harici bir URL'yi `cmd.exe` kabuğu OLMADAN doğrudan Win32 `ShellExecuteW` ile güvenli biçimde açar.
pub fn open_external_url(url: &str) -> Result<(), String> {
    let clean = validate_external_url(url)?;
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }

        let op: Vec<u16> = OsStr::new("open")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let target: Vec<u16> = OsStr::new(&clean)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let res = unsafe {
            ShellExecuteW(
                0,
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1, // SW_SHOWNORMAL
            )
        };
        if res > 32 {
            Ok(())
        } else {
            Err(format!("Bağlantı açılamadı (Win32 hata kodu: {})", res))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = clean;
        Ok(())
    }
}

#[cfg(windows)]
fn read_inno_registry_info(id: AppId) -> Option<(PathBuf, Option<String>)> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    type Hkey = isize;
    const HKEY_LOCAL_MACHINE: Hkey = -2147483646;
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

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    unsafe fn query_string(hkey: Hkey, name: &str) -> Option<String> {
        let wname = to_wide(name);
        let mut val_type: u32 = 0;
        let mut cb_data: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            std::ptr::null_mut(),
            &mut val_type,
            std::ptr::null_mut(),
            &mut cb_data,
        );
        if rc != 0
            || (val_type != REG_SZ && val_type != REG_EXPAND_SZ)
            || cb_data < 2
            || cb_data > 65_536
        {
            return None;
        }
        let mut buf = vec![0u16; (cb_data as usize + 1) / 2];
        let rc2 = RegQueryValueExW(
            hkey,
            wname.as_ptr(),
            std::ptr::null_mut(),
            &mut val_type,
            buf.as_mut_ptr() as *mut u8,
            &mut cb_data,
        );
        if rc2 != 0 {
            return None;
        }
        buf.truncate((cb_data as usize) / 2);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    let guid = id.inno_app_guid()?;
    let subkeys = [
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}", guid),
        ),
        (
            HKEY_CURRENT_USER,
            format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}", guid),
        ),
        (
            HKEY_LOCAL_MACHINE,
            format!(
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{}",
                guid
            ),
        ),
    ];

    for (root, sub) in subkeys {
        let wsub = to_wide(&sub);
        let mut hkey: Hkey = 0;
        let rc = unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut hkey) };
        if rc == 0 && hkey != 0 {
            let loc = unsafe { query_string(hkey, "InstallLocation") };
            let ver = unsafe { query_string(hkey, "DisplayVersion") };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if let Some(dir_str) = loc {
                let p = PathBuf::from(dir_str.trim_matches('"'));
                if p.join(id.exe_name()).is_file() {
                    return Some((p, ver));
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn read_inno_registry_info(_id: AppId) -> Option<(PathBuf, Option<String>)> {
    None
}
