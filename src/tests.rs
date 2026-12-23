use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};

use crate::app::{truncate_ellipsis, AnvilForgeApp, NavTab};
use crate::catalog::{
    find_uninstaller_near, fold_turkish_search, is_newer_version, normalize_path_key,
    route_file_to_app, validate_external_url, AppId, QuickTemplate,
};
use crate::recent::{
    collect_recent_files_from_sources, filter_recent_entries, remove_recent_from_sources,
    RecentFileEntry, RecentFilter,
};
use crate::settings::{patch_theme_in_json_file, ForgeSettings};
use crate::theme::{ForgePalette, ThemeMode};

fn run_frame(app: &mut AnvilForgeApp, ctx: &egui::Context, size: Vec2, events: Vec<Event>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let _ = ctx.run(input, |c| app.render_frame(c));
}

#[test]
fn test_all_embedded_icons_are_valid_256px_png() {
    for (name, bytes) in [
        ("anvilforge", crate::FORGE_ICON_PNG),
        ("anvilgrid", crate::GRID_ICON_PNG),
        ("anvilwrite", crate::WRITE_ICON_PNG),
        ("anvilpress", crate::PRESS_ICON_PNG),
    ] {
        let img = image::load_from_memory(bytes)
            .unwrap_or_else(|e| panic!("{} PNG yüklenemedi: {}", name, e));
        assert_eq!(img.width(), 256, "{} genişliği 256 olmalı", name);
        assert_eq!(img.height(), 256, "{} yüksekliği 256 olmalı", name);
    }
}

