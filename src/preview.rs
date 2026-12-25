//! Saf Rust, düşük RAM'li akıllı dosya önizleme ve üst-veri inceleyicisi.
//!
//! Büyük dosyaları asla belleğe tamamen yüklemez; tüm ZIP XML, PDF ve metin
//! okumaları katı bayt üst sınırları (`Read::take`) ile korunur.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::ZipArchive;

use crate::catalog::{route_file_to_app, AppId};
use crate::profile_sync::format_bytes_tr;

/// ZIP içindeki XML belgeleri (`workbook.xml`, `document.xml`, `content.xml`) için üst okuma sınırı.
const MAX_ZIP_XML_BYTES: u64 = 512 * 1024;
/// ZIP arşivlerinde taranacak maksimum girdi sayısı (zip-bomb merkezi dizin koruması).
const MAX_PREVIEW_ZIP_ENTRIES: usize = 4_096;
/// Önizlemede toplanacak maksimum çalışma sayfası sayısı.
const MAX_PREVIEW_SHEETS: usize = 256;
/// XML etiket döngü üst sınırı (bozuk/saldırgan XML için CPU koruması).
const MAX_PREVIEW_XML_ITER: usize = 10_000;
/// PDF başlangıç ve son blok tarama penceresi (en fazla 2 × 256 KB).
const MAX_PDF_WINDOW_BYTES: usize = 256 * 1024;
/// Metin / CSV / Markdown / RTF dosyaları için üst okuma sınırı.
const MAX_TEXT_READ_BYTES: u64 = 256 * 1024;
/// Görsel başlık (PNG/JPG/GIF/BMP/WebP) boyut inceleme üst sınırı (tam piksel çözme YOK!).
const MAX_IMAGE_HEADER_BYTES: u64 = 64 * 1024;
/// Önizleme panelinde gösterilecek maksimum alıntı satır sayısı.
const MAX_EXCERPT_LINES: usize = 8;
/// Tek bir önizleme satırının maksimum karakter uzunluğu.
const MAX_EXCERPT_LINE_CHARS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePreviewInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub extension: String,
    pub file_exists: bool,
    pub size_bytes: u64,
    pub modified_label: String,
    pub target_app: Option<AppId>,
    pub summary_badges: Vec<String>,
    pub excerpt_lines: Vec<String>,
}

/// Sürükle-bırak ve önizleme çekmecesinde başlık-tabanlı çözünürlük önizlemesi desteklenen görsel uzantıları.
pub fn is_previewable_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp"
            )
        })
        .unwrap_or(false)
}

/// Dosyayı düşük RAM ile inceler ve tür bazlı rozetler + ilk satır alıntılarını döndürür.
pub fn inspect_file_preview(path: &Path) -> FilePreviewInfo {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Adsız Dosya")
        .to_string();
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let target_app = route_file_to_app(path);

    let Ok(meta) = fs::metadata(path) else {
        return FilePreviewInfo {
            path: path.to_path_buf(),
            file_name,
            extension,
            file_exists: false,
            size_bytes: 0,
            modified_label: "Bilinmiyor".to_string(),
            target_app,
            summary_badges: vec!["Dosya Bulunamadı".to_string()],
            excerpt_lines: vec![
                "Dosya diskte bulunamadı; taşınmış veya silinmiş olabilir.".to_string()
            ],
        };
    };

    if !meta.is_file() {
        return FilePreviewInfo {
            path: path.to_path_buf(),
            file_name,
            extension,
            file_exists: false,
            size_bytes: 0,
            modified_label: format_modified_time(meta.modified().ok()),
            target_app,
            summary_badges: vec!["Klasör".to_string()],
            excerpt_lines: vec!["Önizleme yalnızca dosya girdileri için desteklenir.".to_string()],
        };
    }

    let size_bytes = meta.len();
    let modified_label = format_modified_time(meta.modified().ok());
    let mut summary_badges: Vec<String> = Vec::new();
    let mut excerpt_lines: Vec<String> = Vec::new();

    match extension.as_str() {
        "xlsx" | "xlsm" => inspect_xlsx(
            path,
            &extension,
            size_bytes,
            &mut summary_badges,
            &mut excerpt_lines,
        ),
        "docx" => inspect_docx(path, size_bytes, &mut summary_badges, &mut excerpt_lines),
        "odt" => inspect_odt(path, size_bytes, &mut summary_badges, &mut excerpt_lines),
        "ods" => inspect_ods(path, size_bytes, &mut summary_badges, &mut excerpt_lines),
        "pdf" => inspect_pdf(path, size_bytes, &mut summary_badges, &mut excerpt_lines),
        "csv" | "tsv" | "txt" | "md" | "markdown" | "rtf" => inspect_text_like(
            path,
            &extension,
            size_bytes,
            &mut summary_badges,
            &mut excerpt_lines,
        ),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" => inspect_image_header(
            path,
            &extension,
            size_bytes,
            &mut summary_badges,
            &mut excerpt_lines,
        ),
        _ => {
            if !extension.is_empty() {
                summary_badges.push(extension.to_ascii_uppercase());
            }
            summary_badges.push(format_bytes_tr(size_bytes));
            excerpt_lines.push(match target_app {
                Some(app) => format!("{} ile açılmaya hazır dosya.", app.name()),
                None => "Bu uzantı için içerik alıntısı kullanılamıyor.".to_string(),
            });
        }
    }

    FilePreviewInfo {
        path: path.to_path_buf(),
        file_name,
        extension,
        file_exists: true,
        size_bytes,
        modified_label,
        target_app,
        summary_badges,
        excerpt_lines,
    }
}

