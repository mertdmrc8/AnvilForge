//! GitHub Releases tabanlı, API kota sınırsız (403'süz) sürüm denetleyici ve güvenli Win32 kurulum motoru.
//!
//! - Doğrudan `releases/latest` 302 yönlendirmesini zaman aşımlı HTTPS istemcisiyle okur.
//! - İndirme boyutu üst sınırlıdır (256 MB) ve geçici dosya adı benzersizdir.
//! - Kurulumu PowerShell kabuğu OLMADAN doğrudan Win32 `ShellExecuteExW("runas", ...)` ile başlatır;
//!   uygulama kurulumlarında Inno Setup tamamlanana dek bekler (`WaitForSingleObject`) ve ardından
//!   durumu otomatik yeniler.

use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use semver::Version;

use crate::catalog::AppId;

pub const GITHUB_OWNER: &str = "mertdmrc8";
pub const FORGE_REPO: &str = "AnvilForge";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_INSTALLER_BYTES: u64 = 256 * 1024 * 1024;
const MIN_INSTALLER_BYTES: u64 = 100_000;
const STALE_INSTALLER_AGE: Duration = Duration::from_secs(600);
const ALLOWED_INSTALLER_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];
static DL_SEQ: AtomicU64 = AtomicU64::new(1);

fn parse_https_host_and_path(url: &str) -> Result<(String, String), String> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Geçersiz güncelleme bağlantısı: boşluk veya kontrol karakteri içeremez.".to_string());
    }
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| {
            if trimmed.len() >= 8 && trimmed.as_bytes()[..8].eq_ignore_ascii_case(b"https://") {
                Some(&trimmed[8..])
            } else {
                None
            }
        })
    else {
        return Err("Güvenlik ihlali: güncelleme bağlantısı yalnızca HTTPS olabilir.".to_string());
    };
    let split_idx = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..split_idx];
    let path_part = &rest[split_idx..];
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return Err("Güvenlik ihlali: güncelleme bağlantısında geçersiz alan adı yetkisi.".to_string());
    }
    let host = authority.to_ascii_lowercase();
    if host.ends_with('.') || host.starts_with('.') {
        return Err("Güvenlik ihlali: geçersiz alan adı biçimi.".to_string());
    }
    Ok((host, path_part.to_string()))
}

/// GitHub sürüm sayfası URL'sini HTTPS + `github.com/mertdmrc8/...` beyaz listesine göre doğrular.
pub(crate) fn validate_release_page_url(url: &str) -> Result<String, String> {
    let (host, path) = parse_https_host_and_path(url)?;
    if host != "github.com" {
        return Err(format!(
            "Güvenlik ihlali: izin verilmeyen sürüm sayfası sunucusu reddedildi ('{}').",
            host
        ));
    }
    let expected_prefix = format!("/{}/", GITHUB_OWNER);
    if !path
        .get(..expected_prefix.len())
        .map(|p| p.eq_ignore_ascii_case(&expected_prefix))
        .unwrap_or(false)
    {
        return Err("Güvenlik ihlali: sürüm sayfası beklenen GitHub deposuna ait değil.".to_string());
    }
    Ok(url.trim().to_string())
}

/// Kurulum paketi indirme (ve yönlendirme sonrası son) URL'sini HTTPS + resmi GitHub indirme
/// sunucuları beyaz listesine göre doğrular.
pub(crate) fn validate_installer_download_url(url: &str) -> Result<String, String> {
    let (host, path) = parse_https_host_and_path(url)?;
    if !ALLOWED_INSTALLER_HOSTS.contains(&host.as_str()) {
        return Err(format!(
            "Güvenlik ihlali: izin verilmeyen indirme sunucusu reddedildi ('{}').",
            host
        ));
    }
    if host == "github.com" {
        let expected_prefix = format!("/{}/", GITHUB_OWNER);
        if !path
            .get(..expected_prefix.len())
            .map(|p| p.eq_ignore_ascii_case(&expected_prefix))
            .unwrap_or(false)
        {
            return Err("Güvenlik ihlali: indirme bağlantısı beklenen GitHub deposuna ait değil.".to_string());
        }
    }
    Ok(url.trim().to_string())
}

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
    let dl_dir = std::env::temp_dir().join("AnvilForge_Downloads");
    cleanup_stale_installers_in(&dl_dir, STALE_INSTALLER_AGE);
}

