//! GitHub Releases tabanlı, API kota sınırsız (403'süz) sürüm denetleyici ve tek-tık kurulum/güncelleme motoru.
//!
//! Hem `AnvilForge`'un kendi güncellemelerini hem de `AnvilGrid` ve `AnvilWrite`'ın son sürümlerini
//! doğrudan `https://github.com/mertdmrc8/{repo}/releases/latest` 302 yönlendirmesiyle sorgular.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use semver::Version;

use crate::catalog::AppId;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

pub const GITHUB_OWNER: &str = "mertdmrc8";
pub const FORGE_REPO: &str = "AnvilForge";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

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
        target: UpdateTarget,
        result: Result<Option<RepoRelease>, String>,
    },
    InstallProgress {
        target: UpdateTarget,
        status: String,
    },
    InstallLaunched {
        target: UpdateTarget,
        is_self_update: bool,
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
    let latest_url = format!("https://github.com/{}/{}/releases/latest", GITHUB_OWNER, repo);
    let ua = format!("AnvilForge/{}", CURRENT_VERSION);

    let resp = agent.head(&latest_url).set("User-Agent", &ua).call();
    let final_url = match resp {
        Ok(r) => r.get_url().to_string(),
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(format!("Bağlantı hatası: {}", e)),
    };

    let Some(tag_part) = final_url.rsplit("/releases/tag/").next() else {
        return Ok(None);
    };
    let tag_name = tag_part
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if tag_name.is_empty() || final_url.ends_with("/releases") {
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
    let portable_name = format!("{}-windows-x86_64.exe", prefix);
    let portable_url = format!(
        "https://github.com/{}/{}/releases/download/{}/{}",
        GITHUB_OWNER, repo, tag_name, portable_name
    );

    let (download_url, is_setup) =
        if agent.head(&setup_url).set("User-Agent", &ua).call().is_ok() {
            (Some(setup_url), true)
        } else if agent
            .head(&portable_url)
            .set("User-Agent", &ua)
            .call()
            .is_ok()
        {
            (Some(portable_url), false)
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

/// Forge + AnvilGrid + AnvilWrite sürümlerini arka planda paralel olarak denetler.
pub fn check_all_releases_async(tx: Sender<ForgeBgEvent>, ctx: egui::Context) {
    let targets = [
        UpdateTarget::Forge,
        UpdateTarget::App(AppId::AnvilGrid),
        UpdateTarget::App(AppId::AnvilWrite),
    ];
    for target in targets {
        let tx_c = tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let result = fetch_latest_release(target);
            let _ = tx_c.send(ForgeBgEvent::ReleaseChecked { target, result });
            ctx_c.request_repaint();
        });
    }
}

/// Seçili uygulama (veya Forge'un kendisi) için kurulum paketini indirir ve UAC ile başlatır.
pub fn download_and_install_async(
    target: UpdateTarget,
    download_url: String,
    is_setup_installer: bool,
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

        let mut reader = resp.into_reader();
        let mut bytes = Vec::with_capacity(6 * 1024 * 1024);
        if let Err(e) = std::io::Read::read_to_end(&mut reader, &mut bytes) {
            let _ = tx.send(ForgeBgEvent::InstallError {
                target,
                error: format!("Akış okuma hatası: {}", e),
            });
            ctx.request_repaint();
            return;
        }
        if bytes.len() < 100_000 {
            let _ = tx.send(ForgeBgEvent::InstallError {
                target,
                error: "İndirilen kurulum dosyası geçersiz veya eksik.".to_string(),
            });
            ctx.request_repaint();
            return;
        }

        let dir = std::env::temp_dir().join("AnvilForge_Downloads");
        let _ = std::fs::create_dir_all(&dir);
        let fname = format!(
            "{}_setup_{}.exe",
            target.setup_prefix(),
            std::process::id()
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

        let _ = tx.send(ForgeBgEvent::InstallProgress {
            target,
            status: "Kurulum başlatılıyor...".to_string(),
        });
        ctx.request_repaint();

        let launch_res = launch_installer_elevated(&out_path, is_setup_installer);
        match launch_res {
            Ok(()) => {
                let _ = tx.send(ForgeBgEvent::InstallLaunched {
                    target,
                    is_self_update: target == UpdateTarget::Forge,
                });
            }
            Err(e) => {
                let _ = tx.send(ForgeBgEvent::InstallError { target, error: e });
            }
        }
        ctx.request_repaint();
    });
}

fn launch_installer_elevated(path: &PathBuf, is_setup: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let args = if is_setup {
            "/SILENT /CLOSEAPPLICATIONS"
        } else {
            ""
        };
        let ps_cmd = format!(
            "Start-Process -FilePath '{}' {} -Verb RunAs",
            path.display().to_string().replace('\'', "''"),
            if args.is_empty() {
                String::new()
            } else {
                format!("-ArgumentList '{}'", args)
            }
        );
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
            .creation_flags(0x0800_0000)
            .status()
            .map_err(|e| format!("Kurulum başlatılamadı: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("Kurulum yönetici onayı iptal edildi veya başarısız oldu.".to_string())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, is_setup);
        Ok(())
    }
}
