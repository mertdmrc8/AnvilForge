use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};

use crate::app::{truncate_ellipsis, AnvilForgeApp, DroppedItemKind, NavTab, PaletteAction, PaletteCategory};
use crate::bridge::{
    clear_grid_bridge_at, format_bridge_timestamp, is_anvilgrid_running, parse_grid_bridge_json,
    read_grid_bridge_summary_from, BridgeSessionState, UNNAMED_WORKBOOK_TR,
};
use crate::catalog::{
    find_uninstaller_near, fold_turkish_ascii_search, fold_turkish_search, fuzzy_match_score,
    is_newer_version, normalize_path_key, route_file_to_app, validate_custom_app_exe_path,
    validate_external_url, AppId, InstalledInfo, QuickTemplate,
};
use crate::default_apps::{
    canonical_prog_id, default_app_registry_entries, default_extensions_for_app,
    normalize_registry_exe_path, prog_id_for_ext, register_app_as_default,
};
use crate::diagnostics::{
    clean_cache_in, compute_app_footprints_with_forge, default_cleanable_targets,
    parse_autostart_exe_path, scan_cleanable_cache_in, startup_registry_entry,
    validated_startup_registry_entry, AUTOSTART_RUN_SUBKEY, AUTOSTART_VALUE_NAME,
};
use crate::feedback::{
    build_feedback_markdown, build_github_issue_url, detect_os_label, FeedbackCategory,
    FeedbackDraft, FeedbackTargetApp,
};
use crate::preview::{
    decode_xml_entities, extract_pdf_pages_count, extract_pdf_title, inspect_file_preview,
    parse_image_dimensions_from_header, strip_basic_rtf,
};
use crate::profile_sync::{
    create_auto_restore_point_in, export_profile_zip_from, import_profile_zip_into,
    import_profile_zip_into_with_preserved, list_restore_points_in,
    maybe_create_scheduled_restore_point, validate_archive_entry_path, PreservedForgeLocalSettings,
    ProfileManifest, ProfileRoots, MAX_AUTO_RESTORE_POINTS, MAX_PROFILE_FILE_BYTES,
    PROFILE_FORMAT_VERSION, WEEKLY_BACKUP_INTERVAL_SECS,
};
use crate::project_pack::{
    create_project_pack, validate_project_pack_name, PACK_DOCX_NAME, PACK_PDF_SUBDIR,
    PACK_XLSX_NAME,
};
use crate::recent::{
    collect_recent_files_from_all, collect_recent_files_from_sources, filter_recent_entries,
    filter_workspace_entries, remove_recent_from_all_sources, remove_recent_from_sources,
    scan_supported_files_in_folder, scan_supported_files_in_folder_with_caps, RecentFileEntry,
    RecentFilter, WorkspaceFileEntry, MAX_PINNED_FOLDER_SCAN_FILES,
};
use crate::settings::{
    patch_theme_in_json_file, sync_theme_to_installed_apps_in, ForgeSettings,
};
use crate::theme::{apply_forge_theme, readable_on, wcag_contrast_ratio, ForgePalette, ThemeMode};
use crate::updater::{
    build_offline_release_notes, cleanup_stale_installers_in, parse_release_notes_markdown,
    stream_verified_installer_to_file, stream_verified_installer_to_file_cancellable,
    validate_github_api_release_url, validate_installer_download_url, validate_release_page_url,
    BatchItemState, ForgeBgEvent, ReleaseNoteBlock, ReleaseNotesData, UpdateTarget,
};
use crate::win_tray::{
    build_tray_pinned_menu_items, TrayCommand, CMD_PINNED_BASE, MAX_TRAY_PINNED_FILES,
};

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
        "tugbay",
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
    assert_eq!(route_file_to_app(Path::new("belge.odt")), Some(AppId::AnvilWrite));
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

