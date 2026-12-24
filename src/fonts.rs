//! Keskin Türkçe destekli Windows sistem yazı tipleri (`Segoe UI` + `Segoe UI Semibold`
//! + Windows 11 `Segoe Fluent Icons`) ve sıfır ek yükle tam-piksel çizim ayarları.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId, Id};

pub const FORGE_DEFAULT_FONT_OPTIONS: &[(&str, &str)] = &[
    ("Calibri", "calibri.ttf"),
    ("Segoe UI", "segoeui.ttf"),
    ("Times New Roman", "times.ttf"),
    ("Georgia", "georgia.ttf"),
    ("Arial", "arial.ttf"),
    ("Verdana", "verdana.ttf"),
    ("Consolas", "consola.ttf"),
    ("Tahoma", "tahoma.ttf"),
];

fn fluent_flag_id() -> Id {
    Id::new("anvilforge_fluent_icons_loaded")
}

fn preview_flag_id() -> Id {
    Id::new("anvilforge_preview_fonts_loaded")
}

pub fn has_fluent_icons(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(fluent_flag_id()).unwrap_or(false))
}

/// Ayarlar sekmesi açıldığında 8 ortak belge yazı tipini bu `egui::Context` için tembel (lazy) yükler —
/// başlangıç RAM'ini (59 MB) artırmadan canlı font önizlemesi sunar (sıfır CPU dönme döngüsü!).
pub fn ensure_preview_fonts_loaded(ctx: &egui::Context) {
    if ctx.data(|d| d.get_temp::<bool>(preview_flag_id()).unwrap_or(false)) {
        return;
    }
    init_fonts_internal(ctx, true);
    ctx.request_repaint();
}

pub fn preview_font_id(ctx: &egui::Context, family: &str, size: f32) -> FontId {
    let sz = size.round().clamp(9.0, 28.0);
    let key = format!("prev_{}", family.to_ascii_lowercase().replace(' ', "_"));
    let fam = FontFamily::Name(key.into());
    if ctx.fonts(|f| f.families().into_iter().any(|k| k == fam)) {
        FontId::new(sz, fam)
    } else {
        FontId::new(sz, FontFamily::Proportional)
    }
}

pub fn init_system_fonts(ctx: &egui::Context) {
    init_fonts_internal(ctx, false);
}

fn init_fonts_internal(ctx: &egui::Context, include_previews: bool) {
    let mut defs = FontDefinitions::default();
    let fonts_dir = std::env::var_os("WINDIR")
        .map(|w| PathBuf::from(w).join("Fonts"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\Fonts"));

    let regular_candidates = ["segoeui.ttf", "calibri.ttf", "arial.ttf"];
    let bold_candidates = ["seguisb.ttf", "segoeuib.ttf", "calibrib.ttf", "arialbd.ttf"];

    let mut loaded_reg = false;
    for name in regular_candidates {
        let p = fonts_dir.join(name);
        if let Ok(bytes) = std::fs::read(&p) {
            defs.font_data.insert(
                "ui_regular".to_string(),
                Arc::new(FontData::from_owned(bytes)),
            );
            defs.families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "ui_regular".to_string());
            loaded_reg = true;
            break;
        }
    }

    let mut loaded_bold = false;
    for name in bold_candidates {
        let p = fonts_dir.join(name);
        if let Ok(bytes) = std::fs::read(&p) {
            defs.font_data.insert(
                "ui_semibold".to_string(),
                Arc::new(FontData::from_owned(bytes)),
            );
            let semibold_family = FontFamily::Name("semibold".into());
            let mut chain = vec!["ui_semibold".to_string()];
            if loaded_reg {
                chain.push("ui_regular".to_string());
            }
            if let Some(default_prop) = defs.families.get(&FontFamily::Proportional) {
                for f in default_prop {
                    if !chain.contains(f) {
                        chain.push(f.clone());
                    }
                }
            }
            defs.families.insert(semibold_family, chain);
            loaded_bold = true;
            break;
        }
    }

    if !loaded_bold {
        let fallback = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        defs.families
            .insert(FontFamily::Name("semibold".into()), fallback);
    }

    // Sembol yedeği (`→`, `•`, `✓` vb.)
    let sym_path = fonts_dir.join("seguisym.ttf");
    if let Ok(bytes) = std::fs::read(&sym_path) {
        defs.font_data.insert(
            "ui_symbol".to_string(),
            Arc::new(FontData::from_owned(bytes)),
        );
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("ui_symbol".to_string());
        defs.families
            .entry(FontFamily::Name("semibold".into()))
            .or_default()
            .push("ui_symbol".to_string());
    }

    // Windows 11 Segoe Fluent Icons (yedek: Windows 10 Segoe MDL2 Assets)
    let mut loaded_icons = false;
    for name in ["SegoeIcons.ttf", "segmdl2.ttf"] {
        let p = fonts_dir.join(name);
        if let Ok(bytes) = std::fs::read(&p) {
            if bytes.len() > 4096 {
                defs.font_data.insert(
                    "fluent_icons".to_string(),
                    Arc::new(FontData::from_owned(bytes)),
                );
                defs.families.insert(
                    FontFamily::Name("fluent_icons".into()),
                    vec!["fluent_icons".to_string()],
                );
                loaded_icons = true;
                break;
            }
        }
    }
    ctx.data_mut(|d| {
        d.insert_temp(fluent_flag_id(), loaded_icons);
        d.insert_temp(preview_flag_id(), include_previews);
    });

    if include_previews {
        let mut fallback: Vec<String> = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        if loaded_reg && !fallback.iter().any(|f| f == "ui_regular") {
            fallback.insert(0, "ui_regular".to_string());
        }
        if defs.font_data.contains_key("ui_symbol") && !fallback.iter().any(|f| f == "ui_symbol") {
            fallback.push("ui_symbol".to_string());
        }
        for &(label, file) in FORGE_DEFAULT_FONT_OPTIONS {
            let key = format!("prev_{}", label.to_ascii_lowercase().replace(' ', "_"));
            let mut chain = fallback.clone();
            let p = fonts_dir.join(file);
            if let Ok(bytes) = std::fs::read(&p) {
                if bytes.len() > 4096 {
                    defs.font_data
                        .insert(key.clone(), Arc::new(FontData::from_owned(bytes)));
                    chain.insert(0, key.clone());
                }
            }
            defs.families.insert(FontFamily::Name(key.into()), chain);
        }
    }

    ctx.set_fonts(defs);
    // Sıfır ek GPU/RAM maliyetiyle tam piksel hizalı, keskin 1px kenarlıklar ve metinler
    ctx.tessellation_options_mut(|opts| {
        opts.round_text_to_pixels = true;
        opts.round_line_segments_to_pixels = true;
        opts.round_rects_to_pixels = true;
        opts.feathering = true;
        opts.feathering_size_in_pixels = 0.65;
    });
}