#[test]
fn test_themes_wcag_contrast_and_zero_forbidden_brand_strings() {
    fn rel_lum(rgb: [u8; 3]) -> f64 {
        let lin = |c: u8| {
            let s = c as f64 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
    }
    fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
        let la = rel_lum(a);
        let lb = rel_lum(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    let forbidden = [
        "anvil office suite",
        "office suite",
        "ms excel",
        "ms word",
        "microsoft",
        "excel",
        "word",
        "ms office",
    ];

    for &tm in ThemeMode::ALL {
        let pal = ForgePalette::for_mode(tm);
        let (cap, txt, _brd, dark) = tm.window_titlebar_colors();
        assert_eq!(cap, [pal.title_bg.r(), pal.title_bg.g(), pal.title_bg.b()]);
        assert_eq!(dark, !tm.has_light_title_bar());
        let cr = contrast(cap, txt);
        assert!(cr >= 4.5, "{:?} başlık çubuğu kontrastı yetersiz: {:.2}", tm, cr);

        let body_cr = contrast(
            [pal.card_bg.r(), pal.card_bg.g(), pal.card_bg.b()],
            [pal.text_primary.r(), pal.text_primary.g(), pal.text_primary.b()],
        );
        assert!(body_cr >= 4.5, "{:?} kart metin kontrastı yetersiz: {:.2}", tm, body_cr);

        // Yan menü rozet kontrastı (pal.divider üzerinde pal.text_primary >= 4.5!)
        let badge_cr = contrast(
            [pal.divider.r(), pal.divider.g(), pal.divider.b()],
            [pal.text_primary.r(), pal.text_primary.g(), pal.text_primary.b()],
        );
        assert!(
            badge_cr >= 4.5,
            "{:?} yan menü sayı rozeti kontrastı yetersiz: {:.2}",
            tm,
            badge_cr
        );

        let combined =
            format!("{} {} {}", tm.label_tr(), tm.desc_tr(), tm.short_label_tr()).to_lowercase();
        for f in forbidden {
            assert!(!combined.contains(f), "Tema metninde yasaklı ibare '{}': {}", f, combined);
        }
    }

    for &app_id in AppId::ALL {
        let combined = format!(
            "{} {} {}",
            app_id.name(),
            app_id.tagline_tr(),
            app_id.description_tr()
        )
        .to_lowercase();
        for f in forbidden {
            assert!(!combined.contains(f), "{:?} metninde yasaklı ibare '{}'", app_id, f);
        }
    }
}

#[test]
fn test_file_extension_routing_version_and_url_security_allowlist() {
    assert_eq!(route_file_to_app(Path::new("satis.xlsx")), Some(AppId::AnvilGrid));
    assert_eq!(route_file_to_app(Path::new("RAPOR.CSV")), Some(AppId::AnvilGrid));
    assert_eq!(route_file_to_app(Path::new("veri.ods")), Some(AppId::AnvilGrid));
    assert_eq!(route_file_to_app(Path::new("makale.docx")), Some(AppId::AnvilWrite));
    assert_eq!(route_file_to_app(Path::new("gizli.awdoc")), Some(AppId::AnvilWrite));
    assert_eq!(route_file_to_app(Path::new("notlar.md")), Some(AppId::AnvilWrite));
    assert_eq!(route_file_to_app(Path::new("belge.pdf")), Some(AppId::AnvilPress));
    assert_eq!(route_file_to_app(Path::new("resim.png")), None);

    assert!(is_newer_version("8.5.1", "8.5.2"));
    assert!(is_newer_version("v3.3.1", "v3.3.2"));
    assert!(is_newer_version("9.9.9", "10.0.0"));
    assert!(!is_newer_version("8.5.2", "8.5.2"));
    assert!(!is_newer_version("8.5.2", "8.4.0"));
    assert!(!is_newer_version("invalid", "1.0.0"));

    // URL güvenlik beyaz listesi: yalnızca http/https, boşluk ve kontrol karakteri YASAK!
    assert!(validate_external_url("https://github.com/mertdmrc8/AnvilForge/releases?a=1&b=2").is_ok());
    assert!(validate_external_url("HTTPS://example.com/path").is_ok());
    assert!(validate_external_url("javascript:alert(1)").is_err());
    assert!(validate_external_url("file:///C:/Windows/System32/calc.exe").is_err());
    assert!(validate_external_url("cmd.exe /c calc").is_err());
    assert!(validate_external_url("https://example.com & calc.exe").is_err());
    assert!(validate_external_url("https://example.com/\ncalc").is_err());
    assert!(validate_external_url("").is_err());

    // Hızlı şablonlar doğru uygulamaya ve CLI slug'ına eşlenmeli
    assert_eq!(QuickTemplate::ALL.len(), 5);
    assert_eq!(QuickTemplate::AcademicArticle.app(), AppId::AnvilWrite);
    assert_eq!(QuickTemplate::AcademicArticle.cli_slug(), "academic");
    assert_eq!(QuickTemplate::BudgetSheet.app(), AppId::AnvilGrid);
    assert_eq!(QuickTemplate::BudgetSheet.cli_slug(), "budget");

    // Kaldırıcı (unins000.exe) algılaması
    let dir = tempfile::tempdir().unwrap();
    let fake_exe = dir.path().join("AnvilGrid.exe");
    std::fs::write(&fake_exe, b"exe").unwrap();
    assert_eq!(find_uninstaller_near(&fake_exe), None);
    let fake_unins = dir.path().join("unins000.exe");
    std::fs::write(&fake_unins, b"unins").unwrap();
    assert_eq!(find_uninstaller_near(&fake_exe), Some(fake_unins));

    // Varsayılan ayarlar: başlangıçta otomatik başlatma ve sistem tepsisi varsayılan kapalı olmalı
    let def = ForgeSettings::default();
    assert!(!def.start_with_windows);
    assert!(!def.minimize_to_tray);
}

#[test]
fn test_turkish_utf8_folding_path_dedup_and_truncation_safety() {
    // Türkçe İ / I / ı / ş / ğ / ü / ö / ç arama eşleşmesi
    assert_eq!(fold_turkish_search("İSTANBUL"), "istanbul");
    assert_eq!(fold_turkish_search("IŞIK"), "ışık");
    assert!(fold_turkish_search("İstanbul_Raporu_Şubat.xlsx").contains(&fold_turkish_search("istanbul")));
    assert!(fold_turkish_search("ışık_analizi.docx").contains(&fold_turkish_search("IŞIK")));

    // Path normalizasyonu: `/` vs `\` ve Türkçe büyük/küçük harf aynı anahtara katlanmalı!
    let k1 = normalize_path_key(Path::new(r"C:\Belgeler\Şirket\İstanbul.xlsx"));
    let k2 = normalize_path_key(Path::new("c:/belgeler/şirket/İSTANBUL.XLSX"));
    assert_eq!(k1, k2);

    // Çok-baytlı Türkçe metinde truncate_ellipsis asla paniklememeli
    let tr_text = "Şğüöçİı_Çok_Uzun_Türkçe_Belge_Adı_2026_Raporu.docx";
    for max_c in 0..=60 {
        let cut = truncate_ellipsis(tr_text, max_c);
        assert!(cut.is_char_boundary(cut.len()));
    }
}

#[test]
fn test_cross_app_theme_sync_atomic_and_never_wipes_corrupt_json() {
    let dir = tempfile::tempdir().unwrap();
    let grid_cfg = dir.path().join("AnvilGrid_settings.json");
    std::fs::write(
        &grid_cfg,
        r#"{
  "theme": "Dark",
  "default_font_name": "Aptos",
  "default_zoom_pct": 120,
  "turkish_formulas": true
}"#,
    )
    .unwrap();

    patch_theme_in_json_file(&grid_cfg, ThemeMode::Midnight).unwrap();

    let raw = std::fs::read_to_string(&grid_cfg).unwrap();
    let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(val["theme"], "Midnight");
    assert_eq!(val["default_font_name"], "Aptos");
    assert_eq!(val["default_zoom_pct"], 120);
    assert_eq!(val["turkish_formulas"], true);

    // Bozuk/kilitli JSON dosyası ASLA üzerine yazılıp sıfırlanmamalı (hata dönüp orijinali korumalı)!
    let corrupt_cfg = dir.path().join("corrupt.json");
    let orig = "{bozuk json — kullanici verisi!!!";
    std::fs::write(&corrupt_cfg, orig).unwrap();
    assert!(patch_theme_in_json_file(&corrupt_cfg, ThemeMode::Light).is_err());
    assert_eq!(std::fs::read_to_string(&corrupt_cfg).unwrap(), orig);
}

#[test]
fn test_recent_files_aggregation_turkish_dedup_pinning_and_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("İstanbul_Bütçe_2026.xlsx");
    let f2 = dir.path().join("Işık_Tez_Taslağı.docx");
    std::fs::write(&f1, b"xlsx-bytes").unwrap();
    std::fs::write(&f2, b"docx-bytes").unwrap();

    let grid_recent = dir.path().join("recent_files.json");
    let write_settings = dir.path().join("write_settings.json");

    // Farklı ayırıcı + büyük/küçük harfle yinelenen Türkçe yol tekilleştirilmeli
    let dup_f1 = PathBuf::from(f1.to_string_lossy().replace('\\', "/"));
    std::fs::write(
        &grid_recent,
        serde_json::to_string(&vec![&f1, &dup_f1]).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &write_settings,
        serde_json::json!({
            "theme": "Dark",
            "recent_files": [f2.to_string_lossy().to_string()]
        })
        .to_string(),
    )
    .unwrap();

    let mut settings = ForgeSettings::default();
    settings.pinned_files.push(f2.to_string_lossy().replace('\\', "/"));

    let collected = collect_recent_files_from_sources(&grid_recent, &write_settings, &settings);
    assert_eq!(collected.len(), 2, "Yinelenen Türkçe yol tekilleştirilmeli!");
    assert_eq!(collected[0].file_name, "Işık_Tez_Taslağı.docx", "Sabitlenen dosya en üstte olmalı!");
    assert!(collected[0].pinned);
    assert!(collected[0].exists);
    assert_eq!(collected[1].app, AppId::AnvilGrid);

    assert_eq!(filter_recent_entries(&collected, RecentFilter::Grid, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::Write, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::Pinned, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::All, "istanbul").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::All, "IŞIK").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::All, "yok").len(), 0);

    // Listeden kaldırma (hide_recent + remove_recent_from_sources): diskteki dosyaya DOKUNMAZ,
    // diğer ayarları korur, sabitlemeyi kaldırır ve listeden tamamen düşürür!
    settings.hide_recent(&f2);
    remove_recent_from_sources(&grid_recent, &write_settings, std::slice::from_ref(&f2));
    assert!(f2.exists(), "Listeden kaldırma diskteki asıl dosyayı ASLA silmemeli!");
    assert!(!settings.is_pinned(&f2), "Kaldırılan dosya sabitlenenlerden de düşmeli!");
    let after_remove = collect_recent_files_from_sources(&grid_recent, &write_settings, &settings);
    assert_eq!(after_remove.len(), 1);
    assert_eq!(after_remove[0].file_name, "İstanbul_Bütçe_2026.xlsx");
    let write_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&write_settings).unwrap()).unwrap();
    assert_eq!(write_json["theme"], "Dark", "AnvilWrite teması korunmalı!");
    assert_eq!(write_json["recent_files"].as_array().unwrap().len(), 0);

    // Tekrar açıldığında unhide_recent çalışmalı
    settings.unhide_recent(&f2);
    assert!(!settings.is_hidden_recent(&f2));
}

