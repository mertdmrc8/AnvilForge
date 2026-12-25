//! Windows kullanıcı bazlı (`HKCU`) dosya ilişkilendirme ve Varsayılan Programlar kaydı.
//!
//! - Yönetici izni gerektirmeden ve Windows `UserChoice` korumasını aşmaya çalışmadan
//!   yalnızca belgelenmiş `HKCU\Software\Classes`, `OpenWithProgids`,
//!   `HKCU\Software\<App>\Capabilities` ve `HKCU\Software\RegisteredApplications`
//!   anahtarlarını yazar.
//! - Ardından kullanıcının tek tıkla onaylaması için Windows 10/11 `ms-settings:defaultapps`
//!   sayfasını açar.

use std::path::Path;

use crate::catalog::AppId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryStringEntry {
    pub subkey: String,
    /// Boş dize `""`, kayıt defteri `(Varsayılan)` değerini temsil eder.
    pub value_name: String,
    pub value_data: String,
}

/// Her Anvil uygulaması için varsayılan program kaydına dahil edilen uzantılar (noktalı biçim).
pub fn default_extensions_for_app(app: AppId) -> &'static [&'static str] {
    match app {
        AppId::AnvilGrid => &[".xlsx", ".xlsm", ".xls", ".xlsb", ".ods", ".csv", ".tsv"],
        AppId::AnvilWrite => &[".docx", ".odt", ".rtf", ".md", ".txt"],
        AppId::AnvilPress => &[".pdf"],
    }
}

/// Her Anvil uygulaması için kardeş uygulamalarla (AnvilGrid / AnvilWrite / AnvilPress)
/// birebir aynı kanonik Windows ProgID adını döndürür.
pub fn canonical_prog_id(app: AppId) -> &'static str {
    match app {
        AppId::AnvilGrid => "AnvilGrid.Spreadsheet",
        AppId::AnvilWrite => "AnvilWrite.Document",
        AppId::AnvilPress => "AnvilPress.PDF",
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn prog_id_for_ext(app: AppId, _ext: &str) -> String {
    canonical_prog_id(app).to_string()
}

fn canonical_friendly_type_name(app: AppId) -> String {
    match app {
        AppId::AnvilGrid => "AnvilGrid Elektronik Tablo".to_string(),
        AppId::AnvilWrite => "AnvilWrite Belgesi".to_string(),
        AppId::AnvilPress => "AnvilPress PDF Belgesi".to_string(),
    }
}

/// Kayıt defteri komut satırına yazılacak `.exe` yolunu normalize eder:
/// `/` → `\` dönüştürür, `< 260` karakterse `\\?\` önekini temizler; göreceli yolları,
/// ortam değişkeni (`%`) enjeksiyonunu, `"` ve kontrol karakterlerini reddeder.
pub fn normalize_registry_exe_path(exe_path: &Path) -> Result<String, String> {
    let mut s = exe_path.to_string_lossy().replace('/', "\\");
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
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err("Çalıştırılabilir dosya yolu boş olamaz.".to_string());
    }
    if trimmed.contains('"') || trimmed.contains('%') || trimmed.chars().any(char::is_control) {
        return Err(
            "Çalıştırılabilir dosya yolu geçersiz tırnak, '%' veya kontrol karakteri içeriyor."
                .to_string(),
        );
    }
    let is_abs_drive = trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && trimmed.as_bytes()[2] == b'\\';
    let is_unc = trimmed.starts_with(r"\\") && trimmed.len() > 2;
    let is_unix_abs = cfg!(not(windows)) && trimmed.starts_with('/');
    if !(is_abs_drive || is_unc || is_unix_abs) {
        return Err(
            "Çalıştırılabilir dosya yolu tam (mutlak) bir yol olmalıdır.".to_string(),
        );
    }
    Ok(trimmed.to_string())
}