#[test]
fn test_v150_batch_update_pinned_folders_and_ctrl_k_palette() {
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    let tmp = tempfile::tempdir().unwrap();

    // 1. Güncel olmayan uygulama tespiti + "Tümünü Güncelle" paralel toplu güncelleme durumu & arayüzü
    let fake_grid = tmp.path().join("AnvilGrid.exe");
    let fake_write = tmp.path().join("AnvilWrite.exe");
    let fake_press = tmp.path().join("AnvilPress.exe");
    std::fs::write(&fake_grid, b"grid").unwrap();
    std::fs::write(&fake_write, b"write").unwrap();
    std::fs::write(&fake_press, b"press").unwrap();

    if let Some(e) = app.app_entry_mut(AppId::AnvilGrid) {
        e.installed = Some(InstalledInfo {
            exe_path: fake_grid,
            version: Some("8.5.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        e.latest_version = Some("8.6.0".to_string());
        e.latest_download_url = Some("https://example.invalid/AnvilGrid-Setup-v8.6.0.exe".to_string());
        e.latest_is_setup = true;
    }
    if let Some(e) = app.app_entry_mut(AppId::AnvilWrite) {
        e.installed = Some(InstalledInfo {
            exe_path: fake_write,
            version: Some("3.3.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        e.latest_version = Some("3.4.0".to_string());
        e.latest_download_url = Some("https://example.invalid/AnvilWrite-Setup-v3.4.0.exe".to_string());
        e.latest_is_setup = true;
    }
    if let Some(e) = app.app_entry_mut(AppId::AnvilPress) {
        e.installed = Some(InstalledInfo {
            exe_path: fake_press,
            version: Some("1.2.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        e.latest_version = Some("1.2.0".to_string());
        e.latest_download_url = Some("https://example.invalid/AnvilPress-Setup-v1.2.0.exe".to_string());
        e.latest_is_setup = true;
    }

    assert_eq!(app.outdated_apps(), vec![AppId::AnvilGrid, AppId::AnvilWrite]);
    assert_eq!(app.total_update_count(), 2);

    // Ana Sayfa güncelleme şeridi ("Tümünü Güncelle (2)") dar ve geniş ekranda çakışmasız çizilmeli
    for vp in [Vec2::new(820.0, 540.0), Vec2::new(1280.0, 800.0)] {
        app.active_tab = NavTab::Home;
        app.active_workspace_folder = None;
        run_frame(&mut app, &ctx, vp, vec![]);
        let upd_r = app
            .last_update_banner_rect
            .expect("Güncelleme varken Ana Sayfa güncelleme şeridi görünmeli!");
        assert!(upd_r.max.x <= vp.x + 2.0);
        assert!(upd_r.height() >= 36.0 && upd_r.height() <= 130.0);
        let (l, r) = app.last_top_bar_bounds;
        assert!(l <= r + 1.0);

        app.active_tab = NavTab::Apps;
        run_frame(&mut app, &ctx, vp, vec![]);
        assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);
    }

    // "Tümünü Güncelle" toplu ilerleme akışı (İndiriliyor %... -> Kuruluyor... -> Güncellendi -> BatchFinished)
    app.update_all_available(&ctx);
    assert!(app.batch_update.is_running());
    assert_eq!(app.batch_update.items.len(), 2);

    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilGrid),
        state: BatchItemState::Downloading { pct: 48 },
    });
    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilWrite),
        state: BatchItemState::Installing,
    });

    app.active_tab = NavTab::Home;
    run_frame(&mut app, &ctx, Vec2::new(820.0, 540.0), vec![]);
    let strip_r = app
        .last_batch_strip_rect
        .expect("Toplu güncelleme sürerken ilerleme şeridi çizilmeli!");
    assert!(strip_r.max.x <= 822.0);
    assert!(app.batch_update.overall_progress() > 0.45);
    assert_eq!(
        app.batch_update.items[0].state.status_label_tr(),
        "İndiriliyor %48..."
    );
    assert_eq!(
        app.batch_update.items[1].state.status_label_tr(),
        "Kuruluyor..."
    );

    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilGrid),
        state: BatchItemState::Updated,
    });
    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilWrite),
        state: BatchItemState::Updated,
    });
    app.send_test_bg_event(ForgeBgEvent::BatchFinished {
        updated_count: 2,
        error_count: 0,
        has_self_update: false,
    });
    run_frame(&mut app, &ctx, Vec2::new(1280.0, 800.0), vec![]);
    assert!(!app.batch_update.is_running());
    assert!(app.batch_update.finished);
    assert_eq!(app.batch_update.completed_count(), 2);
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, err)| !*err && m.contains("2 uygulama"))
            .unwrap_or(false)
    );
    app.batch_update.clear();

    // 2. Sabitlenen Klasörler (Workspaces): sabitleme, JSON kalıcılığı, dosya tarama & Workspace görünümü
    let ws_dir = tmp.path().join("Proje_Calisma_Alani");
    let sub_dir = ws_dir.join("AltKlasor");
    std::fs::create_dir_all(&sub_dir).unwrap();
    for name in [
        "butce.xlsx",
        "eski_tablo.xls",
        "veriler.csv",
        "rapor.docx",
        "sozlesme.odt",
        "notlar.rtf",
        "fatura.pdf",
        "resim.png",
        "gecici.tmp",
    ] {
        std::fs::write(ws_dir.join(name), b"test-data").unwrap();
    }
    std::fs::write(sub_dir.join("Proje_Notu.docx"), b"nested-docx").unwrap();

    // ForgeSettings JSON kalıcılığı + geriye uyumlu #[serde(default)]
    let mut cfg = ForgeSettings::default();
    assert!(cfg.pin_folder(ws_dir.clone()));
    assert!(!cfg.pin_folder(ws_dir.clone()), "Aynı klasör iki kez eklenmemeli!");
    let serialized = serde_json::to_string(&cfg).unwrap();
    let parsed: ForgeSettings = serde_json::from_str(&serialized).unwrap();
    assert_eq!(parsed.pinned_folders, vec![ws_dir.clone()]);
    let legacy: ForgeSettings = serde_json::from_str(r#"{"theme":"Dark"}"#).unwrap();
    assert!(legacy.pinned_folders.is_empty());

    // Desteklenen dosyaların taranması (.xlsx/.xls/.csv/.docx/.odt/.rtf/.pdf + alt klasör)
    let scanned = scan_supported_files_in_folder(&ws_dir, MAX_PINNED_FOLDER_SCAN_FILES);
    assert_eq!(scanned.len(), 8, "Desteklenmeyen .png/.tmp hariç 8 dosya taranmalı!");
    assert!(scanned.iter().any(|f| f.file_name == "sozlesme.odt" && f.app == AppId::AnvilWrite));
    assert!(scanned.iter().any(|f| f.file_name == "eski_tablo.xls" && f.app == AppId::AnvilGrid));
    assert!(scanned.iter().any(|f| f.file_name == "fatura.pdf" && f.app == AppId::AnvilPress));
    assert!(scanned.iter().any(|f| f.file_name == "Proje_Notu.docx" && f.relative_dir == "AltKlasor"));
    assert_eq!(scan_supported_files_in_folder(&ws_dir, 3).len(), 3, "Üst sınır uygulanmalı!");

    assert!(app.pin_folder(ws_dir.clone()));
    app.open_workspace_folder(ws_dir.clone());
    assert_eq!(app.workspace_files.len(), 8);

    for vp in [Vec2::new(820.0, 540.0), Vec2::new(1280.0, 800.0)] {
        run_frame(&mut app, &ctx, vp, vec![]);
        assert_eq!(app.last_workspace_row_rects.len(), 8);
        for r in &app.last_workspace_row_rects {
            assert!(r.max.x <= vp.x + 2.0, "Workspace satırı sağdan taştı: {:?}", r);
            assert!((r.height() - 46.0).abs() <= 1.0);
        }
        for pair in app.last_workspace_row_rects.windows(2) {
            let gap = pair[1].min.y - pair[0].max.y;
            assert!((0.0..=6.0).contains(&gap), "Workspace satırları çakıştı: gap={}", gap);
        }
    }

    // 3. Global Ctrl+K Komut Paleti: 4 kategoride arama + bulanık eşleştirme + klavye + dar/geniş sıfır çakışma
    let recent_file = tmp.path().join("Son_Rapor_2026.xlsx");
    std::fs::write(&recent_file, b"xlsx").unwrap();
    app.recent_files = vec![RecentFileEntry {
        path: recent_file.clone(),
        file_name: "Son_Rapor_2026.xlsx".to_string(),
        folder_display: tmp.path().to_string_lossy().to_string(),
        app: AppId::AnvilGrid,
        pinned: false,
        exists: true,
        size_bytes: Some(4096),
        modified_secs: Some(1_700_000_000),
    }];

    assert!(fuzzy_match_score("AnvilGrid", "agrd").is_some());
    assert!(fuzzy_match_score("Proje_Notu.docx", "prjnt").is_some());

    let app_hits = app.collect_palette_entries("AnvilPress");
    assert!(app_hits.iter().any(|e| e.category == PaletteCategory::App && e.title.contains("AnvilPress")));

    let tpl_hits = app.collect_palette_entries("Akademik");
    assert!(tpl_hits.iter().any(|e| e.category == PaletteCategory::Template && e.title.contains("Akademik")));

    let recent_hits = app.collect_palette_entries("Son_Rapor");
    assert!(recent_hits.iter().any(|e| e.category == PaletteCategory::RecentFile && e.title == "Son_Rapor_2026.xlsx"));

    let pinned_hits = app.collect_palette_entries("sozlesme");
    assert!(pinned_hits.iter().any(|e| e.category == PaletteCategory::PinnedFolderFile && e.title == "sozlesme.odt"));

    let fuzzy_hits = app.collect_palette_entries("prjnt");
    assert!(fuzzy_hits.iter().any(|e| e.category == PaletteCategory::PinnedFolderFile && e.title == "Proje_Notu.docx"));

    // Dar (820x540) ve Geniş (1280x800) pencerelerde Ctrl+K açma, ArrowDown/ArrowUp, Escape
    for vp in [Vec2::new(820.0, 540.0), Vec2::new(1280.0, 800.0)] {
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vp)),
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
        assert!(app.last_palette_item_count >= 10);
        let pr = app
            .last_palette_rect
            .expect("Komut paleti açıkken last_palette_rect ölçülmeli!");
        assert!(pr.min.x >= 0.0 && pr.max.x <= vp.x + 2.0, "Palet yatayda taştı: {:?} vs {:?}", pr, vp);
        assert!(pr.min.y >= 0.0 && pr.max.y <= vp.y + 2.0, "Palet dikeyde taştı: {:?} vs {:?}", pr, vp);

        run_frame(
            &mut app,
            &ctx,
            vp,
            vec![Event::Key {
                key: Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(app.command_selected, 1);

        run_frame(
            &mut app,
            &ctx,
            vp,
            vec![Event::Key {
                key: Key::ArrowUp,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(app.command_selected, 0);

        run_frame(
            &mut app,
            &ctx,
            vp,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.command_palette_open);
    }

    // Klasör sabitlemesini kaldırma
    assert!(app.unpin_folder(&ws_dir));
    assert!(!app.settings.is_folder_pinned(&ws_dir));
    assert!(app.active_workspace_folder.is_none());
}

#[test]
fn test_v160_profile_backup_restore_bridge_and_feedback_modal() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Profil Yedekleme & Senkronizasyon (.anvilprofile.zip) Round-Trip
    // ---------------------------------------------------------------------
    let src_local = tmp.path().join("src_local");
    let src_roaming = tmp.path().join("src_roaming");

    // 4 uygulama için gerçek ayar / sözlük / parçacık / damga dosyaları
    std::fs::create_dir_all(src_local.join("AnvilForge")).unwrap();
    std::fs::write(
        src_local.join("AnvilForge").join("settings.json"),
        r#"{"theme":"Midnight","default_font":"Georgia"}"#,
    )
    .unwrap();
    // Ephemeral köprü dosyası yedeklemeye dahil EDİLMEMELİ
    std::fs::write(
        src_local.join("AnvilForge").join("bridge_last_table.json"),
        r#"{"sheet_name":"Sayfa1"}"#,
    )
    .unwrap();

    std::fs::create_dir_all(src_local.join("AnvilGrid").join("cache")).unwrap();
    std::fs::write(
        src_local.join("AnvilGrid").join("settings.json"),
        r#"{"theme":"Midnight","turkish_formulas":true}"#,
    )
    .unwrap();
    std::fs::write(
        src_local.join("AnvilGrid").join("cache").join("transient.json"),
        r#"{"skip_me":true}"#,
    )
    .unwrap();

    std::fs::create_dir_all(src_local.join("AnvilWrite").join("logs")).unwrap();
    std::fs::create_dir_all(src_roaming.join("AnvilWrite").join("dictionaries")).unwrap();
    std::fs::write(
        src_local.join("AnvilWrite").join("settings.json"),
        r#"{"theme":"Midnight","default_font":"Georgia"}"#,
    )
    .unwrap();
    std::fs::write(
        src_local.join("AnvilWrite").join("logs").join("run.log"),
        "log-skip",
    )
    .unwrap();
    std::fs::write(
        src_roaming
            .join("AnvilWrite")
            .join("dictionaries")
            .join("custom_tr.txt"),
        "AnvilForge\nAnvilWrite\n",
    )
    .unwrap();

    std::fs::create_dir_all(src_local.join("AnvilPress").join("stamps")).unwrap();
    std::fs::write(
        src_local.join("AnvilPress").join("settings.json"),
        r#"{"theme":"Midnight"}"#,
    )
    .unwrap();
    std::fs::write(
        src_local
            .join("AnvilPress")
            .join("stamps")
            .join("onaylandi.svg"),
        "<svg></svg>",
    )
    .unwrap();
    std::fs::write(
        src_local.join("AnvilPress").join("installer.exe"),
        b"MZ-skip-binary",
    )
    .unwrap();

    let src_roots = ProfileRoots::new(src_local.clone(), Some(src_roaming.clone()));
    let zip_path = tmp.path().join("yedek.anvilprofile.zip");
    let exp_rep = export_profile_zip_from(&zip_path, &src_roots).unwrap();
    assert_eq!(exp_rep.archive_path, zip_path);
    assert_eq!(exp_rep.apps_included.len(), 4);
    assert_eq!(exp_rep.files_count, 6);
    assert!(exp_rep.total_bytes > 0);

    // manifest.json format_version=1, forge_version=1.6.0, 4 uygulama ve atlananlar doğrulanmalı
    {
        let f = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            names.push(archive.by_index(i).unwrap().name().to_string());
        }
        assert!(names.iter().any(|n| n == "manifest.json"));
        assert!(!names.iter().any(|n| n.contains("cache/")));
        assert!(!names.iter().any(|n| n.contains("logs/")));
        assert!(!names.iter().any(|n| n.ends_with(".exe")));
        assert!(!names.iter().any(|n| n.contains("bridge_last_table.json")));

        let mf_entry = archive.by_name("manifest.json").unwrap();
        let manifest: ProfileManifest = serde_json::from_reader(mf_entry).unwrap();
        assert_eq!(manifest.format_version, PROFILE_FORMAT_VERSION);
        assert_eq!(manifest.forge_version, crate::updater::CURRENT_VERSION);
        assert_eq!(manifest.apps.len(), 4);
        assert_eq!(manifest.files.len(), 6);
    }

    // Temiz hedef köklere geri yükleme round-trip
    let dst_local = tmp.path().join("dst_local");
    let dst_roaming = tmp.path().join("dst_roaming");
    let dst_roots = ProfileRoots::new(dst_local.clone(), Some(dst_roaming.clone()));
    let imp_rep = import_profile_zip_into(&zip_path, &dst_roots).unwrap();
    assert_eq!(imp_rep.apps_included.len(), 4);
    assert_eq!(imp_rep.files_count, 6);
    assert_eq!(
        std::fs::read_to_string(dst_local.join("AnvilForge").join("settings.json")).unwrap(),
        r#"{"theme":"Midnight","default_font":"Georgia"}"#
    );
    assert_eq!(
        std::fs::read_to_string(dst_local.join("AnvilGrid").join("settings.json")).unwrap(),
        r#"{"theme":"Midnight","turkish_formulas":true}"#
    );
    assert_eq!(
        std::fs::read_to_string(
            dst_roaming
                .join("AnvilWrite")
                .join("dictionaries")
                .join("custom_tr.txt")
        )
        .unwrap(),
        "AnvilForge\nAnvilWrite\n"
    );
    assert_eq!(
        std::fs::read_to_string(
            dst_local
                .join("AnvilPress")
                .join("stamps")
                .join("onaylandi.svg")
        )
        .unwrap(),
        "<svg></svg>"
    );

    // Zip-Slip yol geçişi saldırıları KESİNLİKLE reddedilmeli ve hedefe hiçbir dosya yazmamalı!
    for bad_path in [
        "../evil.txt",
        "AnvilForge/../../escape.json",
        "/etc/passwd",
        r"\Windows\System32\evil.dll",
        r"C:\evil.txt",
        "AnvilForge/foo:ads.txt",
        "UnknownApp/settings.json",
    ] {
        assert!(
            validate_archive_entry_path(bad_path).is_err(),
            "Güvensiz yol reddedilmeliydi: {}",
            bad_path
        );
    }

    for (idx, bad_entry) in [
        "../evil.txt",
        "AnvilForge/../../evil.json",
        "/abs/evil.json",
        "C:/Windows/evil.json",
    ]
    .iter()
    .enumerate()
    {
        let bad_zip = tmp.path().join(format!("malicious_{}.zip", idx));
        {
            let f = std::fs::File::create(&bad_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Dark"}"#).unwrap();
            zw.start_file(*bad_entry, opts).unwrap();
            zw.write_all(b"pwned").unwrap();
            zw.finish().unwrap();
        }
        let guard_local = tmp.path().join(format!("guard_local_{}", idx));
        let guard_roots = ProfileRoots::new(guard_local.clone(), None);
        assert!(
            import_profile_zip_into(&bad_zip, &guard_roots).is_err(),
            "Kötü niyetli ZIP reddedilmeliydi: {}",
            bad_entry
        );
        assert!(
            !guard_local.join("AnvilForge").join("settings.json").exists(),
            "Çift aşamalı doğrulama kötü niyetli arşivde tek dosya bile yazmamalı!"
        );
    }

    // ---------------------------------------------------------------------
    // 2. Ekosistem Canlı Köprü Kartı (bridge_last_table.json)
    // ---------------------------------------------------------------------
    let fake_xlsx = tmp.path().join("Satis_2026.xlsx");
    std::fs::write(&fake_xlsx, b"xlsx-dummy").unwrap();
    let bridge_json_path = tmp.path().join("bridge_last_table.json");
    std::fs::write(
        &bridge_json_path,
        serde_json::json!({
            "source_path": fake_xlsx.to_string_lossy().to_string(),
            "sheet_name": "Sayfa1",
            "range_a1": "A1:D10",
            "rows": [
                ["Ürün", "Adet", "Fiyat", "Toplam"],
                ["Çelik", 12, 450, 5400],
                ["Bakır", 8, 320, 2560]
            ],
            "updated_at": "2026-12-24T08:30:00Z"
        })
        .to_string(),
    )
    .unwrap();

    let summary = read_grid_bridge_summary_from(&bridge_json_path)
        .expect("Geçerli bridge_last_table.json ayrıştırılmalı!");
    assert_eq!(summary.source_file_name, "Satis_2026.xlsx");
    assert_eq!(summary.qualified_range(), "Sayfa1!A1:D10");
    assert_eq!(summary.row_count, 3);
    assert_eq!(summary.col_count, 4);
    assert_eq!(summary.dimensions_tr(), "3 × 4");
    assert!(summary.source_exists());
    assert!(parse_grid_bridge_json("{}").is_none());
    assert!(parse_grid_bridge_json("bozuk").is_none());

    // ---------------------------------------------------------------------
    // 3. Merkezi Sorun Bildir / Geri Bildirim (Markdown + URL + UI + Yasaklı Marka Kontrolü)
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    app.grid_bridge = Some(summary);
    app.profile_sync_status = Some(("Dışa aktarıldı · 4 uygulama · 6 dosya (2 KB)".into(), false));

    let fake_exe = tmp.path().join("AnvilGrid.exe");
    std::fs::write(&fake_exe, b"exe").unwrap();
    if let Some(e) = app.app_entry_mut(AppId::AnvilGrid) {
        e.installed = Some(InstalledInfo {
            exe_path: fake_exe,
            version: Some("8.9.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
    }

    let diag = app.collect_system_diagnostics();
    assert_eq!(diag.forge_version, crate::updater::CURRENT_VERSION);
    assert_eq!(diag.grid_version, "v8.9.0");
    assert_eq!(diag.gpu_multisampling, 0);

    let forbidden = [
        "anvil office suite",
        "ms word",
        "ms excel",
        "ms office",
        "tugbay",
    ];

    for &target in FeedbackTargetApp::ALL {
        for &cat in FeedbackCategory::ALL {
            let draft = FeedbackDraft {
                open: true,
                target_app: target,
                category: cat,
                title: "Türkçe karakterli test başlığı: Şğüöçİı".to_string(),
                description: "1. Uygulamayı aç\n2. Profili yedekle".to_string(),
                include_system_info: true,
                inline_notice: None,
            };
            let md = build_feedback_markdown(&draft, Some(&diag));
            assert!(md.contains(target.name()));
            assert!(md.contains(cat.label_tr()));
            assert!(md.contains(&format!(
                "AnvilForge:** v{}",
                crate::updater::CURRENT_VERSION
            )));
            assert!(md.contains("multisampling=0"));

            let md_lower = md.to_lowercase();
            for f in forbidden {
                assert!(
                    !md_lower.contains(f),
                    "Geri bildirim raporunda yasaklı ibare '{}': {}",
                    f,
                    md
                );
            }

            let url = build_github_issue_url(&draft, Some(&diag));
            let expected_prefix = format!(
                "https://github.com/mertdmrc8/{}/issues/new?",
                target.github_repo()
            );
            assert!(
                url.starts_with(&expected_prefix),
                "GitHub issue URL yanlış depoya yönlendi: {} (beklenen: {})",
                url,
                expected_prefix
            );
            assert!(
                validate_external_url(&url).is_ok(),
                "Oluşturulan GitHub URL güvenlik doğrulamasından geçmeli: {}",
                url
            );
        }
    }

    // include_system_info=false iken sistem bilgileri eklenmemeli
    let draft_no_sys = FeedbackDraft {
        include_system_info: false,
        title: "Minimal bildirim".to_string(),
        ..Default::default()
    };
    let md_no_sys = build_feedback_markdown(&draft_no_sys, Some(&diag));
    assert!(!md_no_sys.contains("multisampling=0"));

    let os_lower = detect_os_label().to_lowercase();
    for f in forbidden {
        assert!(!os_lower.contains(f), "OS etiketinde yasaklı ibare '{}'", f);
    }

    // ---------------------------------------------------------------------
    // 4. Dar (820x540) ve Geniş (1280x800) UI Duman & Sıfır Çakışma Testi
    // ---------------------------------------------------------------------
    for vp in [Vec2::new(820.0, 540.0), Vec2::new(1280.0, 800.0)] {
        // Ana Sayfa: Ekosistem Köprüsü kaldırıldı + sıfır kart çakışması + sol menü Sorun Bildir
        app.active_tab = NavTab::Home;
        app.active_workspace_folder = None;
        app.feedback_draft.open = false;
        run_frame(&mut app, &ctx, vp, vec![]);
        assert!(
            app.last_bridge_card_rect.is_none(),
            "Ana Sayfa Ekosistem Köprüsü kartı kaldırılmış olmalı!"
        );
        assert!(app.last_sidebar_feedback_rect.is_some());
        assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);
        for (i, c1) in app.last_card_rects.iter().enumerate() {
            for c2 in app.last_card_rects.iter().skip(i + 1) {
                assert!(!c1.shrink(1.0).intersects(c2.shrink(1.0)));
            }
        }

        // Uygulamalar sekmesi: Ekosistem Köprüsü kaldırıldı + kartlar çakışmasız
        app.active_tab = NavTab::Apps;
        run_frame(&mut app, &ctx, vp, vec![]);
        assert!(
            app.last_bridge_card_rect.is_none(),
            "Uygulamalar sekmesi Ekosistem Köprüsü kartı kaldırılmış olmalı!"
        );
        assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);

        // Ayarlar sekmesi: Profil Yedekleme & Senkronizasyon + Varsayılan Programlar kartları
        app.active_tab = NavTab::Settings;
        run_frame(&mut app, &ctx, vp, vec![]);
        let pr = app
            .last_profile_card_rect
            .expect("Ayarlar Profil Yedekleme kartı çizilmeli!");
        assert!(pr.max.x <= vp.x + 2.0, "Profil kartı taştı: {:?}", pr);
        let dr = app
            .last_default_apps_card_rect
            .expect("Ayarlar Varsayılan Programlar kartı çizilmeli!");
        assert!(dr.max.x <= vp.x + 2.0, "Varsayılan Programlar kartı taştı: {:?}", dr);
        assert!(dr.min.y >= pr.max.y, "Varsayılan Programlar kartı Profil kartının altında olmalı!");
        assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);

        // Merkezi Sorun Bildir modalı: sıfır taşma + Esc ile kapanma
        app.open_feedback_modal(FeedbackTargetApp::AnvilWrite);
        run_frame(&mut app, &ctx, vp, vec![]);
        let mr = app
            .last_feedback_modal_rect
            .expect("FeedbackModal açıkken last_feedback_modal_rect ölçülmeli!");
        assert!(
            mr.min.x >= 0.0 && mr.max.x <= vp.x + 2.0,
            "FeedbackModal yatayda taştı: {:?} vs {:?}",
            mr,
            vp
        );
        assert!(
            mr.min.y >= 0.0 && mr.max.y <= vp.y + 2.0,
            "FeedbackModal dikeyde taştı: {:?} vs {:?}",
            mr,
            vp
        );

        run_frame(
            &mut app,
            &ctx,
            vp,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.feedback_draft.open, "Esc FeedbackModal'ı kapatmalı!");
    }

    // Dar 640px simge rayında da Sorun Bildir düğmesi görünmeli ve üst bar çakışmamalı
    app.active_tab = NavTab::Home;
    run_frame(&mut app, &ctx, Vec2::new(640.0, 500.0), vec![]);
    assert_eq!(app.last_sidebar_width, 56.0);
    assert!(app.last_sidebar_feedback_rect.is_some());
    assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);
}

#[test]
fn test_v160_default_app_registry_entries_all_three_apps_no_host_mutation() {
    let forbidden = [
        "anvil office suite",
        "ms word",
        "ms excel",
        "ms office",
        "tugbay",
    ];

    let expected_exts: &[(AppId, &[&str])] = &[
        (
            AppId::AnvilGrid,
            &[".xlsx", ".xlsm", ".xls", ".xlsb", ".ods", ".csv", ".tsv"],
        ),
        (
            AppId::AnvilWrite,
            &[".docx", ".odt", ".rtf", ".md", ".txt"],
        ),
        (AppId::AnvilPress, &[".pdf"]),
    ];

    for &(app_id, exts) in expected_exts {
        assert_eq!(default_extensions_for_app(app_id), exts);

        let fake_exe = PathBuf::from(format!(
            r"C:\Program Files\{}\{}",
            app_id.name(),
            app_id.exe_name()
        ));
        let entries = default_app_registry_entries(app_id, &fake_exe);

        let expected_cmd = format!("\"{}\" \"%1\"", fake_exe.display());
        let expected_icon = format!("\"{}\",0", fake_exe.display());
        let cap_key = format!(r"Software\{}\Capabilities", app_id.name());

        // RegisteredApplications & Capabilities doğrulanmalı
        assert!(entries.iter().any(|e| {
            e.subkey == r"Software\RegisteredApplications"
                && e.value_name == app_id.name()
                && e.value_data == cap_key
        }));
        assert!(entries.iter().any(|e| {
            e.subkey == cap_key && e.value_name == "ApplicationName" && e.value_data == app_id.name()
        }));
        assert!(entries.iter().any(|e| {
            e.subkey
                == format!(
                    r"Software\Classes\Applications\{}\shell\open\command",
                    app_id.exe_name()
                )
                && e.value_name.is_empty()
                && e.value_data == expected_cmd
        }));

        // UserChoice asla değiştirilmemeli!
        assert!(
            entries
                .iter()
                .all(|e| !e.subkey.to_ascii_lowercase().contains("userchoice")),
            "UserChoice anahtarına asla dokunulmamalı!"
        );

        // Her uzantı için ProgId, DefaultIcon, open command, OpenWithProgids ve FileAssociations kontrolü
        for &ext in exts {
            let prog_id = prog_id_for_ext(app_id, ext);
            assert!(entries.iter().any(|e| {
                e.subkey == format!(r"Software\Classes\{}", prog_id) && e.value_name.is_empty()
            }));
            assert!(entries.iter().any(|e| {
                e.subkey == format!(r"Software\Classes\{}\DefaultIcon", prog_id)
                    && e.value_data == expected_icon
            }));
            assert!(entries.iter().any(|e| {
                e.subkey == format!(r"Software\Classes\{}\shell\open\command", prog_id)
                    && e.value_data == expected_cmd
            }));
            assert!(entries.iter().any(|e| {
                e.subkey == format!(r"Software\Classes\{}\OpenWithProgids", ext)
                    && e.value_name == prog_id
            }));
            assert!(entries.iter().any(|e| {
                e.subkey == format!(r"{}\FileAssociations", cap_key)
                    && e.value_name == ext
                    && e.value_data == prog_id
            }));
        }

        // Yasaklı marka dizesi kontrolü
        for entry in &entries {
            let low = format!("{} {} {}", entry.subkey, entry.value_name, entry.value_data)
                .to_lowercase();
            for f in forbidden {
                assert!(
                    !low.contains(f),
                    "Kayıt defteri girdisinde yasaklı ibare '{}': {:?}",
                    f,
                    entry
                );
            }
        }
    }
}

#[test]
fn test_v170_file_preview_diagnostics_cache_clean_and_autostart() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    assert!(is_newer_version("1.6.9", crate::updater::CURRENT_VERSION));

    let forbidden = [
        "anvil office suite",
        "ms word",
        "ms excel",
        "ms office",
        "tugbay",
    ];

    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Akıllı Dosya Önizleme (`inspect_file_preview`: xlsx, docx, odt, pdf, csv)
    // ---------------------------------------------------------------------
    let write_zip = |path: &Path, entry_name: &str, body: &str| {
        let f = std::fs::File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(entry_name, opts).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
        zw.finish().unwrap();
    };

    // 1a. .xlsx (xl/workbook.xml)
    let xlsx_path = tmp.path().join("Butce_2026.xlsx");
    write_zip(
        &xlsx_path,
        "xl/workbook.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheets>
    <sheet name="Özet Tablo" sheetId="1" r:id="rId1"/>
    <sheet name="Gelir &amp; Gider" sheetId="2" r:id="rId2"/>
    <sheet name="İstanbul Şubesi" sheetId="3" r:id="rId3"/>
  </sheets>
</workbook>"#,
    );
    let prev_xlsx = inspect_file_preview(&xlsx_path);
    assert_eq!(prev_xlsx.extension, "xlsx");
    assert_eq!(prev_xlsx.target_app, Some(AppId::AnvilGrid));
    assert!(prev_xlsx.size_bytes > 0);
    assert!(prev_xlsx.summary_badges.iter().any(|b| b == "3 Sayfa"));
    assert!(prev_xlsx.excerpt_lines.iter().any(|l| l.contains("Özet Tablo")));
    assert!(prev_xlsx.excerpt_lines.iter().any(|l| l.contains("Gelir & Gider")));
    assert!(prev_xlsx.excerpt_lines.iter().any(|l| l.contains("İstanbul Şubesi")));

    // 1b. .docx (word/document.xml)
    let docx_path = tmp.path().join("Proje_Raporu.docx");
    write_zip(
        &docx_path,
        "word/document.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Anvil Ekosistem Raporu</w:t></w:r></w:p>
    <w:p><w:r><w:t>Türkçe karakter testi: Şğüöçİı &amp; özet.</w:t></w:r></w:p>
    <w:p><w:r><w:t>Üçüncü paragraf satırı.</w:t></w:r></w:p>
  </w:body>
</w:document>"#,
    );
    let prev_docx = inspect_file_preview(&docx_path);
    assert_eq!(prev_docx.extension, "docx");
    assert_eq!(prev_docx.target_app, Some(AppId::AnvilWrite));
    assert!(prev_docx.summary_badges.iter().any(|b| b == "3 Paragraf"));
    assert!(prev_docx
        .excerpt_lines
        .iter()
        .any(|l| l.contains("Anvil Ekosistem Raporu")));
    assert!(prev_docx
        .excerpt_lines
        .iter()
        .any(|l| l.contains("Şğüöçİı & özet.")));

    // 1c. .odt (content.xml)
    let odt_path = tmp.path().join("Notlar.odt");
    write_zip(
        &odt_path,
        "content.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:text>
    <text:h text:outline-level="1">Toplantı Başlığı</text:h>
    <text:p>İlk <text:span>açık belge</text:span> paragrafı.</text:p>
  </office:text></office:body>
</office:document-content>"#,
    );
    let prev_odt = inspect_file_preview(&odt_path);
    assert_eq!(prev_odt.extension, "odt");
    assert_eq!(prev_odt.target_app, Some(AppId::AnvilWrite));
    assert!(prev_odt.summary_badges.iter().any(|b| b == "2 Paragraf"));
    assert!(prev_odt
        .excerpt_lines
        .iter()
        .any(|l| l.contains("Toplantı Başlığı")));
    assert!(prev_odt
        .excerpt_lines
        .iter()
        .any(|l| l.contains("İlk açık belge paragrafı.")));

    // 1d. .pdf (header version, /Type /Page count excluding /Pages, and /Title)
    let pdf_path = tmp.path().join("Katalog.pdf");
    let fake_pdf = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "4 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "5 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "6 0 obj << /Title (Anvil Yillik Katalog 2026) >> endobj\n",
        "%%EOF\n"
    );
    std::fs::write(&pdf_path, fake_pdf.as_bytes()).unwrap();
    let prev_pdf = inspect_file_preview(&pdf_path);
    assert_eq!(prev_pdf.extension, "pdf");
    assert_eq!(prev_pdf.target_app, Some(AppId::AnvilPress));
    assert!(prev_pdf.summary_badges.iter().any(|b| b == "PDF 1.7"));
    assert!(prev_pdf.summary_badges.iter().any(|b| b.contains("3 Sayfa")));
    assert!(prev_pdf
        .excerpt_lines
        .iter()
        .any(|l| l.contains("Anvil Yillik Katalog 2026")));

    // 1e. .csv (lines + columns)
    let csv_path = tmp.path().join("Stok.csv");
    std::fs::write(
        &csv_path,
        "Urun;Adet;BirimFiyat;Toplam\nCelik;12;450;5400\nBakir;8;320;2560\nAluminyum;5;210;1050\n",
    )
    .unwrap();
    let prev_csv = inspect_file_preview(&csv_path);
    assert_eq!(prev_csv.extension, "csv");
    assert_eq!(prev_csv.target_app, Some(AppId::AnvilGrid));
    assert!(prev_csv.summary_badges.iter().any(|b| b == "4 Satır"));
    assert!(prev_csv.summary_badges.iter().any(|b| b == "4 Sütun"));
    assert_eq!(prev_csv.excerpt_lines.len(), 4);

    // Önizleme çıktılarında yasaklı marka ibaresi olmamalı
    for info in [&prev_xlsx, &prev_docx, &prev_odt, &prev_pdf, &prev_csv] {
        let all_txt = format!(
            "{} {} {} {}",
            info.file_name,
            info.modified_label,
            info.summary_badges.join(" "),
            info.excerpt_lines.join(" ")
        )
        .to_lowercase();
        for f in forbidden {
            assert!(
                !all_txt.contains(f),
                "Önizleme metninde yasaklı ibare '{}': {}",
                f,
                all_txt
            );
        }
    }

    // ---------------------------------------------------------------------
    // 2. Sistem Sağlığı, Ayak İzi & Geçici Önbellek Tarama/Temizleme
    // ---------------------------------------------------------------------
    let cache_dir = tmp.path().join("cache");
    let nested_dir = cache_dir.join("sub");
    std::fs::create_dir_all(&nested_dir).unwrap();
    std::fs::write(cache_dir.join("setup_part.tmp"), vec![0u8; 4096]).unwrap();
    std::fs::write(nested_dir.join("thumb.bin"), vec![1u8; 2048]).unwrap();
    let temp_single = tmp.path().join("AnvilForge-dl-test.exe");
    std::fs::write(&temp_single, vec![2u8; 1024]).unwrap();

    let scan_targets = vec![cache_dir.clone(), temp_single.clone()];
    let before = scan_cleanable_cache_in(&scan_targets);
    assert_eq!(before.file_count, 3);
    assert_eq!(before.total_bytes, 4096 + 2048 + 1024);

    let cleaned = clean_cache_in(&scan_targets);
    assert_eq!(cleaned.removed_files, 3);
    assert_eq!(cleaned.freed_bytes, 4096 + 2048 + 1024);
    assert_eq!(cleaned.failed_entries, 0);

    let after = scan_cleanable_cache_in(&scan_targets);
    assert_eq!(after.file_count, 0);
    assert_eq!(after.total_bytes, 0);
    assert!(!temp_single.exists());
    assert!(cache_dir.is_dir(), "Kök önbellek klasörü korunmalı");

    // 4 Anvil uygulaması ayak izi & kayıt durumu
    let fake_forge = tmp.path().join("AnvilForge.exe");
    let fake_grid = tmp.path().join("AnvilGrid.exe");
    let fake_write = tmp.path().join("AnvilWrite.exe");
    std::fs::write(&fake_forge, vec![0u8; 5000]).unwrap();
    std::fs::write(&fake_grid, vec![0u8; 9000]).unwrap();
    std::fs::write(&fake_write, vec![0u8; 7000]).unwrap();

    let mut mock_apps: Vec<crate::catalog::AppEntry> = AppId::ALL
        .iter()
        .copied()
        .map(crate::catalog::AppEntry::new)
        .collect();
    mock_apps[0].installed = Some(InstalledInfo {
        exe_path: fake_grid.clone(),
        version: Some("8.9.0".into()),
        is_custom_path: false,
        uninstaller_path: None,
    });
    mock_apps[1].installed = Some(InstalledInfo {
        exe_path: fake_write.clone(),
        version: Some("3.9.0".into()),
        is_custom_path: false,
        uninstaller_path: None,
    });
    let footprints =
        compute_app_footprints_with_forge(Some(&fake_forge), &mock_apps, |id| {
            id == AppId::AnvilGrid
        });
    assert_eq!(footprints.len(), 4);
    assert_eq!(footprints[0].name, "AnvilForge");
    assert_eq!(footprints[0].binary_bytes, 5000);
    assert_eq!(footprints[0].registered_default_app, None);
    assert_eq!(footprints[1].name, "AnvilGrid");
    assert_eq!(footprints[1].binary_bytes, 9000);
    assert_eq!(footprints[1].registered_default_app, Some(true));
    assert_eq!(footprints[2].name, "AnvilWrite");
    assert_eq!(footprints[2].binary_bytes, 7000);
    assert_eq!(footprints[2].registered_default_app, Some(false));
    assert_eq!(footprints[3].name, "AnvilPress");
    assert!(!footprints[3].installed);
    assert_eq!(footprints[3].binary_bytes, 0);

    // ---------------------------------------------------------------------
    // 3. Windows ile Başlat (`startup_registry_entry`, sıfır kayıt defteri değişimi!)
    // ---------------------------------------------------------------------
    let reg_entry = startup_registry_entry(Path::new(r"C:\Program Files\AnvilForge\AnvilForge.exe"));
    assert_eq!(reg_entry.subkey, AUTOSTART_RUN_SUBKEY);
    assert_eq!(
        reg_entry.subkey,
        r"Software\Microsoft\Windows\CurrentVersion\Run"
    );
    assert_eq!(reg_entry.value_name, AUTOSTART_VALUE_NAME);
    assert_eq!(reg_entry.value_name, "AnvilForge");
    assert_eq!(
        reg_entry.value_data,
        "\"C:\\Program Files\\AnvilForge\\AnvilForge.exe\" --minimized"
    );
    let reg_low = format!("{} {} {}", reg_entry.subkey, reg_entry.value_name, reg_entry.value_data)
        .to_lowercase();
    for f in forbidden {
        assert!(!reg_low.contains(f));
    }

    // ---------------------------------------------------------------------
    // 4. Ctrl+1 / Ctrl+2 / Ctrl+3 Kısayolları & Komut Paleti İpuçları
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    app.system_health.footprints = footprints;
    app.system_health.total_installed_bytes = 21_000;
    app.system_health.cache_scan.file_count = 2;
    app.system_health.cache_scan.total_bytes = 8192;

    // Kısayol ipuçları palet girdilerinde görünmeli
    let pal_entries = app.collect_palette_entries("");
    assert!(pal_entries
        .iter()
        .any(|e| e.subtitle.contains("Ctrl+1") && e.title.contains("AnvilGrid")));
    assert!(pal_entries
        .iter()
        .any(|e| e.subtitle.contains("Ctrl+2") && e.title.contains("AnvilWrite")));
    assert!(pal_entries
        .iter()
        .any(|e| e.subtitle.contains("Ctrl+3") && e.title.contains("AnvilPress")));

    // Kurulumları temizle ki test ortamında gerçek exe başlatılmasın; yalnızca hedef çağrısı doğrulansın
    for e in &mut app.apps {
        e.installed = None;
    }

    for (key, expected_app) in [
        (Key::Num1, AppId::AnvilGrid),
        (Key::Num2, AppId::AnvilWrite),
        (Key::Num3, AppId::AnvilPress),
    ] {
        app.last_shortcut_launch_target = None;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                modifiers: Modifiers::CTRL,
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                }],
                ..Default::default()
            },
            |c| app.render_frame(c),
        );
        assert_eq!(
            app.last_shortcut_launch_target,
            Some(expected_app),
            "Ctrl+{:?} kısayolu {:?} hedefini tetiklemeli!",
            key,
            expected_app
        );
    }

    // Komut paleti açıkken Ctrl+1 tetiklenmemeli
    app.last_shortcut_launch_target = None;
    app.command_palette_open = true;
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
            modifiers: Modifiers::CTRL,
            events: vec![Event::Key {
                key: Key::Num1,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::CTRL,
            }],
            ..Default::default()
        },
        |c| app.render_frame(c),
    );
    assert_eq!(app.last_shortcut_launch_target, None);
    app.command_palette_open = false;

    // ---------------------------------------------------------------------
    // 5. Headless UI Render Testi: 640x500, 820x540 ve 1280x800 (Sıfır Çakışma!)
    // ---------------------------------------------------------------------
    app.recent_files = vec![
        RecentFileEntry {
            path: xlsx_path.clone(),
            file_name: "Butce_2026.xlsx".into(),
            folder_display: tmp.path().display().to_string(),
            app: AppId::AnvilGrid,
            pinned: true,
            exists: true,
            size_bytes: Some(prev_xlsx.size_bytes),
            modified_secs: Some(1_700_000_000),
        },
        RecentFileEntry {
            path: docx_path.clone(),
            file_name: "Proje_Raporu.docx".into(),
            folder_display: tmp.path().display().to_string(),
            app: AppId::AnvilWrite,
            pinned: false,
            exists: true,
            size_bytes: Some(prev_docx.size_bytes),
            modified_secs: Some(1_699_999_000),
        },
        RecentFileEntry {
            path: pdf_path.clone(),
            file_name: "Katalog.pdf".into(),
            folder_display: tmp.path().display().to_string(),
            app: AppId::AnvilPress,
            pinned: false,
            exists: true,
            size_bytes: Some(prev_pdf.size_bytes),
            modified_secs: Some(1_699_998_000),
        },
    ];
    app.select_file_for_preview(xlsx_path.clone());

    for vp in [
        Vec2::new(640.0, 500.0),
        Vec2::new(820.0, 540.0),
        Vec2::new(1280.0, 800.0),
    ] {
        // A) Son Dosyalar + Önizleme Çekmecesi / Satır-İçi Önizleme Kartı
        app.active_workspace_folder = None;
        app.active_tab = NavTab::Recent;
        app.preview_drawer_open = true;
        run_frame(&mut app, &ctx, vp, vec![]);
        let pr = app
            .last_preview_drawer_rect
            .expect("Önizleme paneli/kartı çizilmeli!");
        assert!(
            pr.min.x >= 0.0 && pr.max.x <= vp.x + 2.0,
            "Önizleme paneli {:?} görünümünde taştı: {:?}",
            vp,
            pr
        );
        if vp.x >= 980.0 {
            // Geniş görünümde sağ çekmece satırlarla çakışmamalı!
            assert!(pr.min.x >= vp.x - 320.0);
            for row_r in &app.last_recent_row_rects {
                assert!(
                    !row_r.shrink(1.0).intersects(pr.shrink(1.0)),
                    "Sağ önizleme çekmecesi dosya satırıyla çakıştı! row={:?} drawer={:?}",
                    row_r,
                    pr
                );
            }
        } else {
            // Dar görünümde satır-içi kart dosya satırlarının üstünde ve çakışmasız olmalı!
            for row_r in &app.last_recent_row_rects {
                assert!(
                    !row_r.shrink(1.0).intersects(pr.shrink(1.0)),
                    "Satır-içi önizleme kartı dosya satırıyla çakıştı! row={:?} card={:?}",
                    row_r,
                    pr
                );
            }
        }
        assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);

        // B) Ana Sayfa + Ctrl+1/2/3 Kart İpuçları (sıfır çakışma)
        app.active_tab = NavTab::Home;
        run_frame(&mut app, &ctx, vp, vec![]);
        for (i, c1) in app.last_card_rects.iter().enumerate() {
            assert!(c1.max.x <= vp.x + 2.0, "Ana Sayfa kartı taştı: {:?}", c1);
            for c2 in app.last_card_rects.iter().skip(i + 1) {
                assert!(!c1.shrink(1.0).intersects(c2.shrink(1.0)));
            }
        }

        // C) Uygulamalar sekmesi + Ctrl+1/2/3 ipuçları
        app.active_tab = NavTab::Apps;
        run_frame(&mut app, &ctx, vp, vec![]);
        for c in &app.last_card_rects {
            assert!(c.max.x <= vp.x + 2.0, "Uygulamalar kartı taştı: {:?}", c);
        }

        // D) Ayarlar sekmesi + Sistem & Depolama kartı + Auto-Start toggle switch
        app.active_tab = NavTab::Settings;
        run_frame(&mut app, &ctx, vp, vec![]);
        let hr = app
            .last_system_health_card_rect
            .expect("Ayarlar -> Sistem & Depolama kartı çizilmeli!");
        assert!(
            hr.max.x <= vp.x + 2.0,
            "Sistem & Depolama kartı {:?} görünümünde taştı: {:?}",
            vp,
            hr
        );
        let dr = app
            .last_default_apps_card_rect
            .expect("Varsayılan Programlar kartı çizilmeli!");
        assert!(
            hr.min.y >= dr.max.y,
            "Sistem & Depolama kartı Varsayılan Programlar kartının altında olmalı!"
        );

        // E) Komut Paleti (`Ctrl+K`) + Ctrl+1/2/3 ipuçları
        app.command_palette_open = true;
        run_frame(&mut app, &ctx, vp, vec![]);
        let pal_r = app
            .last_palette_rect
            .expect("Komut paleti açıkken ölçülmeli!");
        assert!(pal_r.min.x >= 0.0 && pal_r.max.x <= vp.x + 2.0);
        app.command_palette_open = false;
    }
}

