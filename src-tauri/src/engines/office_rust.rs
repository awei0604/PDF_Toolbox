use crate::engines::libreoffice::{validate_office_source_file, OfficeConvertError, OfficeDocKind};
use crate::engines::{CancellationToken, EngineStatus};
use office2pdf::config::{ConvertOptions, Format};
use office2pdf::error::ConvertError;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Crate version of the bundled pure-Rust `office2pdf` conversion engine.
pub const OFFICE2PDF_VERSION: &str = "0.12.1";

/// Returns `true` for modern OOXML formats supported natively by the built-in
/// pure-Rust `office2pdf` engine without requiring LibreOffice or Microsoft Office.
pub fn supports_builtin_office_format(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "docx" | "pptx")
}

/// Returns the `office2pdf::config::Format` for a supported OOXML file path.
fn builtin_format_for_path(path: &Path) -> Option<Format> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "docx" => Some(Format::Docx),
        "pptx" => Some(Format::Pptx),
        _ => None,
    }
}

/// Returns the engine status descriptor for the built-in `office2pdf` engine,
/// optionally appending detected LibreOffice status for legacy `.doc` / `.ppt` support.
pub fn inspect_builtin_engine(libreoffice_status: Option<&EngineStatus>) -> EngineStatus {
    let legacy_note = match libreoffice_status {
        Some(lo) if lo.available => {
            let ver = lo.version.as_deref().unwrap_or("已偵測");
            format!("舊版 .doc / .ppt 自動由 LibreOffice {ver} 支援。")
        }
        _ => "支援免安裝轉換 .docx / .pptx；舊版 .doc / .ppt 需另裝 LibreOffice 或先轉存為 .docx。".to_string(),
    };

    EngineStatus {
        id: "office2pdf".to_string(),
        name: "內建 office2pdf".to_string(),
        available: true,
        version: Some(OFFICE2PDF_VERSION.to_string()),
        executable_path: None,
        license: "Apache-2.0".to_string(),
        bundled: true,
        note: Some(legacy_note),
    }
}

/// Maps `office2pdf::error::ConvertError` to categorized, user-actionable errors
/// without leaking document body content, passwords, or sensitive metadata.
fn map_convert_error(err: ConvertError, doc_kind: OfficeDocKind) -> OfficeConvertError {
    match err {
        ConvertError::UnsupportedFormat(ext) => OfficeConvertError::document(
            format!("不支援的文件格式：{ext}"),
            "請選取有效的 .docx 或 .pptx 檔案；舊版 .doc / .ppt 請安裝 LibreOffice 或另存為新版格式。",
        ),
        ConvertError::UnsupportedEncryption => OfficeConvertError::document(
            format!("此 {} 文件已受密碼保護或加密，無法直接轉換。", doc_kind.display_label()),
            "請先移除文件開啟密碼並另存為未加密檔案後再重試。",
        ),
        ConvertError::Io(io_err) => OfficeConvertError::document(
            format!("讀取來源文件時發生錯誤：{}", io_err.kind()),
            "請確認檔案未被其他程式鎖定且具備讀取權限。",
        ),
        ConvertError::Parse(detail) => {
            let safe_detail = sanitize_error_snippet(&detail);
            OfficeConvertError::document(
                format!("文件結構損毀或無法解析：{safe_detail}"),
                "請確認此文件可在 Microsoft Word / PowerPoint 中正常開啟，或重新另存後再試。",
            )
        }
        ConvertError::Render(detail) => {
            let safe_detail = sanitize_error_snippet(&detail);
            OfficeConvertError::engine(
                format!("內建轉換引擎排版輸出失敗：{safe_detail}"),
                "請確認文件未使用損毀的內嵌圖片或特殊物件；如問題持續可嘗試另存為新檔。",
            )
        }
    }
}

/// Truncates and strips newlines/control chars so diagnostic messages stay concise and safe.
fn sanitize_error_snippet(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.len() <= 200 {
        trimmed.to_string()
    } else {
        let mut end = 200;
        while !trimmed.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}...", &trimmed[..end])
    }
}

/// Builds conversion options optimized for Windows Traditional Chinese documents.
fn build_default_options() -> ConvertOptions {
    ConvertOptions {
        last_resort_font_family: if cfg!(windows) {
            Some("Microsoft JhengHei".to_string())
        } else {
            None
        },
        ..Default::default()
    }
}