/// Belirli bir Anvil uygulaması ve `.exe` yolu için yazılacak tüm `HKCU` kayıt defteri
/// girdilerini saf, test edilebilir bir liste olarak üretir (kayıt defterini DEĞİŞTİRMEZ).
pub fn default_app_registry_entries(app: AppId, exe_path: &Path) -> Vec<RegistryStringEntry> {
    let app_name = app.name();
    let exe_str = normalize_registry_exe_path(exe_path).unwrap_or_else(|_| {
        exe_path
            .to_string_lossy()
            .replace('/', "\\")
            .chars()
            .filter(|c| *c != '"' && !c.is_control())
            .collect()
    });
    let open_cmd = format!("\"{}\" \"%1\"", exe_str);
    let default_icon = format!("\"{}\",0", exe_str);
    let cap_subkey = format!(r"Software\{}\Capabilities", app_name);
    let cap_assoc_subkey = format!(r"{}\FileAssociations", cap_subkey);

    let mut entries = Vec::new();
    let prog_id = canonical_prog_id(app).to_string();

    // 1. Applications\<ExeName>\shell\open\command
    entries.push(RegistryStringEntry {
        subkey: format!(
            r"Software\Classes\Applications\{}\shell\open\command",
            app.exe_name()
        ),
        value_name: String::new(),
        value_data: open_cmd.clone(),
    });

    // 2. Kanonik ProgId tanımı, simge ve açma komutu
    entries.push(RegistryStringEntry {
        subkey: format!(r"Software\Classes\{}", prog_id),
        value_name: String::new(),
        value_data: canonical_friendly_type_name(app),
    });
    entries.push(RegistryStringEntry {
        subkey: format!(r"Software\Classes\{}\DefaultIcon", prog_id),
        value_name: String::new(),
        value_data: default_icon,
    });
    entries.push(RegistryStringEntry {
        subkey: format!(r"Software\Classes\{}\shell\open\command", prog_id),
        value_name: String::new(),
        value_data: open_cmd,
    });

    // 3. Uzantı bazlı OpenWithProgids ve Capabilities\FileAssociations
    for &ext in default_extensions_for_app(app) {
        entries.push(RegistryStringEntry {
            subkey: format!(r"Software\Classes\{}\OpenWithProgids", ext),
            value_name: prog_id.clone(),
            value_data: String::new(),
        });
        entries.push(RegistryStringEntry {
            subkey: cap_assoc_subkey.clone(),
            value_name: ext.to_string(),
            value_data: prog_id.clone(),
        });
    }

    // 4. Capabilities üst-verileri
    entries.push(RegistryStringEntry {
        subkey: cap_subkey.clone(),
        value_name: "ApplicationName".to_string(),
        value_data: app_name.to_string(),
    });
    entries.push(RegistryStringEntry {
        subkey: cap_subkey.clone(),
        value_name: "ApplicationDescription".to_string(),
        value_data: format!("{} — {}", app_name, app.tagline_tr()),
    });

    // 5. `Software\RegisteredApplications\<App>` EN SON yazılır: yalnızca tüm ProgId ve
    // FileAssociations anahtarları eksiksiz yazıldıktan sonra Windows'a duyurulur.
    entries.push(RegistryStringEntry {
        subkey: r"Software\RegisteredApplications".to_string(),
        value_name: app_name.to_string(),
        value_data: cap_subkey,
    });

    entries
}

