//! Saf Win32 Sistem Tepsisi (`Shell_NotifyIconW`), Windows Başlangıç Kayıt Defteri
//! (`HKCU\...\Run\AnvilForge`) ve pencere gizle/göster yardımcıları (sıfır harici crate).

use std::collections::HashMap;
use std::path::PathBuf;

use crate::catalog::AppId;
use crate::updater::{RepoRelease, UpdateTarget};

pub const MAX_TRAY_PINNED_FILES: usize = 3;
pub const CMD_PINNED_BASE: usize = 1020;

#[cfg_attr(test, allow(dead_code))]
#[derive(Clone, Debug, Default)]
pub struct TrayRuntimeState {
    pub exe_paths: HashMap<AppId, PathBuf>,
    pub installed_versions: HashMap<AppId, Option<String>>,
    pub pinned_files: Vec<(PathBuf, AppId)>,
    pub tray_enabled: bool,
    pub hidden_in_tray: bool,
    pub auto_check_updates: bool,
}

/// Sistem tepsisi sağ tık menüsü için en üstteki 3 sabitlenen dosyayı güvenli UTF-8 etiketlerle hazırlar.
pub fn build_tray_pinned_menu_items(
    pinned: &[(PathBuf, AppId)],
) -> Vec<(usize, String, PathBuf, AppId)> {
    pinned
        .iter()
        .take(MAX_TRAY_PINNED_FILES)
        .enumerate()
        .map(|(idx, (path, app))| {
            let raw_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Dosya");
            // Win32 menü metninde NUL, sekme (\t hızlandırıcı ayracı) ve kontrol karakterlerini temizle
            let sanitized: String = raw_name
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_string();
            let safe_name = if sanitized.is_empty() {
                "Dosya".to_string()
            } else {
                sanitized
            };
            let clean_name = if safe_name.chars().count() > 32 {
                let cut: String = safe_name.chars().take(31).collect();
                format!("{}…", cut)
            } else {
                safe_name
            };
            // Win32 menü kısayol çakışmasını önlemek için `&` karakterini kaçır
            let escaped_name = clean_name.replace('&', "&&");
            let label = format!("{} ({})", escaped_name, app.name());
            (CMD_PINNED_BASE + idx, label, path.clone(), *app)
        })
        .collect()
}

#[cfg_attr(test, allow(dead_code))]
#[derive(Debug)]
pub enum TrayCommand {
    ShowWindow,
    LaunchedFromTray {
        app: AppId,
        result: Result<(), String>,
    },
    ReleasesCheckedFromTray {
        results: Vec<(UpdateTarget, Result<Option<RepoRelease>, String>)>,
    },
    Quit,
}

#[cfg(all(windows, not(test)))]
mod imp {
    use super::{
        build_tray_pinned_menu_items, TrayCommand, TrayRuntimeState, CMD_PINNED_BASE,
        MAX_TRAY_PINNED_FILES,
    };
    use crate::catalog::{is_newer_version, launch_app, AppId};
    use crate::updater::{fetch_latest_release, RepoRelease, UpdateTarget, CURRENT_VERSION};
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Instant;

    type Hwnd = isize;
    type Hinstance = isize;
    type Hicon = isize;
    type Hmenu = isize;
    type Hkey = isize;
    type Wparam = usize;
    type Lparam = isize;
    type Lresult = isize;

    const HKEY_CURRENT_USER: Hkey = 0x8000_0001_u32 as i32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;

    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_COMMAND: u32 = 0x0111;
    const WM_TIMER: u32 = 0x0113;
    const WM_APP: u32 = 0x8000;
    const WM_TRAY_ICON: u32 = WM_APP + 1;
    const WM_TRAY_BALLOON: u32 = WM_APP + 2;
    const MSGFLT_ALLOW: u32 = 1;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    const WM_RBUTTONUP: u32 = 0x0205;

    const TIMER_BG_UPDATE_ID: usize = 1;
    const TIMER_BG_UPDATE_INTERVAL_MS: u32 = 60_000;
    const BG_UPDATE_INTERVAL_SECS: u64 = 1800;