#[test]
fn test_v180_bridge_live_vs_previous_session_preview_and_clear() {
    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");

    let forbidden = [
        "anvil office suite",
        "ms word",
        "ms excel",
        "ms office",
        "tugbay",
    ];

    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. GridBridgeSummary: 3×3 değer önizlemesi, zaman damgası, kaynak adı
    // ---------------------------------------------------------------------
    let fake_xlsx = tmp.path().join("Q4_Butce_2026.xlsx");
    std::fs::write(&fake_xlsx, b"xlsx-bytes").unwrap();
    let bridge_file = tmp.path().join("bridge_last_table.json");
    std::fs::write(
        &bridge_file,
        serde_json::json!({
            "source_path": fake_xlsx.to_string_lossy().to_string(),
            "sheet_name": "Sayfa1",
            "range_a1": "A1:D5",
            "rows": [
                ["Ürün", "Adet", "Fiyat", "Toplam"],
                ["Çelik Profil", 12, 450, 5400],
                ["Bakır Kablo", 8, 320, 2560],
                ["Alüminyum", 5, 210, 1050],
                ["Toplam", 25, null, 9010]
            ],
            "updated_at": "2026-12-24T08:30:45Z"
        })
        .to_string(),
    )
    .unwrap();

    let summary = read_grid_bridge_summary_from(&bridge_file)
        .expect("Geçerli bridge_last_table.json okunmalı!");
    assert_eq!(summary.source_file_name, "Q4_Butce_2026.xlsx");
    assert_eq!(summary.qualified_range(), "Sayfa1!A1:D5");
    assert_eq!(summary.row_count, 5);
    assert_eq!(summary.col_count, 4);
    assert_eq!(summary.dimensions_tr(), "5 × 4");
    assert!(summary.source_exists());
    assert_eq!(
        summary.formatted_updated_at().as_deref(),
        Some("24.12.2026 08:30:45")
    );

    // İlk 3 satır × 3 sütun önizleme doğrulaması
    assert_eq!(summary.preview_rows.len(), 3);
    assert_eq!(summary.preview_col_count(), 3);
    assert_eq!(
        summary.preview_rows[0],
        vec!["Ürün".to_string(), "Adet".to_string(), "Fiyat".to_string()]
    );
    assert_eq!(
        summary.preview_rows[1],
        vec!["Çelik Profil".to_string(), "12".to_string(), "450".to_string()]
    );
    assert_eq!(
        summary.preview_rows[2],
        vec!["Bakır Kablo".to_string(), "8".to_string(), "320".to_string()]
    );

    // Kaydedilmemiş çalışma kitabı (source_path boş/yok) + Unix epoch zaman damgası
    let unnamed_json = serde_json::json!({
        "source_path": "",
        "sheet_name": "Sayfa1",
        "range_a1": "A4:B5",
        "rows": [
            ["İstanbul", true],
            [null, 42]
        ],
        "updated_at": 1766565000
    })
    .to_string();
    let unnamed = parse_grid_bridge_json(&unnamed_json).expect("Adsız köprü özeti ayrıştırılmalı!");
    assert_eq!(unnamed.source_file_name, UNNAMED_WORKBOOK_TR);
    assert_eq!(unnamed.source_file_name, "Kaydedilmemiş Çalışma Kitabı");
    assert_eq!(unnamed.qualified_range(), "Sayfa1!A4:B5");
    assert_eq!(unnamed.preview_rows.len(), 2);
    assert_eq!(unnamed.preview_col_count(), 2);
    assert_eq!(unnamed.preview_rows[0], vec!["İstanbul", "DOĞRU"]);
    assert_eq!(unnamed.preview_rows[1], vec!["", "42"]);
    assert_eq!(
        unnamed.formatted_updated_at().as_deref(),
        Some("24.12.2025 08:30:00")
    );
    assert_eq!(format_bridge_timestamp("2026-12-24 14:05"), "24.12.2026 14:05");

    // Canlı Oturum vs Önceki Oturum Anlık Görüntüsü etiket & açıklama kontrolü
    let live_st = BridgeSessionState::from_anvilgrid_running(true);
    let prev_st = BridgeSessionState::from_anvilgrid_running(false);
    assert!(live_st.is_live());
    assert!(!prev_st.is_live());
    assert_eq!(live_st.badge_label_tr(), "Canlı Oturum");
    assert_eq!(prev_st.badge_label_tr(), "Önceki Oturum Anlık Görüntüsü");
    assert!(prev_st.description_tr().contains("çalışmıyor"));

    // Süreç denetimi konsol penceresi açmadan hızlıca tamamlanmalı (duman testi)
    let _running_now = is_anvilgrid_running();

    // Yasaklı marka ibaresi denetimi (tüm köprü etiketleri ve açıklamaları)
    for text in [
        live_st.badge_label_tr(),
        live_st.description_tr(),
        prev_st.badge_label_tr(),
        prev_st.description_tr(),
        UNNAMED_WORKBOOK_TR,
        &summary.source_file_name,
        &summary.qualified_range(),
    ] {
        let low = text.to_lowercase();
        for f in forbidden {
            assert!(!low.contains(f), "Köprü metninde yasaklı ibare '{}': {}", f, text);
        }
    }

    // ---------------------------------------------------------------------
    // 2. clear_grid_bridge_at(path): anlık görüntü dosyasını temizleme
    // ---------------------------------------------------------------------
    assert!(bridge_file.is_file());
    assert_eq!(clear_grid_bridge_at(&bridge_file), Ok(true));
    assert!(!bridge_file.exists(), "clear_grid_bridge_at dosyayı silmeli!");
    assert_eq!(
        clear_grid_bridge_at(&bridge_file),
        Ok(false),
        "Olmayan dosyada tekrar çağrı hatasız Ok(false) dönmeli!"
    );
    assert!(read_grid_bridge_summary_from(&bridge_file).is_none());

    // ---------------------------------------------------------------------
    // 3. Headless UI: v1.9.1 sonrası Ekosistem Köprüsü kartı artık çizilmez (640x500, 820x540, 1280x800)
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);

    for (anvilgrid_running, bridge_data) in [
        (true, summary.clone()),
        (false, unnamed.clone()),
    ] {
        app.anvilgrid_running = anvilgrid_running;
        app.grid_bridge = Some(bridge_data);

        for vp in [
            Vec2::new(640.0, 500.0),
            Vec2::new(820.0, 540.0),
            Vec2::new(1280.0, 800.0),
        ] {
            for &tm in ThemeMode::ALL {
                app.settings.theme = tm;
                for &tab in &[NavTab::Home, NavTab::Apps] {
                    app.active_tab = tab;
                    app.active_workspace_folder = None;
                    run_frame(&mut app, &ctx, vp, vec![]);

                    assert!(
                        app.last_bridge_card_rect.is_none(),
                        "Ekosistem Köprüsü kartı arayüzden kaldırıldığı için çizilmemeli!"
                    );
                    assert!(app.last_bridge_preview_rect.is_none());
                    assert!(app.last_bridge_clear_btn_rect.is_none());
                    assert!(app.last_bridge_status_badge_text.is_none());
                    assert!(app.last_top_bar_bounds.0 <= app.last_top_bar_bounds.1 + 1.0);
                }
            }
        }
    }

    // clear_ecosystem_bridge yardımcı yöntemi `grid_bridge` durumunu temizlemeli
    app.clear_ecosystem_bridge();
    assert!(app.grid_bridge.is_none());
    app.active_tab = NavTab::Home;
    run_frame(&mut app, &ctx, Vec2::new(820.0, 540.0), vec![]);
    assert!(app.last_bridge_card_rect.is_none());
    assert!(app.last_bridge_preview_rect.is_none());
    assert!(app.last_bridge_clear_btn_rect.is_none());
    assert!(app.last_bridge_status_badge_text.is_none());
}