fn inspect_xlsx(
    path: &Path,
    ext: &str,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    badges.push(if ext == "xlsm" {
        "XLSM (Makrolu)".to_string()
    } else {
        "XLSX".to_string()
    });

    match read_zip_entry_capped(path, "xl/workbook.xml", MAX_ZIP_XML_BYTES) {
        Ok((xml, _truncated)) => {
            let sheets = extract_xlsx_sheet_names(&xml);
            badges.push(format!("{} Sayfa", sheets.len()));
            badges.push(format_bytes_tr(size_bytes));
            if sheets.is_empty() {
                lines.push("Çalışma sayfası adı bulunamadı.".to_string());
            } else {
                for (idx, name) in sheets.iter().take(MAX_EXCERPT_LINES).enumerate() {
                    lines.push(format!(
                        "{}. {}",
                        idx + 1,
                        clip_line(name, MAX_EXCERPT_LINE_CHARS)
                    ));
                }
                if sheets.len() > MAX_EXCERPT_LINES {
                    lines.push(format!(
                        "+{} çalışma sayfası daha...",
                        sheets.len() - MAX_EXCERPT_LINES
                    ));
                }
            }
        }
        Err(_) => {
            badges.push(format_bytes_tr(size_bytes));
            lines.push("Çalışma kitabı üst-verisi okunamadı (şifreli veya bozuk arşiv).".to_string());
        }
    }
}

fn inspect_docx(
    path: &Path,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    badges.push("DOCX".to_string());
    match read_zip_entry_capped(path, "word/document.xml", MAX_ZIP_XML_BYTES) {
        Ok((xml, truncated)) => {
            let (para_count, snippets) = extract_docx_paragraphs(&xml);
            badges.push(if truncated {
                format!("{}+ Paragraf", para_count)
            } else {
                format!("{} Paragraf", para_count)
            });
            badges.push(format_bytes_tr(size_bytes));
            if snippets.is_empty() {
                lines.push("Belgede önizlenecek metin paragrafı bulunamadı.".to_string());
            } else {
                for s in snippets.into_iter().take(MAX_EXCERPT_LINES) {
                    lines.push(clip_line(&s, MAX_EXCERPT_LINE_CHARS));
                }
            }
        }
        Err(_) => {
            badges.push(format_bytes_tr(size_bytes));
            lines.push("Belge içeriği okunamadı (şifreli veya bozuk arşiv).".to_string());
        }
    }
}

fn inspect_odt(
    path: &Path,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    badges.push("ODT".to_string());
    match read_zip_entry_capped(path, "content.xml", MAX_ZIP_XML_BYTES) {
        Ok((xml, truncated)) => {
            let (para_count, snippets) = extract_odt_paragraphs(&xml);
            badges.push(if truncated {
                format!("{}+ Paragraf", para_count)
            } else {
                format!("{} Paragraf", para_count)
            });
            badges.push(format_bytes_tr(size_bytes));
            if snippets.is_empty() {
                lines.push("Belgede önizlenecek metin içeriği bulunamadı.".to_string());
            } else {
                for s in snippets.into_iter().take(MAX_EXCERPT_LINES) {
                    lines.push(clip_line(&s, MAX_EXCERPT_LINE_CHARS));
                }
            }
        }
        Err(_) => {
            badges.push(format_bytes_tr(size_bytes));
            lines.push("ODT içeriği okunamadı (şifreli veya bozuk arşiv).".to_string());
        }
    }
}

fn inspect_ods(
    path: &Path,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    badges.push("ODS".to_string());
    match read_zip_entry_capped(path, "content.xml", MAX_ZIP_XML_BYTES) {
        Ok((xml, truncated)) => {
            let sheets = extract_ods_sheet_names(&xml);
            badges.push(if truncated {
                format!("{}+ Sayfa", sheets.len())
            } else {
                format!("{} Sayfa", sheets.len())
            });
            badges.push(format_bytes_tr(size_bytes));
            if sheets.is_empty() {
                lines.push("Tablo sayfası adı bulunamadı.".to_string());
            } else {
                for (idx, name) in sheets.iter().take(MAX_EXCERPT_LINES).enumerate() {
                    lines.push(format!(
                        "{}. {}",
                        idx + 1,
                        clip_line(name, MAX_EXCERPT_LINE_CHARS)
                    ));
                }
            }
        }
        Err(_) => {
            badges.push(format_bytes_tr(size_bytes));
            lines.push("ODS üst-verisi okunamadı.".to_string());
        }
    }
}

fn inspect_pdf(
    path: &Path,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    let Ok(mut file) = File::open(path) else {
        badges.push("PDF".to_string());
        badges.push(format_bytes_tr(size_bytes));
        lines.push("PDF dosyası açılamadı.".to_string());
        return;
    };

    let mut head = vec![0u8; MAX_PDF_WINDOW_BYTES.min(size_bytes as usize)];
    let head_read = file.read(&mut head).unwrap_or(0);
    head.truncate(head_read);

    let mut tail = Vec::new();
    let scanned_full = size_bytes <= MAX_PDF_WINDOW_BYTES as u64;
    if !scanned_full {
        let tail_len = MAX_PDF_WINDOW_BYTES.min((size_bytes as usize).saturating_sub(head_read));
        if tail_len > 0 && file.seek(SeekFrom::End(-(tail_len as i64))).is_ok() {
            tail.resize(tail_len, 0);
            let n = file.read(&mut tail).unwrap_or(0);
            tail.truncate(n);
        }
    }

    let version = extract_pdf_version(&head);
    if version.is_none() {
        badges.push("Bozuk / Geçersiz PDF".to_string());
        badges.push(format_bytes_tr(size_bytes));
        if size_bytes == 0 {
            lines.push("PDF dosyası boş (0 B).".to_string());
        } else {
            lines.push("Geçerli '%PDF-' başlığı bulunamadı (dosya bozuk veya desteklenmeyen biçimde).".to_string());
        }
        return;
    }
    if let Some(ref ver) = version {
        badges.push(format!("PDF {}", ver));
    }

    let pages_count_hint = extract_pdf_pages_count(&head)
        .into_iter()
        .chain(extract_pdf_pages_count(&tail))
        .max();
    let approx_pages = if let Some(verified_pages) = pages_count_hint {
        verified_pages
    } else {
        count_pdf_page_objects(&head) + count_pdf_page_objects(&tail)
    };

    if approx_pages > 0 {
        let prefix = if scanned_full || pages_count_hint.is_some() {
            ""
        } else {
            "~"
        };
        badges.push(format!("{}{} Sayfa", prefix, approx_pages));
    }
    badges.push(format_bytes_tr(size_bytes));

    let title = extract_pdf_title(&head).or_else(|| extract_pdf_title(&tail));
    if let Some(t) = title {
        lines.push(format!(
            "Başlık: {}",
            clip_line(&t, MAX_EXCERPT_LINE_CHARS)
        ));
    }
    if let Some(ver) = version {
        lines.push(format!("Biçim: PDF {}", ver));
    }
    if approx_pages > 0 {
        lines.push(format!("Tahmini sayfa sayısı: {}", approx_pages));
    } else {
        lines.push("Sayfa sayısı hızlı taramada tespit edilemedi (sıkıştırılmış nesne akışı).".to_string());
    }
    lines.push("AnvilPress ile tam görünüm, imza, kırpma ve dönüştürme hazır.".to_string());
}