#[test]
fn test_responsive_ui_all_tabs_themes_command_palette_and_zero_overlap() {
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);

    app.recent_files = vec![
        RecentFileEntry {
            path: PathBuf::from(r"C:\Belgeler\Cok_Uzun_Dosya_Adi_2026_Finansal_Rapor_Tablosu.xlsx"),
            file_name: "Cok_Uzun_Dosya_Adi_2026_Finansal_Rapor_Tablosu.xlsx".into(),
            folder_display: r"C:\Users\Kullanici\Documents\Projeler\Finans\2026\Q4".into(),
            app: AppId::AnvilGrid,
            pinned: true,
            exists: true,
            size_bytes: Some(245_000),
            modified_secs: Some(1_700_000_000),
        },
        RecentFileEntry {
            path: PathBuf::from(r"C:\Belgeler\Akademik_Makale_Taslagi.docx"),
            file_name: "Akademik_Makale_Taslagi.docx".into(),
            folder_display: r"C:\Users\Kullanici\Documents\Makaleler".into(),
            app: AppId::AnvilWrite,
            pinned: false,
            exists: true,
            size_bytes: Some(108_000),
            modified_secs: Some(1_699_000_000),
        },
        RecentFileEntry {
            path: PathBuf::from(r"C:\Belgeler\Stok_Listesi.csv"),
            file_name: "Stok_Listesi.csv".into(),
            folder_display: r"C:\Users\Kullanici\Desktop".into(),
            app: AppId::AnvilGrid,
            pinned: false,
            exists: false,
            size_bytes: None,
            modified_secs: None,
        },
    ];
    app.status_banner = Some((
        "Uzun bildirim şeridi testi: kapatma düğmesi ile metin hiçbir dar ekranda çakışmamalıdır.".into(),
        false,
    ));

    for width in [640.0_f32, 720.0, 820.0, 960.0, 1140.0, 1440.0] {
        let vp = Vec2::new(width, 640.0);
        for &tm in ThemeMode::ALL {
            app.settings.theme = tm;
            for &tab in NavTab::ALL {
                app.active_tab = tab;
                run_frame(&mut app, &ctx, vp, vec![]);

                let (left_end, right_start) = app.last_top_bar_bounds;
                assert!(
                    left_end <= right_start + 1.0,
                    "Üst çubuk çakıştı! width={}, theme={:?}, tab={:?}, left={} > right={}",
                    width,
                    tm,
                    tab,
                    left_end,
                    right_start
                );

                if width < 760.0 {
                    assert_eq!(app.last_sidebar_width, 56.0);
                }

                // Bildirim şeridi (status_banner) ASLA tüm ekran yüksekliğini kaplamamalı!
                let banner_r = app
                    .last_banner_rect
                    .expect("status_banner aktifken last_banner_rect ölçülmeli!");
                assert!(
                    (24.0..=92.0).contains(&banner_r.height()),
                    "Bildirim şeridi yüksekliği bozuldu! width={}, tab={:?}, h={}",
                    width,
                    tab,
                    banner_r.height()
                );
                let scroll_r = app
                    .last_scroll_rect
                    .expect("Ana içerik ScrollArea görünür olmalı!");
                assert!(
                    scroll_r.height() >= 380.0,
                    "Ana içerik alanı sıkıştı/görünmez oldu! width={}, tab={:?}, scroll_h={}",
                    width,
                    tab,
                    scroll_r.height()
                );
                if tab == NavTab::Home {
                    assert!(
                        !app.last_card_rects.is_empty() && app.last_card_rects[0].min.y < 430.0,
                        "Ana Sayfa uygulama kartları ekranın aşağısına itildi! width={}, first_card={:?}",
                        width,
                        app.last_card_rects.first()
                    );
                }

                for (i, r) in app.last_card_rects.iter().enumerate() {
                    assert!(
                        r.max.x <= width + 2.0,
                        "Kart #{} sağdan taştı! width={}, tab={:?}, max.x={}",
                        i,
                        width,
                        tab,
                        r.max.x
                    );
                    for (j, r2) in app.last_card_rects.iter().enumerate().skip(i + 1) {
                        assert!(
                            !r.shrink(1.0).intersects(r2.shrink(1.0)),
                            "Kart #{} ve #{} çakıştı! width={}, tab={:?}, {:?} vs {:?}",
                            i,
                            j,
                            width,
                            tab,
                            r,
                            r2
                        );
                    }
                }

                for w in app.last_recent_row_rects.windows(2) {
                    let gap = w[1].min.y - w[0].max.y;
                    assert!(
                        (0.0..=6.0).contains(&gap),
                        "Son Dosyalar satırları arasında hatalı boşluk! width={}, tab={:?}, gap={}",
                        width,
                        tab,
                        gap
                    );
                }
                for r in &app.last_recent_row_rects {
                    assert!(r.max.x <= width + 2.0);
                    assert!((r.height() - 46.0).abs() <= 1.0);
                }
            }
        }
    }

    // Ctrl+K komut paleti + ArrowDown klavye gezintisi + Esc kapatma
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 500.0))),
            modifiers: Modifiers::CTRL,
            events: vec![Event::Key {
                key: Key::K,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            }],
            ..Default::default()
        },
        |c| app.render_frame(c),
    );
    assert!(app.command_palette_open);
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(640.0, 500.0),
        vec![Event::Key {
            key: Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(app.command_selected, 1, "ArrowDown komut paleti seçimini ilerletmeli!");

    run_frame(
        &mut app,
        &ctx,
        Vec2::new(640.0, 500.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!app.command_palette_open, "Esc komut paletini kapatmalı!");

    // Desteklenmeyen dosya bırakıldığında çökmeden kullanıcıya net uyarı vermeli
    app.open_file_routed(&ctx, Path::new("test_bilinmeyen.xyz"));
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, err)| *err && m.contains("Desteklenmeyen"))
            .unwrap_or(false)
    );
}