#[test]
fn test_v182_round5_security_utf8_pdf_cache_and_shortcuts() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");

    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. P0 Profil İçe Aktarma Güvenliği: .exe, symlink, Windows ayrılmış adlar,
    //    sahte zip-bomb — HİÇBİRİ mevcut settings.json dosyasının üzerine yazmamalı!
    // ---------------------------------------------------------------------
    for bad_win32_path in [
        "AnvilForge/CON.json",
        "AnvilForge/NUL.txt",
        "AnvilGrid/PRN.cfg",
        "AnvilWrite/AUX.ini",
        "AnvilPress/COM1.json",
        "AnvilPress/LPT9.txt",
        "AnvilForge/trailing_dot.",
        "AnvilForge/trailing_space ",
        "AnvilForge/bad<name>.json",
        "AnvilForge/bad|name.json",
        "AnvilForge/bad?name.json",
        "AnvilForge/bad*name.json",
        "AnvilForge/ctrl\x07char.json",
    ] {
        assert!(
            validate_archive_entry_path(bad_win32_path).is_err(),
            "Win32 ayrılmış/geçersiz yol reddedilmeliydi: {}",
            bad_win32_path
        );
    }

    let make_guard_roots = |label: &str| -> (PathBuf, PathBuf, ProfileRoots) {
        let root_local = tmp.path().join(format!("guard_{}", label));
        let settings_file = root_local.join("AnvilForge").join("settings.json");
        std::fs::create_dir_all(settings_file.parent().unwrap()).unwrap();
        std::fs::write(&settings_file, r#"{"theme":"Light","sentinel":"preserved"}"#).unwrap();
        let roots = ProfileRoots::new(root_local.clone(), None);
        (root_local, settings_file, roots)
    };

    // 1a. .exe / .bat / .ps1 içeren arşiv reddedilmeli ve settings.json korunmalı
    for (idx, dangerous_entry) in [
        "AnvilForge/payload.exe",
        "AnvilGrid/run.bat",
        "AnvilWrite/script.ps1",
        "AnvilPress/hook.dll",
    ]
    .iter()
    .enumerate()
    {
        let zip_path = tmp.path().join(format!("bad_exec_{}.zip", idx));
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight","sentinel":"overwritten"}"#)
                .unwrap();
            zw.start_file(*dangerous_entry, opts).unwrap();
            zw.write_all(b"MZ-evil").unwrap();
            zw.finish().unwrap();
        }
        let (_root, sentinel_file, roots) = make_guard_roots(&format!("exec_{}", idx));
        assert!(
            import_profile_zip_into(&zip_path, &roots).is_err(),
            "Tehlikeli uzantılı arşiv reddedilmeliydi: {}",
            dangerous_entry
        );
        assert_eq!(
            std::fs::read_to_string(&sentinel_file).unwrap(),
            r#"{"theme":"Light","sentinel":"preserved"}"#,
            "Reddedilen arşiv mevcut settings.json dosyasını bozmamalı!"
        );
    }

    // 1b. Sembolik bağlantı (symlink) girdisi içeren arşiv reddedilmeli
    {
        let sym_zip = tmp.path().join("bad_symlink.zip");
        {
            let f = std::fs::File::create(&sym_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight"}"#).unwrap();
            zw.add_symlink("AnvilForge/link.json", "../../outside.json", opts)
                .unwrap();
            zw.finish().unwrap();
        }
        let (_root, sentinel_file, roots) = make_guard_roots("symlink");
        assert!(
            import_profile_zip_into(&sym_zip, &roots).is_err(),
            "Sembolik bağlantı içeren arşiv reddedilmeliydi!"
        );
        assert_eq!(
            std::fs::read_to_string(&sentinel_file).unwrap(),
            r#"{"theme":"Light","sentinel":"preserved"}"#
        );
    }

    // 1c. Windows ayrılmış aygıt adı (CON.json, NUL.txt) içeren arşiv reddedilmeli
    for (idx, res_entry) in ["AnvilForge/CON.json", "AnvilGrid/NUL.txt"]
        .iter()
        .enumerate()
    {
        let res_zip = tmp.path().join(format!("bad_reserved_{}.zip", idx));
        {
            let f = std::fs::File::create(&res_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight"}"#).unwrap();
            zw.start_file(*res_entry, opts).unwrap();
            zw.write_all(b"reserved").unwrap();
            zw.finish().unwrap();
        }
        let (_root, sentinel_file, roots) = make_guard_roots(&format!("reserved_{}", idx));
        assert!(
            import_profile_zip_into(&res_zip, &roots).is_err(),
            "Ayrılmış Win32 aygıt adlı arşiv reddedilmeliydi: {}",
            res_entry
        );
        assert_eq!(
            std::fs::read_to_string(&sentinel_file).unwrap(),
            r#"{"theme":"Light","sentinel":"preserved"}"#
        );
    }

    // 1d. Sıkıştırma bombası (Stage 2 bellek-içi doğrulama): ilk dosya geçerli olsa bile
    //     2. dosya 4 MB'ı aştığında (veya sahte başlık boyutuna rağmen akış 4 MB'ı aştığında)
    //     tek bir dosya bile diske yazılmamalı!
    {
        let bomb_zip = tmp.path().join("spoofed_bomb.zip");
        {
            let f = std::fs::File::create(&bomb_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight","sentinel":"overwritten"}"#)
                .unwrap();
            zw.start_file("AnvilGrid/bomb.txt", opts).unwrap();
            let over_limit = vec![b'A'; (MAX_PROFILE_FILE_BYTES as usize) + 16_384];
            zw.write_all(&over_limit).unwrap();
            zw.finish().unwrap();
        }
        // ZIP başlığındaki uncompressed_size alanını küçük (100 bayt) gösterecek şekilde sahteleştir
        // ki Stage 1 geçsin ve Stage 2 gerçek akış sıkıştırma bombası korumasını kanıtlasın!
        let mut raw_zip = std::fs::read(&bomb_zip).unwrap();
        let needle = ((MAX_PROFILE_FILE_BYTES as u32) + 16_384).to_le_bytes();
        let spoofed = 100u32.to_le_bytes();
        let mut patched = 0usize;
        for pos in 0..raw_zip.len().saturating_sub(4) {
            if raw_zip[pos..pos + 4] == needle {
                raw_zip[pos..pos + 4].copy_from_slice(&spoofed);
                patched += 1;
            }
        }
        assert!(patched >= 1, "Sahte boyut yaması uygulanabilmeli!");
        std::fs::write(&bomb_zip, &raw_zip).unwrap();

        let (_root, sentinel_file, roots) = make_guard_roots("bomb");
        assert!(
            import_profile_zip_into(&bomb_zip, &roots).is_err(),
            "Sahte boyutlu sıkıştırma bombası Stage 2'de reddedilmeliydi!"
        );
        assert_eq!(
            std::fs::read_to_string(&sentinel_file).unwrap(),
            r#"{"theme":"Light","sentinel":"preserved"}"#,
            "Stage 2 sıkıştırma bombası reddedildiğinde mevcut settings.json üzerine yazılmamış olmalı!"
        );
    }

    // ---------------------------------------------------------------------
    // 2. P0 RTF & Bridge Timestamp UTF-8 Char-Boundary Panik Koruması
    // ---------------------------------------------------------------------
    for rtf_edge in [
        r"{\Şğüöçİı_çok_baytlı_Türkçe_24_sınır_testi}",
        r"{\fonttbl Şğüöçİı\par}Merhaba \'Şğ\'41\Ş\İ\ü Dünya",
        r"{\*\generator Şğüöçİı}Metin \'zŞ ve \Ö son",
        r"{\'ğ\Ş}İstanbul\par Şırnak",
    ] {
        let plain = strip_basic_rtf(rtf_edge);
        assert!(plain.is_char_boundary(plain.len()));
    }
    let clean_rtf = strip_basic_rtf(r"{\fonttbl Şğüöçİı}Merhaba \'41 Dünya\par İkinci satır");
    assert!(clean_rtf.contains("Merhaba A Dünya"));
    assert!(clean_rtf.contains("İkinci satır"));

    for bad_ts in [
        "2026-12-24T08:0Ş",
        "2026-12-24T08:30:0Ş",
        "2026-12-24T08:Şğ",
        "2026-12-24T08:30:Şğ",
        "Şğüö-12-24T08:30:45",
        "2026-Şğ-24T08:30:45",
    ] {
        let formatted = format_bridge_timestamp(bad_ts);
        assert!(!formatted.is_empty());
    }

    // ---------------------------------------------------------------------
    // 3. P1 PDF /Title Octal UTF-16BE + PDFDocEncoding + /Pages /Count Doğruluğu
    // ---------------------------------------------------------------------
    // 3a. Octal UTF-16BE Türkçe başlık (\376\377 = FE FF BOM) + satır devamı (\\\n)
    let octal_pdf = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Title (\\376\\377\\000T\\000\\374\\000r\\\n\\000k\\000\\347\\000e\\000 \\001\\036\\001\\060) >> endobj\n"
    );
    assert_eq!(
        extract_pdf_title(octal_pdf.as_bytes()).as_deref(),
        Some("Türkçe Ğİ")
    );

    // 3b. ISO 32000-1 PDFDocEncoding Türkçe başlık (0xD6=Ö, 0xE7=ç, 0x9A=ı)
    let pdfdoc_bytes: &[u8] = b"%PDF-1.6\n1 0 obj << /Title (Katalog \xD6zet \xE7\x9Akt\x9As\x9A) >> endobj\n";
    assert_eq!(
        extract_pdf_title(pdfdoc_bytes).as_deref(),
        Some("Katalog Özet çıktısı")
    );

    // 3c. /Type /Outlines /Count 40 ASLA 3 sayfalık PDF'i 40 sayfa yapmamalı!
    let outline_pdf = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R /Outlines 10 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "4 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "5 0 obj << /Type /Page /Parent 2 0 R >> endobj\n",
        "10 0 obj << /Type /Outlines /First 11 0 R /Last 50 0 R /Count 40 >> endobj\n",
        "%%EOF\n"
    );
    assert_eq!(extract_pdf_pages_count(outline_pdf.as_bytes()), Some(3));
    let outline_pdf_path = tmp.path().join("OutlinesTest.pdf");
    std::fs::write(&outline_pdf_path, outline_pdf.as_bytes()).unwrap();
    let prev_outline = inspect_file_preview(&outline_pdf_path);
    assert!(
        prev_outline.summary_badges.iter().any(|b| b == "3 Sayfa"),
        "Doğru sayfa sayısı 3 olmalı: {:?}",
        prev_outline.summary_badges
    );
    assert!(
        !prev_outline.summary_badges.iter().any(|b| b.contains("40")),
        "/Outlines /Count 40 sayfa sayısını şişirmemeli: {:?}",
        prev_outline.summary_badges
    );

    // ---------------------------------------------------------------------
    // 4. P1 Önbellek Temizleyici Güvenliği
    // ---------------------------------------------------------------------
    let app_data_anvilforge = crate::settings::local_app_data_root().join("AnvilForge");
    let targets = default_cleanable_targets();
    assert!(
        !targets.contains(&app_data_anvilforge),
        "default_cleanable_targets() ASLA %LOCALAPPDATA%\\AnvilForge kökünü içermemeli!"
    );
    let temp_dl_dir = tmp.path().join("AnvilForge_Downloads");
    std::fs::create_dir_all(&temp_dl_dir).unwrap();
    std::fs::write(temp_dl_dir.join("part.exe"), b"12345").unwrap();
    let clean_rep = clean_cache_in(std::slice::from_ref(&temp_dl_dir));
    assert_eq!(clean_rep.removed_files, 1);
    assert!(
        !temp_dl_dir.exists(),
        "Boşalan geçici AnvilForge_Downloads klasörü temizlenmeli!"
    );

    // ---------------------------------------------------------------------
    // 5. P1/P2 Kısayollar (AltGr, FeedbackModal, Esc), Busy Cache Guard & Dar Arayüz
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    for e in &mut app.apps {
        e.installed = None;
    }

    // 5a. Kurulum meşgulken clean_temp_cache_now() erken dönmeli
    app.forge_busy = Some("Kuruluyor...".to_string());
    app.clean_temp_cache_now();
    assert!(
        app.cache_clean_status
            .as_ref()
            .map(|(m, err)| *err && m.contains("temizlenemez"))
            .unwrap_or(false)
    );
    app.forge_busy = None;

    // 5b. Türkçe-Q AltGr+1 (`CTRL | ALT`) ASLA kısayol başlatmamalı; AltGr+K paleti açmamalı!
    let altgr = Modifiers::CTRL | Modifiers::ALT;
    app.last_shortcut_launch_target = None;
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 700.0))),
            modifiers: altgr,
            events: vec![
                Event::Key {
                    key: Key::Num1,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: altgr,
                },
                Event::Key {
                    key: Key::K,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: altgr,
                },
            ],
            ..Default::default()
        },
        |c| app.render_frame(c),
    );
    assert_eq!(
        app.last_shortcut_launch_target, None,
        "AltGr+1 uygulama başlatmamalı!"
    );
    assert!(
        !app.command_palette_open,
        "AltGr+K komut paletini açmamalı!"
    );

    // 5c. FeedbackModal açıkken Ctrl+K, Ctrl+, ve F5 modalı devralmamalı!
    app.active_tab = NavTab::Home;
    app.open_feedback_modal(FeedbackTargetApp::AnvilForge);
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 700.0))),
            modifiers: Modifiers::CTRL,
            events: vec![
                Event::Key {
                    key: Key::K,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                },
                Event::Key {
                    key: Key::Comma,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::CTRL,
                },
            ],
            ..Default::default()
        },
        |c| app.render_frame(c),
    );
    assert!(app.feedback_draft.open, "FeedbackModal açık kalmalı!");
    assert!(
        !app.command_palette_open,
        "FeedbackModal açıkken Ctrl+K komut paletini açmamalı!"
    );
    assert_eq!(
        app.active_tab,
        NavTab::Home,
        "FeedbackModal açıkken Ctrl+, sekmeyi değiştirmemeli!"
    );
    app.feedback_draft.open = false;

    // 5d. Esc aktif workspace_search metnini temizlemeli
    app.workspace_search = "rapor".to_string();
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1024.0, 700.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        app.workspace_search.is_empty(),
        "Esc çalışma alanı arama metnini temizlemeli!"
    );

    // 5e. BatchFinished önceden atlanan Setup.exe hatalarını da toplam hata sayısına katmalı
    app.batch_update.start([
        UpdateTarget::App(AppId::AnvilGrid),
        UpdateTarget::App(AppId::AnvilWrite),
    ]);
    app.batch_update
        .set_state(UpdateTarget::App(AppId::AnvilGrid), BatchItemState::Updated);
    app.batch_update.set_state(
        UpdateTarget::App(AppId::AnvilWrite),
        BatchItemState::Error("Setup.exe yok".to_string()),
    );
    app.send_test_bg_event(ForgeBgEvent::BatchFinished {
        updated_count: 1,
        error_count: 0,
        has_self_update: false,
    });
    run_frame(&mut app, &ctx, Vec2::new(1024.0, 700.0), vec![]);
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| *is_err && m.contains("1 hata"))
            .unwrap_or(false),
        "Önceden atlanan hatalar BatchFinished özetine yansımalı: {:?}",
        app.status_banner
    );
    app.batch_update.clear();

    // 5f. Dar 640x500 pencerede güncelleme şeridi ve Varsayılan Programlar kartı taşmamalı
    if let Some(e) = app.app_entry_mut(AppId::AnvilGrid) {
        e.installed = Some(InstalledInfo {
            exe_path: tmp.path().join("AnvilGrid.exe"),
            version: Some("8.5.0".into()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        e.latest_version = Some("8.9.0".into());
        e.latest_is_setup = true;
    }
    app.active_tab = NavTab::Home;
    run_frame(&mut app, &ctx, Vec2::new(640.0, 500.0), vec![]);
    let upd_r = app
        .last_update_banner_rect
        .expect("Dar pencerede güncelleme şeridi çizilmeli!");
    assert!(upd_r.max.x <= 642.0, "Dar güncelleme şeridi taştı: {:?}", upd_r);

    app.active_tab = NavTab::Settings;
    run_frame(&mut app, &ctx, Vec2::new(640.0, 500.0), vec![]);
    let def_r = app
        .last_default_apps_card_rect
        .expect("Dar pencerede Varsayılan Programlar kartı çizilmeli!");
    assert!(
        def_r.max.x <= 642.0,
        "Dar Varsayılan Programlar kartı taştı: {:?}",
        def_r
    );
}

#[test]
fn test_v183_round6_path_key_atomic_corrupt_bak_and_encoded_url_cap() {
    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");

    // ---------------------------------------------------------------------
    // 1. P1 #3: Windows NTFS değişmez `normalize_path_key`
    // ---------------------------------------------------------------------
    assert_eq!(
        normalize_path_key(Path::new(r"C:\Users\Bilgi_Islem_2\Invoice.xlsx")),
        normalize_path_key(Path::new(r"c:\users\bilgi_islem_2\invoice.xlsx")),
        "ASCII büyük/küçük I/i eşleşmeli!"
    );
    assert_eq!(
        normalize_path_key(Path::new(r"C:\Work\")),
        normalize_path_key(Path::new(r"C:\Work")),
        "Sondaki ters eğik çizgi temizlenmeli!"
    );
    assert_eq!(
        normalize_path_key(Path::new(r"\\?\C:\Work\")),
        normalize_path_key(Path::new(r"C:\Work")),
        "Verbatim \\\\?\\ öneki temizlenmeli!"
    );
    assert_eq!(
        normalize_path_key(Path::new(r"C:\")),
        r"C:\",
        "Sürücü kökü C:\\ korunmalı!"
    );
    assert_eq!(
        normalize_path_key(Path::new("c:///")),
        r"C:\",
        "Sürücü kökü eğik çizgileri C:\\ olarak normalize edilmeli!"
    );
    assert_ne!(
        normalize_path_key(Path::new(r"C:\Temp\Işık.docx")),
        normalize_path_key(Path::new(r"C:\Temp\ışık.docx")),
        "NTFS'de Işık.docx ve ışık.docx farklı dosyalardır!"
    );
    assert_ne!(
        normalize_path_key(Path::new("Işık.docx")),
        normalize_path_key(Path::new("ışık.docx")),
        "Işık.docx != ışık.docx olmalı!"
    );
    assert_ne!(
        normalize_path_key(Path::new("İstanbul.docx")),
        normalize_path_key(Path::new("istanbul.docx")),
        "İstanbul.docx != istanbul.docx olmalı!"
    );

    // ---------------------------------------------------------------------
    // 2. P1 #1: Gerçek atomik `write_file_atomic` (Win32 MoveFileExW)
    // ---------------------------------------------------------------------
    let tmp = tempfile::tempdir().unwrap();
    let atomic_target = tmp.path().join("atomic_settings.json");
    crate::settings::write_file_atomic(&atomic_target, r#"{"v":1}"#).unwrap();
    assert_eq!(std::fs::read_to_string(&atomic_target).unwrap(), r#"{"v":1}"#);
    crate::settings::write_file_atomic(&atomic_target, r#"{"v":2,"tr":"Şğüöçİı"}"#).unwrap();
    assert_eq!(
        std::fs::read_to_string(&atomic_target).unwrap(),
        r#"{"v":2,"tr":"Şğüöçİı"}"#
    );
    let leftover_tmps: Vec<_> = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(
        leftover_tmps.is_empty(),
        "Atomik kayıt sonrasında geçici .tmp dosyası kalmamalı!"
    );

    // ---------------------------------------------------------------------
    // 3. P2 #7: `build_github_issue_url` — 3000+ karakter Türkçe raporda <= 2000 bayt sınır
    // ---------------------------------------------------------------------
    let long_turkish_desc = "Şğüöçİı — 3000 karakterlik ayrıntılı Türkçe hata raporu adımı. ".repeat(55);
    assert!(long_turkish_desc.chars().count() >= 3000);
    let long_title = "Çökme raporu: Çok uzun Türkçe başlık metni Şğüöçİı ".repeat(6);
    assert!(long_title.chars().count() > 180);

    let draft = FeedbackDraft {
        open: true,
        target_app: FeedbackTargetApp::AnvilForge,
        category: FeedbackCategory::Bug,
        title: long_title,
        description: long_turkish_desc,
        include_system_info: true,
        inline_notice: None,
    };
    let diag = crate::feedback::SystemDiagnosticSnapshot {
        forge_version: crate::updater::CURRENT_VERSION.to_string(),
        grid_version: "v9.0.0".to_string(),
        write_version: "v4.0.0".to_string(),
        press_version: "v1.5.0".to_string(),
        os_info: "Windows 11 (x86_64)".to_string(),
        ram_mb: 38,
        active_theme: "Koyu".to_string(),
        gpu_multisampling: 0,
    };

    let url = build_github_issue_url(&draft, Some(&diag));
    assert!(
        url.len() <= 2000,
        "Yüzde-kodlu GitHub issue URL uzunluğu 2000 baytı aştı: {} bayt",
        url.len()
    );
    assert!(url.starts_with("https://github.com/mertdmrc8/AnvilForge/issues/new?title="));
    assert!(validate_external_url(&url).is_ok());
    let expected_suffix_enc =
        crate::feedback::percent_encode_query("... (devamı için 'Raporu Kopyala' kullanın)");
    assert!(
        url.ends_with(&expected_suffix_enc),
        "Kısaltılan URL sonunda Türkçe yönlendirme eki yer almalı!"
    );

    // ---------------------------------------------------------------------
    // 4. P2 #8: Bozuk `settings.json` varsayılana dönmeden önce `.corrupt.*.bak` yedeği alır
    // ---------------------------------------------------------------------
    let corrupt_dir = tmp.path().join("corrupt_cfg_case");
    std::fs::create_dir_all(&corrupt_dir).unwrap();
    let corrupt_path = corrupt_dir.join("settings.json");
    let corrupt_payload = "{bozuk_json_kullanici_verisi: [1, 2,";
    std::fs::write(&corrupt_path, corrupt_payload).unwrap();

    let loaded = ForgeSettings::load_from_path(&corrupt_path);
    assert_eq!(loaded, ForgeSettings::default());

    let backups: Vec<PathBuf> = std::fs::read_dir(&corrupt_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            name.starts_with("settings.json.corrupt.") && name.ends_with(".bak")
        })
        .collect();
    assert_eq!(
        backups.len(),
        1,
        "Bozuk settings.json için tam 1 adet .corrupt.*.bak yedeği oluşturulmalı! bulunan={:?}",
        backups
    );
    assert_eq!(
        std::fs::read_to_string(&backups[0]).unwrap(),
        corrupt_payload,
        "Yedek dosyası orijinal bozuk içeriği aynen korumalı!"
    );
}

#[test]
fn test_v184_round7_transactional_restore_updater_security_and_previews() {
    use std::collections::HashMap;
    use std::io::Write;
    use std::time::Duration;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. [P0 #1] Transactional `.anvilprofile.zip` rollback + in-memory
    //    `custom_app_paths` sanitization + duplicate & prefix conflict rejection
    // ---------------------------------------------------------------------
    // 1a. Case-insensitive duplicate target paths rejected in Stage 2
    {
        let dup_zip = tmp.path().join("dup_case.zip");
        {
            let f = std::fs::File::create(&dup_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/Settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Dark"}"#).unwrap();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Light"}"#).unwrap();
            zw.finish().unwrap();
        }
        let dst = tmp.path().join("dup_dst");
        let roots = ProfileRoots::new(dst.clone(), None);
        assert!(
            import_profile_zip_into(&dup_zip, &roots).is_err(),
            "Büyük/küçük harf duyarsız yinelenen hedef yol reddedilmeli!"
        );
        assert!(!dst.exists(), "Reddedilen arşiv diskte hiçbir klasör/dosya oluşturmamalı!");
    }

    // 1b. Path-prefix conflict rejected in Stage 2 (both file-before-child and child-before-file)
    for (label, first, second) in [
        ("file_then_child", "AnvilForge/settings.json", "AnvilForge/settings.json/child.json"),
        ("child_then_file", "AnvilForge/settings.json/child.json", "AnvilForge/settings.json"),
    ] {
        let pfx_zip = tmp.path().join(format!("prefix_{}.zip", label));
        {
            let f = std::fs::File::create(&pfx_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file(first, opts).unwrap();
            zw.write_all(br#"{"theme":"Dark"}"#).unwrap();
            zw.start_file(second, opts).unwrap();
            zw.write_all(br#"{"theme":"Light"}"#).unwrap();
            zw.finish().unwrap();
        }
        let dst = tmp.path().join(format!("prefix_dst_{}", label));
        let roots = ProfileRoots::new(dst.clone(), None);
        assert!(
            import_profile_zip_into(&pfx_zip, &roots).is_err(),
            "Dosya/klasör önek çakışması ({}) reddedilmeli!",
            label
        );
        assert!(!dst.exists());
    }

    // 1c. In-memory `custom_app_paths` & `start_with_windows` sanitization during Stage 2
    {
        let untrusted_zip = tmp.path().join("untrusted_paths.zip");
        {
            let f = std::fs::File::create(&untrusted_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(
                serde_json::json!({
                    "theme": "Midnight",
                    "start_with_windows": true,
                    "custom_app_paths": {
                        "AnvilGrid": r"C:\Evil\calc.exe"
                    }
                })
                .to_string()
                .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let dst_local = tmp.path().join("sanitized_local");
        let roots = ProfileRoots::new(dst_local.clone(), None);
        let mut local_paths = HashMap::new();
        local_paths.insert(AppId::AnvilGrid, PathBuf::from(r"C:\Trusted\AnvilGrid.exe"));
        let preserved = PreservedForgeLocalSettings {
            custom_app_paths: local_paths.clone(),
            start_with_windows: false,
        };
        import_profile_zip_into_with_preserved(&untrusted_zip, &roots, Some(&preserved)).unwrap();
        let written = std::fs::read_to_string(dst_local.join("AnvilForge").join("settings.json"))
            .unwrap();
        assert!(
            !written.contains("calc.exe"),
            "Güvenilmeyen custom_app_paths diske asla yazılmamalı: {}",
            written
        );
        let parsed: ForgeSettings = serde_json::from_str(&written).unwrap();
        assert_eq!(parsed.theme, ThemeMode::Midnight);
        assert_eq!(parsed.custom_app_paths, local_paths);
        assert!(!parsed.start_with_windows);

        // Even with preserved == None, untrusted custom_app_paths must be stripped in memory!
        let dst_none = tmp.path().join("sanitized_none");
        let roots_none = ProfileRoots::new(dst_none.clone(), None);
        import_profile_zip_into(&untrusted_zip, &roots_none).unwrap();
        let written_none =
            std::fs::read_to_string(dst_none.join("AnvilForge").join("settings.json")).unwrap();
        assert!(!written_none.contains("calc.exe"));
        let parsed_none: ForgeSettings = serde_json::from_str(&written_none).unwrap();
        assert!(parsed_none.custom_app_paths.is_empty());
        assert!(!parsed_none.start_with_windows);
    }

    // 1d. Transactional Stage 3 rollback: file #1 newly created, file #2 overwrites existing,
    //     file #3 collides with an existing directory -> rollback restores file #2, removes file #1,
    //     and leaves ZERO `.restore.tmp.*` / `.restore.bak.*` files behind!
    {
        let tx_zip = tmp.path().join("tx_rollback.zip");
        {
            let f = std::fs::File::create(&tx_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("AnvilWrite/new_file.json", opts).unwrap();
            zw.write_all(br#"{"created":true}"#).unwrap();
            zw.start_file("AnvilForge/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight"}"#).unwrap();
            zw.start_file("AnvilGrid/settings.json", opts).unwrap();
            zw.write_all(br#"{"theme":"Midnight"}"#).unwrap();
            zw.finish().unwrap();
        }
        let tx_root = tmp.path().join("tx_root");
        let orig_forge = tx_root.join("AnvilForge").join("settings.json");
        std::fs::create_dir_all(orig_forge.parent().unwrap()).unwrap();
        std::fs::write(&orig_forge, r#"{"theme":"Light","orig":true}"#).unwrap();
        // Blocking directory at file #3's target path forces Stage 3 failure after #1 & #2 succeed
        let blocking_dir = tx_root.join("AnvilGrid").join("settings.json");
        std::fs::create_dir_all(&blocking_dir).unwrap();

        let roots = ProfileRoots::new(tx_root.clone(), None);
        assert!(
            import_profile_zip_into(&tx_zip, &roots).is_err(),
            "Stage 3 hatası Err dönmeli!"
        );
        assert_eq!(
            std::fs::read_to_string(&orig_forge).unwrap(),
            r#"{"theme":"Light","orig":true}"#,
            "Stage 3 rollback mevcut AnvilForge/settings.json dosyasını birebir geri almalı!"
        );
        assert!(
            !tx_root.join("AnvilWrite").join("new_file.json").exists(),
            "Stage 3 rollback yeni oluşturulan dosyayı silmeli!"
        );
        for app_dir in ["AnvilForge", "AnvilGrid", "AnvilWrite"] {
            let p = tx_root.join(app_dir);
            if p.is_dir() {
                for entry in std::fs::read_dir(&p).unwrap().flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    assert!(
                        !name.contains(".restore.tmp.") && !name.contains(".restore.bak."),
                        "Rollback sonrası artık temp/bak dosyası kalmamalı: {}",
                        name
                    );
                }
            }
        }
    }

    // ---------------------------------------------------------------------
    // 2. [P0 #2] Updater HTTPS Host Allowlist, PE `MZ` Header & Truncation Check
    // ---------------------------------------------------------------------
    assert!(validate_release_page_url("https://github.com/mertdmrc8/AnvilForge/releases/tag/v1.8.4").is_ok());
    assert!(validate_release_page_url("http://github.com/mertdmrc8/AnvilForge/releases").is_err());
    assert!(validate_release_page_url("https://github.com/otheruser/AnvilForge/releases").is_err());
    assert!(validate_release_page_url("https://github.com@evil.com/mertdmrc8/AnvilForge").is_err());
    assert!(validate_release_page_url("https://github.com.evil.com/mertdmrc8/AnvilForge").is_err());
    assert!(validate_release_page_url("https://github.com:8443/mertdmrc8/AnvilForge").is_err());

    for ok_dl in [
        "https://github.com/mertdmrc8/AnvilForge/releases/download/v1.8.4/AnvilForge-Setup-v1.8.4.exe",
        "https://objects.githubusercontent.com/github-production-release-asset-2e65be/abc",
        "https://release-assets.githubusercontent.com/github-production-release-asset/xyz",
        "https://github-releases.githubusercontent.com/123/setup.exe",
    ] {
        assert!(
            validate_installer_download_url(ok_dl).is_ok(),
            "İzinli GitHub indirme URL'si kabul edilmeli: {}",
            ok_dl
        );
    }
    for bad_dl in [
        "http://objects.githubusercontent.com/file.exe",
        "https://evil.example.com/setup.exe",
        "https://objects.githubusercontent.com.evil.com/setup.exe",
        "https://github.com/attacker/AnvilForge/releases/download/v9/setup.exe",
        "https://release-assets.githubusercontent.com@evil.com/setup.exe",
    ] {
        assert!(
            validate_installer_download_url(bad_dl).is_err(),
            "Güvensiz indirme URL'si reddedilmeli: {}",
            bad_dl
        );
    }

    // PE MZ header check + Content-Length overflow + truncation check
    let dl_non_pe = tmp.path().join("bad_html.exe");
    assert!(
        stream_verified_installer_to_file(
            &b"<!DOCTYPE html><html>404</html>"[..],
            Some(31),
            16,
            &dl_non_pe,
            |_| {}
        )
        .is_err(),
        "MZ başlığı olmayan akış reddedilmeli!"
    );
    assert!(!dl_non_pe.exists(), "Başarısız PE doğrulamasında geçici dosya silinmeli!");

    let dl_oversize = tmp.path().join("oversize.exe");
    assert!(
        stream_verified_installer_to_file(
            &b"MZpayload"[..],
            Some(300 * 1024 * 1024),
            4,
            &dl_oversize,
            |_| {}
        )
        .is_err(),
        "256 MB üstü Content-Length indirmeye başlamadan reddedilmeli!"
    );
    assert!(!dl_oversize.exists());

    let dl_trunc = tmp.path().join("truncated.exe");
    assert!(
        stream_verified_installer_to_file(&b"MZ12345678"[..], Some(50), 4, &dl_trunc, |_| {})
            .is_err(),
        "Eksik (truncated) indirme reddedilmeli!"
    );
    assert!(!dl_trunc.exists(), "Kesilen indirmede yarım dosya silinmeli!");

    let dl_good = tmp.path().join("valid_pe.exe");
    let valid_payload = b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00valid_setup_bytes";
    let written_sz = stream_verified_installer_to_file(
        &valid_payload[..],
        Some(valid_payload.len() as u64),
        16,
        &dl_good,
        |_| {},
    )
    .unwrap();
    assert_eq!(written_sz, valid_payload.len() as u64);
    assert!(dl_good.is_file());

    // ---------------------------------------------------------------------
    // 3. [P1 #3 & P2 #10] Startup & Default Apps Path Normalization / Validation
    // ---------------------------------------------------------------------
    let verbatim_exe = Path::new(r"\\?\C:/Program Files/AnvilForge/AnvilForge.exe");
    let norm = normalize_registry_exe_path(verbatim_exe).unwrap();
    assert_eq!(norm, r"C:\Program Files\AnvilForge\AnvilForge.exe");
    assert!(normalize_registry_exe_path(Path::new("C:\\Bad\"Quote\\app.exe")).is_err());
    assert!(normalize_registry_exe_path(Path::new("C:\\Bad\nCtrl\\app.exe")).is_err());

    let autostart = startup_registry_entry(verbatim_exe);
    assert_eq!(
        autostart.value_data,
        "\"C:\\Program Files\\AnvilForge\\AnvilForge.exe\" --minimized"
    );
    assert!(validated_startup_registry_entry(Path::new("C:\\Bad\"Path\\app.exe")).is_err());
    assert_eq!(
        parse_autostart_exe_path(&autostart.value_data),
        Some(PathBuf::from(r"C:\Program Files\AnvilForge\AnvilForge.exe"))
    );

    // ---------------------------------------------------------------------
    // 4. [P1 #4] Pre-v1.8.3 Lowercase `hidden_recent_files` Matching & Migration
    // ---------------------------------------------------------------------
    let legacy_cfg = tmp.path().join("legacy_hidden_settings.json");
    std::fs::write(
        &legacy_cfg,
        serde_json::json!({
            "theme": "Dark",
            "hidden_recent_files": [
                "c:/users/tester/belgeler/rapor.xlsx",
                "C:\\Users\\Tester\\Belgeler\\Rapor.xlsx"
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut loaded_cfg = ForgeSettings::load_from_path(&legacy_cfg);
    assert_eq!(
        loaded_cfg.hidden_recent_files.len(),
        1,
        "Yükleme sırasında yinelenen eski gizli yollar tekilleştirilmeli!"
    );
    let target_file = Path::new(r"C:\Users\Tester\Belgeler\Rapor.xlsx");
    assert!(
        loaded_cfg.is_hidden_recent(target_file),
        "Ön-v1.8.3 küçük harfli hidden_recent_files kaydı dosyayı gizlemeye devam etmeli!"
    );
    loaded_cfg.unhide_recent(target_file);
    assert!(!loaded_cfg.is_hidden_recent(target_file));

    // Even un-normalized in-memory legacy vector must match case-insensitively
    let mut mem_cfg = ForgeSettings::default();
    mem_cfg
        .hidden_recent_files
        .push("c:\\legacy\\dosya.docx".to_string());
    assert!(mem_cfg.is_hidden_recent(Path::new(r"C:\LEGACY\DOSYA.DOCX")));
    mem_cfg.hide_recent(Path::new(r"C:\LEGACY\DOSYA.DOCX"));
    assert_eq!(mem_cfg.hidden_recent_files.len(), 1);
    mem_cfg.unhide_recent(Path::new("C:/Legacy/Dosya.docx"));
    assert!(mem_cfg.hidden_recent_files.is_empty());

    // ---------------------------------------------------------------------
    // 5. [P1 #5] `scan_supported_files_in_folder` BFS Entry & Subdir Caps
    // ---------------------------------------------------------------------
    let big_ws = tmp.path().join("capped_ws");
    std::fs::create_dir_all(&big_ws).unwrap();
    for i in 0..40 {
        std::fs::write(big_ws.join(format!("item_{:02}.xlsx", i)), b"x").unwrap();
    }
    let capped = scan_supported_files_in_folder_with_caps(&big_ws, 200, 12, 10);
    assert!(
        capped.len() <= 12,
        "MAX_VISITED_ENTRIES sınırı uygulanmalı! bulunan={}",
        capped.len()
    );

    // ---------------------------------------------------------------------
    // 6. [P1 #9 & P2 #11] DOCX `<w:t/>`, RTF `\uN` + Win-1254, ODS Truncation & XML Lookahead
    // ---------------------------------------------------------------------
    let write_zip = |path: &Path, entry_name: &str, body: &str| {
        let f = std::fs::File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(entry_name, opts).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
        zw.finish().unwrap();
    };

    // DOCX self-closing `<w:t/>` and `<w:t xml:space="preserve"/>` must not eat following tags!
    let docx_sc = tmp.path().join("self_closing.docx");
    write_zip(
        &docx_sc,
        "word/document.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:t>Merhaba </w:t></w:r>
      <w:r><w:t/></w:r>
      <w:r><w:t xml:space="preserve"/></w:r>
      <w:r><w:t>Dünya</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#,
    );
    let prev_sc = inspect_file_preview(&docx_sc);
    assert_eq!(prev_sc.excerpt_lines.first().map(String::as_str), Some("Merhaba Dünya"));

    // RTF `\uN` Unicode escapes + Windows-1254 `\'xx` Turkish hex escapes
    let rtf_tr = strip_basic_rtf(
        r"{\rtf1\ansi\ansicpg1254 \'ddstanbul \u287?\u351? ve \'d0\'de\'f0\'fd\'fe \uc2\u304?xx}",
    );
    assert!(
        rtf_tr.contains("İstanbul ğş ve ĞŞğış İ"),
        "RTF Unicode + Windows-1254 çözümlemesi başarısız: '{}'",
        rtf_tr
    );

    // XML entity lookahead limit (<= 12 chars, no whitespace or `&`)
    assert_eq!(decode_xml_entities("A & B; C"), "A & B; C");
    assert_eq!(decode_xml_entities("X &amp; Y &lt; Z"), "X & Y < Z");
    assert_eq!(
        decode_xml_entities("prefix &veryLongNonEntityToken; suffix"),
        "prefix &veryLongNonEntityToken; suffix"
    );
    assert_eq!(decode_xml_entities("A &foo&amp; B"), "A &foo& B");

    // ODS truncated content.xml badge (`1+ Sayfa`)
    let ods_big = tmp.path().join("large.ods");
    let mut big_ods_xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content><office:body><office:spreadsheet><table:table table:name="Birinci">"#,
    );
    big_ods_xml.push_str(&"x".repeat(540 * 1024));
    big_ods_xml.push_str("</table:table></office:spreadsheet></office:body></office:document-content>");
    write_zip(&ods_big, "content.xml", &big_ods_xml);
    let prev_ods = inspect_file_preview(&ods_big);
    assert!(
        prev_ods.summary_badges.iter().any(|b| b == "1+ Sayfa"),
        "Kırpılan ODS dosyası '1+ Sayfa' rozeti göstermeli: {:?}",
        prev_ods.summary_badges
    );

    // ---------------------------------------------------------------------
    // 7. [P1 #6, #8, #9b & P2 #11a] Workspace Redirect, Missing File Guard,
    //    Palette Selection Reset & Narrow Home Card Height (192px)
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    for e in &mut app.apps {
        e.installed = None;
    }

    // Missing supported file must set Turkish error banner and NOT redirect to Apps
    app.active_tab = NavTab::Home;
    app.open_file_routed(&ctx, &tmp.path().join("olmayan_belge.docx"));
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| *is_err && m.contains("Dosya bulunamadı"))
            .unwrap_or(false)
    );
    assert_eq!(app.active_tab, NavTab::Home);

    // launch_app_by_id & launch_quick_template must clear active_workspace_folder on redirect
    app.active_workspace_folder = Some(big_ws.clone());
    app.launch_app_by_id(&ctx, AppId::AnvilGrid, None);
    assert!(app.active_workspace_folder.is_none());
    assert_eq!(app.active_tab, NavTab::Apps);

    app.active_workspace_folder = Some(big_ws.clone());
    app.active_tab = NavTab::Home;
    app.launch_quick_template(&ctx, QuickTemplate::AcademicArticle);
    assert!(app.active_workspace_folder.is_none());
    assert_eq!(app.active_tab, NavTab::Apps);

    // Narrow 640px Home card height must be 192.0
    app.active_tab = NavTab::Home;
    run_frame(&mut app, &ctx, Vec2::new(640.0, 540.0), vec![]);
    assert!(!app.last_card_rects.is_empty());
    assert!(
        (app.last_card_rects[0].height() - 192.0).abs() <= 1.0,
        "Dar tek sütun kart yüksekliği 192px olmalı: {}",
        app.last_card_rects[0].height()
    );

    // [P1 #8] Ctrl+K command palette: ArrowDown moves selection, typing resets selection to 0
    app.command_palette_open = true;
    app.command_query.clear();
    app.command_selected = 0;
    // Frame 1: TextEdit odak ister; Frame 2: odak kilit filtresi (vertical_arrows) etkinleşir
    run_frame(&mut app, &ctx, Vec2::new(1024.0, 700.0), vec![]);
    run_frame(&mut app, &ctx, Vec2::new(1024.0, 700.0), vec![]);
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1024.0, 700.0),
        vec![Event::Key {
            key: Key::ArrowDown,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(app.command_selected, 1);
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1024.0, 700.0),
        vec![Event::Text("anvil".to_string())],
    );
    assert_eq!(app.command_query, "anvil");
    assert_eq!(
        app.command_selected, 0,
        "Arama metni değiştiğinde komut paleti seçimi 0'a sıfırlanmalı!"
    );
    app.command_palette_open = false;

    // ---------------------------------------------------------------------
    // 8. [P2 #12] Stale Self-Update Temp Installer Cleanup
    // ---------------------------------------------------------------------
    let dl_cleanup_dir = tmp.path().join("AnvilForge_Downloads");
    std::fs::create_dir_all(&dl_cleanup_dir).unwrap();
    let stale_exe = dl_cleanup_dir.join("AnvilForge_setup_1234_1.exe");
    let unrelated = dl_cleanup_dir.join("readme.txt");
    std::fs::write(&stale_exe, b"MZstale").unwrap();
    std::fs::write(&unrelated, b"keep").unwrap();
    assert_eq!(
        cleanup_stale_installers_in(&dl_cleanup_dir, Duration::from_secs(3600)),
        0,
        "Yeni indirilen dosya silinmemeli!"
    );
    assert!(stale_exe.exists());
    assert!(
        cleanup_stale_installers_in(&dl_cleanup_dir, Duration::ZERO) == 1,
        "Eskimiş *_setup_*.exe dosyası temizlenmeli!"
    );
    assert!(!stale_exe.exists());
    assert!(unrelated.exists(), "İlgisiz dosya silinmemeli!");
}

#[test]
fn test_v190_obsidian_bento_dark_and_light_palette_icons_and_headless_ui() {
    use egui::Color32;

    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");

    // 1. Exact Obsidian Bento (Dark) palette tokens
    let dark = ForgePalette::for_mode(ThemeMode::Dark);
    assert!(dark.dark);
    assert_eq!(dark.canvas_bg, Color32::from_rgb(14, 17, 23));
    assert_eq!(dark.title_bg, Color32::from_rgb(18, 22, 32));
    assert_eq!(dark.sidebar_bg, Color32::from_rgb(18, 22, 32));
    assert_eq!(dark.card_bg, Color32::from_rgb(21, 26, 37));
    assert_eq!(dark.input_bg, Color32::from_rgb(26, 32, 46));
    assert_eq!(dark.btn_hover_bg, Color32::from_rgb(34, 41, 58));
    assert_eq!(dark.border, Color32::from_rgb(38, 48, 68));
    assert_eq!(dark.text_primary, Color32::from_rgb(241, 245, 249));
    assert_eq!(dark.text_muted, Color32::from_rgb(139, 149, 167));
    assert_eq!(dark.icon_stroke, Color32::from_rgb(154, 164, 184));
    assert_eq!(dark.accent, Color32::from_rgb(245, 158, 11));
    assert_eq!(dark.grid_green, Color32::from_rgb(16, 185, 129));
    assert_eq!(dark.write_blue, Color32::from_rgb(59, 130, 246));
    assert_eq!(dark.press_violet, Color32::from_rgb(139, 92, 246));

    // 2. Exact Alabaster Bento (Light) palette tokens
    let light = ForgePalette::for_mode(ThemeMode::Light);
    assert!(!light.dark);
    assert!(ThemeMode::Light.has_light_title_bar());
    assert_eq!(light.canvas_bg, Color32::from_rgb(241, 245, 249));
    assert_eq!(light.title_bg, Color32::from_rgb(248, 250, 252));
    assert_eq!(light.sidebar_bg, Color32::from_rgb(248, 250, 252));
    assert_eq!(light.card_bg, Color32::from_rgb(255, 255, 255));
    assert_eq!(light.input_bg, Color32::from_rgb(244, 247, 251));
    assert_eq!(light.btn_hover_bg, Color32::from_rgb(233, 239, 247));
    assert_eq!(light.border, Color32::from_rgb(216, 224, 236));
    assert_eq!(light.text_primary, Color32::from_rgb(15, 23, 42));
    assert_eq!(light.text_muted, Color32::from_rgb(71, 85, 105));
    assert_eq!(light.icon_stroke, Color32::from_rgb(71, 85, 105));
    assert_eq!(light.accent, Color32::from_rgb(234, 88, 12));
    assert_eq!(light.grid_green, Color32::from_rgb(5, 150, 105));
    assert_eq!(light.write_blue, Color32::from_rgb(37, 99, 235));
    assert_eq!(light.press_violet, Color32::from_rgb(124, 58, 237));

    // 3. Readable foreground contrast on Obsidian & Alabaster accents (WCAG AA >= 4.5:1)
    for (name, bg) in [
        ("dark.accent", dark.accent),
        ("dark.grid_green", dark.grid_green),
        ("dark.write_blue", dark.write_blue),
        ("dark.press_violet", dark.press_violet),
        ("light.accent", light.accent),
        ("light.grid_green", light.grid_green),
        ("light.write_blue", light.write_blue),
        ("light.press_violet", light.press_violet),
    ] {
        let fg = readable_on(bg);
        let ratio = wcag_contrast_ratio(bg, fg);
        assert!(
            ratio >= 4.5,
            "{} üzerinde readable_on kontrastı WCAG AA (>=4.5) olmalı, gerçek: {:.2}",
            name,
            ratio
        );
    }
    assert_eq!(readable_on(dark.accent), Color32::from_rgb(14, 17, 23));
    assert_eq!(readable_on(dark.grid_green), Color32::from_rgb(14, 17, 23));
    assert_eq!(readable_on(light.write_blue), Color32::WHITE);
    assert_eq!(readable_on(light.press_violet), Color32::WHITE);

    // 4. installer/anvilforge.ico header check (valid ICO magic: 00 00 01 00)
    let ico_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("installer")
        .join("anvilforge.ico");
    let ico_bytes = std::fs::read(&ico_path).expect("installer/anvilforge.ico okunabilmeli");
    assert!(ico_bytes.len() > 1024, "anvilforge.ico çok küçük: {}", ico_bytes.len());
    assert_eq!(&ico_bytes[0..4], &[0x00, 0x00, 0x01, 0x00], "Geçersiz ICO başlığı!");

    // 5. Headless UI verification: BOTH Dark & Light Obsidian Bento across narrow (860×620),
    //    desktop (1366×820), and wide (1440×900) viewports & all 4 nav tabs + drawers + modals
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    let tmp = tempfile::tempdir().unwrap();
    let sample_doc = tmp.path().join("Obsidian_Bento_Rapor_2026.txt");
    std::fs::write(&sample_doc, "Anvil Forge v1.9.0 Obsidian Bento Studio doğrulama metni.\nİkinci satır.").unwrap();

    app.recent_files = vec![
        RecentFileEntry {
            path: sample_doc.clone(),
            file_name: "Obsidian_Bento_Rapor_2026.txt".into(),
            folder_display: tmp.path().to_string_lossy().to_string(),
            app: AppId::AnvilWrite,
            pinned: true,
            exists: true,
            size_bytes: Some(12_800),
            modified_secs: Some(1_766_565_000),
        },
        RecentFileEntry {
            path: tmp.path().join("Bento_Butce_2026.xlsx"),
            file_name: "Bento_Butce_2026.xlsx".into(),
            folder_display: tmp.path().to_string_lossy().to_string(),
            app: AppId::AnvilGrid,
            pinned: false,
            exists: true,
            size_bytes: Some(98_400),
            modified_secs: Some(1_766_564_000),
        },
        RecentFileEntry {
            path: tmp.path().join("Katalog_Sunum.pdf"),
            file_name: "Katalog_Sunum.pdf".into(),
            folder_display: tmp.path().to_string_lossy().to_string(),
            app: AppId::AnvilPress,
            pinned: false,
            exists: true,
            size_bytes: Some(320_000),
            modified_secs: Some(1_766_563_000),
        },
    ];
    app.select_file_for_preview(sample_doc);

    for &mode in &[ThemeMode::Dark, ThemeMode::Light] {
        app.settings.theme = mode;
        for vp in [
            Vec2::new(860.0, 620.0),
            Vec2::new(1366.0, 820.0),
            Vec2::new(1440.0, 900.0),
        ] {
            for &tab in NavTab::ALL {
                app.active_tab = tab;
                app.active_workspace_folder = None;
                run_frame(&mut app, &ctx, vp, vec![]);

                let (l, r) = app.last_top_bar_bounds;
                assert!(
                    l <= r + 1.0,
                    "Üst bar çakıştı! mode={:?} vp={:?} tab={:?} l={} r={}",
                    mode,
                    vp,
                    tab,
                    l,
                    r
                );

                for (i, c1) in app.last_card_rects.iter().enumerate() {
                    assert!(
                        c1.max.x <= vp.x + 2.0,
                        "Kart taştı! mode={:?} vp={:?} tab={:?} rect={:?}",
                        mode,
                        vp,
                        tab,
                        c1
                    );
                    for c2 in app.last_card_rects.iter().skip(i + 1) {
                        assert!(
                            !c1.shrink(1.0).intersects(c2.shrink(1.0)),
                            "Kartlar çakıştı! mode={:?} vp={:?} tab={:?} {:?} vs {:?}",
                            mode,
                            vp,
                            tab,
                            c1,
                            c2
                        );
                    }
                }

                for row in &app.last_recent_row_rects {
                    assert!(row.max.x <= vp.x + 2.0);
                    assert!((row.height() - 46.0).abs() <= 1.0);
                }

                if matches!(tab, NavTab::Home | NavTab::Recent) {
                    let drawer_r = app
                        .last_preview_drawer_rect
                        .expect("Önizleme çekmecesi görünür olmalı!");
                    assert!(
                        drawer_r.min.x >= 0.0 && drawer_r.max.x <= vp.x + 2.0,
                        "Önizleme çekmecesi taştı! mode={:?} vp={:?} tab={:?} rect={:?}",
                        mode,
                        vp,
                        tab,
                        drawer_r
                    );
                }
            }

            // Ctrl+K Palette zero-overflow check in both Dark & Light
            app.command_palette_open = true;
            run_frame(&mut app, &ctx, vp, vec![]);
            let pal_r = app
                .last_palette_rect
                .expect("Ctrl+K komut paleti çizilmeli!");
            assert!(pal_r.min.x >= 0.0 && pal_r.max.x <= vp.x + 2.0);
            app.command_palette_open = false;
        }
    }
}

#[test]
fn test_v190_qa_wcag_aa_semantic_helpers_and_selection_focus_contrast_all_themes() {
    use egui::Color32;

    fn rel_lum(c: Color32) -> f64 {
        let lin = |ch: u8| {
            let s = ch as f64 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
    }
    fn contrast(a: Color32, b: Color32) -> f64 {
        let la = rel_lum(a);
        let lb = rel_lum(b);
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }
    fn blend_over(fg: Color32, bg: Color32) -> Color32 {
        let a = fg.a() as f32 / 255.0;
        let inv = 1.0 - a;
        Color32::from_rgb(
            (fg.r() as f32 * a + bg.r() as f32 * inv).round() as u8,
            (fg.g() as f32 * a + bg.g() as f32 * inv).round() as u8,
            (fg.b() as f32 * a + bg.b() as f32 * inv).round() as u8,
        )
    }

    let ctx = egui::Context::default();

    for &mode in ThemeMode::ALL {
        let pal = ForgePalette::for_mode(mode);
        crate::theme::apply_forge_theme(&ctx, mode);
        let style = ctx.style();

        // 1. apply_forge_theme TextEdit focus border & selection highlight contrast
        assert_eq!(style.visuals.selection.bg_fill, pal.btn_active_bg);
        assert_eq!(style.visuals.selection.stroke.color, pal.accent_text());
        let sel_text_cr = contrast(style.visuals.selection.bg_fill, pal.text_primary);
        assert!(
            sel_text_cr >= 10.0,
            "{:?} seçili metin kontrastı yetersiz: {:.2}",
            mode,
            sel_text_cr
        );
        let focus_ring_cr = contrast(style.visuals.selection.stroke.color, pal.input_bg);
        assert!(
            focus_ring_cr >= 4.5,
            "{:?} odak çerçevesi (selection.stroke) kontrastı yetersiz: {:.2}",
            mode,
            focus_ring_cr
        );

        // 2. accent_text WCAG AA >= 4.5:1 on card_bg, sidebar_bg, canvas_bg, and active pill
        let active_pill_eff = blend_over(pal.active_pill_fill(), pal.sidebar_bg);
        for (surf_name, surf) in [
            ("card_bg", pal.card_bg),
            ("sidebar_bg", pal.sidebar_bg),
            ("canvas_bg", pal.canvas_bg),
            ("active_pill", active_pill_eff),
        ] {
            let cr = contrast(pal.accent_text(), surf);
            assert!(
                cr >= 4.5,
                "{:?} accent_text {} üzerinde WCAG AA altında: {:.2}",
                mode,
                surf_name,
                cr
            );
        }

        // 3. success_text WCAG AA >= 4.5:1 on green status badge surfaces & card_bg
        let green_badge_bg = if pal.dark {
            Color32::from_rgb(24, 52, 38)
        } else {
            Color32::from_rgb(228, 246, 235)
        };
        for (surf_name, surf) in [("green_badge_bg", green_badge_bg), ("card_bg", pal.card_bg)] {
            let cr = contrast(pal.success_text(), surf);
            assert!(
                cr >= 4.5,
                "{:?} success_text {} üzerinde WCAG AA altında: {:.2}",
                mode,
                surf_name,
                cr
            );
        }

        // 4. danger_text WCAG AA >= 4.5:1 on input_bg, btn_hover_bg, card_bg, and error badge bg
        let err_badge_bg = if pal.dark {
            Color32::from_rgb(72, 24, 28)
        } else {
            Color32::from_rgb(254, 226, 226)
        };
        for (surf_name, surf) in [
            ("input_bg", pal.input_bg),
            ("btn_hover_bg", pal.btn_hover_bg),
            ("card_bg", pal.card_bg),
            ("err_badge_bg", err_badge_bg),
        ] {
            let cr = contrast(pal.danger_text(), surf);
            assert!(
                cr >= 4.5,
                "{:?} danger_text {} üzerinde WCAG AA altında: {:.2}",
                mode,
                surf_name,
                cr
            );
        }

        // 5. info_text WCAG AA >= 4.5:1 on template & download blue badge backgrounds
        let info_badge_bg = if pal.dark {
            Color32::from_rgb(26, 48, 82)
        } else {
            Color32::from_rgb(219, 234, 254)
        };
        let dl_badge_bg = if pal.dark {
            Color32::from_rgb(28, 44, 72)
        } else {
            Color32::from_rgb(219, 234, 254)
        };
        for (surf_name, surf) in [("template_pill", info_badge_bg), ("download_pill", dl_badge_bg)]
        {
            let cr = contrast(pal.info_text(), surf);
            assert!(
                cr >= 4.5,
                "{:?} info_text {} üzerinde WCAG AA altında: {:.2}",
                mode,
                surf_name,
                cr
            );
        }

        // 6. Disabled primary button WCAG AA >= 4.5:1 across all 4 brand colors
        let (sr, sg, sb): (f32, f32, f32) = if pal.dark {
            (30.0, 36.0, 48.0)
        } else {
            (226.0, 232.0, 240.0)
        };
        let dis_fg = if pal.dark {
            Color32::from_rgb(196, 205, 220)
        } else {
            Color32::from_rgb(51, 65, 85)
        };
        for (bname, bg) in [
            ("accent", pal.accent),
            ("grid_green", pal.grid_green),
            ("write_blue", pal.write_blue),
            ("press_violet", pal.press_violet),
        ] {
            let fill = Color32::from_rgb(
                (bg.r() as f32 * 0.30 + sr * 0.70).round().clamp(0.0, 255.0) as u8,
                (bg.g() as f32 * 0.30 + sg * 0.70).round().clamp(0.0, 255.0) as u8,
                (bg.b() as f32 * 0.30 + sb * 0.70).round().clamp(0.0, 255.0) as u8,
            );
            let cr = contrast(dis_fg, fill);
            assert!(
                cr >= 4.5,
                "{:?} devre dışı {} düğme kontrastı WCAG AA altında: {:.2}",
                mode,
                bname,
                cr
            );
        }
    }
}

#[test]
fn test_v191_audit_url_traversal_junctions_install_queue_escape_and_previews() {
    let tmp = tempfile::tempdir().unwrap();

    // 1. Updater URL path-traversal & encoded-escape rejection
    for bad_url in [
        "https://github.com/mertdmrc8/../attacker/AnvilForge/releases/tag/v9.0.0",
        "https://github.com/mertdmrc8/AnvilForge/../../attacker/evil.exe",
        "https://github.com/mertdmrc8/%2e%2e/attacker/AnvilForge/releases",
        "https://github.com/mertdmrc8/%2E%2E/attacker/evil.exe",
        "https://github.com/mertdmrc8/AnvilForge/%2f..%2fattacker",
        "https://github.com/mertdmrc8/AnvilForge/%5c..%5cattacker",
        r"https://github.com/mertdmrc8\..\attacker\evil.exe",
        "https://github.com/mertdmrc8/./AnvilForge/releases/tag/v1.0.0",
    ] {
        assert!(
            validate_release_page_url(bad_url).is_err(),
            "Path-traversal release URL reddedilmeli: {}",
            bad_url
        );
        assert!(
            validate_installer_download_url(bad_url).is_err(),
            "Path-traversal download URL reddedilmeli: {}",
            bad_url
        );
    }

    // 2. Windows NTFS directory junction isolation in profile export & pinned folder scan
    #[cfg(windows)]
    {
        let secret_dir = tmp.path().join("outside_secret");
        std::fs::create_dir_all(&secret_dir).unwrap();
        std::fs::write(secret_dir.join("secret.json"), r#"{"secret":"do_not_export"}"#).unwrap();
        std::fs::write(secret_dir.join("gizli.xlsx"), b"secret-xlsx").unwrap();

        let local_root = tmp.path().join("junc_local");
        let forge_dir = local_root.join("AnvilForge");
        std::fs::create_dir_all(&forge_dir).unwrap();
        std::fs::write(forge_dir.join("settings.json"), r#"{"theme":"Dark"}"#).unwrap();

        let junction_in_profile = forge_dir.join("linked_secret");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_in_profile.to_string_lossy(),
                &secret_dir.to_string_lossy(),
            ])
            .status()
            .expect("mklink /J çalıştırılabilmeli");
        assert!(status.success(), "NTFS kavşağı oluşturulamadı");

        let zip_out = tmp.path().join("junction_guard.anvilprofile.zip");
        let roots = ProfileRoots::new(local_root.clone(), None);
        let rep = export_profile_zip_from(&zip_out, &roots).unwrap();
        assert_eq!(
            rep.files_count, 1,
            "Profil dışa aktarma NTFS kavşağı içindeki dosyaları ASLA almamalı!"
        );
        let zf = std::fs::File::open(&zip_out).unwrap();
        let mut archive = zip::ZipArchive::new(zf).unwrap();
        for i in 0..archive.len() {
            let name = archive.by_index(i).unwrap().name().to_string();
            assert!(
                !name.contains("secret.json"),
                "NTFS kavşağı dışındaki gizli dosya arşive sızdı: {}",
                name
            );
        }

        // Pinned folder scanner must also skip NTFS junctions
        let ws_root = tmp.path().join("junc_ws");
        std::fs::create_dir_all(&ws_root).unwrap();
        std::fs::write(ws_root.join("normal.xlsx"), b"ok").unwrap();
        let ws_junc = ws_root.join("linked_outside");
        let st2 = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &ws_junc.to_string_lossy(),
                &secret_dir.to_string_lossy(),
            ])
            .status()
            .expect("mklink /J çalıştırılabilmeli");
        assert!(st2.success());
        let scanned = scan_supported_files_in_folder(&ws_root, MAX_PINNED_FOLDER_SCAN_FILES);
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].file_name, "normal.xlsx");
    }

    // 3. Duplicate install re-queueing guard (single & batch)
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    if let Some(e) = app.app_entry_mut(AppId::AnvilGrid) {
        e.busy_status = Some("İndiriliyor %50...".to_string());
    }
    assert!(app.is_target_install_busy(UpdateTarget::App(AppId::AnvilGrid)));
    assert!(!app.is_target_install_busy(UpdateTarget::App(AppId::AnvilWrite)));

    app.start_install_or_update(&ctx, UpdateTarget::App(AppId::AnvilGrid));
    assert!(
        app.update_queue.is_empty(),
        "Zaten kurulumda olan uygulama kuyruğa ikinci kez eklenmemeli!"
    );
    app.start_install_or_update(&ctx, UpdateTarget::App(AppId::AnvilWrite));
    assert_eq!(
        app.update_queue.len(),
        1,
        "Farklı bir uygulama sıraya alınabilmeli!"
    );
    app.update_queue.clear();
    if let Some(e) = app.app_entry_mut(AppId::AnvilGrid) {
        e.busy_status = None;
    }

    app.batch_update.start([UpdateTarget::App(AppId::AnvilPress)]);
    assert!(app.is_target_install_busy(UpdateTarget::App(AppId::AnvilPress)));
    app.start_install_or_update(&ctx, UpdateTarget::App(AppId::AnvilPress));
    assert!(app.update_queue.is_empty());
    app.batch_update.clear();

    // 4. Escape key on Settings/Apps ignores hidden preview drawer & cancels confirm_uninstall + banner
    let sample_txt = tmp.path().join("ornek.txt");
    std::fs::write(&sample_txt, "Merhaba Anvil").unwrap();
    app.select_file_for_preview(sample_txt.clone());
    app.active_workspace_folder = None;
    app.active_tab = NavTab::Apps;
    app.confirm_uninstall = Some(AppId::AnvilGrid);
    app.status_banner = Some(("Test bildirimi".to_string(), false));

    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1024.0, 700.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.confirm_uninstall, None,
        "Esc kaldırma onayını iptal etmeli!"
    );
    assert!(
        app.preview_drawer_open,
        "Apps sekmesindeyken görünmeyen önizleme çekmecesi Esc ile yutulmamalı!"
    );

    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1024.0, 700.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(
        app.status_banner.is_none(),
        "İkinci Esc görünmeyen çekmece yerine status_banner'ı kapatmalı!"
    );
    assert!(app.preview_drawer_open);

    // Narrow workspace view with 0 matching files still displays open inline preview card
    let empty_ws = tmp.path().join("bos_ws");
    std::fs::create_dir_all(&empty_ws).unwrap();
    app.open_workspace_folder(empty_ws);
    app.workspace_search = "eslesmeyen_sorgu".to_string();
    run_frame(&mut app, &ctx, Vec2::new(820.0, 540.0), vec![]);
    assert!(
        app.last_preview_drawer_rect.is_some(),
        "Dar çalışma alanı görünümünde sonuç 0 olsa bile açık önizleme kartı görünür kalmalı!"
    );
    app.active_workspace_folder = None;
    app.clear_file_preview();

    // 5. Preview fixes: RTF {\pict}/{\info}/{\object}, leading blank lines, UTF-16LE/BE BOM
    let rtf_with_pict = r"{\rtf1\ansi{\info{\title GizliUstVeri}}{\pict\pngblip 89504e470d0a1a0a0000000d49484452}{\object\objemb deadbeef}Gerçek Belge Metni\par İkinci Satır}";
    let stripped_rtf = strip_basic_rtf(rtf_with_pict);
    assert!(stripped_rtf.contains("Gerçek Belge Metni"));
    assert!(stripped_rtf.contains("İkinci Satır"));
    assert!(!stripped_rtf.contains("89504e47"));
    assert!(!stripped_rtf.contains("GizliUstVeri"));
    assert!(!stripped_rtf.contains("deadbeef"));

    let blank_lead_txt = tmp.path().join("bosluklu.txt");
    std::fs::write(
        &blank_lead_txt,
        "\n\n\n\n\n\n\n\n\n\nİlk gerçek satır\nİkinci gerçek satır\n",
    )
    .unwrap();
    let prev_blank = inspect_file_preview(&blank_lead_txt);
    assert_eq!(
        prev_blank.excerpt_lines.first().map(String::as_str),
        Some("İlk gerçek satır"),
        "Başta 10 boş satır olsa bile gerçek içerik gösterilmeli!"
    );

    let utf16le_txt = tmp.path().join("turkce_utf16le.txt");
    let mut le_bytes = vec![0xFFu8, 0xFEu8];
    for u in "İstanbul Şğüöçİı\r\nİkinci Satır".encode_utf16() {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    std::fs::write(&utf16le_txt, &le_bytes).unwrap();
    let prev_le = inspect_file_preview(&utf16le_txt);
    assert_eq!(
        prev_le.excerpt_lines.first().map(String::as_str),
        Some("İstanbul Şğüöçİı")
    );

    let utf16be_txt = tmp.path().join("turkce_utf16be.txt");
    let mut be_bytes = vec![0xFEu8, 0xFFu8];
    for u in "AnvilForge UTF-16BE Önizleme".encode_utf16() {
        be_bytes.extend_from_slice(&u.to_be_bytes());
    }
    std::fs::write(&utf16be_txt, &be_bytes).unwrap();
    let prev_be = inspect_file_preview(&utf16be_txt);
    assert_eq!(
        prev_be.excerpt_lines.first().map(String::as_str),
        Some("AnvilForge UTF-16BE Önizleme")
    );

    // 6. Bridge timestamp microsecond/nanosecond scaling & recent directory size_bytes == None
    assert_eq!(
        format_bridge_timestamp("1766565000000000"),
        "24.12.2025 08:30:00"
    );
    assert_eq!(
        format_bridge_timestamp("1766565000000000000"),
        "24.12.2025 08:30:00"
    );

    let fake_dir_as_recent = tmp.path().join("klasor.xlsx");
    std::fs::create_dir_all(&fake_dir_as_recent).unwrap();
    let grid_recent = tmp.path().join("dir_recent.json");
    let write_settings = tmp.path().join("empty_write.json");
    std::fs::write(
        &grid_recent,
        serde_json::to_string(&vec![&fake_dir_as_recent]).unwrap(),
    )
    .unwrap();
    std::fs::write(&write_settings, "{}").unwrap();
    let recs =
        collect_recent_files_from_sources(&grid_recent, &write_settings, &ForgeSettings::default());
    assert_eq!(recs.len(), 1);
    assert!(!recs[0].exists);
    assert_eq!(recs[0].size_bytes, None);
}

#[test]
fn test_v1100_all_five_features_project_pack_release_notes_backups_drop_pill_and_recents() {
    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");

    let forbidden = [
        "anvil office suite",
        "ms word",
        "ms excel",
        "ms office",
        "tugbay",
    ];
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Çalışma Alanı "Yeni Proje Paketi" Başlatıcı
    // ---------------------------------------------------------------------
    for bad_name in [
        "",
        "   ",
        ".",
        "..",
        "a/../b",
        r"foo\bar",
        "foo/bar",
        "CON",
        "NUL.txt",
        "COM1",
        "trailing.",
        "trailing. ",
        "bad<name>",
        "bad:name",
        "bad|name",
        "bad?name",
        "bad*name",
        &"Ş".repeat(81),
    ] {
        assert!(
            validate_project_pack_name(bad_name).is_err(),
            "Geçersiz proje adı reddedilmeli: {:?}",
            bad_name
        );
    }
    assert_eq!(
        validate_project_pack_name("  2026_İstanbul_Şube  ").unwrap(),
        "2026_İstanbul_Şube"
    );

    let ws_root = tmp.path().join("Calisma_Alani");
    std::fs::create_dir_all(&ws_root).unwrap();
    let pack = create_project_pack(&ws_root, "2026_İstanbul_Şube", false).unwrap();
    assert!(pack.pack_dir.is_dir());
    assert!(pack.xlsx_path.is_file());
    assert!(pack.docx_path.is_file());
    assert!(pack.pdf_archive_dir.is_dir());
    assert_eq!(
        pack.xlsx_path.file_name().and_then(|s| s.to_str()),
        Some(PACK_XLSX_NAME)
    );
    assert_eq!(
        pack.docx_path.file_name().and_then(|s| s.to_str()),
        Some(PACK_DOCX_NAME)
    );
    assert_eq!(
        pack.pdf_archive_dir.file_name().and_then(|s| s.to_str()),
        Some(PACK_PDF_SUBDIR)
    );

    // Oluşturulan OOXML dosyaları preview inceleyicisinden tam geçerli geçmeli
    let xlsx_prev = inspect_file_preview(&pack.xlsx_path);
    assert!(xlsx_prev.summary_badges.iter().any(|b| b == "2 Sayfa"));
    assert!(xlsx_prev.excerpt_lines.iter().any(|l| l.contains("Bütçe Özeti")));
    assert!(xlsx_prev.excerpt_lines.iter().any(|l| l.contains("Gelir-Gider")));

    let docx_prev = inspect_file_preview(&pack.docx_path);
    assert!(docx_prev
        .excerpt_lines
        .iter()
        .any(|l| l.contains("2026_İstanbul_Şube — Proje Raporu")));

    // overwrite=false iken mevcut dosyalar korunmalı ve hata dönmeli
    assert!(create_project_pack(&ws_root, "2026_İstanbul_Şube", false).is_err());
    // overwrite=true iken başarıyla yeniden üretilmeli
    assert!(create_project_pack(&ws_root, "2026_İstanbul_Şube", true).is_ok());

    // ---------------------------------------------------------------------
    // 2. Uygulama İçi Sürüm Notları Çekmecesi (API allowlist, Markdown, Offline)
    // ---------------------------------------------------------------------
    assert!(
        validate_github_api_release_url(
            "https://api.github.com/repos/mertdmrc8/AnvilGrid/releases/latest"
        )
        .is_ok()
    );
    for bad_api in [
        "http://api.github.com/repos/mertdmrc8/AnvilGrid/releases/latest",
        "https://evil.example.com/repos/mertdmrc8/AnvilGrid/releases/latest",
        "https://api.github.com/repos/attacker/AnvilGrid/releases/latest",
        "https://api.github.com/repos/mertdmrc8/../attacker/releases/latest",
        "https://api.github.com/repos/mertdmrc8/%2e%2e/attacker/releases/latest",
    ] {
        assert!(
            validate_github_api_release_url(bad_api).is_err(),
            "Güvensiz GitHub API URL reddedilmeli: {}",
            bad_api
        );
    }

    let md_blocks = parse_release_notes_markdown(
        "# AnvilGrid v9.5.0\n## Yenilikler\n- **KDV Hesaplayıcı** eklendi (`%20`)\n* Türkçe karakterler: ĞğİıŞş\n---\nAçıklama satırı.",
    );
    assert!(md_blocks.contains(&ReleaseNoteBlock::Heading {
        level: 1,
        text: "AnvilGrid v9.5.0".to_string()
    }));
    assert!(md_blocks.contains(&ReleaseNoteBlock::Heading {
        level: 2,
        text: "Yenilikler".to_string()
    }));
    assert!(md_blocks.contains(&ReleaseNoteBlock::Bullet(
        "KDV Hesaplayıcı eklendi (%20)".to_string()
    )));
    assert!(md_blocks.contains(&ReleaseNoteBlock::Bullet(
        "Türkçe karakterler: ĞğİıŞş".to_string()
    )));
    assert!(md_blocks.contains(&ReleaseNoteBlock::Divider));
    assert!(md_blocks.contains(&ReleaseNoteBlock::Paragraph("Açıklama satırı.".to_string())));

    let offline = build_offline_release_notes(
        UpdateTarget::App(AppId::AnvilWrite),
        Some("3.12.0"),
        Some("https://evil.com/phish"),
        "ağ yok",
    );
    assert!(offline.is_offline_fallback);
    assert_eq!(offline.tag_name, "v3.12.0");
    assert!(
        offline
            .html_url
            .starts_with("https://github.com/mertdmrc8/AnvilWrite/"),
        "Geçersiz yedek URL güvenli GitHub adresine düşmeli: {}",
        offline.html_url
    );
    let offline_low = offline.body_markdown.to_lowercase();
    for f in forbidden {
        assert!(!offline_low.contains(f));
    }

    // ---------------------------------------------------------------------
    // 3. Otomatik Profil Geri Dönüş Noktaları (Son 3 Budama + İşlemsel Geri Yükleme)
    // ---------------------------------------------------------------------
    let prof_local = tmp.path().join("auto_bk_local");
    std::fs::create_dir_all(prof_local.join("AnvilForge")).unwrap();
    std::fs::create_dir_all(prof_local.join("AnvilGrid")).unwrap();
    std::fs::write(
        prof_local.join("AnvilForge").join("settings.json"),
        r#"{"theme":"Midnight","default_font":"Georgia"}"#,
    )
    .unwrap();
    std::fs::write(
        prof_local.join("AnvilGrid").join("settings.json"),
        r#"{"theme":"Midnight","turkish_formulas":true}"#,
    )
    .unwrap();

    let bk_roots = ProfileRoots::new(prof_local.clone(), None);
    let mut created_rps = Vec::new();
    for reason in ["manual", "preupdate", "scheduled", "manual", "preupdate"] {
        created_rps.push(create_auto_restore_point_in(&bk_roots, reason).unwrap());
    }
    let listed = list_restore_points_in(&bk_roots);
    assert_eq!(
        listed.len(),
        MAX_AUTO_RESTORE_POINTS,
        "Yalnızca en yeni 3 geri dönüş noktası saklanmalı!"
    );
    assert_eq!(listed[0].reason_slug, "preupdate");
    assert_eq!(listed[0].reason_label_tr, "Güncelleme Öncesi");

    // Yedek arşivi `backups/` klasörünü kendi içine özyinelemeli eklememeli!
    {
        let f = std::fs::File::open(&listed[0].path).unwrap();
        let mut archive = zip::ZipArchive::new(f).unwrap();
        for i in 0..archive.len() {
            let name = archive.by_index(i).unwrap().name().to_string();
            assert!(
                !name.to_ascii_lowercase().contains("backups/"),
                "Geri dönüş noktası backups/ klasörünü içermemeli: {}",
                name
            );
        }
    }

    // Zamanlanmış yedekleme aralığı kontrolü
    assert!(maybe_create_scheduled_restore_point(
        &bk_roots,
        1_700_000_000,
        1_700_000_000 + 3600,
        WEEKLY_BACKUP_INTERVAL_SECS,
    )
    .is_none());
    let due = maybe_create_scheduled_restore_point(
        &bk_roots,
        1_700_000_000,
        1_700_000_000 + WEEKLY_BACKUP_INTERVAL_SECS,
        WEEKLY_BACKUP_INTERVAL_SECS,
    );
    assert!(due.is_some());
    assert!(due.unwrap().is_ok());
    assert_eq!(list_restore_points_in(&bk_roots).len(), 3);

    // Geri yükleme yerel custom_app_paths'i korurken ayarları geri getirmeli
    std::fs::write(
        prof_local.join("AnvilForge").join("settings.json"),
        r#"{"theme":"Light","default_font":"Arial"}"#,
    )
    .unwrap();
    let mut kept_paths = std::collections::HashMap::new();
    kept_paths.insert(AppId::AnvilGrid, PathBuf::from(r"C:\Local\AnvilGrid.exe"));
    let preserved = PreservedForgeLocalSettings {
        custom_app_paths: kept_paths.clone(),
        start_with_windows: false,
    };
    let latest_rp = list_restore_points_in(&bk_roots).into_iter().next().unwrap();
    import_profile_zip_into_with_preserved(&latest_rp.path, &bk_roots, Some(&preserved)).unwrap();
    let restored_cfg =
        ForgeSettings::load_from_path(&prof_local.join("AnvilForge").join("settings.json"));
    assert_eq!(restored_cfg.theme, ThemeMode::Midnight);
    assert_eq!(restored_cfg.custom_app_paths, kept_paths);

    // ---------------------------------------------------------------------
    // 4. Tepsi Menüsü İlk 3 Sabitlenen Dosya & Ctrl+K Son 5 Eylem
    // ---------------------------------------------------------------------
    let pinned_input = vec![
        (
            PathBuf::from(r"C:\Belgeler\İstanbul_Çok_Uzun_Bütçe_Raporu_2026_Final&Onay.xlsx"),
            AppId::AnvilGrid,
        ),
        (PathBuf::from(r"C:\Belgeler\Makale.docx"), AppId::AnvilWrite),
        (PathBuf::from(r"C:\Belgeler\Katalog.pdf"), AppId::AnvilPress),
        (PathBuf::from(r"C:\Belgeler\Dorduncu.csv"), AppId::AnvilGrid),
    ];
    let tray_items = build_tray_pinned_menu_items(&pinned_input);
    assert_eq!(tray_items.len(), MAX_TRAY_PINNED_FILES);
    assert_eq!(tray_items[0].0, CMD_PINNED_BASE);
    assert_eq!(tray_items[2].0, CMD_PINNED_BASE + 2);
    assert!(tray_items[0].1.contains("…"));
    assert!(tray_items[0].1.ends_with("(AnvilGrid)"));
    assert!(tray_items[1].1.contains("Makale.docx (AnvilWrite)"));
    assert!(tray_items[2].1.contains("Katalog.pdf (AnvilPress)"));

    // & kaçışı doğrulaması (Win32 menü kısayol çakışması olmamalı)
    let amp_items = build_tray_pinned_menu_items(&[(
        PathBuf::from(r"C:\Docs\Gelir&Gider.xlsx"),
        AppId::AnvilGrid,
    )]);
    assert!(amp_items[0].1.contains("Gelir&&Gider.xlsx"));

    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    app.restore_points = list_restore_points_in(&bk_roots);

    // Ctrl+K son 5 eylem kaydı, tekilleştirme ve üste taşıma
    app.execute_palette_action(&ctx, PaletteAction::Theme(ThemeMode::Dark));
    app.execute_palette_action(&ctx, PaletteAction::Theme(ThemeMode::Light));
    app.execute_palette_action(&ctx, PaletteAction::Theme(ThemeMode::Midnight));
    app.execute_palette_action(&ctx, PaletteAction::Nav(NavTab::Apps));
    app.execute_palette_action(&ctx, PaletteAction::Nav(NavTab::Recent));
    app.execute_palette_action(&ctx, PaletteAction::Nav(NavTab::Settings));
    assert_eq!(
        app.settings.recent_palette_commands.len(),
        crate::settings::MAX_RECENT_PALETTE_COMMANDS
    );
    // Tekrar çalıştırılan eski eylem en üste taşınmalı
    app.execute_palette_action(&ctx, PaletteAction::Theme(ThemeMode::Light));
    assert_eq!(
        app.settings.recent_palette_commands.first().map(String::as_str),
        Some("theme:Light")
    );
    let empty_q_entries = app.collect_palette_entries("");
    assert!(empty_q_entries.len() >= 5);
    assert!(empty_q_entries[0].is_recent_command);
    assert_eq!(empty_q_entries[0].action, PaletteAction::Theme(ThemeMode::Light));
    assert_eq!(empty_q_entries[1].action, PaletteAction::Nav(NavTab::Settings));

    // ---------------------------------------------------------------------
    // 5. Sürükle-Bırak Akıllı Eylem Kapsülü + Tüm Yeni UI Öğeleri Headless Doğrulaması
    // ---------------------------------------------------------------------
    // Tek klasör bırakma -> Folder eylem kapsülü
    app.handle_dropped_paths(&ctx, vec![ws_root.clone()]);
    assert_eq!(
        app.drop_action_pill,
        Some(DroppedItemKind::Folder(ws_root.clone()))
    );

    for &mode in &[ThemeMode::Dark, ThemeMode::Light] {
        app.settings.theme = mode;
        for vp in [
            Vec2::new(640.0, 500.0),
            Vec2::new(820.0, 540.0),
            Vec2::new(1280.0, 800.0),
        ] {
            // A) Sürükle-Bırak Kapsülü (Klasör & Dosya)
            app.drop_action_pill = Some(DroppedItemKind::Folder(ws_root.clone()));
            run_frame(&mut app, &ctx, vp, vec![]);
            let dp = app
                .last_drop_pill_rect
                .expect("Klasör bırakma eylem kapsülü çizilmeli!");
            assert!(dp.min.x >= 0.0 && dp.max.x <= vp.x + 2.0);
            assert!(dp.min.y >= 0.0 && dp.max.y <= vp.y + 2.0);

            app.handle_dropped_paths(&ctx, vec![pack.xlsx_path.clone()]);
            assert_eq!(
                app.drop_action_pill,
                Some(DroppedItemKind::SupportedFile {
                    path: pack.xlsx_path.clone(),
                    app: AppId::AnvilGrid,
                })
            );
            run_frame(&mut app, &ctx, vp, vec![]);
            let dp2 = app
                .last_drop_pill_rect
                .expect("Dosya bırakma eylem kapsülü çizilmeli!");
            assert!(dp2.min.x >= 0.0 && dp2.max.x <= vp.x + 2.0);

            // Esc kapsülü kapatmalı
            run_frame(
                &mut app,
                &ctx,
                vp,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert!(app.drop_action_pill.is_none());

            // B) Uygulama İçi Sürüm Notları Çekmecesi (Apps sekmesinde sağ/satır-içi)
            app.active_workspace_folder = None;
            app.active_tab = NavTab::Apps;
            app.open_release_notes_drawer(&ctx, UpdateTarget::App(AppId::AnvilGrid));
            app.release_notes_data = Some(ReleaseNotesData {
                target: UpdateTarget::App(AppId::AnvilGrid),
                tag_name: "v9.5.0".to_string(),
                latest_version: "9.5.0".to_string(),
                published_at: Some("25.12.2026 12:00:00".to_string()),
                body_markdown: "## Yenilikler\n- KDV ve Tevkifat aracı\n- Yan yana sayfa görünümü"
                    .to_string(),
                html_url: "https://github.com/mertdmrc8/AnvilGrid/releases/tag/v9.5.0".to_string(),
                is_offline_fallback: false,
            });
            run_frame(&mut app, &ctx, vp, vec![]);
            let rn = app
                .last_release_notes_drawer_rect
                .expect("Sürüm notları çekmecesi çizilmeli!");
            assert!(rn.min.x >= 0.0 && rn.max.x <= vp.x + 2.0);
            if vp.x >= 980.0 {
                for card_r in &app.last_card_rects {
                    assert!(
                        !card_r.shrink(1.0).intersects(rn.shrink(1.0)),
                        "Sürüm notları çekmecesi uygulama kartıyla çakıştı!"
                    );
                }
            }
            app.release_notes_open = false;

            // C) Ayarlar sekmesi: Otomatik geri dönüş noktaları görünümü
            app.active_tab = NavTab::Settings;
            run_frame(&mut app, &ctx, vp, vec![]);
            assert_eq!(app.last_restore_points_count, 3);
            let prof_r = app.last_profile_card_rect.expect("Profil kartı çizilmeli!");
            assert!(prof_r.max.x <= vp.x + 2.0);

            // D) Çalışma Alanı + Yeni Proje Paketi Modalı
            app.open_workspace_folder(ws_root.clone());
            app.project_pack_open = true;
            run_frame(&mut app, &ctx, vp, vec![]);
            let pm = app
                .last_project_pack_modal_rect
                .expect("Proje paketi modalı çizilmeli!");
            assert!(pm.min.x >= 0.0 && pm.max.x <= vp.x + 2.0);
            assert!(pm.min.y >= 0.0 && pm.max.y <= vp.y + 2.0);
            app.project_pack_open = false;
            app.active_workspace_folder = None;
        }
    }
}

#[test]
fn test_v1101_round9_stability_audit_edge_cases() {
    use std::io::Read;

    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Project Starter Pack: leading dot, >200 chars, XML escaping,
    //    partial-failure cleanup & NTFS junction guard
    // ---------------------------------------------------------------------
    assert!(validate_project_pack_name(".hidden").is_err());
    assert!(validate_project_pack_name(".git").is_err());
    assert!(validate_project_pack_name(&"A".repeat(220)).is_err());

    let ws_root = tmp.path().join("r9_ws");
    std::fs::create_dir_all(&ws_root).unwrap();
    let special_name = "Proje & Analiz '2026' Şubesi";
    let pack = create_project_pack(&ws_root, special_name, false).unwrap();

    // Verify OOXML ZIP integrity & XML escaping of `&` and `'`
    {
        let xf = std::fs::File::open(&pack.xlsx_path).unwrap();
        let mut xzip = zip::ZipArchive::new(xf).unwrap();
        let mut s1 = String::new();
        xzip.by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut s1)
            .unwrap();
        assert!(s1.contains("Proje &amp; Analiz &apos;2026&apos; Şubesi"));

        let df = std::fs::File::open(&pack.docx_path).unwrap();
        let mut dzip = zip::ZipArchive::new(df).unwrap();
        let mut doc = String::new();
        dzip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut doc)
            .unwrap();
        assert!(doc.contains("Proje &amp; Analiz &apos;2026&apos; Şubesi"));
    }

    // Partial-failure cleanup: blocking directory at `Rapor.docx` forces failure after `Bütçe.xlsx`
    // -> newly created `Bütçe.xlsx` and `PDF Arşiv` must be cleaned up!
    {
        let fail_pack_dir = ws_root.join("KismiHata");
        std::fs::create_dir_all(fail_pack_dir.join(PACK_DOCX_NAME)).unwrap();
        let err = create_project_pack(&ws_root, "KismiHata", true);
        assert!(err.is_err(), "Rapor.docx konumunda klasör varken hata dönmeli!");
        assert!(
            !fail_pack_dir.join(PACK_XLSX_NAME).exists(),
            "Kısmi hata sonrası yeni oluşturulan Bütçe.xlsx geri alınmalı!"
        );
        assert!(
            !fail_pack_dir.join(PACK_PDF_SUBDIR).exists(),
            "Kısmi hata sonrası yeni oluşturulan PDF Arşiv klasörü geri alınmalı!"
        );
    }

    // NTFS junction target rejected on Windows
    #[cfg(windows)]
    {
        let outside = tmp.path().join("pack_outside");
        std::fs::create_dir_all(&outside).unwrap();
        let junc_root = tmp.path().join("pack_junc");
        let st = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc_root.to_string_lossy(),
                &outside.to_string_lossy(),
            ])
            .status()
            .unwrap();
        assert!(st.success());
        assert!(
            create_project_pack(&junc_root, "GuvenliProje", false).is_err(),
            "NTFS kavşağı hedefi reddedilmeli!"
        );
    }

    // ---------------------------------------------------------------------
    // 2. Release Notes Drawer: async generation/target race + huge single-line DoS cap
    // ---------------------------------------------------------------------
    let huge_single_line = format!("- {}", "Ş".repeat(50_000));
    let parsed_huge = parse_release_notes_markdown(&huge_single_line);
    assert_eq!(parsed_huge.len(), 1);
    if let ReleaseNoteBlock::Bullet(ref text) = parsed_huge[0] {
        assert!(
            text.chars().count() <= 402,
            "Aşırı uzun tek satır 400 karakterle sınırlanmalı: {}",
            text.chars().count()
        );
        assert!(text.ends_with('…'));
    } else {
        panic!("Bullet bekleniyordu");
    }

    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    app.active_tab = NavTab::Apps;
    app.open_release_notes_drawer(&ctx, UpdateTarget::App(AppId::AnvilGrid));
    app.open_release_notes_drawer(&ctx, UpdateTarget::App(AppId::AnvilWrite));
    // Simulate stale response arriving for earlier generation (0 or mismatched target)
    app.send_test_bg_event(ForgeBgEvent::ReleaseNotesLoaded {
        generation: 1,
        notes: ReleaseNotesData {
            target: UpdateTarget::App(AppId::AnvilGrid),
            tag_name: "v9.9.9".to_string(),
            latest_version: "9.9.9".to_string(),
            published_at: None,
            body_markdown: "Stale Grid".to_string(),
            html_url: "https://github.com/mertdmrc8/AnvilGrid/releases".to_string(),
            is_offline_fallback: false,
        },
    });
    // Also send matching generation=2 but mismatched target (AnvilPress)
    app.send_test_bg_event(ForgeBgEvent::ReleaseNotesLoaded {
        generation: 2,
        notes: ReleaseNotesData {
            target: UpdateTarget::App(AppId::AnvilPress),
            tag_name: "v1.9.9".to_string(),
            latest_version: "1.9.9".to_string(),
            published_at: None,
            body_markdown: "Wrong Target".to_string(),
            html_url: "https://github.com/mertdmrc8/AnvilPress/releases".to_string(),
            is_offline_fallback: false,
        },
    });
    run_frame(&mut app, &ctx, Vec2::new(1280.0, 800.0), vec![]);
    assert_eq!(
        app.release_notes_data.as_ref().map(|d| d.target),
        Some(UpdateTarget::App(AppId::AnvilWrite)),
        "Eski/yanlış hedefli asenkron sürüm notları mevcut çekmeceyi bozmamalı!"
    );

    // Narrow (<980) <-> Wide (>=980) transition + Esc dismissal
    run_frame(&mut app, &ctx, Vec2::new(820.0, 540.0), vec![]);
    assert!(app.last_release_notes_drawer_rect.is_some());
    run_frame(&mut app, &ctx, Vec2::new(1280.0, 800.0), vec![]);
    assert!(app.last_release_notes_drawer_rect.is_some());
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1280.0, 800.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!app.release_notes_open);

    // ---------------------------------------------------------------------
    // 3. Auto Restore Points: corrupt/0-byte ZIP ignored & pruned without evicting healthy backups
    // ---------------------------------------------------------------------
    let bk_local = tmp.path().join("r9_bk_local");
    std::fs::create_dir_all(bk_local.join("AnvilForge")).unwrap();
    std::fs::write(
        bk_local.join("AnvilForge").join("settings.json"),
        r#"{"theme":"Midnight","default_font":"Georgia"}"#,
    )
    .unwrap();
    let bk_roots = ProfileRoots::new(bk_local.clone(), None);
    let _rp1 = create_auto_restore_point_in(&bk_roots, "manual").unwrap();
    let _rp2 = create_auto_restore_point_in(&bk_roots, "preupdate").unwrap();
    let _rp3 = create_auto_restore_point_in(&bk_roots, "scheduled").unwrap();

    // Plant a future-timestamped corrupt 0-byte & garbage checkpoint in backups/
    let bk_dir = crate::profile_sync::auto_backups_dir(&bk_roots);
    let corrupt_zero = bk_dir.join("anvil-checkpoint-9999999999-99-manual.anvilprofile.zip");
    let corrupt_junk = bk_dir.join("anvil-checkpoint-9999999998-98-manual.anvilprofile.zip");
    std::fs::write(&corrupt_zero, b"").unwrap();
    std::fs::write(&corrupt_junk, b"NOT_A_VALID_ZIP_ARCHIVE_DATA_1234567890").unwrap();

    let listed = list_restore_points_in(&bk_roots);
    assert_eq!(
        listed.len(),
        3,
        "Bozuk/0-bayt arşivler listelenmemeli ve 3 sağlam yedeği gizlememeli!"
    );
    assert!(listed.iter().all(|e| e.path != corrupt_zero && e.path != corrupt_junk));

    let pruned = crate::profile_sync::prune_restore_points_in(&bk_roots, MAX_AUTO_RESTORE_POINTS);
    assert_eq!(pruned, 2, "Bozuk checkpoint dosyaları temizlenmeli!");
    assert!(!corrupt_zero.exists());
    assert!(!corrupt_junk.exists());
    assert_eq!(
        list_restore_points_in(&bk_roots).len(),
        3,
        "Sağlam 3 yedek korunmalı!"
    );

    // In-memory UI restore via restore_from_restore_point_in
    let mut local_custom = std::collections::HashMap::new();
    local_custom.insert(AppId::AnvilGrid, PathBuf::from(r"C:\KeepMe\AnvilGrid.exe"));
    app.settings.theme = ThemeMode::Light;
    app.settings.custom_app_paths = local_custom.clone();
    let chosen_rp = list_restore_points_in(&bk_roots).into_iter().next().unwrap();
    app.restore_from_restore_point_in(&ctx, &chosen_rp.path, &bk_roots);
    assert_eq!(app.settings.theme, ThemeMode::Midnight);
    assert_eq!(app.settings.custom_app_paths, local_custom);
    assert_eq!(app.restore_points.len(), 3);

    // ---------------------------------------------------------------------
    // 4. Smart Drop Pill: 0 items, mixed files+folders, deleted/unsupported,
    //    uninstalled AnvilPress quick-convert, & 640x480 clamping
    // ---------------------------------------------------------------------
    app.drop_action_pill = None;
    app.status_banner = None;
    app.handle_dropped_paths(&ctx, vec![]);
    assert!(app.drop_action_pill.is_none());
    assert!(app.status_banner.is_none());

    // Mixed folder + supported file
    for e in &mut app.apps {
        e.installed = None;
    }
    app.handle_dropped_paths(&ctx, vec![ws_root.clone(), pack.xlsx_path.clone()]);
    assert!(app.drop_action_pill.is_none());
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| !*is_err && m.contains("1 dosya") && m.contains("1 klasör"))
            .unwrap_or(false),
        "Karışık dosya+klasör bırakma net özet vermeli: {:?}",
        app.status_banner
    );

    // Deleted file passed to launch_anvilpress_quick_convert
    app.launch_anvilpress_quick_convert(&ctx, &tmp.path().join("silinmis_dosya.pdf"));
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| *is_err && m.contains("Dosya bulunamadı"))
            .unwrap_or(false)
    );

    // Existing file passed to launch_anvilpress_quick_convert when AnvilPress is NOT installed
    app.active_tab = NavTab::Home;
    app.launch_anvilpress_quick_convert(&ctx, &pack.docx_path);
    assert_eq!(app.active_tab, NavTab::Apps);
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| *is_err && m.contains("AnvilPress kurulu değil"))
            .unwrap_or(false)
    );

    // 640x480 4-edge clamping for drop pill & project pack modal
    app.drop_action_pill = Some(DroppedItemKind::SupportedFile {
        path: pack.xlsx_path.clone(),
        app: AppId::AnvilGrid,
    });
    run_frame(&mut app, &ctx, Vec2::new(640.0, 480.0), vec![]);
    let dp_r = app.last_drop_pill_rect.expect("Drop pill çizilmeli!");
    assert!(dp_r.min.x >= 0.0 && dp_r.max.x <= 642.0);
    assert!(dp_r.min.y >= 0.0 && dp_r.max.y <= 482.0);
    app.drop_action_pill = None;

    app.open_workspace_folder(ws_root.clone());
    app.project_pack_open = true;
    run_frame(&mut app, &ctx, Vec2::new(640.0, 480.0), vec![]);
    let pm_r = app
        .last_project_pack_modal_rect
        .expect("Proje paketi modalı 640x480'de çizilmeli!");
    assert!(pm_r.min.x >= 0.0 && pm_r.max.x <= 642.0);
    assert!(pm_r.min.y >= 0.0 && pm_r.max.y <= 482.0);
    app.project_pack_open = false;

    // ---------------------------------------------------------------------
    // 5. Tray Pinned Control Chars & Ctrl+K Stale Command Pruning
    // ---------------------------------------------------------------------
    let nasty_tray = build_tray_pinned_menu_items(&[(
        PathBuf::from("Rapor\tCtrl+X\n\r&Özet_Çok_Uzun_Türkçe_İsim_Şğüöçİı_2026.xlsx"),
        AppId::AnvilGrid,
    )]);
    assert_eq!(nasty_tray.len(), 1);
    assert!(
        !nasty_tray[0].1.chars().any(char::is_control),
        "Win32 tepsi menü etiketinde kontrol karakteri olmamalı: {:?}",
        nasty_tray[0].1
    );
    assert!(nasty_tray[0].1.contains("&&"));

    app.settings.recent_palette_commands = vec![
        "file:C:\\SILINMIS\\DOSYA.XLSX".to_string(),
        "ws:C:\\KALDIRILMIS\\KLASOR".to_string(),
        "theme:Dark".to_string(),
    ];
    app.prune_stale_palette_commands();
    assert_eq!(
        app.settings.recent_palette_commands,
        vec!["theme:Dark".to_string()],
        "Silinmiş dosya ve klasör komut anahtarları temizlenmeli, geçerli komutlar korunmalı!"
    );
}

#[test]
fn test_v1102_round10_deep_stability_and_polish() {
    use std::sync::atomic::AtomicBool;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    assert_eq!(crate::updater::CURRENT_VERSION, "1.10.3");
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. CRITICAL Cross-App Theme Sync Preservation (UTF-8 BOM + Pretty JSON
    //    + sibling fields like saved_cell_styles, pinned_qat_actions, quick_wheel_*)
    // ---------------------------------------------------------------------
    let grid_cfg = tmp.path().join("anvilgrid_settings.json");
    let write_cfg = tmp.path().join("anvilwrite_settings.json");
    let press_cfg = tmp.path().join("anvilpress_settings.json");

    let grid_bom_json = "\u{FEFF}{\n  \"theme\": \"Dark\",\n  \"default_font_name\": \"Calibri\",\n  \"saved_cell_styles\": [\n    { \"name\": \"Başlık KDV\", \"bold\": true, \"fill\": \"#1E293B\" }\n  ],\n  \"side_by_side_sync_scroll\": true\n}\n";
    let write_bom_json = "\u{FEFF}{\n  \"theme\": \"Light\",\n  \"default_font\": \"Georgia\",\n  \"pinned_qat_actions\": [\"save\", \"undo\", \"redo\", \"pdf_export\"],\n  \"recent_files\": [\"C:\\\\Belgeler\\\\Şirket_Raporu.docx\"]\n}\n";
    let press_bom_json = "\u{FEFF}{\n  \"theme\": \"Midnight\",\n  \"quick_wheel_preset\": \"Balanced\",\n  \"quick_wheel_subfolder\": \"Dönüştürülenler\",\n  \"quick_wheel_jpg_quality\": 88,\n  \"recent_files\": [\"C:\\\\PDF\\\\Sözleşme.pdf\"]\n}\n";

    std::fs::write(&grid_cfg, grid_bom_json).unwrap();
    std::fs::write(&write_cfg, write_bom_json).unwrap();
    std::fs::write(&press_cfg, press_bom_json).unwrap();

    for &mode in ThemeMode::ALL {
        patch_theme_in_json_file(&grid_cfg, mode).unwrap();
        patch_theme_in_json_file(&write_cfg, mode).unwrap();
        patch_theme_in_json_file(&press_cfg, mode).unwrap();

        let gv: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&grid_cfg).unwrap()).unwrap();
        assert_eq!(gv["theme"], mode.serde_name());
        assert_eq!(gv["default_font_name"], "Calibri");
        assert_eq!(gv["saved_cell_styles"][0]["name"], "Başlık KDV");
        assert_eq!(gv["side_by_side_sync_scroll"], true);

        let wv: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&write_cfg).unwrap()).unwrap();
        assert_eq!(wv["theme"], mode.serde_name());
        assert_eq!(wv["default_font"], "Georgia");
        assert_eq!(wv["pinned_qat_actions"].as_array().unwrap().len(), 4);
        assert_eq!(wv["recent_files"][0], "C:\\Belgeler\\Şirket_Raporu.docx");

        let pv: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&press_cfg).unwrap()).unwrap();
        assert_eq!(pv["theme"], mode.serde_name());
        assert_eq!(pv["quick_wheel_preset"], "Balanced");
        assert_eq!(pv["quick_wheel_subfolder"], "Dönüştürülenler");
        assert_eq!(pv["quick_wheel_jpg_quality"], 88);
    }

    // UTF-8 BOM in AnvilForge's own settings.json loads cleanly without corrupt backup
    let forge_bom_cfg = tmp.path().join("forge_bom_settings.json");
    std::fs::write(
        &forge_bom_cfg,
        "\u{FEFF}{\"theme\":\"Midnight\",\"default_font\":\"Segoe UI\",\"minimize_to_tray\":true}",
    )
    .unwrap();
    let loaded_forge = ForgeSettings::load_from_path(&forge_bom_cfg);
    assert_eq!(loaded_forge.theme, ThemeMode::Midnight);
    assert_eq!(loaded_forge.default_font, "Segoe UI");
    assert!(loaded_forge.minimize_to_tray);
    assert!(
        forge_bom_cfg.exists(),
        "UTF-8 BOM'lu geçerli settings.json bozuk (.corrupt.bak) diye taşınmamalı!"
    );

    // UTF-8 BOM in recent_files.json + remove_recent_from_all_sources preserves sibling keys
    let grid_recent = tmp.path().join("grid_recent.json");
    std::fs::write(
        &grid_recent,
        "\u{FEFF}[\"C:\\\\Tablo\\\\Bütçe_2026.xlsx\"]",
    )
    .unwrap();
    let collected = collect_recent_files_from_all(
        &grid_recent,
        &write_cfg,
        Some(&press_cfg),
        &ForgeSettings::default(),
    );
    assert_eq!(collected.len(), 3, "BOM'lu 3 kaynak dosyadan tüm son dosyalar okunmalı!");
    remove_recent_from_all_sources(
        &grid_recent,
        &write_cfg,
        Some(&press_cfg),
        &[
            PathBuf::from(r"C:\Tablo\Bütçe_2026.xlsx"),
            PathBuf::from(r"C:\PDF\Sözleşme.pdf"),
        ],
    );
    let pv_after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&press_cfg).unwrap()).unwrap();
    assert_eq!(pv_after["quick_wheel_subfolder"], "Dönüştürülenler");
    assert!(pv_after["recent_files"].as_array().unwrap().is_empty());

    // ---------------------------------------------------------------------
    // 2. Batch Updater Cancel & Partial Failure Retry Recovery
    // ---------------------------------------------------------------------
    let cancel_out = tmp.path().join("cancelled_setup.exe");
    let cancel_flag = AtomicBool::new(true);
    let cancel_res = stream_verified_installer_to_file_cancellable(
        &b"MZ\x90\x00dummy_installer_payload"[..],
        Some(25),
        10,
        &cancel_out,
        Some(&cancel_flag),
        |_| {},
    );
    assert!(cancel_res.is_err());
    assert!(
        !cancel_out.exists(),
        "İptal edilen indirmede geçici kurulum dosyası silinmiş olmalı!"
    );

    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);
    let fake_exe = tmp.path().join("AnvilGrid.exe");
    std::fs::write(&fake_exe, b"MZ").unwrap();
    if let Some(g) = app.app_entry_mut(AppId::AnvilGrid) {
        g.installed = Some(InstalledInfo {
            exe_path: fake_exe.clone(),
            version: Some("9.5.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        g.latest_version = Some("9.5.2".to_string());
        g.latest_download_url =
            Some("https://github.com/mertdmrc8/AnvilGrid/releases/download/v9.5.2/AnvilGrid-Setup-v9.5.2.exe".to_string());
        g.latest_is_setup = true;
    }
    if let Some(w) = app.app_entry_mut(AppId::AnvilWrite) {
        w.installed = Some(InstalledInfo {
            exe_path: fake_exe.clone(),
            version: Some("3.12.0".to_string()),
            is_custom_path: false,
            uninstaller_path: None,
        });
        w.latest_version = Some("3.12.2".to_string());
        w.latest_download_url =
            Some("https://github.com/mertdmrc8/AnvilWrite/releases/download/v3.12.2/AnvilWrite-Setup-v3.12.2.exe".to_string());
        w.latest_is_setup = true;
    }
    app.update_all_available(&ctx);
    assert!(app.batch_update.is_running());
    app.cancel_batch_update();
    assert!(app.batch_update.is_cancel_requested());

    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilGrid),
        state: BatchItemState::Updated,
    });
    app.send_test_bg_event(ForgeBgEvent::BatchItemUpdate {
        target: UpdateTarget::App(AppId::AnvilWrite),
        state: BatchItemState::Cancelled,
    });
    app.send_test_bg_event(ForgeBgEvent::BatchFinished {
        updated_count: 1,
        error_count: 0,
        has_self_update: false,
    });
    app.active_tab = NavTab::Apps;
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        app.set_theme(&ctx, mode);
        run_frame(&mut app, &ctx, Vec2::new(1140.0, 740.0), vec![]);
        assert!(app.last_batch_strip_rect.is_some());
    }
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, is_err)| !*is_err && m.contains("1 iptal edildi"))
            .unwrap_or(false),
        "İptal özeti doğru yansıtılmalı: {:?}",
        app.status_banner
    );
    assert_eq!(
        app.batch_update.failed_or_cancelled_targets(),
        vec![UpdateTarget::App(AppId::AnvilWrite)]
    );
    app.retry_failed_batch_updates(&ctx);
    assert!(app.batch_update.is_running());
    assert_eq!(app.batch_update.items.len(), 1);
    assert_eq!(
        app.batch_update.items[0].target,
        UpdateTarget::App(AppId::AnvilWrite)
    );

    // ---------------------------------------------------------------------
    // 3. Cache Cleaner Protection (NEVER touches AutoRecover / backups / settings)
    // ---------------------------------------------------------------------
    let cache_root = tmp.path().join("cache_safety_root");
    let backups_dir = cache_root.join("backups");
    let autorecover_dir = cache_root.join("autorecover");
    let recovery_dir = cache_root.join("recovery");
    std::fs::create_dir_all(&backups_dir).unwrap();
    std::fs::create_dir_all(&autorecover_dir).unwrap();
    std::fs::create_dir_all(&recovery_dir).unwrap();

    let disposable = cache_root.join("temp_dl_1.tmp");
    let protected_backup = backups_dir.join("anvil-checkpoint-100-1-manual.anvilprofile.zip");
    let protected_ar = autorecover_dir.join("unsaved.autorecover.json");
    let protected_rec = recovery_dir.join("sheet_snapshot.bin");
    let protected_cfg = cache_root.join("settings.json");

    std::fs::write(&disposable, b"disposable_cache_bytes").unwrap();
    std::fs::write(&protected_backup, b"important_backup").unwrap();
    std::fs::write(&protected_ar, b"important_autorecover").unwrap();
    std::fs::write(&protected_rec, b"important_recovery").unwrap();
    std::fs::write(&protected_cfg, b"{}").unwrap();

    let scan = scan_cleanable_cache_in(std::slice::from_ref(&cache_root));
    assert_eq!(scan.file_count, 1, "Yalnızca tek kullanımlık dosya sayılmalı!");
    let clean = clean_cache_in(std::slice::from_ref(&cache_root));
    assert_eq!(clean.removed_files, 1);
    assert!(!disposable.exists());
    assert!(protected_backup.exists(), "Yedek dosyası asla silinmemeli!");
    assert!(protected_ar.exists(), "AutoRecover dosyası asla silinmemeli!");
    assert!(protected_rec.exists(), "Recovery dosyası asla silinmemeli!");
    assert!(protected_cfg.exists(), "settings.json asla silinmemeli!");

    // ---------------------------------------------------------------------
    // 4. Default Apps & Custom App Path Hardening
    // ---------------------------------------------------------------------
    assert!(normalize_registry_exe_path(Path::new("AnvilGrid.exe")).is_err());
    assert!(normalize_registry_exe_path(Path::new(r".\AnvilGrid.exe")).is_err());
    assert!(normalize_registry_exe_path(Path::new(r"C:\%TEMP%\AnvilGrid.exe")).is_err());
    assert_eq!(
        normalize_registry_exe_path(Path::new(r"\\?\UNC\server\share\AnvilGrid.exe")).unwrap(),
        r"\\server\share\AnvilGrid.exe"
    );

    let fake_bat = tmp.path().join("bad_script.bat");
    std::fs::write(&fake_bat, b"@echo hi").unwrap();
    assert!(validate_custom_app_exe_path(AppId::AnvilGrid, &fake_bat).is_err());
    assert!(register_app_as_default(AppId::AnvilGrid, &fake_bat).is_err());
    assert!(validate_custom_app_exe_path(AppId::AnvilGrid, &fake_exe).is_ok());

    // ---------------------------------------------------------------------
    // 5. File Preview Caps (Zip-Bomb Entry Cap, Corrupt PDF, Binary TXT, Image Headers)
    // ---------------------------------------------------------------------
    // 5a. Zip-bomb with >4096 entries rejected safely
    let bomb_xlsx = tmp.path().join("entry_bomb.xlsx");
    {
        let f = std::fs::File::create(&bomb_xlsx).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for i in 0..4_150 {
            zw.start_file(format!("e{}.txt", i), opts).unwrap();
        }
        zw.finish().unwrap();
    }
    let bomb_prev = inspect_file_preview(&bomb_xlsx);
    assert!(
        bomb_prev
            .excerpt_lines
            .iter()
            .any(|l| l.contains("okunamadı")),
        "4096+ girdili zip-bomb güvenli biçimde reddedilmeli: {:?}",
        bomb_prev.excerpt_lines
    );

    // 5b. Corrupt & 0-byte PDF detection
    let bad_pdf = tmp.path().join("bozuk.pdf");
    std::fs::write(&bad_pdf, b"NOT_A_PDF_HEADER").unwrap();
    let bad_pdf_prev = inspect_file_preview(&bad_pdf);
    assert!(bad_pdf_prev
        .summary_badges
        .iter()
        .any(|b| b.contains("Bozuk")));

    // 5c. Binary/NUL disguised .txt
    let bin_txt = tmp.path().join("sahte_metin.txt");
    std::fs::write(&bin_txt, b"MZ\x00\x00\x03\x00binary_payload").unwrap();
    let bin_prev = inspect_file_preview(&bin_txt);
    assert!(bin_prev
        .summary_badges
        .iter()
        .any(|b| b.contains("İkili")));

    // 5d. Zero-allocation Image Header Preview (PNG, GIF, BMP, JPEG, WebP)
    let mut png_hdr = vec![0u8; 24];
    png_hdr[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    png_hdr[12..16].copy_from_slice(b"IHDR");
    png_hdr[16..20].copy_from_slice(&1920u32.to_be_bytes());
    png_hdr[20..24].copy_from_slice(&1080u32.to_be_bytes());
    assert_eq!(
        parse_image_dimensions_from_header(&png_hdr),
        Some((1920, 1080, "PNG"))
    );

    let png_path = tmp.path().join("ekran_goruntusu.png");
    std::fs::write(&png_path, &png_hdr).unwrap();
    let png_prev = inspect_file_preview(&png_path);
    assert!(png_prev.summary_badges.iter().any(|b| b == "1920 × 1080 px"));

    let mut gif_hdr = *b"GIF89a\x40\x01\xf0\x00"; // 320 x 240
    assert_eq!(
        parse_image_dimensions_from_header(&gif_hdr),
        Some((320, 240, "GIF"))
    );
    gif_hdr[0] = b'X';
    assert_eq!(parse_image_dimensions_from_header(&gif_hdr), None);

    let jpeg_hdr: [u8; 15] = [
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x02, 0xD0, 0x05, 0x00, 0x01, 0x01, 0x11, 0x00,
    ]; // 1280 x 720 (SOF0, 1 component, seg_len=11)
    assert_eq!(
        parse_image_dimensions_from_header(&jpeg_hdr),
        Some((1280, 720, "JPEG"))
    );

    let mut webp_vp8x = vec![0u8; 30];
    webp_vp8x[0..4].copy_from_slice(b"RIFF");
    webp_vp8x[8..12].copy_from_slice(b"WEBP");
    webp_vp8x[12..16].copy_from_slice(b"VP8X");
    // 800x600 => width-1=799 (0x031F), height-1=599 (0x0257)
    webp_vp8x[24..27].copy_from_slice(&[0x1F, 0x03, 0x00]);
    webp_vp8x[27..30].copy_from_slice(&[0x57, 0x02, 0x00]);
    assert_eq!(
        parse_image_dimensions_from_header(&webp_vp8x),
        Some((800, 600, "WebP"))
    );

    // ---------------------------------------------------------------------
    // 6. Turkish Diacritic-Tolerant Fuzzy Search (Ctrl+K, Recent & Workspace)
    // ---------------------------------------------------------------------
    assert_eq!(fold_turkish_search("İSTANBUL"), "istanbul");
    assert_eq!(fold_turkish_search("IŞIK"), "ışık");
    assert_eq!(fold_turkish_ascii_search("Bütçe_Şirket_Öğrenci_Çalışma_Işık_İstanbul"), "butce_sirket_ogrenci_calisma_isik_istanbul");

    assert!(fuzzy_match_score("Bütçe_2026.xlsx", "butce").is_some());
    assert!(fuzzy_match_score("Şirket_Raporu.docx", "sirket").is_some());
    assert!(fuzzy_match_score("Öğrenci_Listesi.xlsx", "ogrenci").is_some());
    assert!(fuzzy_match_score("Çalışma_Planı.md", "calisma").is_some());
    assert!(fuzzy_match_score("Işık_Analizi.pdf", "isik").is_some());
    assert!(
        fuzzy_match_score("Işık", "ışık").unwrap() > fuzzy_match_score("Işık", "isik").unwrap(),
        "Birebir Türkçe eşleşme aksansız eşleşmeden yüksek puan almalı!"
    );

    let sample_recent = vec![
        RecentFileEntry {
            path: PathBuf::from(r"C:\Projeler\Bütçe_Şubat.xlsx"),
            file_name: "Bütçe_Şubat.xlsx".to_string(),
            folder_display: r"C:\Projeler".to_string(),
            app: AppId::AnvilGrid,
            pinned: false,
            exists: true,
            size_bytes: Some(1024),
            modified_secs: Some(100),
        },
        RecentFileEntry {
            path: PathBuf::from(r"C:\Çalışma\Öğrenci_Raporu.docx"),
            file_name: "Öğrenci_Raporu.docx".to_string(),
            folder_display: r"C:\Çalışma".to_string(),
            app: AppId::AnvilWrite,
            pinned: false,
            exists: true,
            size_bytes: Some(2048),
            modified_secs: Some(200),
        },
    ];
    assert_eq!(
        filter_recent_entries(&sample_recent, RecentFilter::All, "butce").len(),
        1
    );
    assert_eq!(
        filter_recent_entries(&sample_recent, RecentFilter::All, "ogrenci").len(),
        1
    );
    assert_eq!(
        filter_recent_entries(&sample_recent, RecentFilter::All, "calisma").len(),
        1
    );

    let sample_ws = vec![WorkspaceFileEntry {
        path: PathBuf::from(r"C:\İşler\Şirket_Işık_Özeti.pdf"),
        file_name: "Şirket_Işık_Özeti.pdf".to_string(),
        relative_dir: "Arşiv".to_string(),
        folder_root: PathBuf::from(r"C:\İşler"),
        folder_name: "İşler".to_string(),
        app: AppId::AnvilPress,
        size_bytes: Some(4096),
        modified_secs: Some(300),
    }];
    assert_eq!(filter_workspace_entries(&sample_ws, None, "sirket").len(), 1);
    assert_eq!(filter_workspace_entries(&sample_ws, None, "isik").len(), 1);
    assert_eq!(filter_workspace_entries(&sample_ws, None, "arsiv").len(), 1);
}

