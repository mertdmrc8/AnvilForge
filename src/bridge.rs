//! Ekosistem Köprüsü (`AnvilGrid ↔ AnvilWrite ↔ AnvilPress`).
//!
//! `AnvilGrid` tarafından kopyalama sırasında `%LOCALAPPDATA%\AnvilForge\bridge_last_table.json`
//! konumuna yazılan son tablo anlık görüntüsünü hafifçe okur, `AnvilGrid` sürecinin
//! çalışıp çalışmadığını (konsol penceresi açmadan, ~0ms Win32 snapshot ile) denetler,
//! ilk 3×3 hücre önizlemesini çıkarır ve tek tıkla temizlenmesine olanak tanır.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::settings::local_app_data_root;

pub const BRIDGE_PREVIEW_MAX_ROWS: usize = 3;
pub const BRIDGE_PREVIEW_MAX_COLS: usize = 3;
pub const UNNAMED_WORKBOOK_TR: &str = "Kaydedilmemiş Çalışma Kitabı";

/// Ekosistem Köprüsü'ndeki tablo verisinin canlı bir `AnvilGrid` oturumundan mı,
/// yoksa kapanmış önceki bir oturumun kayıtlı anlık görüntüsünden mi geldiğini belirtir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeSessionState {
    LiveSession,
    PreviousSessionSnapshot,
}

impl BridgeSessionState {
    pub fn from_anvilgrid_running(running: bool) -> Self {
        if running {
            Self::LiveSession
        } else {
            Self::PreviousSessionSnapshot
        }
    }

    pub fn is_live(self) -> bool {
        matches!(self, Self::LiveSession)
    }

    pub fn badge_label_tr(self) -> &'static str {
        match self {
            Self::LiveSession => "Canlı Oturum",
            Self::PreviousSessionSnapshot => "Önceki Oturum Anlık Görüntüsü",
        }
    }

    pub fn description_tr(self) -> &'static str {
        match self {
            Self::LiveSession => {
                "AnvilGrid şu anda açık — kopyalanan son tablo AnvilWrite'a aktarılmaya hazır."
            }
            Self::PreviousSessionSnapshot => {
                "AnvilGrid şu anda çalışmıyor — bu veri daha önceki bir oturumdan kalan kayıtlı anlık görüntüdür."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridBridgeSummary {
    pub source_path: Option<PathBuf>,
    pub source_file_name: String,
    pub source_exists: bool,
    pub sheet_name: String,
    pub range_a1: String,
    pub row_count: usize,
    pub col_count: usize,
    pub updated_at: Option<String>,
    /// Anlık görüntüdeki ilk en fazla 3 satır × 3 sütun hücre metinleri.
    pub preview_rows: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BridgeFileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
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
        self.source_exists
    }

    /// Kayıt zamanını okunaklı tarih/saat biçimine dönüştürür (`GG.AA.YYYY SS:DD:sn`).
    pub fn formatted_updated_at(&self) -> Option<String> {
        self.updated_at
            .as_deref()
            .map(format_bridge_timestamp)
            .filter(|s| !s.is_empty())
    }

    pub fn preview_col_count(&self) -> usize {
        self.preview_rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(BRIDGE_PREVIEW_MAX_COLS)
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
#[allow(dead_code)]
pub fn read_grid_bridge_summary() -> Option<GridBridgeSummary> {
    read_grid_bridge_summary_from(&bridge_file_path())
}

/// Köprü dosyasının `(modified_time, file_len)` damgasını kontrol eder; değişmediyse
/// çok MB'lık JSON dosyasını yeniden okumadan ve ayrıştırmadan hemen döner.
pub fn read_grid_bridge_if_changed(
    cached_stamp: &mut Option<BridgeFileStamp>,
    current: &mut Option<GridBridgeSummary>,
) {
    let path = bridge_file_path();
    let Ok(meta) = fs::metadata(&path) else {
        *cached_stamp = None;
        *current = None;
        return;
    };
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        *cached_stamp = None;
        *current = None;
        return;
    }
    let stamp = BridgeFileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    };
    if *cached_stamp == Some(stamp) {
        return;
    }
    *cached_stamp = Some(stamp);
    *current = read_grid_bridge_summary_from(&path);
}

/// Belirli bir JSON dosya yolundan köprü özetini okur (test edilebilir).
pub fn read_grid_bridge_summary_from(path: &Path) -> Option<GridBridgeSummary> {
    let meta = fs::metadata(path).ok()?;
    // Kötü niyetli veya aşırı büyük dosyalara karşı 8 MB koruma
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let mut summary = parse_grid_bridge_json(&raw)?;
    if summary.updated_at.is_none() {
        if let Some(ts) = format_system_time_tr(meta.modified().ok()) {
            summary.updated_at = Some(ts);
        }
    }
    Some(summary)
}

/// `%LOCALAPPDATA%\AnvilForge\bridge_last_table.json` dosyasını temizler.
pub fn clear_grid_bridge() -> Result<bool, String> {
    clear_grid_bridge_at(&bridge_file_path())
}

/// Belirli bir köprü anlık görüntü dosyasını diskten siler (test edilebilir).
/// Dosya silindiyse `Ok(true)`, zaten yoksa `Ok(false)` döner.
pub fn clear_grid_bridge_at(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Köprü anlık görüntüsü silinemedi: {}", e)),
    }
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
    let source_exists = source_path
        .as_deref()
        .map(Path::is_file)
        .unwrap_or(false);
    let source_file_name = source_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| UNNAMED_WORKBOOK_TR.to_string());

    let updated_at = payload.updated_at.and_then(|v| match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    });

    let preview_rows: Vec<Vec<String>> = payload
        .rows
        .iter()
        .take(BRIDGE_PREVIEW_MAX_ROWS)
        .map(|row| {
            row.iter()
                .take(BRIDGE_PREVIEW_MAX_COLS)
                .map(format_cell_preview_value)
                .collect()
        })
        .collect();

    Some(GridBridgeSummary {
        source_path,
        source_file_name,
        source_exists,
        sheet_name,
        range_a1,
        row_count,
        col_count,
        updated_at,
        preview_rows,
    })
}