    const NIM_ADD: u32 = 0x0000_0000;
    const NIM_MODIFY: u32 = 0x0000_0001;
    const NIM_DELETE: u32 = 0x0000_0002;
    const NIF_MESSAGE: u32 = 0x0000_0001;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;
    const NIF_INFO: u32 = 0x0000_0010;
    const NIIF_INFO: u32 = 0x0000_0001;

    const MF_STRING: u32 = 0x0000_0000;
    const MF_SEPARATOR: u32 = 0x0000_0800;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_BOTTOMALIGN: u32 = 0x0020;

    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const GW_OWNER: u32 = 4;

    const IMAGE_ICON: u32 = 1;
    const LR_DEFAULTSIZE: u32 = 0x0040;
    const LR_LOADFROMFILE: u32 = 0x0010;

    const CMD_SHOW: usize = 1001;
    const CMD_GRID: usize = 1002;
    const CMD_WRITE: usize = 1003;
    const CMD_PRESS: usize = 1006;
    const CMD_CHECK: usize = 1004;
    const CMD_QUIT: usize = 1005;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
        time: u32,
        pt: Point,
        lprivate: u32,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: isize,
        hbr_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: Hicon,
    }

    #[repr(C)]
    pub(crate) struct NotifyIconDataW {
        pub cb_size: u32,
        pub hwnd: Hwnd,
        pub u_id: u32,
        pub u_flags: u32,
        pub u_callback_message: u32,
        pub h_icon: Hicon,
        pub sz_tip: [u16; 128],
        pub dw_state: u32,
        pub dw_state_mask: u32,
        pub sz_info: [u16; 256],
        pub u_timeout_or_version: u32,
        pub sz_info_title: [u16; 64],
        pub dw_info_flags: u32,
        pub guid_item: [u8; 16],
        pub h_balloon_icon: Hicon,
    }

    impl Default for NotifyIconDataW {
        fn default() -> Self {
            Self {
                cb_size: std::mem::size_of::<Self>() as u32,
                hwnd: 0,
                u_id: 1,
                u_flags: 0,
                u_callback_message: 0,
                h_icon: 0,
                sz_tip: [0; 128],
                dw_state: 0,
                dw_state_mask: 0,
                sz_info: [0; 256],
                u_timeout_or_version: 0,
                sz_info_title: [0; 64],
                dw_info_flags: 0,
                guid_item: [0; 16],
                h_balloon_icon: 0,
            }
        }
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam_desired: u32,
            security_attributes: *const c_void,
            phk_result: *mut Hkey,
            disposition: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegSetValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: Hkey, value_name: *const u16) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> Hinstance;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *mut NotifyIconDataW) -> i32;
        fn ExtractIconExW(
            lpsz_file: *const u16,
            n_icon_index: i32,
            phicon_large: *mut Hicon,
            phicon_small: *mut Hicon,
            n_icons: u32,
        ) -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            hwnd_parent: Hwnd,
            h_menu: Hmenu,
            h_instance: Hinstance,
            lp_param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: Wparam, lparam: Lparam) -> Lresult;
        fn GetMessageW(lp_msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> Lresult;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: Wparam, lparam: Lparam) -> i32;
        fn PostQuitMessage(n_exit_code: i32);
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(h_menu: Hmenu, u_flags: u32, u_id_new_item: usize, lp_new_item: *const u16) -> i32;
        fn TrackPopupMenu(
            h_menu: Hmenu,
            u_flags: u32,
            x: i32,
            y: i32,
            n_reserved: i32,
            hwnd: Hwnd,
            prc_rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(h_menu: Hmenu) -> i32;
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn ShowWindow(hwnd: Hwnd, n_cmd_show: i32) -> i32;
        fn LoadImageW(
            hinst: Hinstance,
            name: *const u16,
            img_type: u32,
            cx: i32,
            cy: i32,
            fu_load: u32,
        ) -> Hicon;
        fn DestroyIcon(h_icon: Hicon) -> i32;
        fn EnumWindows(
            lp_enum_func: unsafe extern "system" fn(Hwnd, Lparam) -> i32,
            lparam: Lparam,
        ) -> i32;
        fn GetWindowThreadProcessId(hwnd: Hwnd, lpdw_process_id: *mut u32) -> u32;
        fn GetWindow(hwnd: Hwnd, u_cmd: u32) -> Hwnd;
        fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn RegisterWindowMessageW(lp_string: *const u16) -> u32;
        fn SetTimer(hwnd: Hwnd, n_id_event: usize, u_elapse: u32, lp_timer_func: usize) -> usize;
        fn KillTimer(hwnd: Hwnd, u_id_event: usize) -> i32;
        fn ChangeWindowMessageFilterEx(
            hwnd: Hwnd,
            message: u32,
            action: u32,
            p_change_filter_struct: *mut c_void,
        ) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn copy_wide_into(dst: &mut [u16], src: &str) {
        dst.fill(0);
        for (i, ch) in src.encode_utf16().take(dst.len().saturating_sub(1)).enumerate() {
            dst[i] = ch;
        }
    }

    pub fn set_windows_autostart(enable: bool) -> Result<(), String> {
        let entry_opt = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Çalıştırılabilir yol alınamadı: {}", e))?;
            Some(crate::diagnostics::validated_startup_registry_entry(&exe)?)
        } else {
            None
        };
        let subkey_str = entry_opt
            .as_ref()
            .map(|e| e.subkey.as_str())
            .unwrap_or(crate::diagnostics::AUTOSTART_RUN_SUBKEY);
        let val_name_str = entry_opt
            .as_ref()
            .map(|e| e.value_name.as_str())
            .unwrap_or(crate::diagnostics::AUTOSTART_VALUE_NAME);
        let subkey = to_wide(subkey_str);
        let val_name = to_wide(val_name_str);
        unsafe {
            let mut hkey: Hkey = 0;
            if let Some(entry) = entry_opt {
                let rc = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    KEY_SET_VALUE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                );
                if rc != 0 || hkey == 0 {
                    return Err(format!(
                        "Başlangıç kayıt defteri anahtarı oluşturulamadı (kod: {}).",
                        rc
                    ));
                }
                let wide_val = to_wide(&entry.value_data);
                let byte_len = (wide_val.len() * std::mem::size_of::<u16>()) as u32;
                let wrc = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide_val.as_ptr() as *const u8,
                    byte_len,
                );
                RegCloseKey(hkey);
                if wrc == 0 {
                    Ok(())
                } else {
                    Err(format!("Başlangıç kaydı yazılamadı (kod: {}).", wrc))
                }
            } else {
                let rc = RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                );
                // 2 = ERROR_FILE_NOT_FOUND (Run anahtarı hiç yoksa zaten kapalıdır)
                if rc == 2 {
                    return Ok(());
                }
                if rc != 0 || hkey == 0 {
                    return Err(format!("Başlangıç kayıt defteri açılamadı (kod: {}).", rc));
                }
                let drc = RegDeleteValueW(hkey, val_name.as_ptr());
                RegCloseKey(hkey);
                // 0 = başarı, 2 = ERROR_FILE_NOT_FOUND (zaten yok)
                if drc == 0 || drc == 2 {
                    Ok(())
                } else {
                    Err(format!("Başlangıç kaydı kaldırılamadı (kod: {}).", drc))
                }
            }
        }
    }

    pub fn is_windows_autostart_enabled() -> bool {
        let subkey = to_wide(crate::diagnostics::AUTOSTART_RUN_SUBKEY);
        let val_name = to_wide(crate::diagnostics::AUTOSTART_VALUE_NAME);
        unsafe {
            let mut hkey: Hkey = 0;
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            ) != 0
                || hkey == 0
            {
                return false;
            }
            let mut ty: u32 = 0;
            let mut size: u32 = 0;
            let rc = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                &mut size,
            );
            if rc != 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) || size < 4 || size > 16_384 {
                RegCloseKey(hkey);
                return false;
            }
            let mut buf = vec![0u16; (size as usize + 1) / 2];
            let rc2 = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
            );
            RegCloseKey(hkey);
            if rc2 != 0 {
                return false;
            }
            while buf.last() == Some(&0) {
                buf.pop();
            }
            let raw = String::from_utf16_lossy(&buf);
            crate::diagnostics::parse_autostart_exe_path(&raw)
                .map(|p| p.is_file())
                .unwrap_or(false)
        }
    }

    struct MainWinSearch {
        pid: u32,
        tray_hwnd: Hwnd,
        found: Hwnd,
    }

    static TRAY_HWND_GLOBAL: AtomicIsize = AtomicIsize::new(0);
    static MAIN_HWND_CACHE: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn find_main_enum(hwnd: Hwnd, lparam: Lparam) -> i32 {
        let st = &mut *(lparam as *mut MainWinSearch);
        if hwnd == st.tray_hwnd {
            return 1;
        }
        let mut wpid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        if wpid == st.pid && GetWindow(hwnd, GW_OWNER) == 0 {
            let len = GetWindowTextLengthW(hwnd);
            if len > 0 {
                let mut buf = vec![0u16; (len as usize).min(255) + 1];
                let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
                if got > 0 {
                    let title = String::from_utf16_lossy(&buf[..got as usize]);
                    if title.starts_with("AnvilForge") || title.starts_with("Anvil Forge") {
                        st.found = hwnd;
                        return 0;
                    }
                }
            }
        }
        1
    }

    fn find_main_window() -> Hwnd {
        let cached = MAIN_HWND_CACHE.load(Ordering::Relaxed);
        if cached != 0 && unsafe { IsWindow(cached) != 0 } {
            return cached;
        }
        if cached != 0 {
            MAIN_HWND_CACHE.store(0, Ordering::Relaxed);
        }
        let mut search = MainWinSearch {
            pid: std::process::id(),
            tray_hwnd: TRAY_HWND_GLOBAL.load(Ordering::Relaxed),
            found: 0,
        };
        unsafe {
            EnumWindows(find_main_enum, &mut search as *mut MainWinSearch as Lparam);
        }
        if search.found != 0 {
            MAIN_HWND_CACHE.store(search.found, Ordering::Relaxed);
        }
        search.found
    }

    pub fn is_main_window_visible() -> bool {
        let h = find_main_window();
        h != 0 && unsafe { IsWindowVisible(h) != 0 }
    }

    pub fn try_hide_main_window_if_visible() -> bool {
        let h = find_main_window();
        if h != 0 && unsafe { IsWindowVisible(h) != 0 } {
            unsafe {
                ShowWindow(h, SW_HIDE);
            }
            true
        } else {
            false
        }
    }

    pub fn hide_main_window() {
        let h = find_main_window();
        if h != 0 {
            unsafe {
                ShowWindow(h, SW_HIDE);
            }
        }
    }

    pub fn show_and_focus_main_window() {
        let h = find_main_window();
        if h != 0 {
            unsafe {
                if IsIconic(h) != 0 {
                    ShowWindow(h, SW_RESTORE);
                } else {
                    ShowWindow(h, SW_SHOW);
                }
                SetForegroundWindow(h);
            }
        }
    }

    struct TrayShared {
        tx: Sender<TrayCommand>,
        ctx: egui::Context,
        runtime: Arc<Mutex<TrayRuntimeState>>,
        lifecycle: Arc<Mutex<(Hwnd, bool)>>,
        pending_balloon: Mutex<Option<(String, String)>>,
        update_check_running: AtomicBool,
        last_bg_check: Mutex<Instant>,
    }

    impl TrayShared {
        fn post_balloon(&self, title: &str, body: &str) {
            if let Ok(mut b) = self.pending_balloon.lock() {
                *b = Some((title.to_string(), body.to_string()));
            }
            let h = {
                let guard = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
                if guard.1 {
                    0
                } else {
                    guard.0
                }
            };
            if h != 0 {
                unsafe {
                    PostMessageW(h, WM_TRAY_BALLOON, 0, 0);
                }
            }
        }
    }

    static SHARED: Mutex<Option<Arc<TrayShared>>> = Mutex::new(None);
    static TRAY_ICON_HANDLE: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
    static ACTIVATE_INSTANCE_MSG: AtomicU32 = AtomicU32::new(0);

    unsafe fn add_tray_icon(hwnd: Hwnd, icon: Hicon) {
        let mut nid = NotifyIconDataW::default();
        nid.hwnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_TIP | if icon != 0 { NIF_ICON } else { 0 };
        nid.u_callback_message = WM_TRAY_ICON;
        nid.h_icon = icon;
        copy_wide_into(&mut nid.sz_tip, "AnvilForge — Uygulama Başlatıcı");
        Shell_NotifyIconW(NIM_ADD, &mut nid);
    }

    fn launch_app_from_tray(sh: Arc<TrayShared>, app: AppId, file_arg: Option<std::path::PathBuf>) {
        std::thread::spawn(move || {
            let exe_opt = sh
                .runtime
                .lock()
                .ok()
                .and_then(|rt| rt.exe_paths.get(&app).cloned());
            let result = match (exe_opt, file_arg) {
                (Some(exe), Some(file)) => {
                    if !file.is_file() {
                        Err(format!("Dosya bulunamadı: {}", file.display()))
                    } else {
                        launch_app(&exe, Some(&file))
                    }
                }
                (Some(exe), None) => launch_app(&exe, None),
                (None, _) => Err(format!(
                    "{} kurulu değil — Uygulamalar sekmesinden tek tıkla kurabilirsiniz.",
                    app.name()
                )),
            };
            if let Err(ref err) = result {
                sh.post_balloon("AnvilForge", err);
            }
            let _ = sh
                .tx
                .send(TrayCommand::LaunchedFromTray { app, result });
            sh.ctx.request_repaint();
        });
    }

    fn spawn_tray_update_check(sh: Arc<TrayShared>, manual: bool) {
        if sh.update_check_running.swap(true, Ordering::SeqCst) {
            if manual {
                sh.post_balloon("AnvilForge", "Güncelleme denetimi zaten sürüyor...");
            }
            return;
        }
        if let Ok(mut last) = sh.last_bg_check.lock() {
            *last = Instant::now();
        }
        std::thread::spawn(move || {
            let targets = [
                UpdateTarget::Forge,
                UpdateTarget::App(AppId::AnvilGrid),
                UpdateTarget::App(AppId::AnvilWrite),
                UpdateTarget::App(AppId::AnvilPress),
            ];
            let mut handles = Vec::with_capacity(targets.len());
            for target in targets {
                handles.push(std::thread::spawn(move || {
                    (target, fetch_latest_release(target))
                }));
            }
            let mut results: Vec<(UpdateTarget, Result<Option<RepoRelease>, String>)> =
                Vec::with_capacity(targets.len());
            for h in handles {
                if let Ok(pair) = h.join() {
                    results.push(pair);
                }
            }

            let installed_versions = sh
                .runtime
                .lock()
                .map(|rt| rt.installed_versions.clone())
                .unwrap_or_default();

            let mut updates_found = 0usize;
            let mut had_error = false;
            for (target, res) in &results {
                match (target, res) {
                    (UpdateTarget::Forge, Ok(Some(rel))) => {
                        if is_newer_version(CURRENT_VERSION, &rel.version) {
                            updates_found += 1;
                        }
                    }
                    (UpdateTarget::App(id), Ok(Some(rel))) => {
                        if let Some(Some(cur_ver)) = installed_versions.get(id) {
                            if is_newer_version(cur_ver, &rel.version) {
                                updates_found += 1;
                            }
                        }
                    }
                    (_, Err(_)) => had_error = true,
                    _ => {}
                }
            }

            if updates_found > 0 {
                sh.post_balloon(
                    "AnvilForge — Güncelleme Hazır",
                    &format!(
                        "{} yeni güncelleme mevcut. Yüklemek için tepsi simgesine tıklayın.",
                        updates_found
                    ),
                );
            } else if manual {
                if had_error {
                    sh.post_balloon(
                        "AnvilForge — Güncelleme",
                        "Bazı uygulamalar için sürüm denetimi tamamlanamadı.",
                    );
                } else {
                    sh.post_balloon(
                        "AnvilForge — Güncel",
                        "Tüm Anvil uygulamaları güncel.",
                    );
                }
            }

            let _ = sh
                .tx
                .send(TrayCommand::ReleasesCheckedFromTray { results });
            sh.ctx.request_repaint();
            sh.update_check_running.store(false, Ordering::SeqCst);
        });
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        let tb_msg = TASKBAR_CREATED_MSG.load(Ordering::SeqCst);
        if tb_msg != 0 && msg == tb_msg {
            let icon = TRAY_ICON_HANDLE.load(Ordering::SeqCst);
            add_tray_icon(hwnd, icon);
            return 0;
        }
        let act_msg = ACTIVATE_INSTANCE_MSG.load(Ordering::SeqCst);
        if act_msg != 0 && msg == act_msg {
            show_and_focus_main_window();
            if let Ok(guard) = SHARED.lock() {
                if let Some(ref sh) = *guard {
                    let _ = sh.tx.send(TrayCommand::ShowWindow);
                    sh.ctx.request_repaint();
                }
            }
            return 0;
        }

        match msg {
            WM_TRAY_ICON => {
                let ev = (lparam as u32) & 0xFFFF;
                if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                    show_and_focus_main_window();
                    if let Ok(guard) = SHARED.lock() {
                        if let Some(ref sh) = *guard {
                            let _ = sh.tx.send(TrayCommand::ShowWindow);
                            sh.ctx.request_repaint();
                        }
                    }
                } else if ev == WM_RBUTTONUP {
                    let hmenu = CreatePopupMenu();
                    if hmenu != 0 {
                        let s_show = to_wide("AnvilForge'u Göster");
                        let s_grid = to_wide("+ Yeni Tablo (AnvilGrid)");
                        let s_write = to_wide("+ Yeni Belge (AnvilWrite)");
                        let s_press = to_wide("+ PDF Düzenle (AnvilPress)");
                        let s_chk = to_wide("Güncellemeleri Denetle");
                        let s_quit = to_wide("Çıkış");
                        AppendMenuW(hmenu, MF_STRING, CMD_SHOW, s_show.as_ptr());
                        AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(hmenu, MF_STRING, CMD_GRID, s_grid.as_ptr());
                        AppendMenuW(hmenu, MF_STRING, CMD_WRITE, s_write.as_ptr());
                        AppendMenuW(hmenu, MF_STRING, CMD_PRESS, s_press.as_ptr());

                        let pinned_snapshot = SHARED
                            .lock()
                            .ok()
                            .and_then(|g| {
                                g.as_ref()
                                    .and_then(|sh| sh.runtime.lock().ok().map(|rt| rt.pinned_files.clone()))
                            })
                            .unwrap_or_default();
                        let pinned_items = build_tray_pinned_menu_items(&pinned_snapshot);
                        if !pinned_items.is_empty() {
                            AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                            for (cmd_id, label, _, _) in &pinned_items {
                                let wl = to_wide(label);
                                AppendMenuW(hmenu, MF_STRING, *cmd_id, wl.as_ptr());
                            }
                        }

                        AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(hmenu, MF_STRING, CMD_CHECK, s_chk.as_ptr());
                        AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
                        AppendMenuW(hmenu, MF_STRING, CMD_QUIT, s_quit.as_ptr());

                        let mut pt = Point { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        TrackPopupMenu(
                            hmenu,
                            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            std::ptr::null(),
                        );
                        PostMessageW(hwnd, WM_NULL, 0, 0);
                        DestroyMenu(hmenu);
                    }
                }
                0
            }
            WM_COMMAND => {
                let cmd_id = wparam & 0xFFFF;
                let shared_opt = SHARED.lock().ok().and_then(|g| g.clone());
                match cmd_id {
                    CMD_SHOW => {
                        show_and_focus_main_window();
                        if let Some(sh) = shared_opt {
                            let _ = sh.tx.send(TrayCommand::ShowWindow);
                            sh.ctx.request_repaint();
                        }
                    }
                    CMD_GRID => {
                        if let Some(sh) = shared_opt {
                            launch_app_from_tray(sh, AppId::AnvilGrid, None);
                        }
                    }
                    CMD_WRITE => {
                        if let Some(sh) = shared_opt {
                            launch_app_from_tray(sh, AppId::AnvilWrite, None);
                        }
                    }
                    CMD_PRESS => {
                        if let Some(sh) = shared_opt {
                            launch_app_from_tray(sh, AppId::AnvilPress, None);
                        }
                    }
                    id if (CMD_PINNED_BASE..CMD_PINNED_BASE + MAX_TRAY_PINNED_FILES)
                        .contains(&id) =>
                    {
                        if let Some(sh) = shared_opt {
                            let idx = id - CMD_PINNED_BASE;
                            let target = sh
                                .runtime
                                .lock()
                                .ok()
                                .and_then(|rt| rt.pinned_files.get(idx).cloned());
                            if let Some((path, app)) = target {
                                launch_app_from_tray(sh, app, Some(path));
                            }
                        }
                    }
                    CMD_CHECK => {
                        if let Some(sh) = shared_opt {
                            spawn_tray_update_check(sh, true);
                        }
                    }
                    CMD_QUIT => {
                        show_and_focus_main_window();
                        if let Some(sh) = shared_opt {
                            let _ = sh.tx.send(TrayCommand::Quit);
                            sh.ctx.request_repaint();
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_TIMER => {
                if wparam == TIMER_BG_UPDATE_ID {
                    if let Some(sh) = SHARED.lock().ok().and_then(|g| g.clone()) {
                        let should_check = sh
                            .runtime
                            .lock()
                            .map(|rt| {
                                rt.tray_enabled && rt.hidden_in_tray && rt.auto_check_updates
                            })
                            .unwrap_or(false);
                        if should_check {
                            let due = sh
                                .last_bg_check
                                .lock()
                                .map(|t| t.elapsed().as_secs() >= BG_UPDATE_INTERVAL_SECS)
                                .unwrap_or(false);
                            if due {
                                spawn_tray_update_check(sh, false);
                            }
                        }
                    }
                }
                0
            }
            WM_TRAY_BALLOON => {
                let data = SHARED
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|s| s.pending_balloon.lock().ok()?.take()));
                if let Some((title, body)) = data {
                    let mut nid = NotifyIconDataW::default();
                    nid.hwnd = hwnd;
                    nid.u_id = 1;
                    nid.u_flags = NIF_INFO;
                    nid.dw_info_flags = NIIF_INFO;
                    copy_wide_into(&mut nid.sz_info_title, &title);
                    copy_wide_into(&mut nid.sz_info, &body);
                    Shell_NotifyIconW(NIM_MODIFY, &mut nid);
                }
                0
            }
            WM_CLOSE => {
                KillTimer(hwnd, TIMER_BG_UPDATE_ID);
                let mut nid = NotifyIconDataW::default();
                nid.hwnd = hwnd;
                nid.u_id = 1;
                Shell_NotifyIconW(NIM_DELETE, &mut nid);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let ico = TRAY_ICON_HANDLE.swap(0, Ordering::SeqCst);
                if ico != 0 {
                    DestroyIcon(ico);
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn load_tray_icon(hinst: Hinstance) -> Hicon {
        unsafe {
            // 1. Gömülü .ico kaynağı (ID = 1, build.rs)
            let h = LoadImageW(hinst, 1usize as *const u16, IMAGE_ICON, 16, 16, LR_DEFAULTSIZE);
            if h != 0 {
                return h;
            }
            // 2. Çalışan exe dosyasından küçük simge ayıkla
            if let Ok(exe) = std::env::current_exe() {
                let wide = to_wide(&exe.to_string_lossy());
                let mut small: Hicon = 0;
                if ExtractIconExW(wide.as_ptr(), 0, std::ptr::null_mut(), &mut small, 1) > 0
                    && small != 0
                {
                    return small;
                }
                // 3. Yan klasördeki `anvilforge.ico` dosyası yedeği
                if let Some(dir) = exe.parent() {
                    let ico = dir.join("anvilforge.ico");
                    if ico.is_file() {
                        let wp = to_wide(&ico.to_string_lossy());
                        let fh = LoadImageW(0, wp.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE);
                        if fh != 0 {
                            return fh;
                        }
                    }
                }
            }
            0
        }
    }

    pub struct SystemTrayHandle {
        lifecycle: Arc<Mutex<(Hwnd, bool)>>,
        shared: Arc<TrayShared>,
        join: Option<JoinHandle<()>>,
    }

    impl SystemTrayHandle {
        pub fn start(
            tx: Sender<TrayCommand>,
            ctx: egui::Context,
            runtime: Arc<Mutex<TrayRuntimeState>>,
        ) -> Self {
            let lifecycle = Arc::new(Mutex::new((0 as Hwnd, false)));
            let shared = Arc::new(TrayShared {
                tx,
                ctx,
                runtime,
                lifecycle: Arc::clone(&lifecycle),
                pending_balloon: Mutex::new(None),
                update_check_running: AtomicBool::new(false),
                last_bg_check: Mutex::new(Instant::now()),
            });
            if let Ok(mut g) = SHARED.lock() {
                *g = Some(Arc::clone(&shared));
            }
            let lifecycle_clone = Arc::clone(&lifecycle);
            let join = std::thread::spawn(move || unsafe {
                let tb_name = to_wide("TaskbarCreated");
                let tb_msg = RegisterWindowMessageW(tb_name.as_ptr());
                TASKBAR_CREATED_MSG.store(tb_msg, Ordering::SeqCst);

                let act_name = to_wide(crate::win_chrome::ACTIVATE_INSTANCE_MSG_NAME);
                let act_msg = RegisterWindowMessageW(act_name.as_ptr());
                ACTIVATE_INSTANCE_MSG.store(act_msg, Ordering::SeqCst);

                let hinst = GetModuleHandleW(std::ptr::null());
                let cls_name = to_wide("AnvilForgeTrayWndClass");
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: 0,
                    lpfn_wnd_proc: tray_wnd_proc,
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance: hinst,
                    h_icon: 0,
                    h_cursor: 0,
                    hbr_background: 0,
                    lpsz_menu_name: std::ptr::null(),
                    lpsz_class_name: cls_name.as_ptr(),
                    h_icon_sm: 0,
                };
                RegisterClassExW(&wc);

                let hwnd = CreateWindowExW(
                    0,
                    cls_name.as_ptr(),
                    cls_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    hinst,
                    std::ptr::null_mut(),
                );
                if hwnd == 0 {
                    return;
                }

                let should_abort = {
                    let mut guard = lifecycle_clone.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.1 {
                        true
                    } else {
                        guard.0 = hwnd;
                        false
                    }
                };
                if should_abort {
                    DestroyWindow(hwnd);
                    return;
                }
                TRAY_HWND_GLOBAL.store(hwnd, Ordering::SeqCst);
                if act_msg != 0 {
                    // UIPI koruması: yükseltilmiş (admin) oturumda çalışan tepsi penceresi,
                    // normal kullanıcıdan gelen tek-örnek uyandırma mesajını kabul etmelidir.
                    let _ = ChangeWindowMessageFilterEx(
                        hwnd,
                        act_msg,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                }

                let icon = load_tray_icon(hinst);
                TRAY_ICON_HANDLE.store(icon, Ordering::SeqCst);
                add_tray_icon(hwnd, icon);
                SetTimer(hwnd, TIMER_BG_UPDATE_ID, TIMER_BG_UPDATE_INTERVAL_MS, 0);

                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                {
                    let mut guard = lifecycle_clone.lock().unwrap_or_else(|e| e.into_inner());
                    guard.0 = 0;
                }
                TRAY_HWND_GLOBAL.store(0, Ordering::SeqCst);
            });

            Self {
                lifecycle,
                shared,
                join: Some(join),
            }
        }

        pub fn show_balloon(&self, title: &str, body: &str) {
            self.shared.post_balloon(title, body);
        }
    }

    impl Drop for SystemTrayHandle {
        fn drop(&mut self) {
            let hwnd_to_close = {
                let mut guard = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
                guard.1 = true;
                let h = guard.0;
                guard.0 = 0;
                h
            };
            if hwnd_to_close != 0 {
                unsafe {
                    PostMessageW(hwnd_to_close, WM_CLOSE, 0, 0);
                }
            }
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            if let Ok(mut g) = SHARED.lock() {
                *g = None;
            }
        }
    }
}

#[cfg(any(not(windows), test))]
mod imp {
    use super::{TrayCommand, TrayRuntimeState};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    pub fn set_windows_autostart(_enable: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn is_windows_autostart_enabled() -> bool {
        false
    }

    pub fn is_main_window_visible() -> bool {
        true
    }
    pub fn try_hide_main_window_if_visible() -> bool {
        true
    }
    pub fn hide_main_window() {}
    pub fn show_and_focus_main_window() {}

    pub struct SystemTrayHandle;
    impl SystemTrayHandle {
        pub fn start(
            _tx: Sender<TrayCommand>,
            _ctx: egui::Context,
            _runtime: Arc<Mutex<TrayRuntimeState>>,
        ) -> Self {
            Self
        }
        pub fn show_balloon(&self, _title: &str, _body: &str) {}
    }
}

pub use imp::{
    hide_main_window, is_main_window_visible, is_windows_autostart_enabled, set_windows_autostart,
    show_and_focus_main_window, try_hide_main_window_if_visible, SystemTrayHandle,
};
