//! GitHub Releases tabanlı, API kota sınırsız (403'süz) sürüm denetleyici ve güvenli Win32 kurulum motoru.
//!
//! - Doğrudan `releases/latest` 302 yönlendirmesini zaman aşımlı HTTPS istemcisiyle okur.
//! - İndirme boyutu üst sınırlıdır (256 MB) ve geçici dosya adı benzersizdir.
//! - Kurulumu PowerShell kabuğu OLMADAN doğrudan Win32 `ShellExecuteExW("runas", ...)` ile başlatır;
//!   uygulama kurulumlarında Inno Setup tamamlanana dek bekler (`WaitForSingleObject`) ve ardından
//!   durumu otomatik yeniler.

use std::io::{BufWriter, Read, Write};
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchItemState {
    Queued,
    Downloading { pct: u8 },
    ReadyToInstall,
    Installing,
    Updated,
    Error(String),
}

impl BatchItemState {
    pub fn status_label_tr(&self) -> String {
        match self {
            Self::Queued => "Bekliyor...".to_string(),
            Self::Downloading { pct } => format!("İndiriliyor %{}...", (*pct).min(100)),
            Self::ReadyToInstall => "Sırada...".to_string(),
            Self::Installing => "Kuruluyor...".to_string(),
            Self::Updated => "Güncellendi".to_string(),
            Self::Error(_) => "Hata".to_string(),
        }
    }