fn inspect_text_like(
    path: &Path,
    ext: &str,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    let badge_ext = match ext {
        "markdown" => "MD".to_string(),
        other => other.to_ascii_uppercase(),
    };
    badges.push(badge_ext);

    let Ok(file) = File::open(path) else {
        badges.push(format_bytes_tr(size_bytes));
        lines.push("Dosya içeriği okunamadı.".to_string());
        return;
    };

    let mut buf = Vec::new();
    let read_res = file.take(MAX_TEXT_READ_BYTES).read_to_end(&mut buf);
    if read_res.is_err() {
        badges.push(format_bytes_tr(size_bytes));
        lines.push("Dosya içeriği okunamadı.".to_string());
        return;
    }
    let truncated = size_bytes > MAX_TEXT_READ_BYTES;
    let is_utf16_le = buf.len() >= 2 && buf[0] == 0xFF && buf[1] == 0xFE;
    let is_utf16_be = buf.len() >= 2 && buf[0] == 0xFE && buf[1] == 0xFF;
    if !is_utf16_le && !is_utf16_be && buf.iter().take(4096).any(|&b| b == 0) {
        badges.push("İkili İçerik".to_string());
        badges.push(format_bytes_tr(size_bytes));
        lines.push("İkili (binary) veri tespit edildi — metin önizlemesi güvenlik için atlandı.".to_string());
        return;
    }
    let decoded_owned: String;
    let raw_text: &str = if is_utf16_le {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        decoded_owned = String::from_utf16_lossy(&u16s);
        &decoded_owned
    } else if is_utf16_be {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        decoded_owned = String::from_utf16_lossy(&u16s);
        &decoded_owned
    } else {
        decoded_owned = String::from_utf8_lossy(&buf).into_owned();
        &decoded_owned
    };
    let cleaned = raw_text.trim_start_matches('\u{FEFF}');

    if ext == "rtf" {
        let plain = strip_basic_rtf(cleaned);
        let all_lines: Vec<&str> = plain
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let count_lbl = if truncated {
            format!("{}+ Satır", all_lines.len())
        } else {
            format!("{} Satır", all_lines.len())
        };
        badges.push(count_lbl);
        badges.push(format_bytes_tr(size_bytes));
        if all_lines.is_empty() {
            lines.push("RTF dosyasında düz metin alıntısı bulunamadı.".to_string());
        } else {
            for l in all_lines.into_iter().take(MAX_EXCERPT_LINES) {
                lines.push(clip_line(l, MAX_EXCERPT_LINE_CHARS));
            }
        }
        return;
    }

    let line_count = cleaned.lines().count();
    badges.push(if truncated {
        format!("{}+ Satır", line_count)
    } else {
        format!("{} Satır", line_count)
    });

    if matches!(ext, "csv" | "tsv") {
        if let Some(first) = cleaned.lines().find(|l| !l.trim().is_empty()) {
            let delim = if ext == "tsv" || first.contains('\t') {
                '\t'
            } else if first.matches(';').count() > first.matches(',').count() {
                ';'
            } else {
                ','
            };
            let cols = first.split(delim).count();
            if cols > 0 {
                badges.push(format!("{} Sütun", cols));
            }
        }
    }
    badges.push(format_bytes_tr(size_bytes));

    for l in cleaned
        .lines()
        .skip_while(|l| l.trim().is_empty())
        .take(MAX_EXCERPT_LINES)
    {
        let t = l.trim_end();
        lines.push(clip_line(t, MAX_EXCERPT_LINE_CHARS));
    }
    if lines.is_empty() {
        lines.push("(Boş metin dosyası)".to_string());
    }
}

fn inspect_image_header(
    path: &Path,
    ext: &str,
    size_bytes: u64,
    badges: &mut Vec<String>,
    lines: &mut Vec<String>,
) {
    let badge = if ext == "jpeg" {
        "JPG".to_string()
    } else {
        ext.to_ascii_uppercase()
    };
    badges.push(badge);

    let Ok(file) = File::open(path) else {
        badges.push(format_bytes_tr(size_bytes));
        lines.push("Görsel dosyası açılamadı.".to_string());
        return;
    };
    let mut buf = Vec::new();
    if file
        .take(MAX_IMAGE_HEADER_BYTES)
        .read_to_end(&mut buf)
        .is_err()
    {
        badges.push(format_bytes_tr(size_bytes));
        lines.push("Görsel başlığı okunamadı.".to_string());
        return;
    }

    if let Some((w, h, fmt_name)) = parse_image_dimensions_from_header(&buf) {
        badges.push(format!("{} × {} px", w, h));
        badges.push(format_bytes_tr(size_bytes));
        let mp = (w as f64 * h as f64) / 1_000_000.0;
        lines.push(format!("Biçim: {} görsel dosyası", fmt_name));
        if mp >= 0.1 {
            lines.push(format!("Çözünürlük: {} × {} piksel ({:.1} MP)", w, h, mp));
        } else {
            lines.push(format!("Çözünürlük: {} × {} piksel", w, h));
        }
        lines.push("Tam çözünürlük bellek tüketmeden başlık üzerinden doğrulandı.".to_string());
    } else {
        badges.push(format_bytes_tr(size_bytes));
        lines.push("Görsel boyut bilgisi başlıkta bulunamadı (bozuk veya eksik dosya).".to_string());
    }
}

