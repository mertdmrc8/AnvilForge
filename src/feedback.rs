//! Merkezi Sorun Bildir / Geri Bildirim yardımcıları.
//!
//! - Hedef Anvil uygulamasına (`AnvilForge`, `AnvilGrid`, `AnvilWrite`, `AnvilPress`) göre
//!   birebir doğru GitHub deposuna (`https://github.com/mertdmrc8/<Repo>/issues/new?...`) yönlendirir.
//! - Tüm 4 uygulamanın kurulu sürüm, Windows sürümü, RAM, aktif tema ve `multisampling=0`
//!   bilgilerini isteğe bağlı olarak Markdown rapora otomatik ekler.

use crate::updater::GITHUB_OWNER;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeedbackTargetApp {
    AnvilForge,
    AnvilGrid,
    AnvilWrite,
    AnvilPress,
}

impl FeedbackTargetApp {
    pub const ALL: &'static [FeedbackTargetApp] = &[
        FeedbackTargetApp::AnvilForge,
        FeedbackTargetApp::AnvilGrid,
        FeedbackTargetApp::AnvilWrite,
        FeedbackTargetApp::AnvilPress,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::AnvilForge => "AnvilForge",
            Self::AnvilGrid => "AnvilGrid",
            Self::AnvilWrite => "AnvilWrite",
            Self::AnvilPress => "AnvilPress",
        }
    }

    pub fn github_repo(self) -> &'static str {
        self.name()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeedbackCategory {
    Bug,
    Feature,
    Performance,
    General,
}

impl FeedbackCategory {
    pub const ALL: &'static [FeedbackCategory] = &[
        FeedbackCategory::Bug,
        FeedbackCategory::Feature,
        FeedbackCategory::Performance,
        FeedbackCategory::General,
    ];

    pub fn label_tr(self) -> &'static str {
        match self {
            Self::Bug => "Hata Bildir",
            Self::Feature => "Özellik Önerisi",
            Self::Performance => "Performans / Çökme",
            Self::General => "Genel Görüş",
        }
    }

    pub fn github_label(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Feature => "enhancement",
            Self::Performance => "performance",
            Self::General => "feedback",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemDiagnosticSnapshot {
    pub forge_version: String,
    pub grid_version: String,
    pub write_version: String,
    pub press_version: String,
    pub os_info: String,
    pub ram_mb: u64,
    pub active_theme: String,
    pub gpu_multisampling: u16,
}

#[derive(Clone, Debug)]
pub struct FeedbackDraft {
    pub open: bool,
    pub target_app: FeedbackTargetApp,
    pub category: FeedbackCategory,
    pub title: String,
    pub description: String,
    pub include_system_info: bool,
    pub inline_notice: Option<(String, bool)>,
}

impl Default for FeedbackDraft {
    fn default() -> Self {
        Self {
            open: false,
            target_app: FeedbackTargetApp::AnvilForge,
            category: FeedbackCategory::Bug,
            title: String::new(),
            description: String::new(),
            include_system_info: true,
            inline_notice: None,
        }
    }
}

/// RFC 3986 uyumlu sorgu parametresi yüzde-kodlayıcısı (sıfır boşluk ve kontrol karakteri).
pub fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + input.len() / 3);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Geri bildirim taslağından düzenli Markdown raporu üretir.
pub fn build_feedback_markdown(
    draft: &FeedbackDraft,
    sys: Option<&SystemDiagnosticSnapshot>,
) -> String {
    let clean_title = draft.title.trim();
    let heading_title = if clean_title.is_empty() {
        format!("{} — {}", draft.target_app.name(), draft.category.label_tr())
    } else {
        clean_title.to_string()
    };
    let clean_desc = draft.description.trim();
    let body_desc = if clean_desc.is_empty() {
        "(Açıklama veya yeniden üretme adımları eklenmedi.)"
    } else {
        clean_desc
    };

    let mut md = String::with_capacity(512);
    md.push_str(&format!("# [{}] {}\n\n", draft.category.label_tr(), heading_title));
    md.push_str(&format!("- **Hedef Uygulama:** {}\n", draft.target_app.name()));
    md.push_str(&format!("- **Kategori:** {}\n\n", draft.category.label_tr()));
    md.push_str("## Açıklama / Adımlar\n\n");
    md.push_str(body_desc);
    md.push('\n');

    if draft.include_system_info {
        if let Some(s) = sys {
            md.push_str("\n## Sistem ve Anvil Sürüm Bilgileri\n\n");
            md.push_str(&format!("- **AnvilForge:** v{}\n", s.forge_version));
            md.push_str(&format!("- **AnvilGrid:** {}\n", s.grid_version));
            md.push_str(&format!("- **AnvilWrite:** {}\n", s.write_version));
            md.push_str(&format!("- **AnvilPress:** {}\n", s.press_version));
            md.push_str(&format!("- **İşletim Sistemi:** {}\n", s.os_info));
            md.push_str(&format!("- **AnvilForge Bellek (RSS):** {} MB\n", s.ram_mb));
            md.push_str(&format!("- **Aktif Tema:** {}\n", s.active_theme));
            md.push_str(&format!(
                "- **Grafik Ayarı:** `multisampling={}`\n",
                s.gpu_multisampling
            ));
        }
    }

    md
}