    pub fn progress_fraction(&self) -> f32 {
        match self {
            Self::Queued => 0.0,
            Self::Downloading { pct } => ((*pct).min(100) as f32 / 100.0) * 0.70,
            Self::ReadyToInstall => 0.75,
            Self::Installing => 0.88,
            Self::Updated | Self::Error(_) => 1.0,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Updated | Self::Error(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchItemProgress {
    pub target: UpdateTarget,
    pub state: BatchItemState,
}

#[derive(Clone, Debug, Default)]
pub struct BatchUpdateState {
    pub active: bool,
    pub finished: bool,
    pub items: Vec<BatchItemProgress>,
}

impl BatchUpdateState {
    pub fn start(&mut self, targets: impl IntoIterator<Item = UpdateTarget>) {
        self.items = targets
            .into_iter()
            .map(|target| BatchItemProgress {
                target,
                state: BatchItemState::Queued,
            })
            .collect();
        self.active = !self.items.is_empty();
        self.finished = false;
    }

    pub fn set_state(&mut self, target: UpdateTarget, state: BatchItemState) {
        if let Some(item) = self.items.iter_mut().find(|i| i.target == target) {
            item.state = state;
        } else {
            self.items.push(BatchItemProgress { target, state });
        }
    }

    pub fn is_running(&self) -> bool {
        self.active && !self.finished
    }

    pub fn overall_progress(&self) -> f32 {
        if self.items.is_empty() {
            return 0.0;
        }
        let sum: f32 = self.items.iter().map(|i| i.state.progress_fraction()).sum();
        (sum / self.items.len() as f32).clamp(0.0, 1.0)
    }

    pub fn completed_count(&self) -> usize {
        self.items.iter().filter(|i| i.state.is_terminal()).count()
    }

    pub fn clear(&mut self) {
        self.active = false;
        self.finished = false;
        self.items.clear();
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
    BatchItemUpdate {
        target: UpdateTarget,
        state: BatchItemState,
    },
    BatchFinished {
        updated_count: usize,
        error_count: usize,
        has_self_update: bool,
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

/// Kurulum paketini 64 KB sabit tamponla doğrudan diske akışlı olarak indirir (sıfır RAM sıçraması),
/// canlı ilerleme yüzdesini bildirir ve hata/boyut ihlalinde yarım kalan dosyayı temizler.
fn download_installer_to_temp<F>(
    target: UpdateTarget,
    download_url: &str,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(u8),
{
    let agent = build_https_agent()?;
    let resp = agent
        .get(download_url)
        .set("User-Agent", &format!("AnvilForge/{}", CURRENT_VERSION))
        .call()
        .map_err(|e| format!("İndirme hatası: {}", e))?;

    let content_len = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0 && n <= MAX_INSTALLER_BYTES);

    let dir = std::env::temp_dir().join("AnvilForge_Downloads");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Geçici indirme klasörü oluşturulamadı: {}", e))?;
    let seq = DL_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = format!(
        "{}_setup_{}_{}.exe",
        target.setup_prefix(),
        std::process::id(),
        seq
    );
    let out_path: PathBuf = dir.join(fname);

    let stream_res = (|| -> Result<u64, String> {
        let out_file = std::fs::File::create(&out_path)
            .map_err(|e| format!("Geçici dosya oluşturulamadı: {}", e))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, out_file);
        let mut reader = resp.into_reader().take(MAX_INSTALLER_BYTES + 1);
        let mut buf = [0u8; 64 * 1024];
        let mut total_written: u64 = 0;
        let mut last_pct: u8 = 0;
        on_progress(0);

        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Akış okuma hatası: {}", e))?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > MAX_INSTALLER_BYTES {
                return Err("İndirilen kurulum dosyası boyut sınırını aştı.".to_string());
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("Geçici dosyaya yazma hatası: {}", e))?;

            let pct: u8 = if let Some(total) = content_len {
                ((total_written.saturating_mul(100)) / total).min(99) as u8
            } else {
                // Content-Length yoksa tahmini yumuşak ilerleme (en fazla %95)
                ((total_written / (128 * 1024)).min(95)) as u8
            };
            if pct >= last_pct.saturating_add(2) {
                last_pct = pct;
                on_progress(pct);
            }
        }

        writer
            .flush()
            .map_err(|e| format!("Geçici dosya diske yazılamadı: {}", e))?;
        Ok(total_written)
    })();

    let total_written = match stream_res {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            return Err(e);
        }
    };

    if total_written < 100_000 || total_written > MAX_INSTALLER_BYTES {
        let _ = std::fs::remove_file(&out_path);
        return Err("İndirilen kurulum dosyası boyut doğrulamasından geçemedi.".to_string());
    }
    on_progress(100);
    Ok(out_path)
}

/// Birden fazla güncel olmayan uygulamayı paralel indirme iş parçacıklarıyla indirir,
/// ardından Inno Setup sessiz kurulumlarını (`/VERYSILENT /NORESTART`) çakışmasız biçimde sırayla çalıştırır.
pub fn start_batch_parallel_update(
    jobs: Vec<(UpdateTarget, String)>,
    tx: Sender<ForgeBgEvent>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let mut handles = Vec::with_capacity(jobs.len());
        for (target, url) in jobs {
            let tx_c = tx.clone();
            let ctx_c = ctx.clone();
            let handle = std::thread::spawn(move || {
                let _ = tx_c.send(ForgeBgEvent::BatchItemUpdate {
                    target,
                    state: BatchItemState::Downloading { pct: 0 },
                });
                ctx_c.request_repaint();

                let dl_res = download_installer_to_temp(target, &url, |pct| {
                    let _ = tx_c.send(ForgeBgEvent::BatchItemUpdate {
                        target,
                        state: BatchItemState::Downloading { pct },
                    });
                    ctx_c.request_repaint();
                });

                match dl_res {
                    Ok(path) => {
                        let _ = tx_c.send(ForgeBgEvent::BatchItemUpdate {
                            target,
                            state: BatchItemState::ReadyToInstall,
                        });
                        ctx_c.request_repaint();
                        Ok((target, path))
                    }
                    Err(e) => {
                        let _ = tx_c.send(ForgeBgEvent::BatchItemUpdate {
                            target,
                            state: BatchItemState::Error(e.clone()),
                        });
                        ctx_c.request_repaint();
                        Err((target, e))
                    }
                }
            });
            handles.push(handle);
        }

        let mut downloaded: Vec<(UpdateTarget, PathBuf)> = Vec::new();
        let mut error_count = 0usize;
        for h in handles {
            match h.join() {
                Ok(Ok(pair)) => downloaded.push(pair),
                Ok(Err(_)) => error_count += 1,
                Err(_) => error_count += 1,
            }
        }

        // Anvil Forge kendi güncellemesi uygulamayı kapattığı için daima en sonda çalıştırılır.
        downloaded.sort_by_key(|(t, _)| usize::from(*t == UpdateTarget::Forge));

        let mut updated_count = 0usize;
        let mut has_self_update = false;
        for (target, out_path) in downloaded {
            let is_self_update = target == UpdateTarget::Forge;
            let _ = tx.send(ForgeBgEvent::BatchItemUpdate {
                target,
                state: BatchItemState::Installing,
            });
            ctx.request_repaint();

            let wait_for_exit = !is_self_update;
            match launch_setup_elevated_win32_with_args(
                &out_path,
                wait_for_exit,
                "/VERYSILENT /NORESTART /CLOSEAPPLICATIONS",
            ) {
                Ok(()) => {
                    if wait_for_exit {
                        let _ = std::fs::remove_file(&out_path);
                    } else {
                        has_self_update = true;
                    }
                    updated_count += 1;
                    let _ = tx.send(ForgeBgEvent::BatchItemUpdate {
                        target,
                        state: BatchItemState::Updated,
                    });
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&out_path);
                    error_count += 1;
                    let _ = tx.send(ForgeBgEvent::BatchItemUpdate {
                        target,
                        state: BatchItemState::Error(e),
                    });
                }
            }
            ctx.request_repaint();
        }

        let _ = tx.send(ForgeBgEvent::BatchFinished {
            updated_count,
            error_count,
            has_self_update,
        });
        ctx.request_repaint();
    });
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