/// Tam piksel çözmesi (decompression bomb) yapmadan en fazla 64 KB başlık baytından
/// PNG / JPEG / GIF / BMP / WebP piksel boyutlarını çıkarır.
pub(crate) fn parse_image_dimensions_from_header(bytes: &[u8]) -> Option<(u32, u32, &'static str)> {
    // PNG: 8-byte imza + IHDR chunk (width @ 16..20, height @ 20..24)
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return Some((w, h, "PNG"));
        }
    }
    // GIF87a / GIF89a: width @ 6..8, height @ 8..10 (LE)
    if bytes.len() >= 10 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        if w > 0 && h > 0 {
            return Some((w, h, "GIF"));
        }
    }
    // BMP: "BM" + DIB başlık boyutu (12 = OS/2 BITMAPCOREHEADER 16-bit u16; >=40 = BITMAPINFOHEADER 32-bit i32)
    if bytes.len() >= 22 && &bytes[0..2] == b"BM" {
        let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
        if dib_size == 12 {
            let w = u16::from_le_bytes([bytes[18], bytes[19]]) as u32;
            let h = u16::from_le_bytes([bytes[20], bytes[21]]) as u32;
            if w > 0 && h > 0 {
                return Some((w, h, "BMP"));
            }
        } else if dib_size >= 40 && bytes.len() >= 26 {
            let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
            let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
            if w > 0 && h > 0 {
                return Some((w, h, "BMP"));
            }
        }
    }
    // WebP: RIFF....WEBP + VP8 / VP8L / VP8X
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        if &bytes[12..16] == b"VP8X" && bytes.len() >= 30 {
            let w = 1 + (bytes[24] as u32 | ((bytes[25] as u32) << 8) | ((bytes[26] as u32) << 16));
            let h = 1 + (bytes[27] as u32 | ((bytes[28] as u32) << 8) | ((bytes[29] as u32) << 16));
            return Some((w, h, "WebP"));
        }
        if &bytes[12..16] == b"VP8 " && bytes.len() >= 30 && &bytes[23..26] == b"\x9d\x01\x2a" {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            if w > 0 && h > 0 {
                return Some((w, h, "WebP"));
            }
        }
        if &bytes[12..16] == b"VP8L" && bytes.len() >= 25 && bytes[20] == 0x2F {
            let b0 = bytes[21] as u32;
            let b1 = bytes[22] as u32;
            let b2 = bytes[23] as u32;
            let b3 = bytes[24] as u32;
            let w = 1 + (b0 | ((b1 & 0x3F) << 8));
            let h = 1 + (((b1 & 0xC0) >> 6) | (b2 << 2) | ((b3 & 0x0F) << 10));
            return Some((w, h, "WebP"));
        }
    }
    // JPEG: SOI (FF D8) ardından SOF0..SOF3 / SOF5..SOF7 / SOF9..SOF11 / SOF13..SOF15 işaretçisi
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 4 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
            );
            if is_sof && seg_len >= 7 && i + 7 <= bytes.len() {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h, "JPEG"));
                }
            }
            if i + seg_len > bytes.len() {
                break;
            }
            i += seg_len;
        }
    }
    None
}

fn read_zip_entry_capped(
    zip_path: &Path,
    target_name: &str,
    max_bytes: u64,
) -> Result<(String, bool), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;
    if archive.len() > MAX_PREVIEW_ZIP_ENTRIES {
        return Err(format!(
            "Arşiv güvenlik sınırından fazla girdi içeriyor ({}).",
            archive.len()
        ));
    }

    let matched_idx = archive
        .file_names()
        .enumerate()
        .find(|(_, name)| name.replace('\\', "/").eq_ignore_ascii_case(target_name))
        .map(|(i, _)| i);
    let idx = matched_idx.ok_or_else(|| format!("Arşiv girdisi bulunamadı: {}", target_name))?;
    let entry = archive.by_index(idx).map_err(|e| e.to_string())?;
    if entry.is_symlink() {
        return Err("Sembolik bağlantı içeren arşiv girdisi reddedildi.".to_string());
    }
    let mut buf = Vec::with_capacity((entry.size().min(max_bytes) as usize).saturating_add(1));
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    let truncated = (buf.len() as u64) > max_bytes;
    if truncated {
        buf.truncate(max_bytes as usize);
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

fn extract_xlsx_sheet_names(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    let mut iter = 0usize;
    while let Some(lt) = rest.find('<') {
        iter += 1;
        if iter > MAX_PREVIEW_XML_ITER || out.len() >= MAX_PREVIEW_SHEETS {
            break;
        }
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];

        let tag_trim = tag.trim_start();
        let tag_name = tag_trim
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let local = tag_name.rsplit(':').next().unwrap_or(tag_name);
        if local == "sheet" {
            if let Some(name) = extract_xml_attr(tag_trim, "name") {
                let decoded = decode_xml_entities(&name).trim().to_string();
                if !decoded.is_empty() {
                    out.push(decoded);
                }
            }
        }
    }
    out
}

fn extract_ods_sheet_names(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    let mut iter = 0usize;
    while let Some(lt) = rest.find('<') {
        iter += 1;
        if iter > MAX_PREVIEW_XML_ITER || out.len() >= MAX_PREVIEW_SHEETS {
            break;
        }
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];

        let tag_trim = tag.trim_start();
        let tag_name = tag_trim
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if tag_name == "table:table" {
            if let Some(name) = extract_xml_attr(tag_trim, "table:name")
                .or_else(|| extract_xml_attr(tag_trim, "name"))
            {
                let decoded = decode_xml_entities(&name).trim().to_string();
                if !decoded.is_empty() {
                    out.push(decoded);
                }
            }
        }
    }
    out
}

