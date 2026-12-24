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
/// PDF başlangıç ve son blok tarama penceresi (en fazla 2 × 256 KB).
const MAX_PDF_WINDOW_BYTES: usize = 256 * 1024;
/// Metin / CSV / Markdown / RTF dosyaları için üst okuma sınırı.
const MAX_TEXT_READ_BYTES: u64 = 256 * 1024;
/// Önizleme panelinde gösterilecek maksimum alıntı satır sayısı.
const MAX_EXCERPT_LINES: usize = 8;
/// Tek bir önizleme satırının maksimum karakter uzunluğu.
const MAX_EXCERPT_LINE_CHARS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePreviewInfo {
    pub path: PathBuf,
    pub file_name: String,
    pub extension: String,
    pub size_bytes: u64,
    pub modified_label: String,
    pub target_app: Option<AppId>,
    pub summary_badges: Vec<String>,
    pub excerpt_lines: Vec<String>,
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
        Ok((xml, _)) => {
            let sheets = extract_ods_sheet_names(&xml);
            badges.push(format!("{} Sayfa", sheets.len()));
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
    if let Some(ref ver) = version {
        badges.push(format!("PDF {}", ver));
    } else {
        badges.push("PDF".to_string());
    }

    let direct_pages = count_pdf_page_objects(&head) + count_pdf_page_objects(&tail);
    let pages_count_hint = extract_pdf_pages_count(&head)
        .into_iter()
        .chain(extract_pdf_pages_count(&tail))
        .max();
    let approx_pages = match (direct_pages, pages_count_hint) {
        (d, Some(h)) if !scanned_full || d == 0 => h.max(d),
        (d, Some(h)) => d.max(h),
        (d, None) => d,
    };

    if approx_pages > 0 {
        let prefix = if scanned_full { "" } else { "~" };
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
    let raw_text = String::from_utf8_lossy(&buf);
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

    for l in cleaned.lines().take(MAX_EXCERPT_LINES) {
        let t = l.trim_end();
        if !t.is_empty() || !lines.is_empty() {
            lines.push(clip_line(t, MAX_EXCERPT_LINE_CHARS));
        }
    }
    if lines.is_empty() {
        lines.push("(Boş metin dosyası)".to_string());
    }
}

fn read_zip_entry_capped(
    zip_path: &Path,
    target_name: &str,
    max_bytes: u64,
) -> Result<(String, bool), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;

    let matched_idx = (0..archive.len()).find(|&i| {
        archive
            .by_index(i)
            .ok()
            .map(|e| e.name().replace('\\', "/").eq_ignore_ascii_case(target_name))
            .unwrap_or(false)
    });
    let idx = matched_idx.ok_or_else(|| format!("Arşiv girdisi bulunamadı: {}", target_name))?;
    let entry = archive.by_index(idx).map_err(|e| e.to_string())?;
    let orig_size = entry.size();
    let mut buf = Vec::with_capacity((orig_size.min(max_bytes)) as usize);
    entry
        .take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok((
        String::from_utf8_lossy(&buf).into_owned(),
        orig_size > max_bytes,
    ))
}

fn extract_xlsx_sheet_names(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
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
    while let Some(lt) = rest.find('<') {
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
        if next_b != b'>' && next_b != b' ' && next_b != b'\t' && next_b != b'\n' && next_b != b'\r' {
            pos = after;
            continue;
        }
        let Some(gt_rel) = para_xml[start..].find('>') else {
            break;
        };
        let text_start = start + gt_rel + 1;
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

fn decode_xml_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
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
                    }
                }
                _ if entity.starts_with('#') => {
                    if let Ok(cp) = entity[1..].parse::<u32>() {
                        if let Some(c) = char::from_u32(cp) {
                            out.push(c);
                        }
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

fn extract_pdf_pages_count(bytes: &[u8]) -> Option<usize> {
    let mut max_count: Option<usize> = None;
    let mut i = 0usize;
    let needle = b"/Count";
    while i + needle.len() < bytes.len() {
        let Some(rel) = find_subslice(&bytes[i..], needle) else {
            break;
        };
        let mut p = i + rel + needle.len();
        if p < bytes.len() && bytes[p].is_ascii_whitespace() {
            while p < bytes.len() && bytes[p].is_ascii_whitespace() {
                p += 1;
            }
            let num_start = p;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if p > num_start {
                if let Ok(s) = std::str::from_utf8(&bytes[num_start..p]) {
                    if let Ok(val) = s.parse::<usize>() {
                        if val > 0 && val <= 100_000 {
                            max_count = Some(max_count.map_or(val, |m| m.max(val)));
                        }
                    }
                }
            }
        }
        i = p.max(i + rel + 1);
    }
    max_count
}

fn extract_pdf_title(bytes: &[u8]) -> Option<String> {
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
                        b'n' => raw.push(b'\n'),
                        b'r' => raw.push(b'\r'),
                        b't' => raw.push(b'\t'),
                        b'(' | b')' | b'\\' => raw.push(next),
                        _ => raw.push(next),
                    }
                    p += 2;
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

fn decode_pdf_string_bytes(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let u16s: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    String::from_utf8_lossy(raw).into_owned()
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

fn strip_basic_rtf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 2);
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut skip_group_depth: Option<usize> = None;
    let mut depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'{' => {
                depth += 1;
                // Üst veri gruplarını (fonttbl, colortbl, stylesheet, info) atla
                if skip_group_depth.is_none() {
                    let peek = &input[i + 1..input.len().min(i + 24)];
                    if peek.starts_with(r"\fonttbl")
                        || peek.starts_with(r"\colortbl")
                        || peek.starts_with(r"\stylesheet")
                        || peek.starts_with(r"\*\")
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
                } else if next == b'\'' && i + 2 < bytes.len() {
                    let val = (hex_val(bytes[i + 1]) << 4) | hex_val(bytes[i + 2]);
                    if skip_group_depth.is_none() && val >= 0x20 {
                        out.push(val as char);
                    }
                    i += 3;
                } else if next.is_ascii_alphabetic() {
                    let word_start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &input[word_start..i];
                    if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                        if bytes[i] == b'-' {
                            i += 1;
                        }
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                    if i < bytes.len() && bytes[i] == b' ' {
                        i += 1;
                    }
                    if skip_group_depth.is_none() {
                        if word == "par" || word == "line" {
                            out.push('\n');
                        } else if word == "tab" {
                            out.push('\t');
                        }
                    }
                } else {
                    i += 1;
                }
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            _ => {
                if skip_group_depth.is_none() {
                    if let Some(ch) = input[i..].chars().next() {
                        out.push(ch);
                        i += ch.len_utf8();
                        continue;
                    }
                }
                i += 1;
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
