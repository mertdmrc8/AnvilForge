use std::path::{Path, PathBuf};

use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};

use crate::app::{AnvilForgeApp, NavTab};
use crate::catalog::{is_newer_version, route_file_to_app, AppId};
use crate::recent::{collect_recent_files_from_sources, filter_recent_entries, RecentFilter};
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

        let combined = format!("{} {} {}", tm.label_tr(), tm.desc_tr(), tm.short_label_tr()).to_lowercase();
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
fn test_file_extension_routing_and_version_comparison() {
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
    assert!(!is_newer_version("8.5.2", "8.5.2"));
    assert!(!is_newer_version("8.5.2", "8.4.0"));
}

#[test]
fn test_cross_app_theme_sync_preserves_all_existing_json_fields() {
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

    // Bozuk JSON dosyası da çökmeden temizce güncellenebilmeli
    let corrupt_cfg = dir.path().join("corrupt.json");
    std::fs::write(&corrupt_cfg, "{bozuk json!!!").unwrap();
    patch_theme_in_json_file(&corrupt_cfg, ThemeMode::Light).unwrap();
    let v2: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&corrupt_cfg).unwrap()).unwrap();
    assert_eq!(v2["theme"], "Light");
}

#[test]
fn test_recent_files_aggregation_dedup_pinning_and_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let f1 = dir.path().join("Butce_2026.xlsx");
    let f2 = dir.path().join("Tez_Taslagi.docx");
    std::fs::write(&f1, b"xlsx-bytes").unwrap();
    std::fs::write(&f2, b"docx-bytes").unwrap();

    let grid_recent = dir.path().join("recent_files.json");
    let write_settings = dir.path().join("write_settings.json");

    // Aynı dosya farklı büyük/küçük harfle yinelenmiş olsa bile tekilleştirilmeli
    let dup_f1 = PathBuf::from(f1.to_string_lossy().to_uppercase());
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
    settings.pinned_files.push(f2.to_string_lossy().to_string());

    let collected = collect_recent_files_from_sources(&grid_recent, &write_settings, &settings);
    assert_eq!(collected.len(), 2, "Yinelenen yol tekilleştirilmeli!");
    assert_eq!(collected[0].file_name, "Tez_Taslagi.docx", "Sabitlenen dosya en üstte olmalı!");
    assert!(collected[0].pinned);
    assert!(collected[0].exists);
    assert_eq!(collected[1].app, AppId::AnvilGrid);

    assert_eq!(filter_recent_entries(&collected, RecentFilter::Grid, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::Write, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::Pinned, "").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::All, "butce").len(), 1);
    assert_eq!(filter_recent_entries(&collected, RecentFilter::All, "yok").len(), 0);
}

#[test]
fn test_responsive_ui_all_tabs_themes_command_palette_and_zero_topbar_overlap() {
    let ctx = egui::Context::default();
    let mut app = AnvilForgeApp::new(&ctx);

    for width in [820.0_f32, 960.0, 1140.0, 1440.0] {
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
            }
        }
    }

    // Ctrl+K komut paleti açılıp Esc ile kapanmalı!
    let _ = ctx.run(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1140.0, 740.0))),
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
    assert!(app.command_palette_open, "Ctrl+K komut paletini açmalı!");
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
    assert!(!app.command_palette_open, "Esc komut paletini kapatmalı!");

    // Desteklenmeyen dosya bırakıldığında çökmeden kullanıcıya net uyarı vermeli
    app.open_file_routed(&ctx, Path::new("test_bilinmeyen.xyz"));
    assert!(
        app.status_banner
            .as_ref()
            .map(|(m, err)| *err && m.contains("Desteklenmeyen"))
            .unwrap_or(false),
        "Desteklenmeyen dosya türü için uyarı gösterilmeli!"
    );
}
