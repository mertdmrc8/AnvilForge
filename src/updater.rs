//! GitHub Releases tabanlı, API kota sınırsız (403'süz) sürüm denetleyici ve güvenli Win32 kurulum motoru.
//!
//! - Doğrudan `releases/latest` 302 yönlendirmesini zaman aşımlı HTTPS istemcisiyle okur.
//! - İndirme boyutu üst sınırlıdır (256 MB) ve geçici dosya adı benzersizdir.
//! - Kurulumu PowerShell kabuğu OLMADAN doğrudan Win32 `ShellExecuteExW("runas", ...)` ile başlatır;
//!   uygulama kurulumlarında Inno Setup tamamlanana dek bekler (`WaitForSingleObject`) ve ardından
//!   durumu otomatik yeniler.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;

use crate::catalog::AppId;

pub const GITHUB_OWNER: &str = "mertdmrc8";
pub const FORGE_REPO: &str = "AnvilForge";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;
static DL_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct RepoRelease {
    pub version: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub is_setup_installer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateTarget {
    Forge,
    App(AppId),
}

impl UpdateTarget {
    pub fn repo_name(self) -> Option<&'static str> {
        match self {
            Self::Forge => Some(FORGE_REPO),
            Self::App(id) => id.github_repo(),
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Forge => "Anvil Forge",
            Self::App(id) => id.name(),
        }
    }

    pub fn setup_prefix(self) -> &'static str {
        match self {
            Self::Forge => "AnvilForge",
            Self::App(AppId::AnvilGrid) => "AnvilGrid",
            Self::App(AppId::AnvilWrite) => "AnvilWrite",
            Self::App(AppId::AnvilPress) => "AnvilPress",
        }
    }
}

#[derive(Debug)]
pub enum ForgeBgEvent {
    ReleaseChecked {
        generation: u64,
        target: UpdateTarget,
        result: Result<Option<RepoRelease>, String>,
    },
    InstallProgress {
        target: UpdateTarget,
        status: String,
    },
    InstallFinished {
        target: UpdateTarget,
        is_self_update: bool,
    },
    UninstallFinished {
        id: AppId,
    },
    InstallError {
        target: UpdateTarget,
        error: String,
    },
}

fn build_https_agent() -> Result<ureq::Agent, String> {
    let tls = native_tls::TlsConnector::new()
        .map_err(|e| format!("TLS bağlantısı başlatılamadı: {}", e))?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(tls))
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build())
}

pub fn cleanup_old_binary() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("old.exe");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Tek bir GitHub deposunun en son sürümünü kota sınırı olmadan sorgular.
pub fn fetch_latest_release(target: UpdateTarget) -> Result<Option<RepoRelease>, String> {
    let Some(repo) = target.repo_name() else {
        return Ok(None);
    };
    let agent = build_https_agent()?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let latest_url = format!(
        "https://github.com/{}/{}/releases/latest?_={}",
        GITHUB_OWNER, repo, ts
    );
    let ua = format!("AnvilForge/{}", CURRENT_VERSION);

    let resp = agent
        .head(&latest_url)
        .set("User-Agent", &ua)
        .set("Cache-Control", "no-cache")
        .set("Pragma", "no-cache")
        .call();
    let final_url = match resp {
        Ok(r) => r.get_url().to_string(),
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(format!("Bağlantı hatası: {}", e)),
    };

    let Some((_, tag_part)) = final_url.rsplit_once("/releases/tag/") else {
        return Ok(None);
    };
    let tag_name = tag_part
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if tag_name.is_empty() {
        return Ok(None);
    }

    let clean_ver = tag_name.trim_start_matches('v').trim();
    let Ok(parsed) = Version::parse(clean_ver) else {
        return Ok(None);
    };

    let prefix = target.setup_prefix();
    let setup_name = format!("{}-Setup-{}.exe", prefix, tag_name);
    let setup_url = format!(
        "https://github.com/{}/{}/releases/download/{}/{}",
        GITHUB_OWNER, repo, tag_name, setup_name
    );

    // Yalnızca gerçek Inno Setup kurulum paketini otomatik indir-kur olarak işaretle;
    // aksi durumda kullanıcıyı güvenle GitHub sürüm sayfasına yönlendir.
    let (download_url, is_setup) =
        if agent.head(&setup_url).set("User-Agent", &ua).call().is_ok() {
            (Some(setup_url), true)
        } else {
            (None, false)
        };

    Ok(Some(RepoRelease {
        version: parsed.to_string(),
        html_url: final_url,
        download_url,
        is_setup_installer: is_setup,
    }))
}

