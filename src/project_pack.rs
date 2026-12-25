//! Çalışma Alanı "Yeni Proje Paketi" Başlatıcı.
//!
//! Sabitlenen bir çalışma klasörü içinde güvenli yol ve üzerine yazma doğrulamasıyla
//! hazır Anvil proje iskeleti (`Bütçe.xlsx`, `Rapor.docx` ve `PDF Arşiv/` alt klasörü) üretir.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

pub const PACK_XLSX_NAME: &str = "Bütçe.xlsx";
pub const PACK_DOCX_NAME: &str = "Rapor.docx";
pub const PACK_PDF_SUBDIR: &str = "PDF Arşiv";
const MAX_PROJECT_NAME_CHARS: usize = 80;
static PACK_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPackReport {
    pub project_name: String,
    pub pack_dir: PathBuf,
    pub xlsx_path: PathBuf,
    pub docx_path: PathBuf,
    pub pdf_archive_dir: PathBuf,
}

fn is_symlink_or_reparse_point(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn is_windows_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end();
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Proje paketi klasör adını yol geçişi, Win32 ayrılmış aygıt adları ve geçersiz karakterlere karşı doğrular.
pub fn validate_project_pack_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Proje adı boş olamaz.".to_string());
    }
    if trimmed.chars().count() > MAX_PROJECT_NAME_CHARS {
        return Err(format!(
            "Proje adı en fazla {} karakter olabilir.",
            MAX_PROJECT_NAME_CHARS
        ));
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err("Proje adı '..' veya '.' yol geçişi içeremez.".to_string());
    }
    if trimmed.starts_with('.') {
        return Err("Proje adı nokta ('.') ile başlayamaz.".to_string());
    }
    if trimmed.ends_with('.') || trimmed.ends_with(' ') {
        return Err("Proje adı nokta veya boşluk ile bitemez.".to_string());
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
            )
    }) {
        return Err(
            "Proje adı yol ayırıcı (/, \\) veya geçersiz dosya adı karakteri içeremez.".to_string(),
        );
    }
    if is_windows_reserved_name(trimmed) {
        return Err("Proje adı Windows ayrılmış aygıt adı olamaz.".to_string());
    }
    Ok(trimmed.to_string())
}

fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn verify_safe_target(path: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if is_symlink_or_reparse_point(&meta) {
            return Err(format!(
                "Güvenlik ihlali: hedef konumda sembolik bağlantı veya NTFS kavşağı var ('{}').",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Sabitlenen bir çalışma alanı klasörü içinde hazır Anvil proje paketi oluşturur:
/// - `<workspace_root>/<Proje Adı>/Bütçe.xlsx`
/// - `<workspace_root>/<Proje Adı>/Rapor.docx`
/// - `<workspace_root>/<Proje Adı>/PDF Arşiv/`
pub fn create_project_pack(
    workspace_root: &Path,
    project_name: &str,
    overwrite: bool,
) -> Result<ProjectPackReport, String> {
    let clean_name = validate_project_pack_name(project_name)?;
    let root_meta = fs::symlink_metadata(workspace_root)
        .map_err(|_| format!("Çalışma klasörü bulunamadı: {}", workspace_root.display()))?;
    if is_symlink_or_reparse_point(&root_meta) || !root_meta.is_dir() {
        return Err("Çalışma klasörü geçerli bir yerel klasör değil.".to_string());
    }

    let pack_dir = workspace_root.join(&clean_name);
    verify_safe_target(&pack_dir)?;
    if pack_dir.exists() && !pack_dir.is_dir() {
        return Err(format!(
            "Hedef konumda aynı adlı bir dosya zaten var: {}",
            pack_dir.display()
        ));
    }

    let xlsx_path = pack_dir.join(PACK_XLSX_NAME);
    let docx_path = pack_dir.join(PACK_DOCX_NAME);
    let pdf_archive_dir = pack_dir.join(PACK_PDF_SUBDIR);

    verify_safe_target(&xlsx_path)?;
    verify_safe_target(&docx_path)?;
    verify_safe_target(&pdf_archive_dir)?;

    if !overwrite {
        let mut conflicts: Vec<&str> = Vec::new();
        if xlsx_path.exists() {
            conflicts.push(PACK_XLSX_NAME);
        }
        if docx_path.exists() {
            conflicts.push(PACK_DOCX_NAME);
        }
        if !conflicts.is_empty() {
            return Err(format!(
                "'{}' klasöründe şu dosyalar zaten mevcut: {} (üzerine yazmak için ilgili seçeneği işaretleyin).",
                clean_name,
                conflicts.join(", ")
            ));
        }
    }

    if pdf_archive_dir.exists() && !pdf_archive_dir.is_dir() {
        return Err(format!(
            "'{}' konumunda klasör yerine bir dosya bulunuyor.",
            pdf_archive_dir.display()
        ));
    }

    let created_pack_dir = !pack_dir.exists();
    let created_pdf_dir = !pdf_archive_dir.exists();
    let xlsx_existed = xlsx_path.exists();

    if xlsx_path.exists() && !xlsx_path.is_file() {
        return Err(format!(
            "'{}' konumunda dosya yerine bir klasör bulunuyor.",
            xlsx_path.display()
        ));
    }
    if docx_path.exists() && !docx_path.is_file() {
        return Err(format!(
            "'{}' konumunda dosya yerine bir klasör bulunuyor.",
            docx_path.display()
        ));
    }

    fs::create_dir_all(&pdf_archive_dir)
        .map_err(|e| format!("Proje klasörleri oluşturulamadı: {}", e))?;

    let cleanup_dirs = || {
        if created_pdf_dir {
            let _ = fs::remove_dir(&pdf_archive_dir);
        }
        if created_pack_dir {
            let _ = fs::remove_dir(&pack_dir);
        }
    };

    // 1. Aşama: Önce HER İKİ dosyayı da geçici (.tmp) dosyalara eksiksiz yaz ve diske eşitle.
    let xlsx_tmp = stage_minimal_xlsx(&xlsx_path, &clean_name).map_err(|e| {
        cleanup_dirs();
        e
    })?;
    let docx_tmp = match stage_minimal_docx(&docx_path, &clean_name) {
        Ok(p) => p,
        Err(e) => {
            let _ = fs::remove_file(&xlsx_tmp);
            cleanup_dirs();
            return Err(e);
        }
    };

    // 2. Aşama: Mevcut `Bütçe.xlsx` üzerine yazılacaksa atomik değişimden önce kardeş `.bak` yedeğini al.
    let xlsx_bak: Option<PathBuf> = if xlsx_existed {
        let seq = PACK_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let bak = xlsx_path.with_file_name(format!(
            "{}.pack.bak.{}.{}",
            PACK_XLSX_NAME,
            std::process::id(),
            seq
        ));
        if let Err(e) = fs::copy(&xlsx_path, &bak) {
            let _ = fs::remove_file(&bak);
            let _ = fs::remove_file(&xlsx_tmp);
            let _ = fs::remove_file(&docx_tmp);
            cleanup_dirs();
            return Err(format!(
                "Mevcut {} dosyası yedeklenemedi: {}",
                PACK_XLSX_NAME, e
            ));
        }
        Some(bak)
    } else {
        None
    };

    // 3. Aşama: Atomik yer değiştirme; ikinci dosya başarısız olursa birinciyi eski haline geri al!
    if let Err(e) = replace_file_atomic(&xlsx_tmp, &xlsx_path) {
        if let Some(ref bak) = xlsx_bak {
            let _ = fs::remove_file(bak);
        }
        let _ = fs::remove_file(&docx_tmp);
        cleanup_dirs();
        return Err(e);
    }

    if let Err(e) = replace_file_atomic(&docx_tmp, &docx_path) {
        if let Some(ref bak) = xlsx_bak {
            let _ = restore_backup_atomic(bak, &xlsx_path);
        } else {
            let _ = fs::remove_file(&xlsx_path);
        }
        cleanup_dirs();
        return Err(e);
    }

    if let Some(ref bak) = xlsx_bak {
        let _ = fs::remove_file(bak);
    }

    Ok(ProjectPackReport {
        project_name: clean_name,
        pack_dir,
        xlsx_path,
        docx_path,
        pdf_archive_dir,
    })
}

#[cfg(windows)]
fn to_win32_wide_path(path: &Path) -> Vec<u16> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let raw = path.to_string_lossy();
    let owned: String;
    let effective: &OsStr = if raw.starts_with(r"\\?\") {
        path.as_os_str()
    } else if raw.chars().count() >= 240 {
        let norm = raw.replace('/', "\\");
        if let Some(rest) = norm.strip_prefix(r"\\") {
            owned = format!(r"\\?\UNC\{}", rest);
            OsStr::new(&owned)
        } else if norm.len() >= 3
            && norm.as_bytes()[0].is_ascii_alphabetic()
            && norm.as_bytes()[1] == b':'
            && norm.as_bytes()[2] == b'\\'
        {
            owned = format!(r"\\?\{}", norm);
            OsStr::new(&owned)
        } else {
            path.as_os_str()
        }
    } else {
        path.as_os_str()
    };
    effective
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn replace_file_atomic_impl(
    src: &Path,
    target: &Path,
    remove_src_on_err: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::time::Duration;

        const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
        const ERROR_ACCESS_DENIED: u32 = 5;
        const ERROR_SHARING_VIOLATION: u32 = 32;

        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
            fn GetLastError() -> u32;
        }

        let src_w = to_win32_wide_path(src);
        let dst_w = to_win32_wide_path(target);
        const BACKOFF_MS: [u64; 3] = [25, 50, 75];

        let mut last_err = 0u32;
        for attempt in 0..4 {
            let ok = unsafe {
                MoveFileExW(
                    src_w.as_ptr(),
                    dst_w.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            last_err = unsafe { GetLastError() };
            if (last_err == ERROR_SHARING_VIOLATION || last_err == ERROR_ACCESS_DENIED)
                && attempt < BACKOFF_MS.len()
            {
                std::thread::sleep(Duration::from_millis(BACKOFF_MS[attempt]));
                continue;
            }
            break;
        }

        if remove_src_on_err {
            let _ = fs::remove_file(src);
        }
        Err(format!(
            "Dosya hedefe yazılamadı ({}): salt-okunur veya kullanımda olabilir (Win32 kod: {}).",
            target.display(),
            last_err
        ))
    }
    #[cfg(not(windows))]
    {
        fs::rename(src, target).map_err(|e| {
            if remove_src_on_err {
                let _ = fs::remove_file(src);
            }
            format!("Dosya hedefe taşınamadı ({}): {}", target.display(), e)
        })
    }
}

fn replace_file_atomic(tmp: &Path, target: &Path) -> Result<(), String> {
    replace_file_atomic_impl(tmp, target, true)
}

/// Geri alma sırasında `.bak` yedeğini asla hata yolunda silmeden hedefe geri yükler;
/// atomik taşıma başarısız olursa `fs::copy` + `sync_all` başarılı olana dek `.bak` dosyasını korur.
pub(crate) fn restore_backup_atomic(bak: &Path, target: &Path) -> Result<(), String> {
    if replace_file_atomic_impl(bak, target, false).is_ok() {
        return Ok(());
    }
    fs::copy(bak, target)
        .map_err(|e| format!("Yedek geri kopyalanamadı ({}): {}", target.display(), e))?;
    if let Ok(f) = fs::OpenOptions::new().write(true).open(target) {
        f.sync_all()
            .map_err(|e| format!("Geri yüklenen dosya diske eşitlenemedi: {}", e))?;
    }
    let _ = fs::remove_file(bak);
    Ok(())
}

fn stage_zip_entries(target: &Path, entries: &[(&str, String)]) -> Result<PathBuf, String> {
    let fname = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("pack");
    let seq = PACK_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_file_name(format!("{}.tmp.{}.{}", fname, std::process::id(), seq));

    let res = (|| -> Result<(), String> {
        let f = File::create(&tmp)
            .map_err(|e| format!("Dosya oluşturulamadı ({}): {}", target.display(), e))?;
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, content) in entries {
            zw.start_file(*name, opts)
                .map_err(|e| format!("OOXML girdisi yazılamadı ({}): {}", name, e))?;
            zw.write_all(content.as_bytes())
                .map_err(|e| format!("OOXML içeriği yazılamadı ({}): {}", name, e))?;
        }
        let finished = zw
            .finish()
            .map_err(|e| format!("OOXML arşivi kapatılamadı: {}", e))?;
        finished
            .sync_all()
            .map_err(|e| format!("Dosya diske eşitlenemedi: {}", e))?;
        Ok(())
    })();

    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    Ok(tmp)
}

fn stage_minimal_xlsx(target: &Path, project_name: &str) -> Result<PathBuf, String> {
    let title_xml = escape_xml_text(&format!("{} — Bütçe Planı", project_name));

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#
        .to_string();

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#
        .to_string();

    let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Bütçe Özeti" sheetId="1" r:id="rId1"/>
    <sheet name="Gelir-Gider" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#
        .to_string();

    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#
        .to_string();

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border/></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
</styleSheet>"#
        .to_string();

    let sheet1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>{}</t></is></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>Kalem</t></is></c>
      <c r="B3" t="inlineStr"><is><t>Kategori</t></is></c>
      <c r="C3" t="inlineStr"><is><t>Planlanan (TL)</t></is></c>
      <c r="D3" t="inlineStr"><is><t>Gerçekleşen (TL)</t></is></c>
    </row>
    <row r="4">
      <c r="A4" t="inlineStr"><is><t>Başlangıç Bütçesi</t></is></c>
      <c r="B4" t="inlineStr"><is><t>Genel</t></is></c>
      <c r="C4"><v>0</v></c>
      <c r="D4"><v>0</v></c>
    </row>
    <row r="5">
      <c r="A5" t="inlineStr"><is><t>Toplam</t></is></c>
      <c r="C5"><f>SUM(C4:C4)</f><v>0</v></c>
      <c r="D5"><f>SUM(D4:D4)</f><v>0</v></c>
    </row>
  </sheetData>
</worksheet>"#,
        title_xml
    );

    let sheet2 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Tarih</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Açıklama</t></is></c>
      <c r="C1" t="inlineStr"><is><t>Tür</t></is></c>
      <c r="D1" t="inlineStr"><is><t>Tutar (TL)</t></is></c>
    </row>
  </sheetData>
</worksheet>"#
        .to_string();

    stage_zip_entries(
        target,
        &[
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", rels),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", wb_rels),
            ("xl/styles.xml", styles),
            ("xl/worksheets/sheet1.xml", sheet1),
            ("xl/worksheets/sheet2.xml", sheet2),
        ],
    )
}

fn stage_minimal_docx(target: &Path, project_name: &str) -> Result<PathBuf, String> {
    let safe_title = escape_xml_text(&format!("{} — Proje Raporu", project_name));
    let safe_intro = escape_xml_text(&format!(
        "Bu belge AnvilForge proje paketi kapsamında '{}' için oluşturulmuştur.",
        project_name
    ));

    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#
        .to_string();

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#
        .to_string();

    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#
        .to_string();

    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:r><w:rPr><w:b/><w:sz w:val="32"/></w:rPr><w:t>{}</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>{}</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:rPr><w:b/></w:rPr><w:t>1. Amaç ve Kapsam</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Proje hedeflerini, zaman çizelgesini ve teslimatları bu bölüme ekleyin.</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:rPr><w:b/></w:rPr><w:t>2. Maliyet ve Kaynak Özeti</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Ayrıntılı tablo için aynı klasördeki Bütçe.xlsx dosyasını AnvilGrid ile açabilirsiniz.</w:t></w:r>
    </w:p>
    <w:sectPr/>
  </w:body>
</w:document>"#,
        safe_title, safe_intro
    );

    stage_zip_entries(
        target,
        &[
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", rels),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document),
        ],
    )
}