/// Ağır Yük & Dinamik Boyutlandırma Stres Testi (500 Türkçe son dosya + 100 hızlı kare + 640→1920px tarama!)
#[test]
fn test_heavy_stress_500_recent_files_rapid_resize_sweep_and_low_ram() {
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);

    app.recent_files = (0..500)
        .map(|i| {
            let is_grid = i % 2 == 0;
            let ext = if is_grid { "xlsx" } else { "docx" };
            RecentFileEntry {
                path: PathBuf::from(format!(
                    r"C:\Kullanıcılar\İstanbul\Belgeler\Proje_{:03}\Şubat_Özet_Raporu_{:03}.{}",
                    i, i, ext
                )),
                file_name: format!("Şubat_Özet_Raporu_{:03}.{}", i, ext),
                folder_display: format!(r"C:\Kullanıcılar\İstanbul\Belgeler\Proje_{:03}", i),
                app: if is_grid { AppId::AnvilGrid } else { AppId::AnvilWrite },
                pinned: i < 5,
                exists: i % 10 != 0,
                size_bytes: Some((i as u64 + 1) * 4096),
                modified_secs: Some(1_700_000_000 - i as u64 * 60),
            }
        })
        .collect();

    let mut frame_ms: Vec<f64> = Vec::with_capacity(100);
    for step in 0..100 {
        let w = 640.0 + ((step * 37) % 1280) as f32;
        let h = 480.0 + ((step * 23) % 520) as f32;
        app.active_tab = NavTab::ALL[step % NavTab::ALL.len()];
        app.settings.theme = ThemeMode::ALL[step % ThemeMode::ALL.len()];
        app.recent_search = if step % 3 == 0 { "istanbul".into() } else { String::new() };

        let t0 = Instant::now();
        run_frame(&mut app, &ctx, Vec2::new(w, h), vec![]);
        frame_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

        // Her dinamik boyutta sıfır çakışma & sıfır taşma!
        let (l, r) = app.last_top_bar_bounds;
        assert!(l <= r + 1.0, "Stress step={} w={} topbar çakıştı: {} > {}", step, w, l, r);
        for (i, c1) in app.last_card_rects.iter().enumerate() {
            assert!(c1.max.x <= w + 2.0, "Stress step={} w={} kart taştı: {}", step, w, c1.max.x);
            for c2 in app.last_card_rects.iter().skip(i + 1) {
                assert!(!c1.shrink(1.0).intersects(c2.shrink(1.0)), "Stress step={} w={} kartlar çakıştı!", step, w);
            }
        }
        for pair in app.last_recent_row_rects.windows(2) {
            let gap = pair[1].min.y - pair[0].max.y;
            assert!((0.0..=6.0).contains(&gap), "Stress step={} w={} satır boşluğu: {}", step, w, gap);
        }
    }

    frame_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = frame_ms[frame_ms.len() / 2];
    let p95 = frame_ms[(frame_ms.len() * 95) / 100];
    let rss_mb = memory_stats::memory_stats()
        .map(|m| m.physical_mem as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    println!(
        "[ANVILFORGE STRESS 500 FILES × 100 RESIZE FRAMES] p50={:.2}ms | p95={:.2}ms | RSS={:.1}MB",
        p50, p95, rss_mb
    );
    assert!(p95 < 120.0, "Stres altında p95 kare süresi çok yüksek: {:.2}ms", p95);
    assert!(rss_mb < 350.0, "Stres altında RAM tüketimi çok yüksek: {:.1}MB", rss_mb);
}