/// Forge + AnvilGrid + AnvilWrite + AnvilPress sürümlerini arka planda paralel olarak denetler.
pub fn check_all_releases_async(generation: u64, tx: Sender<ForgeBgEvent>, ctx: egui::Context) -> usize {
    let targets = [
        UpdateTarget::Forge,
        UpdateTarget::App(AppId::AnvilGrid),
        UpdateTarget::App(AppId::AnvilWrite),
        UpdateTarget::App(AppId::AnvilPress),
    ];
    for target in targets {
        let tx_c = tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let result = fetch_latest_release(target);
            let _ = tx_c.send(ForgeBgEvent::ReleaseChecked {
                generation,
                target,
                result,
            });
            ctx_c.request_repaint();
        });
    }
    targets.len()
}

/// Seçili uygulama (veya Forge'un kendisi) için Setup kurulum paketini indirip Win32 UAC ile çalıştırır.
pub fn download_and_install_async(
    target: UpdateTarget,
    download_url: String,
    tx: Sender<ForgeBgEvent>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let _ = tx.send(ForgeBgEvent::InstallProgress {
            target,
            status: "İndiriliyor...".to_string(),
        });
        ctx.request_repaint();

        let agent = match build_https_agent() {
            Ok(a) => a,
            Err(e) => {
                let _ = tx.send(ForgeBgEvent::InstallError { target, error: e });
                ctx.request_repaint();
                return;
            }
        };

        let resp = match agent
            .get(&download_url)
            .set("User-Agent", &format!("AnvilForge/{}", CURRENT_VERSION))
            .call()
        {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(ForgeBgEvent::InstallError {
                    target,
                    error: format!("İndirme hatası: {}", e),
                });
                ctx.request_repaint();
                return;
            }
        };

        let mut reader = resp.into_reader().take(MAX_INSTALLER_BYTES + 1);
        let mut bytes = Vec::with_capacity(6 * 1024 * 1024);
        if let Err(e) = reader.read_to_end(&mut bytes) {
            let _ = tx.send(ForgeBgEvent::InstallError {
                target,
                error: format!("Akış okuma hatası: {}", e),
            });
            ctx.request_repaint();
            return;
        }
        if bytes.len() < 100_000 || (bytes.len() as u64) > MAX_INSTALLER_BYTES {
            let _ = tx.send(ForgeBgEvent::InstallError {
                target,
                error: "İndirilen kurulum dosyası boyut doğrulamasından geçemedi.".to_string(),
            });
            ctx.request_repaint();
            return;
        }

        let dir = std::env::temp_dir().join("AnvilForge_Downloads");
        let _ = std::fs::create_dir_all(&dir);
        let seq = DL_SEQ.fetch_add(1, Ordering::Relaxed);
        let fname = format!(
            "{}_setup_{}_{}.exe",
            target.setup_prefix(),
            std::process::id(),
            seq
        );
        let out_path: PathBuf = dir.join(fname);
        if let Err(e) = std::fs::write(&out_path, &bytes) {
            let _ = tx.send(ForgeBgEvent::InstallError {
                target,
                error: format!("Geçici dosya yazılamadı: {}", e),
            });
            ctx.request_repaint();
            return;
        }

        let is_self_update = target == UpdateTarget::Forge;
        let _ = tx.send(ForgeBgEvent::InstallProgress {
            target,
            status: if is_self_update {
                "Kurulum başlatılıyor...".to_string()
            } else {
                "Kuruluyor...".to_string()
            },
        });
        ctx.request_repaint();

        // Kendi güncellememizde beklemeyiz (Forge kapanmalı ki setup üzerine yazabilsin);
        // AnvilGrid / AnvilWrite kurulumunda Inno Setup bitene kadar bekleriz ki sürüm hemen güncellensin!
        let wait_for_exit = !is_self_update;
        match launch_setup_elevated_win32(&out_path, wait_for_exit) {
            Ok(()) => {
                if wait_for_exit {
                    let _ = std::fs::remove_file(&out_path);
                }
                let _ = tx.send(ForgeBgEvent::InstallFinished {
                    target,
                    is_self_update,
                });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&out_path);
                let _ = tx.send(ForgeBgEvent::InstallError { target, error: e });
            }
        }
        ctx.request_repaint();
    });
}