        let out_path = match download_installer_to_temp(target, &download_url, |pct| {
            let _ = tx.send(ForgeBgEvent::InstallProgress {
                target,
                status: format!("İndiriliyor %{}...", pct),
            });
            ctx.request_repaint();
        }) {
            Ok(p) => p,
            Err(error) => {
                let _ = tx.send(ForgeBgEvent::InstallError { target, error });
                ctx.request_repaint();
                return;
            }
        };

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
        // AnvilGrid / AnvilWrite / AnvilPress kurulumunda Inno Setup bitene kadar bekleriz ki sürüm hemen güncellensin!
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
    launch_setup_elevated_win32_with_args(path, wait_for_exit, "/SILENT /CLOSEAPPLICATIONS")
}

fn launch_setup_elevated_win32_with_args(
    path: &PathBuf,
    wait_for_exit: bool,
    args: &str,
) -> Result<(), String> {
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
            fn GetExitCodeProcess(h_process: isize, lp_exit_code: *mut u32) -> i32;
            fn CloseHandle(h_object: isize) -> i32;
        }

        let to_w = |s: &str| -> Vec<u16> {
            OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
        };
        let verb = to_w("runas");
        let file = to_w(&path.to_string_lossy());
        let params = to_w(args);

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
        let mut exit_err: Option<String> = None;
        if sei.h_process != 0 {
            if wait_for_exit {
                unsafe {
                    let _ = WaitForSingleObject(sei.h_process, INFINITE);
                    let mut exit_code: u32 = 0;
                    if GetExitCodeProcess(sei.h_process, &mut exit_code) != 0 && exit_code != 0 {
                        exit_err = Some(format!(
                            "Kurulum veya kaldırma başarısız oldu ya da iptal edildi (çıkış kodu: {}).",
                            exit_code
                        ));
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(sei.h_process);
            }
        }
        if let Some(err) = exit_err {
            return Err(err);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, wait_for_exit, args);
        Ok(())
    }
}
