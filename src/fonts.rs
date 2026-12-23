//! Keskin Türkçe destekli Windows sistem yazı tipleri (`Segoe UI` + `Segoe UI Semibold`).

use std::path::PathBuf;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

pub fn init_system_fonts(ctx: &egui::Context) {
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

    ctx.set_fonts(defs);
}
