//! Ekosistem Canlı Köprüsü (`AnvilGrid ↔ AnvilWrite ↔ AnvilPress`).
//!
//! `AnvilGrid` tarafından kopyalama sırasında `%LOCALAPPDATA%\AnvilForge\bridge_last_table.json`
//! konumuna yazılan son tablo özetini hafifçe okur ve çapraz uygulama iş akışı kartında sunar.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::settings::local_app_data_root;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridBridgeSummary {
    pub source_path: Option<PathBuf>,
    pub source_file_name: String,
    pub sheet_name: String,
    pub range_a1: String,
    pub row_count: usize,
    pub col_count: usize,
    pub updated_at: Option<String>,
}

impl GridBridgeSummary {
    /// Sayfa adı ile hücre aralığını birleştirir (örn. `Sayfa1!A1:D10`).
    pub fn qualified_range(&self) -> String {
        let range = self.range_a1.trim();
        let sheet = self.sheet_name.trim();
        if range.contains('!') || sheet.is_empty() {
            range.to_string()
        } else if range.is_empty() {
            sheet.to_string()
        } else {
            format!("{}!{}", sheet, range)
        }
    }

    pub fn dimensions_tr(&self) -> String {
        format!("{} × {}", self.row_count, self.col_count)
    }

    pub fn source_exists(&self) -> bool {
        self.source_path
            .as_deref()
            .map(Path::is_file)
            .unwrap_or(false)
    }
}

#[derive(Deserialize)]
struct RawBridgePayload {
    #[serde(default)]
    source_path: Option<String>,
    #[serde(default)]
    sheet_name: Option<String>,
    #[serde(default)]
    range_a1: Option<String>,
    #[serde(default)]
    rows: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    updated_at: Option<serde_json::Value>,
}

pub fn bridge_file_path() -> PathBuf {
    local_app_data_root()
        .join("AnvilForge")
        .join("bridge_last_table.json")
}

/// `%LOCALAPPDATA%\AnvilForge\bridge_last_table.json` dosyasını okur; yoksa veya geçersizse `None` döner.
pub fn read_grid_bridge_summary() -> Option<GridBridgeSummary> {
    read_grid_bridge_summary_from(&bridge_file_path())
}

/// Belirli bir JSON dosya yolundan köprü özetini okur (test edilebilir).
pub fn read_grid_bridge_summary_from(path: &Path) -> Option<GridBridgeSummary> {
    let meta = fs::metadata(path).ok()?;
    // Kötü niyetli veya aşırı büyük dosyalara karşı 8 MB koruma
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    parse_grid_bridge_json(&raw)
}

/// Ham köprü JSON içeriğini `GridBridgeSummary` yapısına ayrıştırır.
pub fn parse_grid_bridge_json(raw: &str) -> Option<GridBridgeSummary> {
    let payload: RawBridgePayload = serde_json::from_str(raw).ok()?;
    let row_count = payload.rows.len();
    let col_count = payload.rows.iter().map(Vec::len).max().unwrap_or(0);
    let sheet_name = payload
        .sheet_name
        .unwrap_or_default()
        .trim()
        .to_string();
    let range_a1 = payload
        .range_a1
        .unwrap_or_default()
        .trim()
        .to_string();

    if row_count == 0 && range_a1.is_empty() && sheet_name.is_empty() {
        return None;
    }

    let source_path = payload
        .source_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let source_file_name = source_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| "Adsız Çalışma Kitabı".to_string());

    let updated_at = payload.updated_at.and_then(|v| match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    });

    Some(GridBridgeSummary {
        source_path,
        source_file_name,
        sheet_name,
        range_a1,
        row_count,
        col_count,
        updated_at,
    })
}