/// Seçili Anvil uygulaması için ön-doldurulmuş, yüzde-kodlu GitHub Issue URL'si oluşturur.
/// Başlığı 180 karakterle, son yüzde-kodlu URL uzunluğunu ise kesinlikle `<= 2000` baytla sınırlar.
pub fn build_github_issue_url(
    draft: &FeedbackDraft,
    sys: Option<&SystemDiagnosticSnapshot>,
) -> String {
    const MAX_ENCODED_URL_BYTES: usize = 2000;
    const MAX_TITLE_CHARS: usize = 180;
    const TRUNCATED_SUFFIX: &str = "\n\n... (devamı için 'Raporu Kopyala' kullanın)";

    let repo = draft.target_app.github_repo();
    let raw_title = draft.title.trim();
    let full_title = if raw_title.is_empty() {
        format!("[{}] ", draft.category.label_tr())
    } else {
        format!("[{}] {}", draft.category.label_tr(), raw_title)
    };
    let mut issue_title: String = full_title.chars().take(MAX_TITLE_CHARS).collect();

    let base_prefix = format!(
        "https://github.com/{}/{}/issues/new?title=",
        GITHUB_OWNER, repo
    );
    let label_part = format!(
        "&labels={}&body=",
        percent_encode_query(draft.category.github_label())
    );
    let enc_suffix = percent_encode_query(TRUNCATED_SUFFIX);

    let mut enc_title = percent_encode_query(&issue_title);
    let max_title_encoded = MAX_ENCODED_URL_BYTES
        .saturating_sub(base_prefix.len() + label_part.len() + enc_suffix.len() + 32);
    while enc_title.len() > max_title_encoded && !issue_title.is_empty() {
        issue_title.pop();
        enc_title = percent_encode_query(&issue_title);
    }

    let prefix = format!("{}{}{}", base_prefix, enc_title, label_part);
    let full_body = build_feedback_markdown(draft, sys);
    let enc_full_body = percent_encode_query(&full_body);
    if prefix.len() + enc_full_body.len() <= MAX_ENCODED_URL_BYTES {
        return format!("{}{}", prefix, enc_full_body);
    }

    let max_body_encoded = MAX_ENCODED_URL_BYTES.saturating_sub(prefix.len());
    if enc_suffix.len() >= max_body_encoded {
        return prefix;
    }

    let content_budget = max_body_encoded - enc_suffix.len();
    let mut end_byte = full_body.len().min(content_budget);
    while end_byte > 0 && !full_body.is_char_boundary(end_byte) {
        end_byte -= 1;
    }
    let mut enc_part = percent_encode_query(&full_body[..end_byte]);
    while enc_part.len() > content_budget && end_byte > 0 {
        let excess = enc_part.len() - content_budget;
        let step = (excess / 6).max(1);
        end_byte = end_byte.saturating_sub(step);
        while end_byte > 0 && !full_body.is_char_boundary(end_byte) {
            end_byte -= 1;
        }
        enc_part = percent_encode_query(&full_body[..end_byte]);
    }

    format!("{}{}{}", prefix, enc_part, enc_suffix)
}

/// Çalışan Windows sürümünü güvenli biçimde algılar (yasaklı marka ibaresi içermez).
pub fn detect_os_label() -> String {
    #[cfg(windows)]
    {
        if let Some(lbl) = read_windows_version_from_registry() {
            return format!("{} ({})", lbl, std::env::consts::ARCH);
        }
        format!("Windows ({})", std::env::consts::ARCH)
    }
    #[cfg(not(windows))]
    {
        format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH)
    }
}

#[cfg(windows)]
fn read_windows_version_from_registry() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    type Hkey = isize;
    const HKEY_LOCAL_MACHINE: Hkey = -2147483646;
    const KEY_READ: u32 = 0x20019;
    const REG_SZ: u32 = 1;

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

    unsafe fn read_sz(hkey: Hkey, name: &str) -> Option<String> {
        let wn = to_w(name);
        let mut vt: u32 = 0;
        let mut cb: u32 = 0;
        if RegQueryValueExW(
            hkey,
            wn.as_ptr(),
            std::ptr::null_mut(),
            &mut vt,
            std::ptr::null_mut(),
            &mut cb,
        ) != 0
            || vt != REG_SZ
            || cb < 2
            || cb > 65_536
        {
            return None;
        }
        let mut buf = vec![0u16; (cb as usize + 1) / 2];
        if RegQueryValueExW(
            hkey,
            wn.as_ptr(),
            std::ptr::null_mut(),
            &mut vt,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        ) != 0
        {
            return None;
        }
        buf.truncate((cb as usize) / 2);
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

    let sub = to_w(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut hkey: Hkey = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey == 0 {
        return None;
    }
    let build = unsafe { read_sz(hkey, "CurrentBuildNumber") };
    let display = unsafe { read_sz(hkey, "DisplayVersion") };
    unsafe {
        let _ = RegCloseKey(hkey);
    }

    let build_num: u32 = build.as_deref().and_then(|b| b.parse().ok()).unwrap_or(0);
    let win_ver = if build_num >= 22000 {
        "Windows 11"
    } else if build_num >= 10240 {
        "Windows 10"
    } else {
        "Windows"
    };
    match (display, build) {
        (Some(d), Some(b)) => Some(format!("{} {} (Derleme {})", win_ver, d, b)),
        (None, Some(b)) => Some(format!("{} (Derleme {})", win_ver, b)),
        _ => Some(win_ver.to_string()),
    }
}