/// Kurulu bir Anvil uygulamasını geçerli kullanıcı (`HKCU`) için Windows varsayılan program
/// adayı olarak kaydeder. Başarılıysa kaydedilen uzantı sayısını döndürür.
pub fn register_app_as_default(app: AppId, exe_path: &Path) -> Result<usize, String> {
    let meta = std::fs::symlink_metadata(exe_path).map_err(|_| {
        format!(
            "{} çalıştırılabilir dosyası bulunamadı: {}",
            app.name(),
            exe_path.display()
        )
    })?;
    let is_reparse = meta.file_type().is_symlink() || {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            (meta.file_attributes() & 0x0400) != 0
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    if is_reparse || !meta.is_file() {
        return Err(format!(
            "{} çalıştırılabilir yolu geçerli bir yerel dosya değil: {}",
            app.name(),
            exe_path.display()
        ));
    }
    let is_exe = exe_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe {
        return Err(format!(
            "{} için yalnızca .exe çalıştırılabilir dosyası varsayılan program olarak kaydedilebilir.",
            app.name()
        ));
    }
    let _validated = normalize_registry_exe_path(exe_path)?;

    let entries = default_app_registry_entries(app, exe_path);
    let ext_count = default_extensions_for_app(app).len();

    #[cfg(windows)]
    {
        write_hkcu_string_entries(&entries)?;
        notify_shell_associations_changed();
    }
    #[cfg(not(windows))]
    {
        let _ = entries;
    }

    Ok(ext_count)
}

/// Windows 10/11 Varsayılan Uygulamalar ayar sayfasını (`ms-settings:defaultapps`) açar.
pub fn open_windows_default_apps_settings() -> Result<(), String> {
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
        let target: Vec<u16> = OsStr::new("ms-settings:defaultapps")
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
                1,
            )
        };
        if res > 32 {
            Ok(())
        } else {
            Err(format!(
                "Windows Varsayılan Uygulamalar sayfası açılamadı (kod: {}).",
                res
            ))
        }
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(windows)]
fn write_hkcu_string_entries(entries: &[RegistryStringEntry]) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = -2147483647;
    const KEY_READ_WRITE: u32 = 0x2001F;
    const REG_SZ: u32 = 1;
    const REG_CREATED_NEW_KEY: u32 = 1;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const std::ffi::c_void,
            phk_result: *mut Hkey,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: Hkey, lp_value_name: *const u16) -> i32;
        fn RegDeleteKeyW(hkey: Hkey, lp_sub_key: *const u16) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    fn to_w(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    struct RegRollbackItem {
        subkey: String,
        value_name: String,
        prev_val: Option<(u32, Vec<u8>)>,
        created_new_key: bool,
    }

    unsafe fn read_existing_value(hkey: Hkey, name_ptr: *const u16) -> Option<(u32, Vec<u8>)> {
        let mut val_type: u32 = 0;
        let mut cb_data: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null_mut(),
            &mut val_type,
            std::ptr::null_mut(),
            &mut cb_data,
        );
        if rc != 0 || cb_data > 65_536 {
            return None;
        }
        let mut buf = vec![0u8; cb_data as usize];
        let rc2 = RegQueryValueExW(
            hkey,
            name_ptr,
            std::ptr::null_mut(),
            &mut val_type,
            buf.as_mut_ptr(),
            &mut cb_data,
        );
        if rc2 != 0 {
            return None;
        }
        buf.truncate(cb_data as usize);
        Some((val_type, buf))
    }

    unsafe fn rollback_hkcu(applied: Vec<RegRollbackItem>) {
        for item in applied.into_iter().rev() {
            let wsub = to_w(&item.subkey);
            let mut hkey: Hkey = 0;
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wsub.as_ptr(),
                0,
                KEY_READ_WRITE,
                &mut hkey,
            ) == 0
                && hkey != 0
            {
                let wname_opt = if item.value_name.is_empty() {
                    None
                } else {
                    Some(to_w(&item.value_name))
                };
                let name_ptr = wname_opt
                    .as_ref()
                    .map(|v| v.as_ptr())
                    .unwrap_or(std::ptr::null());
                if let Some((prev_type, prev_bytes)) = item.prev_val {
                    let _ = RegSetValueExW(
                        hkey,
                        name_ptr,
                        0,
                        prev_type,
                        prev_bytes.as_ptr(),
                        prev_bytes.len() as u32,
                    );
                } else {
                    let _ = RegDeleteValueW(hkey, name_ptr);
                }
                let _ = RegCloseKey(hkey);
            }
            if item.created_new_key {
                let _ = RegDeleteKeyW(HKEY_CURRENT_USER, wsub.as_ptr());
            }
        }
    }

    let mut applied: Vec<RegRollbackItem> = Vec::with_capacity(entries.len());

    for entry in entries {
        let wsub = to_w(&entry.subkey);
        let mut hkey: Hkey = 0;
        let mut disposition: u32 = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wsub.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_READ_WRITE,
                std::ptr::null(),
                &mut hkey,
                &mut disposition,
            )
        };
        if rc != 0 || hkey == 0 {
            unsafe {
                rollback_hkcu(applied);
            }
            return Err(format!(
                "Kayıt defteri anahtarı oluşturulamadı ({} · hata: {})",
                entry.subkey, rc
            ));
        }

        let wval = to_w(&entry.value_data);
        let cb_data = (wval.len() * 2) as u32;
        let wname_opt = if entry.value_name.is_empty() {
            None
        } else {
            Some(to_w(&entry.value_name))
        };
        let name_ptr = wname_opt
            .as_ref()
            .map(|v| v.as_ptr())
            .unwrap_or(std::ptr::null());
        let prev_val = unsafe { read_existing_value(hkey, name_ptr) };

        let rc_set = unsafe {
            RegSetValueExW(
                hkey,
                name_ptr,
                0,
                REG_SZ,
                wval.as_ptr() as *const u8,
                cb_data,
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if rc_set != 0 {
            if disposition == REG_CREATED_NEW_KEY {
                unsafe {
                    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, wsub.as_ptr());
                }
            }
            unsafe {
                rollback_hkcu(applied);
            }
            return Err(format!(
                "Kayıt defteri değeri yazılamadı ({} / {} · hata: {})",
                entry.subkey, entry.value_name, rc_set
            ));
        }

        applied.push(RegRollbackItem {
            subkey: entry.subkey.clone(),
            value_name: entry.value_name.clone(),
            prev_val,
            created_new_key: disposition == REG_CREATED_NEW_KEY,
        });
    }
    Ok(())
}

#[cfg(windows)]
fn notify_shell_associations_changed() {
    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;

    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(
            w_event_id: i32,
            u_flags: u32,
            dw_item1: *const std::ffi::c_void,
            dw_item2: *const std::ffi::c_void,
        );
    }

    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}