fn extract_docx_paragraphs(xml: &str) -> (usize, Vec<String>) {
    let mut para_count = 0usize;
    let mut snippets = Vec::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();

    while pos < bytes.len() {
        let Some(rel_start) = xml[pos..].find("<w:p") else {
            break;
        };
        let start = pos + rel_start;
        let after = start + 4;
        if after >= bytes.len() {
            break;
        }
        let next_b = bytes[after];
        // `<w:pPr>` veya `<w:pStyle>` etiketlerini atla; yalnızca `<w:p>` veya `<w:p ...>`
        if next_b != b'>' && next_b != b' ' && next_b != b'\t' && next_b != b'\n' && next_b != b'\r' && next_b != b'/' {
            pos = after;
            continue;
        }
        let Some(open_end_rel) = xml[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        if xml[start..open_end].trim_end().ends_with('/') {
            // Kendinden kapalı boş `<w:p/>`
            para_count += 1;
            pos = open_end + 1;
            continue;
        }
        para_count += 1;
        let body_start = open_end + 1;
        let Some(close_rel) = xml[body_start..].find("</w:p>") else {
            break;
        };
        let body_end = body_start + close_rel;
        if snippets.len() < MAX_EXCERPT_LINES {
            let text = collect_docx_text_runs(&xml[body_start..body_end]);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                snippets.push(trimmed.to_string());
            }
        }
        pos = body_end + 6;
    }

    (para_count, snippets)
}

fn collect_docx_text_runs(para_xml: &str) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    let bytes = para_xml.as_bytes();
    while pos < bytes.len() {
        let Some(rel) = para_xml[pos..].find("<w:t") else {
            break;
        };
        let start = pos + rel;
        let after = start + 4;
        if after >= bytes.len() {
            break;
        }
        let next_b = bytes[after];
        if next_b != b'>'
            && next_b != b' '
            && next_b != b'\t'
            && next_b != b'\n'
            && next_b != b'\r'
            && next_b != b'/'
        {
            pos = after;
            continue;
        }
        let Some(gt_rel) = para_xml[start..].find('>') else {
            break;
        };
        let text_start = start + gt_rel + 1;
        if para_xml[start..start + gt_rel].trim_end().ends_with('/') {
            pos = text_start;
            continue;
        }
        let Some(close_rel) = para_xml[text_start..].find("</w:t>") else {
            break;
        };
        let chunk = &para_xml[text_start..text_start + close_rel];
        out.push_str(&decode_xml_entities(chunk));
        pos = text_start + close_rel + 6;
    }
    out
}

fn extract_odt_paragraphs(xml: &str) -> (usize, Vec<String>) {
    let mut para_count = 0usize;
    let mut snippets = Vec::new();
    let mut pos = 0usize;

    while pos < xml.len() {
        let next_p = xml[pos..].find("<text:p").map(|i| (pos + i, "</text:p>", 7usize));
        let next_h = xml[pos..].find("<text:h").map(|i| (pos + i, "</text:h>", 7usize));
        let chosen = match (next_p, next_h) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some((start, close_tag, tag_len)) = chosen else {
            break;
        };
        let after = start + tag_len;
        if after >= xml.len() {
            break;
        }
        let next_b = xml.as_bytes()[after];
        if next_b != b'>' && next_b != b' ' && next_b != b'\t' && next_b != b'\n' && next_b != b'\r' && next_b != b'/' {
            pos = after;
            continue;
        }
        let Some(open_end_rel) = xml[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel;
        if xml[start..open_end].trim_end().ends_with('/') {
            para_count += 1;
            pos = open_end + 1;
            continue;
        }
        para_count += 1;
        let body_start = open_end + 1;
        let Some(close_rel) = xml[body_start..].find(close_tag) else {
            break;
        };
        let body_end = body_start + close_rel;
        if snippets.len() < MAX_EXCERPT_LINES {
            let plain = strip_xml_tags(&xml[body_start..body_end]);
            let decoded = decode_xml_entities(&plain);
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                snippets.push(trimmed.to_string());
            }
        }
        pos = body_end + close_tag.len();
    }

    (para_count, snippets)
}

fn extract_xml_attr(tag: &str, attr_name: &str) -> Option<String> {
    let mut search = tag;
    while let Some(idx) = search.find(attr_name) {
        let before_ok = idx == 0
            || search[..idx]
                .chars()
                .last()
                .map(|c| c.is_ascii_whitespace())
                .unwrap_or(false);
        let after = &search[idx + attr_name.len()..];
        if before_ok {
            let trimmed = after.trim_start();
            if let Some(after_eq) = trimmed.strip_prefix('=') {
                let val_start = after_eq.trim_start();
                let quote = val_start.chars().next()?;
                if quote == '"' || quote == '\'' {
                    let inner = &val_start[1..];
                    if let Some(end_q) = inner.find(quote) {
                        return Some(inner[..end_q].to_string());
                    }
                }
            }
        }
        search = &search[idx + attr_name.len()..];
    }
    None
}

fn strip_xml_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