#[test]
fn test_v1102_round11_fix_wave_regressions() {
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Windows Reserved Device Names (spaces before dot, COM0/LPT0, CONIN$/CONOUT$)
    // ---------------------------------------------------------------------
    for bad_name in [
        "CON .2026",
        "NUL   .txt",
        "AUX .proje",
        "CONIN$",
        "CONOUT$",
        "COM0",
        "LPT0",
        "com0 .test",
    ] {
        assert!(
            validate_project_pack_name(bad_name).is_err(),
            "Ayrılmış Win32 aygıt adı reddedilmeli: '{}'",
            bad_name
        );
        let zip_entry = format!("AnvilForge/{}.json", bad_name);
        assert!(
            validate_archive_entry_path(&zip_entry).is_err(),
            "Profil arşivinde ayrılmış Win32 aygıt adı reddedilmeli: '{}'",
            zip_entry
        );
    }

    // ---------------------------------------------------------------------
    // 2. WCAG AA >= 4.5:1 on readable_on() across ALL 5 themes + global PointingHand
    // ---------------------------------------------------------------------
    let ctx = egui::Context::default();
    for &mode in ThemeMode::ALL {
        apply_forge_theme(&ctx, mode);
        assert_eq!(
            ctx.style().visuals.interact_cursor,
            Some(egui::CursorIcon::PointingHand),
            "{:?} temasında global interact_cursor PointingHand olmalı!",
            mode
        );
        let pal = ForgePalette::for_mode(mode);
        for (slot, bg) in [
            ("accent", pal.accent),
            ("grid_green", pal.grid_green),
            ("write_blue", pal.write_blue),
            ("press_violet", pal.press_violet),
            ("danger_red", pal.danger_red),
        ] {
            let fg = readable_on(bg);
            let ratio = wcag_contrast_ratio(bg, fg);
            assert!(
                ratio >= 4.5,
                "{:?}.{} üzerinde readable_on kontrastı >= 4.5 olmalı, gerçek: {:.2}",
                mode,
                slot,
                ratio
            );
            // Hover tonu da WCAG AA >= 4.5 sağlamalı
            let hover_fill = if fg == egui::Color32::WHITE {
                egui::Color32::from_rgb(
                    (bg.r() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
                    (bg.g() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
                    (bg.b() as f32 * 0.88).round().clamp(0.0, 255.0) as u8,
                )
            } else {
                egui::Color32::from_rgb(
                    bg.r().saturating_add(14),
                    bg.g().saturating_add(14),
                    bg.b().saturating_add(14),
                )
            };
            let hover_ratio = wcag_contrast_ratio(hover_fill, readable_on(hover_fill));
            assert!(
                hover_ratio >= 4.5,
                "{:?}.{} hover kontrastı >= 4.5 olmalı, gerçek: {:.2}",
                mode,
                slot,
                hover_ratio
            );
        }
    }

    // ---------------------------------------------------------------------
    // 3. Atomic Project Pack Staging & Overwrite Rollback (existing Bütçe.xlsx preserved!)
    // ---------------------------------------------------------------------
    let ws_root = tmp.path().join("r11_ws");
    let proj_dir = ws_root.join("MevcutProje");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let user_budget = proj_dir.join(PACK_XLSX_NAME);
    let original_bytes = b"KULLANICI_GERCEK_BUTCE_VERISI_2026";
    std::fs::write(&user_budget, original_bytes).unwrap();
    // `Rapor.docx` konumunda engelleyici bir klasör varsa overwrite=true başarısız olmalı
    // VE mevcut `Bütçe.xlsx` içeriği birebir korunmalıdır!
    let blocking_docx_dir = proj_dir.join(PACK_DOCX_NAME);
    std::fs::create_dir_all(&blocking_docx_dir).unwrap();
    assert!(
        create_project_pack(&ws_root, "MevcutProje", true).is_err(),
        "Rapor.docx konumunda klasör varken hata dönmeli!"
    );
    assert_eq!(
        std::fs::read(&user_budget).unwrap(),
        original_bytes,
        "Kısmi hata durumunda kullanıcının mevcut Bütçe.xlsx dosyası asla bozulmamalı!"
    );
    // Engel kaldırıldığında overwrite=true başarıyla çalışmalı ve .bak/.tmp artığı bırakmamalı
    std::fs::remove_dir(&blocking_docx_dir).unwrap();
    let rep = create_project_pack(&ws_root, "MevcutProje", true).unwrap();
    assert!(rep.xlsx_path.is_file() && rep.docx_path.is_file());
    for entry in std::fs::read_dir(&proj_dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        assert!(
            !name.contains(".pack.bak.") && !name.contains(".tmp."),
            "Geçici/yedek dosya artığı kalmamalı: {}",
            name
        );
    }

    // ---------------------------------------------------------------------
    // 4. `--minimized` Startup Race: TrayCommand::ShowWindow clears pending_start_minimized
    // ---------------------------------------------------------------------
    let mut app = AnvilForgeApp::new(&ctx);
    app.settings.minimize_to_tray = true;
    app.set_test_pending_start_minimized(true);
    app.send_test_tray_cmd(TrayCommand::ShowWindow);
    run_frame(&mut app, &ctx, Vec2::new(1140.0, 740.0), vec![]);
    assert!(
        !app.is_pending_start_minimized(),
        "ShowWindow geldikten sonra pending_start_minimized sıfırlanmalı!"
    );
    assert!(
        !app.hidden_in_tray,
        "ShowWindow geldikten sonra pencere tekrar tepsiye gizlenmemeli!"
    );
    run_frame(&mut app, &ctx, Vec2::new(1140.0, 740.0), vec![]);
    assert!(!app.hidden_in_tray);

    // ---------------------------------------------------------------------
    // 5. Batch Update: Partial Failure Must NOT Auto-Close Window on Self-Update
    // ---------------------------------------------------------------------
    app.batch_update.start([
        UpdateTarget::App(AppId::AnvilGrid),
        UpdateTarget::Forge,
    ]);
    app.batch_update.set_state(
        UpdateTarget::App(AppId::AnvilGrid),
        BatchItemState::Error("İndirme hatası".to_string()),
    );
    app.batch_update
        .set_state(UpdateTarget::Forge, BatchItemState::Cancelled);
    app.send_test_bg_event(ForgeBgEvent::BatchFinished {
        updated_count: 0,
        error_count: 1,
        has_self_update: true,
    });
    app.active_tab = NavTab::Apps;
    run_frame(&mut app, &ctx, Vec2::new(980.0, 680.0), vec![]);
    assert!(
        !app.allow_quit_from_tray,
        "Kısmi hata varken BatchFinished pencereyi kapatmamalı!"
    );
    assert_eq!(
        app.batch_update.failed_or_cancelled_targets(),
        vec![UpdateTarget::App(AppId::AnvilGrid), UpdateTarget::Forge]
    );

    // ---------------------------------------------------------------------
    // 6. 12-byte OS/2 BMP + Drag-Drop Image Preview + Project Pack Overwrite Reset
    //    + Detailed Theme Sync Error Reporting
    // ---------------------------------------------------------------------
    let mut os2_bmp = vec![0u8; 26];
    os2_bmp[0..2].copy_from_slice(b"BM");
    os2_bmp[14..18].copy_from_slice(&12u32.to_le_bytes()); // BITMAPCOREHEADER
    os2_bmp[18..20].copy_from_slice(&640u16.to_le_bytes());
    os2_bmp[20..22].copy_from_slice(&480u16.to_le_bytes());
    assert_eq!(
        parse_image_dimensions_from_header(&os2_bmp),
        Some((640, 480, "BMP"))
    );

    let mut png_hdr = vec![0u8; 24];
    png_hdr[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    png_hdr[12..16].copy_from_slice(b"IHDR");
    png_hdr[16..20].copy_from_slice(&800u32.to_be_bytes());
    png_hdr[20..24].copy_from_slice(&600u32.to_be_bytes());
    let img_path = tmp.path().join("dropped_preview.png");
    std::fs::write(&img_path, &png_hdr).unwrap();
    app.active_tab = NavTab::Apps;
    app.handle_dropped_paths(&ctx, vec![img_path.clone()]);
    assert_eq!(app.active_tab, NavTab::Home);
    assert!(app.preview_drawer_open);
    assert!(app
        .selected_preview_info
        .as_ref()
        .map(|i| i.summary_badges.iter().any(|b| b == "800 × 600 px"))
        .unwrap_or(false));

    // Project Pack overwrite checkbox resets on Escape
    app.open_workspace_folder(ws_root.clone());
    app.project_pack_open = true;
    app.project_pack_overwrite = true;
    run_frame(
        &mut app,
        &ctx,
        Vec2::new(1140.0, 740.0),
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!app.project_pack_open);
    assert!(
        !app.project_pack_overwrite,
        "Proje Paketi kapatıldığında üzerine yazma onay kutusu sıfırlanmalı!"
    );

    // Theme sync detailed error reporting
    let sync_root = tmp.path().join("theme_sync_root");
    std::fs::create_dir_all(sync_root.join("AnvilGrid")).unwrap();
    std::fs::create_dir_all(sync_root.join("AnvilWrite")).unwrap();
    std::fs::write(sync_root.join("AnvilGrid").join("settings.json"), "{}").unwrap();
    std::fs::write(
        sync_root.join("AnvilWrite").join("settings.json"),
        "{ bozuk_json",
    )
    .unwrap();
    let sync_rep = sync_theme_to_installed_apps_in(
        &sync_root,
        ThemeMode::Midnight,
        &[AppId::AnvilGrid, AppId::AnvilWrite],
    );
    assert_eq!(sync_rep.synced, 1);
    assert_eq!(sync_rep.failed, 1);
    assert!(sync_rep.first_error.is_some());
}

#[test]
fn test_v1102_wave2_rollback_bak_canonical_progids_unique_tmp_and_theme_labels() {
    let tmp = tempfile::tempdir().unwrap();

    // ---------------------------------------------------------------------
    // 1. Rollback `.bak` preservation: remove_src_on_err=false NEVER deletes `.bak`
    // ---------------------------------------------------------------------
    let blocking_dir = tmp.path().join("locked_target_dir");
    std::fs::create_dir_all(&blocking_dir).unwrap();

    let pack_bak = tmp.path().join("Bütçe.xlsx.pack.bak.test");
    std::fs::write(&pack_bak, b"ORIGINAL_BUDGET_BAK").unwrap();
    assert!(
        crate::project_pack::replace_file_atomic_impl(&pack_bak, &blocking_dir, false).is_err(),
        "Hedef klasörken atomik taşıma hata vermeli"
    );
    assert!(
        pack_bak.is_file(),
        "remove_src_on_err=false ile rollback .bak dosyası hata yolunda ASLA silinmemeli!"
    );
    assert_eq!(std::fs::read(&pack_bak).unwrap(), b"ORIGINAL_BUDGET_BAK");

    let prof_bak = tmp.path().join("settings.json.restore.bak.test");
    std::fs::write(&prof_bak, b"{\"theme\":\"Midnight\"}").unwrap();
    assert!(
        crate::profile_sync::replace_file_atomic_impl(&prof_bak, &blocking_dir, false).is_err()
    );
    assert!(
        prof_bak.is_file(),
        "profile_sync rollback .bak dosyası hata yolunda ASLA silinmemeli!"
    );

    // Başarılı geri yükleme hedefe yazar ve ancak ondan sonra .bak dosyasını temizler
    let restore_dst = tmp.path().join("restored_budget.xlsx");
    std::fs::write(&restore_dst, b"CORRUPTED_PARTIAL").unwrap();
    crate::project_pack::restore_backup_atomic(&pack_bak, &restore_dst).unwrap();
    assert_eq!(std::fs::read(&restore_dst).unwrap(), b"ORIGINAL_BUDGET_BAK");
    assert!(!pack_bak.exists());

    let restore_prof_dst = tmp.path().join("restored_settings.json");
    std::fs::write(&restore_prof_dst, b"{}").unwrap();
    crate::profile_sync::restore_backup_atomic(&prof_bak, &restore_prof_dst).unwrap();
    assert_eq!(
        std::fs::read(&restore_prof_dst).unwrap(),
        b"{\"theme\":\"Midnight\"}"
    );
    assert!(!prof_bak.exists());

    // ---------------------------------------------------------------------
    // 2. Canonical ProgID alignment & `Software\RegisteredApplications` LAST
    // ---------------------------------------------------------------------
    assert_eq!(canonical_prog_id(AppId::AnvilGrid), "AnvilGrid.Spreadsheet");
    assert_eq!(canonical_prog_id(AppId::AnvilWrite), "AnvilWrite.Document");
    assert_eq!(canonical_prog_id(AppId::AnvilPress), "AnvilPress.PDF");

    for &app_id in AppId::ALL {
        let exe = PathBuf::from(format!(r"C:\Program Files\{}\{}", app_id.name(), app_id.exe_name()));
        let entries = default_app_registry_entries(app_id, &exe);
        assert!(!entries.is_empty());

        let last = entries.last().unwrap();
        assert_eq!(
            last.subkey, r"Software\RegisteredApplications",
            "{} için RegisteredApplications en son yazılmalı!",
            app_id.name()
        );
        assert_eq!(last.value_name, app_id.name());

        for &ext in default_extensions_for_app(app_id) {
            assert_eq!(prog_id_for_ext(app_id, ext), canonical_prog_id(app_id));
            assert!(
                entries.iter().any(|e| {
                    e.subkey == format!(r"Software\{}\Capabilities\FileAssociations", app_id.name())
                        && e.value_name == ext
                        && e.value_data == canonical_prog_id(app_id)
                }),
                "{} / {} için kanonik ProgID FileAssociations kaydı bulunmalı",
                app_id.name(),
                ext
            );
        }
    }

    // ---------------------------------------------------------------------
    // 3. Unique profile export temp ZIP naming (AtomicU64 + with_file_name)
    // ---------------------------------------------------------------------
    let target_zip = tmp.path().join("yedek.anvilprofile.zip");
    let t1 = crate::profile_sync::profile_export_temp_path(&target_zip);
    let t2 = crate::profile_sync::profile_export_temp_path(&target_zip);
    assert_ne!(t1, t2, "Ardışık dışa aktarım geçici dosya adları çakışmamalı!");
    assert_eq!(t1.parent(), target_zip.parent());
    assert_eq!(t2.parent(), target_zip.parent());

    let no_ext = tmp.path().join("profil_yedegi");
    let t3 = crate::profile_sync::profile_export_temp_path(&no_ext);
    assert!(
        t3.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("profil_yedegi.tmp."),
        "Uzantısız hedef adı bozulmamalı: {:?}",
        t3
    );

    // ---------------------------------------------------------------------
    // 4. Aligned 5 theme display names & serde alias backward-compatibility
    // ---------------------------------------------------------------------
    let short_labels: Vec<&str> = ThemeMode::ALL.iter().map(|m| m.short_label_tr()).collect();
    assert_eq!(
        short_labels,
        vec!["Koyu", "Koyu Gri", "Açık", "Beyaz", "Renkli"]
    );
    assert_eq!(
        serde_json::from_str::<ThemeMode>("\"Light\"").unwrap(),
        ThemeMode::Light
    );
    assert_eq!(
        serde_json::from_str::<ThemeMode>("\"Colorful\"").unwrap(),
        ThemeMode::Light
    );
}