fn format_cell_preview_value(v: &serde_json::Value) -> String {
    let raw = match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => {
            if *b {
                "DOĞRU".to_string()
            } else {
                "YANLIŞ".to_string()
            }
        }
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => v.to_string(),
    };
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// ISO-8601 (`2026-12-24T08:30:00Z`), Unix zaman damgası (sn veya ms) veya düz tarih
/// dizelerini okunaklı Türkçe tarih/saat biçimine (`24.12.2026 08:30:00`) çevirir.
pub fn format_bridge_timestamp(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }

    // 1. ISO-8601: YYYY-MM-DD[T ]HH:MM(:SS)?...
    let bytes = s.as_bytes();
    if bytes.len() >= 16
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && (bytes[10] == b'T' || bytes[10] == b't' || bytes[10] == b' ')
        && bytes[13] == b':'
    {
        if let (Some(ys), Some(ms), Some(ds), Some(hs), Some(mins)) = (
            s.get(0..4),
            s.get(5..7),
            s.get(8..10),
            s.get(11..13),
            s.get(14..16),
        ) {
            if let (Ok(year), Ok(month), Ok(day), Ok(hour), Ok(min)) = (
                ys.parse::<u32>(),
                ms.parse::<u32>(),
                ds.parse::<u32>(),
                hs.parse::<u32>(),
                mins.parse::<u32>(),
            ) {
                if (1..=12).contains(&month) && (1..=31).contains(&day) && hour <= 23 && min <= 59 {
                    if bytes.len() >= 19 && bytes[16] == b':' {
                        if let Some(secs_str) = s.get(17..19) {
                            if let Ok(sec) = secs_str.parse::<u32>() {
                                if sec <= 60 {
                                    return format!(
                                        "{:02}.{:02}.{:04} {:02}:{:02}:{:02}",
                                        day, month, year, hour, min, sec
                                    );
                                }
                            }
                        }
                    }
                    return format!(
                        "{:02}.{:02}.{:04} {:02}:{:02}",
                        day, month, year, hour, min
                    );
                }
            }
        }
    }

    // 2. Saf Unix zaman damgası (saniye, milisaniye, mikrosaniye veya nanosaniye)
    if let Ok(num) = s.parse::<u64>() {
        let secs = if num >= 1_000_000_000_000_000_000 {
            num / 1_000_000_000
        } else if num >= 1_000_000_000_000_000 {
            num / 1_000_000
        } else if num >= 1_000_000_000_000 {
            num / 1000
        } else {
            num
        };
        if secs > 0 && secs <= 4_102_444_800 {
            return format_unix_secs_tr(secs);
        }
    }

    s.to_string()
}

fn format_system_time_tr(time: Option<SystemTime>) -> Option<String> {
    let dur = time?.duration_since(UNIX_EPOCH).ok()?;
    Some(format_unix_secs_tr(dur.as_secs()))
}

fn format_unix_secs_tr(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:02}.{:02}.{:04} {:02}:{:02}:{:02}",
        day, month, year, hour, min, sec
    )
}

/// Howard Hinnant `civil_from_days`: Unix gün sayısından `(Yıl, Ay, Gün)` hesabı.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

/// `AnvilGrid.exe` sürecinin şu anda çalışıp çalışmadığını konsol penceresi açmadan,
/// Win32 `CreateToolhelp32Snapshot` FFI ile (<1 ms) denetler.
pub fn is_anvilgrid_running() -> bool {
    is_process_running_by_name("AnvilGrid.exe")
}

#[cfg(windows)]
fn is_process_running_by_name(target_exe: &str) -> bool {
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    const MAX_PATH: usize = 260;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; MAX_PATH],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
        fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap == 0 {
            return false;
        }

        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; MAX_PATH],
        };

        let mut found = false;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let nul_pos = entry
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(MAX_PATH);
                if let Ok(name) = String::from_utf16(&entry.sz_exe_file[..nul_pos]) {
                    if name.eq_ignore_ascii_case(target_exe) {
                        found = true;
                        break;
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
fn is_process_running_by_name(_target_exe: &str) -> bool {
    false
}