/// Converts a single `.docx` or `.pptx` file completely in-process using pure-Rust `office2pdf`.
///
/// Writes the resulting PDF bytes to a freshly created temporary directory and returns
/// `(temp_root_dir, temp_pdf_path, warning_summaries)`. On any error, the temporary directory
/// is cleaned up before returning.
pub async fn convert_with_office2pdf(
    input_path: &Path,
    timeout_secs: u64,
    mut cancel: CancellationToken,
) -> Result<(PathBuf, PathBuf, Vec<String>), OfficeConvertError> {
    if cancel.is_cancelled() {
        return Err(OfficeConvertError::cancelled());
    }

    let (doc_kind, _) = validate_office_source_file(input_path)?;
    let format = builtin_format_for_path(input_path).ok_or_else(|| {
        OfficeConvertError::environment(
            "此檔案為舊版二進位格式（.doc / .ppt），內建引擎僅直接支援 .docx 與 .pptx。",
            "請安裝本機 LibreOffice 7.0+，或先於 Office 將檔案另存為 .docx / .pptx。",
        )
    })?;

    let src_bytes = fs::read(input_path).map_err(|e| {
        OfficeConvertError::document(
            format!("無法讀取來源文件：{}", e.kind()),
            "請確認檔案存在、未被其他程式獨占鎖定且具有讀取權限。",
        )
    })?;

    if cancel.is_cancelled() {
        return Err(OfficeConvertError::cancelled());
    }

    let options = build_default_options();
    let mut handle = tokio::task::spawn_blocking(move || {
        office2pdf::convert_bytes(&src_bytes, format, &options)
    });

    let deadline = Duration::from_secs(timeout_secs.max(10));
    let conv_res = tokio::select! {
        res = tokio::time::timeout(deadline, &mut handle) => {
            match res {
                Ok(Ok(inner)) => inner.map_err(|e| map_convert_error(e, doc_kind))?,
                Ok(Err(join_err)) => {
                    return Err(OfficeConvertError::engine(
                        format!("內建轉換執行緒異常中止：{join_err}"),
                        "請重新執行轉換；若特定文件持續失敗，請檢查檔案完整性。",
                    ));
                }
                Err(_) => {
                    handle.abort();
                    return Err(OfficeConvertError::engine(
                        format!("轉換逾時（超過 {} 秒）。", deadline.as_secs()),
                        "文件可能過大或含有極複雜物件，請拆分文件後再試。",
                    ));
                }
            }
        }
        _ = cancel.cancelled() => {
            handle.abort();
            return Err(OfficeConvertError::cancelled());
        }
    };

    if cancel.is_cancelled() {
        return Err(OfficeConvertError::cancelled());
    }

    if conv_res.pdf.len() < 8 || !conv_res.pdf.starts_with(b"%PDF-") {
        return Err(OfficeConvertError::engine(
            "內建引擎未產生有效的 PDF 內容標頭。",
            "已捨棄無效結果，請確認原始文件內容是否正常。",
        ));
    }

    let temp_root = std::env::temp_dir().join(format!("pdf-toolbox-office-{}", uuid::Uuid::new_v4()));
    if let Err(e) = fs::create_dir_all(&temp_root) {
        return Err(OfficeConvertError::output(
            format!("無法建立暫存資料夾：{}", e.kind()),
            "請確認系統暫存目錄可寫入且仍有可用磁碟空間。",
        ));
    }

    let temp_pdf = temp_root.join("output.pdf");
    if let Err(e) = fs::write(&temp_pdf, &conv_res.pdf) {
        let _ = fs::remove_dir_all(&temp_root);
        return Err(OfficeConvertError::output(
            format!("無法寫入轉換暫存 PDF：{}", e.kind()),
            "請確認磁碟空間充足及暫存目錄權限。",
        ));
    }

    let warnings: Vec<String> = conv_res
        .warnings
        .into_iter()
        .map(|w| sanitize_error_snippet(&w.to_string()))
        .collect();

    Ok((temp_root, temp_pdf, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::office_convert::convert_single_office_file_verified;
    use crate::engines::libreoffice::{LibreOfficeAdapter, OfficeErrorCategory};
    use crate::engines::qpdf::QpdfAdapter;

    #[test]
    fn supports_only_ooxml_docx_and_pptx() {
        assert!(supports_builtin_office_format(Path::new("report.docx")));
        assert!(supports_builtin_office_format(Path::new("REPORT.DOCX")));
        assert!(supports_builtin_office_format(Path::new("deck.pptx")));
        assert!(!supports_builtin_office_format(Path::new("legacy.doc")));
        assert!(!supports_builtin_office_format(Path::new("legacy.ppt")));
        assert!(!supports_builtin_office_format(Path::new("sheet.xlsx")));
        assert!(!supports_builtin_office_format(Path::new("notes.pdf")));
    }

    #[test]
    fn inspect_reports_builtin_available_without_libreoffice() {
        let status = inspect_builtin_engine(None);
        assert!(status.available);
        assert!(status.bundled);
        assert_eq!(status.license, "Apache-2.0");
        assert_eq!(status.version.as_deref(), Some(OFFICE2PDF_VERSION));
        assert!(status.note.as_deref().unwrap_or("").contains(".docx"));
    }

    #[tokio::test]
    async fn honors_pre_cancelled_token_and_rejects_legacy_doc() {
        let tmp = std::env::temp_dir().join(format!("pdf-toolbox-rust-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let doc_path = tmp.join("sample.doc");
        // Write OLE2 magic bytes so validate_office_source_file accepts the header.
        let mut ole = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        ole.extend_from_slice(&[0u8; 64]);
        fs::write(&doc_path, &ole).unwrap();

        let (tx, cancel) = CancellationToken::pair();
        let _ = tx.send(true);
        let err = convert_with_office2pdf(&doc_path, 30, cancel).await.unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Cancelled);

        let (_tx2, cancel2) = CancellationToken::pair();
        let err2 = convert_with_office2pdf(&doc_path, 30, cancel2).await.unwrap_err();
        assert_eq!(err2.category, OfficeErrorCategory::Environment);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn rejects_corrupt_docx_as_document_error() {
        let tmp = std::env::temp_dir().join(format!("pdf-toolbox-rust-corrupt-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let corrupt = tmp.join("broken.docx");
        // Valid ZIP magic prefix but invalid OOXML archive
        fs::write(&corrupt, b"PK\x03\x04not-a-valid-zip-structure").unwrap();

        let (_tx, cancel) = CancellationToken::pair();
        let err = convert_with_office2pdf(&corrupt, 30, cancel).await.unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Document);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn converts_real_docx_and_pptx_and_handles_conflicts_and_partial_batch() {
        let fixture_dir = Path::new(
            r"C:\Users\USER\.gemini\antigravity\brain\d7d0f093-47ba-44c7-8cd7-e2571ca948ce\scratch\office_fixtures",
        );
        let comp_docx = fixture_dir.join("eval_comprehensive.docx");
        let simple_pptx = fixture_dir.join("簡報測試.pptx");
        if !comp_docx.is_file() || !simple_pptx.is_file() {
            return;
        }

        let out_dir = std::env::temp_dir().join(format!("pdf-toolbox-rust-batch-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&out_dir).unwrap();
        // Pre-create a conflicting file to verify safe rename without overwrite.
        let existing_pdf = out_dir.join("eval_comprehensive.pdf");
        fs::write(&existing_pdf, b"%PDF-1.4\nexisting\n").unwrap();

        let corrupt_docx = out_dir.join("corrupt.docx");
        fs::write(&corrupt_docx, b"PK\x03\x04broken-content").unwrap();

        let lo = LibreOfficeAdapter::new();
        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        // 1. Valid comprehensive DOCX (Traditional Chinese, bold/italic/underline, table, image, header/footer, page break)
        let (dest1, bytes1, pages1) = convert_single_office_file_verified(
            &lo,
            &qpdf,
            &comp_docx,
            Some(&out_dir),
            cancel.clone(),
        )
        .await
        .expect("comprehensive DOCX conversion should succeed");
        assert_ne!(dest1, existing_pdf, "must not overwrite existing PDF");
        assert_eq!(fs::read(&existing_pdf).unwrap(), b"%PDF-1.4\nexisting\n");
        assert!(bytes1 > 10_000);
        assert_eq!(pages1, 2);

        // 2. Corrupt DOCX fails cleanly with Document category without stopping batch
        let err_bad = convert_single_office_file_verified(
            &lo,
            &qpdf,
            &corrupt_docx,
            Some(&out_dir),
            cancel.clone(),
        )
        .await
        .unwrap_err();
        assert_eq!(err_bad.category, OfficeErrorCategory::Document);

        // 3. Valid PPTX still succeeds after failure
        let (dest2, bytes2, pages2) = convert_single_office_file_verified(
            &lo,
            &qpdf,
            &simple_pptx,
            Some(&out_dir),
            cancel,
        )
        .await
        .expect("PPTX conversion should succeed");
        assert!(dest2.is_file());
        assert!(bytes2 > 1_000);
        assert_eq!(pages2, 2);

        let _ = fs::remove_dir_all(&out_dir);
    }
}