pub(crate) fn cleanup_stale_installers_in(dir: &Path, max_age: Duration) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut removed = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        if !(lower.contains("_setup_") && lower.ends_with(".exe")) {
            continue;
        }
        let is_stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .map(|age| age >= max_age)
            .unwrap_or(false);
        if is_stale && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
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
        Ok(r) => {
            if r.status() != 200 {
                return Err(format!("Beklenmeyen HTTP yanıtı: {}", r.status()));
            }
            validate_release_page_url(r.get_url())?
        }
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

    // Yalnızca gerçek Inno Setup kurulum paketini (ve yönlendirme sonrası güvenli GitHub hostunu)
    // otomatik indir-kur olarak işaretle; aksi durumda kullanıcıyı güvenle GitHub sürüm sayfasına yönlendir.
    let (download_url, is_setup) = match agent.head(&setup_url).set("User-Agent", &ua).call() {
        Ok(r) if r.status() == 200 && validate_installer_download_url(r.get_url()).is_ok() => {
            (Some(setup_url), true)
        }
        _ => (None, false),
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

/// Akıştan gelen veriyi PE `MZ` başlığı, boyut üst sınırı (`MAX_INSTALLER_BYTES`) ve
/// `Content-Length` kesilme (truncation) denetimiyle doğrudan diske yazar.
/// Herhangi bir doğrulama hatasında geçici dosyayı derhal siler.
pub(crate) fn stream_verified_installer_to_file<R, F>(
    reader: R,
    content_len: Option<u64>,
    min_bytes: u64,
    out_path: &Path,
    mut on_progress: F,
) -> Result<u64, String>
where
    R: Read,
    F: FnMut(u8),
{
    if let Some(expected) = content_len {
        if expected == 0 {
            return Err("İndirilen kurulum dosyası boş (Content-Length: 0).".to_string());
        }
        if expected > MAX_INSTALLER_BYTES {
            return Err("Kurulum paketi maksimum boyut sınırını (256 MB) aşıyor.".to_string());
        }
    }

    let stream_res = (|| -> Result<u64, String> {
        let out_file = std::fs::File::create(out_path)
            .map_err(|e| format!("Geçici dosya oluşturulamadı: {}", e))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, out_file);
        let mut capped_reader = reader.take(MAX_INSTALLER_BYTES + 1);
        let mut buf = [0u8; 64 * 1024];
        let mut total_written: u64 = 0;
        let mut last_pct: u8 = 0;
        let mut pe_header = [0u8; 2];
        let mut pe_header_len = 0usize;
        on_progress(0);

        loop {
            let n = capped_reader
                .read(&mut buf)
                .map_err(|e| format!("Akış okuma hatası: {}", e))?;
            if n == 0 {
                break;
            }
            if pe_header_len < 2 {
                let take_n = (2 - pe_header_len).min(n);
                pe_header[pe_header_len..pe_header_len + take_n].copy_from_slice(&buf[..take_n]);
                pe_header_len += take_n;
                if pe_header_len == 2 && &pe_header != b"MZ" {
                    return Err(
                        "Güvenlik ihlali: indirilen dosya geçerli bir Windows kurulum paketi (PE/MZ) değil."
                            .to_string(),
                    );
                }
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
                ((total_written / (128 * 1024)).min(95)) as u8
            };
            if pct >= last_pct.saturating_add(2) {
                last_pct = pct;
                on_progress(pct);
            }
        }

        if pe_header_len < 2 || &pe_header != b"MZ" {
            return Err(
                "Güvenlik ihlali: indirilen dosya geçerli bir Windows kurulum paketi (PE/MZ) değil."
                    .to_string(),
            );
        }

        writer
            .flush()
            .map_err(|e| format!("Geçici dosya diske yazılamadı: {}", e))?;

        if let Some(expected) = content_len {
            if total_written != expected {
                return Err(format!(
                    "İndirme eksik tamamlandı (beklenen {} bayt, alınan {} bayt).",
                    expected, total_written
                ));
            }
        }
        Ok(total_written)
    })();

    let total_written = match stream_res {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_file(out_path);
            return Err(e);
        }
    };

    if total_written < min_bytes || total_written > MAX_INSTALLER_BYTES {
        let _ = std::fs::remove_file(out_path);
        return Err("İndirilen kurulum dosyası boyut doğrulamasından geçemedi.".to_string());
    }
    on_progress(100);
    Ok(total_written)
}

/// Kurulum paketini 64 KB sabit tamponla doğrudan diske akışlı olarak indirir (sıfır RAM sıçraması),
/// canlı ilerleme yüzdesini bildirir ve hata/boyut/PE/kesilme ihlalinde yarım kalan dosyayı temizler.
fn download_installer_to_temp<F>(
    target: UpdateTarget,
    download_url: &str,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(u8),
{
    // İstek öncesi doğrulama: yalnızca https://github.com/mertdmrc8/... adresi kabul edilir
    let clean_url = validate_release_page_url(download_url)?;

    let agent = build_https_agent()?;
    let resp = agent
        .get(&clean_url)
        .set("User-Agent", &format!("AnvilForge/{}", CURRENT_VERSION))
        .call()
        .map_err(|e| format!("İndirme hatası: {}", e))?;

    if resp.status() != 200 {
        return Err(format!("İndirme sunucusu beklenmeyen HTTP kodu döndürdü: {}", resp.status()));
    }
    // Yönlendirme sonrası son URL doğrulaması (GitHub CDN/release-assets beyaz listesi)
    let _final_url = validate_installer_download_url(resp.get_url())?;

    let content_len = if let Some(cl_hdr) = resp.header("Content-Length") {
        let parsed = cl_hdr
            .trim()
            .parse::<u64>()
            .map_err(|_| "Sunucudan geçersiz Content-Length başlığı alındı.".to_string())?;
        if parsed == 0 {
            return Err("İndirilen kurulum dosyası boş (Content-Length: 0).".to_string());
        }
        if parsed > MAX_INSTALLER_BYTES {
            return Err("Kurulum paketi maksimum boyut sınırını (256 MB) aşıyor.".to_string());
        }
        Some(parsed)
    } else {
        None
    };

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

    stream_verified_installer_to_file(
        resp.into_reader(),
        content_len,
        MIN_INSTALLER_BYTES,
        &out_path,
        on_progress,
    )?;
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
