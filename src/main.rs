//! Anvil Forge — AnvilGrid, AnvilWrite ve AnvilPress için yerel Rust başlatıcı ve paket yöneticisi.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bridge;
mod catalog;
mod default_apps;
mod diagnostics;
mod feedback;
mod fonts;
mod icons;
mod preview;
mod profile_sync;
mod project_pack;
mod recent;
mod settings;
mod theme;
mod updater;
mod win_chrome;
mod win_tray;

use std::sync::Arc;

use app::AnvilForgeApp;

pub const FORGE_ICON_PNG: &[u8] = include_bytes!("../assets/anvilforge_icon.png");
pub const GRID_ICON_PNG: &[u8] = include_bytes!("../assets/anvilgrid_icon.png");
pub const WRITE_ICON_PNG: &[u8] = include_bytes!("../assets/anvilwrite_icon.png");
pub const PRESS_ICON_PNG: &[u8] = include_bytes!("../assets/anvilpress_icon.png");

fn load_window_icon() -> Option<Arc<egui::IconData>> {
    let img = image::load_from_memory(FORGE_ICON_PNG).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }))
}

fn main() -> eframe::Result<()> {
    win_chrome::init_app_user_model_id();
    let start_minimized = std::env::args().any(|a| a == "--minimized");
    // Tek örnek (single-instance) koruması: zaten çalışan AnvilForge varsa (tepside gizli olsa dahi)
    // mevcut pencereyi öne getirir ve çift süreç / çift tepsi simgesi oluşmasını önler.
    let Some(_single_instance_guard) = win_chrome::try_acquire_single_instance(!start_minimized)
    else {
        return Ok(());
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("Anvil Forge v{}", updater::CURRENT_VERSION))
        .with_decorations(false)
        .with_inner_size([1140.0, 740.0])
        .with_min_inner_size([640.0, 480.0])
        // `winit 0.30` OLE `IDropTarget::QueryInterface` çökmesini önlemek için
        // güvenli Win32 `WM_DROPFILES` alt-sınıflaması (`win_chrome`) kullanılır.
        .with_drag_and_drop(false);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };

    eframe::run_native(
        "Anvil Forge",
        options,
        Box::new(move |cc| Ok(Box::new(AnvilForgeApp::new_with_opts(&cc.egui_ctx, start_minimized)))),
    )
}

#[cfg(test)]
mod tests;