/// Kurulu bir Anvil uygulamasının Inno Setup kaldırıcısını (`unins000.exe`) Win32 UAC ile çalıştırır
/// ve tamamlanınca yerel durumu yenilemesi için olayı iletir.
pub fn uninstall_app_async(
    id: AppId,
    uninstaller_path: PathBuf,
    tx: Sender<ForgeBgEvent>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let target = UpdateTarget::App(id);
        let _ = tx.send(ForgeBgEvent::InstallProgress {
            target,
            status: "Kaldırılıyor...".to_string(),
        });
        ctx.request_repaint();

        match launch_setup_elevated_win32(&uninstaller_path, true) {
            Ok(()) => {
                let _ = tx.send(ForgeBgEvent::UninstallFinished { id });
            }
            Err(e) => {
                let _ = tx.send(ForgeBgEvent::InstallError { target, error: e });
            }
        }
        ctx.request_repaint();
    });
}

/// PowerShell kabuğu kullanmadan doğrudan Win32 `ShellExecuteExW("runas")` ile Inno Setup çalıştırır.
fn launch_setup_elevated_win32(path: &PathBuf, wait_for_exit: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;

        const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
        const SW_SHOWNORMAL: i32 = 1;
        const INFINITE: u32 = 0xFFFF_FFFF;

        #[repr(C)]
        struct ShellExecuteInfoW {
            cb_size: u32,
            f_mask: u32,
            hwnd: isize,
            lp_verb: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show: i32,
            h_inst_app: isize,
            lp_id_list: *mut std::ffi::c_void,
            lp_class: *const u16,
            hkey_class: isize,
            dw_hot_key: u32,
            h_icon_or_monitor: isize,
            h_process: isize,
        }

        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteExW(p_exec_info: *mut ShellExecuteInfoW) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(h_handle: isize, dw_milliseconds: u32) -> u32;
            fn CloseHandle(h_object: isize) -> i32;
        }

        let to_w = |s: &str| -> Vec<u16> {
            OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
        };
        let verb = to_w("runas");
        let file = to_w(&path.to_string_lossy());
        let params = to_w("/SILENT /CLOSEAPPLICATIONS");

        let mut sei = ShellExecuteInfoW {
            cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
            f_mask: SEE_MASK_NOCLOSEPROCESS,
            hwnd: 0,
            lp_verb: verb.as_ptr(),
            lp_file: file.as_ptr(),
            lp_parameters: params.as_ptr(),
            lp_directory: std::ptr::null(),
            n_show: SW_SHOWNORMAL,
            h_inst_app: 0,
            lp_id_list: std::ptr::null_mut(),
            lp_class: std::ptr::null(),
            hkey_class: 0,
            dw_hot_key: 0,
            h_icon_or_monitor: 0,
            h_process: 0,
        };

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            return Err("Kurulum yönetici onayı iptal edildi veya başlatılamadı.".to_string());
        }
        if sei.h_process != 0 {
            if wait_for_exit {
                unsafe {
                    let _ = WaitForSingleObject(sei.h_process, INFINITE);
                }
            }
            unsafe {
                let _ = CloseHandle(sei.h_process);
            }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, wait_for_exit);
        Ok(())
    }
}