pub(crate) fn decode_xml_entities(s: &str) -> String {
    const MAX_ENTITY_LEN: usize = 12;
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let search_limit = after
            .char_indices()
            .nth(MAX_ENTITY_LEN + 1)
            .map(|(i, _)| i)
            .unwrap_or(after.len());
        let window = &after[..search_limit];
        let valid_semi = window.find(';').filter(|&semi| {
            semi > 0
                && !window[..semi]
                    .chars()
                    .any(|c| c == '&' || c.is_whitespace())
        });
        if let Some(semi) = valid_semi {
            let entity = &after[..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    if let Ok(cp) = u32::from_str_radix(&entity[2..], 16) {
                        if let Some(c) = char::from_u32(cp) {
                            out.push(c);
                        }
                    } else {
                        out.push('&');
                        out.push_str(entity);
                        out.push(';');
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Ok(cp) = entity[1..].parse::<u32>() {
                        if let Some(c) = char::from_u32(cp) {
                            out.push(c);
                        }
                    } else {
                        out.push('&');
                        out.push_str(entity);
                        out.push(';');
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn extract_pdf_version(bytes: &[u8]) -> Option<String> {
    let header_window = &bytes[..bytes.len().min(64)];
    let pos = find_subslice(header_window, b"%PDF-")?;
    let start = pos + 5;
    let ver_bytes: Vec<u8> = header_window[start..]
        .iter()
        .copied()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .take(8)
        .collect();
    if ver_bytes.is_empty() {
        None
    } else {
        String::from_utf8(ver_bytes).ok()
    }
}

fn count_pdf_page_objects(bytes: &[u8]) -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    let needle = b"/Type";
    while i + needle.len() < bytes.len() {
        let Some(rel) = find_subslice(&bytes[i..], needle) else {
            break;
        };
        let mut p = i + rel + needle.len();
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if bytes[p..].starts_with(b"/Page") {
            let after_page = p + 5;
            let boundary_ok = after_page >= bytes.len()
                || !bytes[after_page].is_ascii_alphanumeric();
            if boundary_ok {
                count += 1;
            }
        }
        i = p.max(i + rel + 1);
    }
    count
}

pub(crate) fn extract_pdf_pages_count(bytes: &[u8]) -> Option<usize> {
    let mut max_count: Option<usize> = None;
    let mut i = 0usize;
    let type_needle = b"/Type";

    while i + type_needle.len() < bytes.len() {
        let Some(rel) = find_subslice(&bytes[i..], type_needle) else {
            break;
        };
        let type_pos = i + rel;
        let mut p = type_pos + type_needle.len();
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if bytes[p..].starts_with(b"/Pages") {
            let after_pages = p + 6;
            let boundary_ok =
                after_pages >= bytes.len() || !bytes[after_pages].is_ascii_alphanumeric();
            if boundary_ok {
                if let Some((dict_start, dict_end)) = find_enclosing_pdf_dict(bytes, type_pos) {
                    if let Some(cnt) = extract_top_level_count_in_dict(&bytes[dict_start..dict_end])
                    {
                        max_count = Some(max_count.map_or(cnt, |m| m.max(cnt)));
                    }
                }
            }
        }
        i = p.max(type_pos + 1);
    }
    max_count
}

fn find_enclosing_pdf_dict(bytes: &[u8], anchor: usize) -> Option<(usize, usize)> {
    const MAX_SCAN: usize = 8192;
    let min_back = anchor.saturating_sub(MAX_SCAN);
    let mut nested = 0usize;
    let mut dict_start: Option<usize> = None;
    let mut b = anchor;
    while b >= min_back + 2 {
        if bytes[b - 2] == b'>' && bytes[b - 1] == b'>' {
            nested += 1;
            b -= 2;
        } else if bytes[b - 2] == b'<' && bytes[b - 1] == b'<' {
            if nested == 0 {
                dict_start = Some(b);
                break;
            }
            nested -= 1;
            b -= 2;
        } else {
            b -= 1;
        }
    }
    let start = dict_start?;

    let max_fwd = (anchor + MAX_SCAN).min(bytes.len());
    let mut nested_fwd = 0usize;
    let mut f = anchor;
    while f + 1 < max_fwd {
        if bytes[f] == b'<' && bytes[f + 1] == b'<' {
            nested_fwd += 1;
            f += 2;
        } else if bytes[f] == b'>' && bytes[f + 1] == b'>' {
            if nested_fwd == 0 {
                return Some((start, f));
            }
            nested_fwd -= 1;
            f += 2;
        } else {
            f += 1;
        }
    }
    None
}

fn extract_top_level_count_in_dict(dict_body: &[u8]) -> Option<usize> {
    let mut i = 0usize;
    let mut nested = 0usize;
    while i < dict_body.len() {
        if i + 1 < dict_body.len() && dict_body[i] == b'<' && dict_body[i + 1] == b'<' {
            nested += 1;
            i += 2;
            continue;
        }
        if i + 1 < dict_body.len() && dict_body[i] == b'>' && dict_body[i + 1] == b'>' {
            nested = nested.saturating_sub(1);
            i += 2;
            continue;
        }
        if nested == 0 && dict_body[i..].starts_with(b"/Count") {
            let mut p = i + 6;
            if p < dict_body.len() && dict_body[p].is_ascii_whitespace() {
                while p < dict_body.len() && dict_body[p].is_ascii_whitespace() {
                    p += 1;
                }
                let num_start = p;
                while p < dict_body.len() && dict_body[p].is_ascii_digit() {
                    p += 1;
                }
                if p > num_start {
                    if let Ok(s) = std::str::from_utf8(&dict_body[num_start..p]) {
                        if let Ok(val) = s.parse::<usize>() {
                            if val > 0 && val <= 100_000 {
                                return Some(val);
                            }
                        }
                    }
                }
            }
            i = p;
            continue;
        }
        i += 1;
    }
    None
}

pub(crate) fn extract_pdf_title(bytes: &[u8]) -> Option<String> {
    let needle = b"/Title";
    let mut i = 0usize;
    while i + needle.len() < bytes.len() {
        let rel = find_subslice(&bytes[i..], needle)?;
        let mut p = i + rel + needle.len();
        while p < bytes.len() && bytes[p].is_ascii_whitespace() {
            p += 1;
        }
        if p >= bytes.len() {
            return None;
        }
        if bytes[p] == b'(' {
            p += 1;
            let mut raw = Vec::new();
            let mut depth = 1usize;
            while p < bytes.len() && raw.len() < 512 {
                let b = bytes[p];
                if b == b'\\' && p + 1 < bytes.len() {
                    let next = bytes[p + 1];
                    match next {
                        b'n' => {
                            raw.push(b'\n');
                            p += 2;
                        }
                        b'r' => {
                            raw.push(b'\r');
                            p += 2;
                        }
                        b't' => {
                            raw.push(b'\t');
                            p += 2;
                        }
                        b'b' => {
                            raw.push(0x08);
                            p += 2;
                        }
                        b'f' => {
                            raw.push(0x0C);
                            p += 2;
                        }
                        b'\r' => {
                            p += if p + 2 < bytes.len() && bytes[p + 2] == b'\n' {
                                3
                            } else {
                                2
                            };
                        }
                        b'\n' => {
                            p += 2;
                        }
                        b'0'..=b'7' => {
                            let mut val: u16 = (next - b'0') as u16;
                            let mut consumed = 2usize;
                            while consumed < 4 && p + consumed < bytes.len() {
                                let d = bytes[p + consumed];
                                if (b'0'..=b'7').contains(&d) {
                                    val = (val << 3) | ((d - b'0') as u16);
                                    consumed += 1;
                                } else {
                                    break;
                                }
                            }
                            raw.push((val & 0xFF) as u8);
                            p += consumed;
                        }
                        b'(' | b')' | b'\\' => {
                            raw.push(next);
                            p += 2;
                        }
                        _ => {
                            raw.push(next);
                            p += 2;
                        }
                    }
                    continue;
                }
                if b == b'(' {
                    depth += 1;
                    raw.push(b);
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    raw.push(b);
                } else {
                    raw.push(b);
                }
                p += 1;
            }
            let decoded = decode_pdf_string_bytes(&raw);
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        } else if bytes[p] == b'<' && (p + 1 >= bytes.len() || bytes[p + 1] != b'<') {
            p += 1;
            let start = p;
            while p < bytes.len() && bytes[p] != b'>' && p - start < 1024 {
                p += 1;
            }
            let hex_digits: Vec<u8> = bytes[start..p]
                .iter()
                .copied()
                .filter(|b| b.is_ascii_hexdigit())
                .collect();
            let mut raw = Vec::with_capacity(hex_digits.len() / 2);
            for pair in hex_digits.chunks(2) {
                let hi = hex_val(pair[0]);
                let lo = if pair.len() == 2 { hex_val(pair[1]) } else { 0 };
                raw.push((hi << 4) | lo);
            }
            let decoded = decode_pdf_string_bytes(&raw);
            let trimmed = decoded.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        i = p.max(i + rel + 1);
    }
    None
}

fn decode_pdf_doc_encoding_byte(b: u8) -> Option<char> {
    match b {
        0x00..=0x17 | 0x20..=0x7E => Some(b as char),
        0x18 => Some('\u{02D8}'),
        0x19 => Some('\u{02C7}'),
        0x1A => Some('\u{02C6}'),
        0x1B => Some('\u{02D9}'),
        0x1C => Some('\u{02DD}'),
        0x1D => Some('\u{02DB}'),
        0x1E => Some('\u{02DA}'),
        0x1F => Some('\u{02DC}'),
        0x7F | 0x9F => None,
        0x80 => Some('\u{2022}'),
        0x81 => Some('\u{2020}'),
        0x82 => Some('\u{2021}'),
        0x83 => Some('\u{2026}'),
        0x84 => Some('\u{2014}'),
        0x85 => Some('\u{2013}'),
        0x86 => Some('\u{0192}'),
        0x87 => Some('\u{2044}'),
        0x88 => Some('\u{2039}'),
        0x89 => Some('\u{203A}'),
        0x8A => Some('\u{2212}'),
        0x8B => Some('\u{2030}'),
        0x8C => Some('\u{201E}'),
        0x8D => Some('\u{201C}'),
        0x8E => Some('\u{201D}'),
        0x8F => Some('\u{2018}'),
        0x90 => Some('\u{2019}'),
        0x91 => Some('\u{201A}'),
        0x92 => Some('\u{2122}'),
        0x93 => Some('\u{FB01}'),
        0x94 => Some('\u{FB02}'),
        0x95 => Some('\u{0141}'),
        0x96 => Some('\u{0152}'),
        0x97 => Some('\u{0160}'),
        0x98 => Some('\u{0178}'),
        0x99 => Some('\u{017D}'),
        0x9A => Some('\u{0131}'),
        0x9B => Some('\u{0142}'),
        0x9C => Some('\u{0153}'),
        0x9D => Some('\u{0161}'),
        0x9E => Some('\u{017E}'),
        0xA0 => Some('\u{20AC}'),
        0xAD => None,
        0xA1..=0xFF => char::from_u32(b as u32),
    }
}

fn decode_pdf_string_bytes(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let u16s: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if raw.len() >= 3 && raw[0] == 0xEF && raw[1] == 0xBB && raw[2] == 0xBF {
        return String::from_utf8_lossy(&raw[3..]).into_owned();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    raw.iter()
        .filter_map(|&b| decode_pdf_doc_encoding_byte(b))
        .collect()
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_windows_1254_byte(b: u8) -> Option<char> {
    match b {
        0x20..=0x7E => Some(b as char),
        0x80 => Some('\u{20AC}'),
        0x82 => Some('\u{201A}'),
        0x83 => Some('\u{0192}'),
        0x84 => Some('\u{201E}'),
        0x85 => Some('\u{2026}'),
        0x86 => Some('\u{2020}'),
        0x87 => Some('\u{2021}'),
        0x88 => Some('\u{02C6}'),
        0x89 => Some('\u{2030}'),
        0x8A => Some('\u{0160}'),
        0x8B => Some('\u{2039}'),
        0x8C => Some('\u{0152}'),
        0x91 => Some('\u{2018}'),
        0x92 => Some('\u{2019}'),
        0x93 => Some('\u{201C}'),
        0x94 => Some('\u{201D}'),
        0x95 => Some('\u{2022}'),
        0x96 => Some('\u{2013}'),
        0x97 => Some('\u{2014}'),
        0x98 => Some('\u{02DC}'),
        0x99 => Some('\u{2122}'),
        0x9A => Some('\u{0161}'),
        0x9B => Some('\u{203A}'),
        0x9C => Some('\u{0153}'),
        0x9F => Some('\u{0178}'),
        0xD0 => Some('\u{011E}'), // Ğ
        0xDD => Some('\u{0130}'), // İ
        0xDE => Some('\u{015E}'), // Ş
        0xF0 => Some('\u{011F}'), // ğ
        0xFD => Some('\u{0131}'), // ı
        0xFE => Some('\u{015F}'), // ş
        0xA0..=0xFF => char::from_u32(b as u32),
        _ => None,
    }
}

pub(crate) fn strip_basic_rtf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut skip_group_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut uc_skip: usize = 1;
    let mut uc_stack: Vec<usize> = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'{' => {
                depth += 1;
                uc_stack.push(uc_skip);
                // Üst veri ve gömülü ikili gruplarını (fonttbl, colortbl, stylesheet, pict, object, info, listtable) atla
                if skip_group_depth.is_none() {
                    let peek = &bytes[i + 1..bytes.len().min(i + 24)];
                    if peek.starts_with(b"\\fonttbl")
                        || peek.starts_with(b"\\colortbl")
                        || peek.starts_with(b"\\stylesheet")
                        || peek.starts_with(b"\\pict")
                        || peek.starts_with(b"\\object")
                        || peek.starts_with(b"\\info")
                        || peek.starts_with(b"\\listtable")
                        || peek.starts_with(b"\\listoverridetable")
                        || peek.starts_with(b"\\*\\")
                    {
                        skip_group_depth = Some(depth);
                    }
                }
                i += 1;
            }
            b'}' => {
                if skip_group_depth == Some(depth) {
                    skip_group_depth = None;
                }
                depth = depth.saturating_sub(1);
                if let Some(prev_uc) = uc_stack.pop() {
                    uc_skip = prev_uc;
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                let next = bytes[i];
                if next == b'\\' || next == b'{' || next == b'}' {
                    if skip_group_depth.is_none() {
                        out.push(next as char);
                    }
                    i += 1;
                } else if next == b'\''
                    && i + 2 < bytes.len()
                    && bytes[i + 1].is_ascii_hexdigit()
                    && bytes[i + 2].is_ascii_hexdigit()
                {
                    let val = (hex_val(bytes[i + 1]) << 4) | hex_val(bytes[i + 2]);
                    if skip_group_depth.is_none() {
                        if let Some(ch) = decode_windows_1254_byte(val) {
                            out.push(ch);
                        }
                    }
                    i += 3;
                } else if next.is_ascii_alphabetic() {
                    let word_start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &input[word_start..i];
                    let num_start = i;
                    let mut num_opt: Option<i32> = None;
                    if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                        if bytes[i] == b'-' {
                            i += 1;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                        num_opt = input[num_start..i].parse::<i32>().ok();
                    }
                    if i < bytes.len() && bytes[i] == b' ' {
                        i += 1;
                    }
                    if word == "uc" {
                        if let Some(n) = num_opt {
                            if n >= 0 {
                                uc_skip = (n as usize).min(8);
                            }
                        }
                    } else if word == "u" {
                        if let Some(n) = num_opt {
                            let code_unit = if n < 0 {
                                (n + 65_536) as u32
                            } else {
                                n as u32
                            };
                            if skip_group_depth.is_none() {
                                if let Some(ch) = char::from_u32(code_unit) {
                                    out.push(ch);
                                }
                            }
                            // RTF `\uN` ardından gelen `\ucN` yedek karakterini atla
                            for _ in 0..uc_skip {
                                if i >= bytes.len() || bytes[i] == b'{' || bytes[i] == b'}' {
                                    break;
                                }
                                if bytes[i] == b'\\'
                                    && i + 3 < bytes.len()
                                    && bytes[i + 1] == b'\''
                                    && bytes[i + 2].is_ascii_hexdigit()
                                    && bytes[i + 3].is_ascii_hexdigit()
                                {
                                    i += 4;
                                } else if let Some(ch) = input[i..].chars().next() {
                                    i += ch.len_utf8();
                                } else {
                                    i += 1;
                                }
                            }
                        }
                    } else if skip_group_depth.is_none() {
                        if word == "par" || word == "line" {
                            out.push('\n');
                        } else if word == "tab" {
                            out.push('\t');
                        }
                    }
                } else {
                    i += input[i..].chars().next().map_or(1, char::len_utf8);
                }
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            _ => {
                if let Some(ch) = input[i..].chars().next() {
                    if skip_group_depth.is_none() {
                        out.push(ch);
                    }
                    i += ch.len_utf8();
                } else {
                    i += 1;
                }
            }
        }
    }
    out
}

fn clip_line(s: &str, max_chars: usize) -> String {
    let single_line = s.replace(['\r', '\n', '\t'], " ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

/// Değiştirilme zamanını harici tarih crate'i olmadan okunaklı Türkçe etikete çevirir.
fn format_modified_time(time: Option<SystemTime>) -> String {
    let Some(t) = time else {
        return "Bilinmiyor".to_string();
    };
    let Ok(dur) = t.duration_since(UNIX_EPOCH) else {
        return "Bilinmiyor".to_string();
    };
    let secs = dur.as_secs();
    if let Ok(now_dur) = SystemTime::now().duration_since(UNIX_EPOCH) {
        let now_secs = now_dur.as_secs();
        if now_secs >= secs {
            let diff = now_secs - secs;
            if diff < 60 {
                return "Az önce".to_string();
            } else if diff < 3600 {
                return format!("{} dk önce", diff / 60);
            } else if diff < 86_400 {
                return format!("{} sa önce", diff / 3600);
            }
        }
    }
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{:02}.{:02}.{:04} {:02}:{:02}", day, month, year, hour, min)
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
