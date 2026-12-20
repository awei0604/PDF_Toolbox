use crate::engines::libreoffice::{
    default_timeout_secs, validate_office_source_file, validate_output_dir_writable,
    LibreOfficeAdapter, LibreOfficeConvertInput, OfficeConvertError, OfficeDocKind,
    OfficeErrorCategory,
};
use crate::engines::office_rust;
use crate::engines::qpdf::{QpdfAdapter, QpdfInput};
use crate::engines::{CancellationToken, EngineStatus, PdfEngineAdapter};
use crate::fs_safe::{commit_temp_to_output, resolve_safe_output_path};
use crate::tasks::TaskRegistry;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeFileMeta {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub doc_kind: Option<String>, // "word" | "powerpoint"
    pub error: Option<String>,
    pub error_category: Option<OfficeErrorCategory>,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeBatchFileRequest {
    pub id: String,
    pub path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeConvertBatchRequest {
    pub batch_id: Option<String>,
    pub files: Vec<OfficeBatchFileRequest>,
    pub output_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeConvertProgressEvent {
    pub batch_id: String,
    pub item_id: String,
    pub status: String, // "processing" | "success" | "error" | "cancelled"
    pub stage: Option<String>,
    pub output_path: Option<String>,
    pub output_bytes: Option<u64>,
    pub page_count: Option<u32>,
    pub error_category: Option<OfficeErrorCategory>,
    pub error: Option<String>,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeConvertBatchFinishedEvent {
    pub batch_id: String,
    pub cancelled: bool,
    pub succeeded: u32,
    pub failed: u32,
    pub skipped: u32,
}

#[tauri::command]
pub async fn inspect_office_engine() -> Result<EngineStatus, String> {
    let lo = LibreOfficeAdapter::new();
    let lo_status = lo.inspect().await;
    if lo_status.available {
        return Ok(lo_status);
    }
    Ok(office_rust::inspect_builtin_engine(None))
}

#[tauri::command]
pub async fn inspect_office_files(paths: Vec<String>) -> Result<Vec<OfficeFileMeta>, String> {
    use crate::engines::libreoffice::OfficeDocKind;
    tokio::task::spawn_blocking(move || {
        let mut results = Vec::with_capacity(paths.len());
        for raw_path in paths {
            let pb = PathBuf::from(&raw_path);
            let name = pb
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw_path)
                .to_string();
            let size_bytes = fs::metadata(&pb).map(|m| m.len()).unwrap_or(0);
            match validate_office_source_file(&pb) {
                Ok((kind, sz)) => results.push(OfficeFileMeta {
                    path: raw_path,
                    name,
                    size_bytes: sz,
                    doc_kind: Some(match kind {
                        OfficeDocKind::Word => "word".to_string(),
                        OfficeDocKind::PowerPoint => "powerpoint".to_string(),
                    }),
                    error: None,
                    error_category: None,
                    suggestion: None,
                }),
                Err(err) => results.push(OfficeFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    doc_kind: OfficeDocKind::from_path(&pb).map(|k| match k {
                        OfficeDocKind::Word => "word".to_string(),
                        OfficeDocKind::PowerPoint => "powerpoint".to_string(),
                    }),
                    error: Some(err.message),
                    error_category: Some(err.category),
                    suggestion: Some(err.suggestion),
                }),
            }
        }
        results
    })
    .await
    .map_err(|e| format!("檔案檢查任務失敗：{e}"))
}

#[tauri::command]
pub async fn start_office_to_pdf_batch(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: OfficeConvertBatchRequest,
) -> Result<String, String> {
    if request.files.is_empty() {
        return Err("請至少選取一個 Word 或 PowerPoint 檔案。".to_string());
    }

    let output_dir_opt = request.output_dir.as_deref().map(PathBuf::from);
    if let Some(ref dir) = output_dir_opt {
        validate_output_dir_writable(dir)
            .map_err(|e| format!("[輸出問題] {} {}", e.message, e.suggestion))?;
    }

    let batch_id = request
        .batch_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let cancel_token = registry.register(batch_id.clone());
    let batch_id_for_task = batch_id.clone();
    let resource_dir = app.path().resource_dir().ok();

    tauri::async_runtime::spawn(async move {
        let lo = LibreOfficeAdapter::new();
        let qpdf = QpdfAdapter::new(resource_dir);
        let mut succeeded = 0u32;
        let mut failed = 0u32;
        let mut skipped = 0u32;
        let mut was_cancelled = false;

        for item in request.files {
            if cancel_token.is_cancelled() {
                was_cancelled = true;
                skipped += 1;
                let _ = app.emit(
                    "office-convert-progress",
                    OfficeConvertProgressEvent {
                        batch_id: batch_id_for_task.clone(),
                        item_id: item.id,
                        status: "cancelled".to_string(),
                        stage: None,
                        output_path: None,
                        output_bytes: None,
                        page_count: None,
                        error_category: Some(OfficeErrorCategory::Cancelled),
                        error: Some("已取消轉換。".to_string()),
                        suggestion: None,
                    },
                );
                continue;
            }

            let item_path = Path::new(&item.path);
            let ext = item_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let stage_msg = if ext == "docx" || ext == "doc" {
                "正在使用最高還原度本機引擎轉換 Word 文件..."
            } else {
                "正在使用本機引擎轉換簡報..."
            };

            let _ = app.emit(
                "office-convert-progress",
                OfficeConvertProgressEvent {
                    batch_id: batch_id_for_task.clone(),
                    item_id: item.id.clone(),
                    status: "processing".to_string(),
                    stage: Some(stage_msg.to_string()),
                    output_path: None,
                    output_bytes: None,
                    page_count: None,
                    error_category: None,
                    error: None,
                    suggestion: None,
                },
            );

            let res = convert_single_office_file_verified(
                &lo,
                &qpdf,
                item_path,
                output_dir_opt.as_deref(),
                cancel_token.clone(),
            )
            .await;

            match res {
                Ok((dest, bytes, pages)) => {
                    succeeded += 1;
                    let _ = app.emit(
                        "office-convert-progress",
                        OfficeConvertProgressEvent {
                            batch_id: batch_id_for_task.clone(),
                            item_id: item.id,
                            status: "success".to_string(),
                            stage: None,
                            output_path: Some(dest.display().to_string()),
                            output_bytes: Some(bytes),
                            page_count: Some(pages),
                            error_category: None,
                            error: None,
                            suggestion: None,
                        },
                    );
                }
                Err(err) => {
                    if err.category == OfficeErrorCategory::Cancelled {
                        was_cancelled = true;
                        skipped += 1;
                        let _ = app.emit(
                            "office-convert-progress",
                            OfficeConvertProgressEvent {
                                batch_id: batch_id_for_task.clone(),
                                item_id: item.id,
                                status: "cancelled".to_string(),
                                stage: None,
                                output_path: None,
                                output_bytes: None,
                                page_count: None,
                                error_category: Some(err.category),
                                error: Some(err.message),
                                suggestion: Some(err.suggestion),
                            },
                        );
                    } else {
                        failed += 1;
                        let _ = app.emit(
                            "office-convert-progress",
                            OfficeConvertProgressEvent {
                                batch_id: batch_id_for_task.clone(),
                                item_id: item.id,
                                status: "error".to_string(),
                                stage: None,
                                output_path: None,
                                output_bytes: None,
                                page_count: None,
                                error_category: Some(err.category),
                                error: Some(err.message),
                                suggestion: Some(err.suggestion),
                            },
                        );
                    }
                }
            }
        }

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&batch_id_for_task);
        }

        let _ = app.emit(
            "office-convert-batch-finished",
            OfficeConvertBatchFinishedEvent {
                batch_id: batch_id_for_task,
                cancelled: was_cancelled,
                succeeded,
                failed,
                skipped,
            },
        );
    });

    Ok(batch_id)
}

/// Converts a single Office file to PDF, verifies the output with `qpdf --check` and
/// `--show-npages`, safely resolves filename conflicts without overwriting existing files,
/// and guarantees cleanup of temporary directories.
pub(crate) async fn convert_single_office_file_verified(
    lo: &LibreOfficeAdapter,
    qpdf: &QpdfAdapter,
    source_path: &Path,
    output_dir_override: Option<&Path>,
    cancel: CancellationToken,
) -> Result<(PathBuf, u64, u32), OfficeConvertError> {
    let (doc_kind, _) = validate_office_source_file(source_path)?;

    let effective_dir = output_dir_override
        .map(Path::to_path_buf)
        .or_else(|| source_path.parent().map(Path::to_path_buf))
        .ok_or_else(|| {
            OfficeConvertError::output(
                "無法判定輸出資料夾。",
                "請明確指定輸出資料夾位置。",
            )
        })?;
    validate_output_dir_writable(&effective_dir)?;

    let lo_available = lo.inspect().await.available;
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // 2-tier automatic routing prioritizing real document layout fidelity while staying zero-dependency:
    //   .docx / .pptx: LibreOffice (primary when installed) -> built-in office2pdf (fallback)
    //   .doc / .ppt:   LibreOffice required (legacy binary formats)
    let (temp_root, temp_pdf) = match (doc_kind, ext.as_str()) {
        (OfficeDocKind::Word, "docx") | (OfficeDocKind::PowerPoint, "pptx") => {
            let mut last_err: Option<OfficeConvertError> = None;
            let mut converted: Option<(PathBuf, PathBuf)> = None;

            if lo_available {
                match lo
                    .convert_single(
                        &LibreOfficeConvertInput {
                            input_path: source_path.to_path_buf(),
                            output_dir: effective_dir.clone(),
                            doc_kind,
                            timeout_secs: default_timeout_secs(),
                        },
                        cancel.clone(),
                    )
                    .await
                {
                    Ok(out) => converted = Some((out.temp_root_dir, out.temp_pdf_path)),
                    Err(e) if e.category == OfficeErrorCategory::Cancelled => return Err(e),
                    Err(e) if e.category == OfficeErrorCategory::Document => return Err(e),
                    Err(e) => last_err = Some(e),
                }
            }
            if converted.is_none() {
                match office_rust::convert_with_office2pdf(
                    source_path,
                    default_timeout_secs(),
                    cancel.clone(),
                )
                .await
                {
                    Ok((root, pdf, _warnings)) => converted = Some((root, pdf)),
                    Err(e) if e.category == OfficeErrorCategory::Document => return Err(e),
                    Err(e) if e.category == OfficeErrorCategory::Cancelled => return Err(e),
                    Err(e) => return Err(last_err.unwrap_or(e)),
                }
            }
            converted.unwrap()
        }
        (OfficeDocKind::Word, _) => {
            if lo_available {
                let out = lo
                    .convert_single(
                        &LibreOfficeConvertInput {
                            input_path: source_path.to_path_buf(),
                            output_dir: effective_dir.clone(),
                            doc_kind,
                            timeout_secs: default_timeout_secs(),
                        },
                        cancel.clone(),
                    )
                    .await?;
                (out.temp_root_dir, out.temp_pdf_path)
            } else {
                return Err(OfficeConvertError::environment(
                    "舊版二進位 .doc 格式需要本機 LibreOffice 才能轉換。",
                    "請安裝 LibreOffice 7.0+，或先於 Word 將檔案另存為 .docx。",
                ));
            }
        }
        (OfficeDocKind::PowerPoint, _) => {
            if lo_available {
                let out = lo
                    .convert_single(
                        &LibreOfficeConvertInput {
                            input_path: source_path.to_path_buf(),
                            output_dir: effective_dir.clone(),
                            doc_kind,
                            timeout_secs: default_timeout_secs(),
                        },
                        cancel.clone(),
                    )
                    .await?;
                (out.temp_root_dir, out.temp_pdf_path)
            } else {
                return Err(OfficeConvertError::environment(
                    "舊版二進位 .ppt 格式需要本機 LibreOffice 才能轉換。",
                    "請安裝 LibreOffice 7.0+，或先將簡報另存為 .pptx。",
                ));
            }
        }
    };

    // Output file validation: exists, non-empty, valid PDF structure, page_count >= 1
    let output_bytes = match fs::metadata(&temp_pdf) {
        Ok(m) if m.is_file() && m.len() > 0 => m.len(),
        _ => {
            let _ = fs::remove_dir_all(&temp_root);
            return Err(OfficeConvertError::engine(
                "輸出的 PDF 檔案為空或不存在，已捨棄不完整結果。",
                "請確認原始文件可正常開啟並重試。",
            ));
        }
    };

    if let Err(err) = qpdf
        .execute(
            QpdfInput::Check {
                input_path: temp_pdf.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        let _ = fs::remove_dir_all(&temp_root);
        return Err(OfficeConvertError::engine(
            format!("輸出 PDF 結構驗證失敗：{err}"),
            "產生的檔案可能不完整，已自動清除暫存檔。",
        ));
    }

    let page_count = match qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: temp_pdf.clone(),
            },
            cancel,
        )
        .await
    {
        Ok(o) => o.stdout.trim().parse::<u32>().unwrap_or(0),
        Err(err) => {
            let _ = fs::remove_dir_all(&temp_root);
            return Err(OfficeConvertError::engine(
                format!("無法讀取輸出 PDF 頁數：{err}"),
                "產生的 PDF 可能損毀，已自動清除暫存檔。",
            ));
        }
    };

    if page_count == 0 {
        let _ = fs::remove_dir_all(&temp_root);
        return Err(OfficeConvertError::engine(
            "輸出 PDF 不包含任何頁面（頁數為 0）。",
            "請確認原始文件是否為空白文件。",
        ));
    }

    let dest_path =
        resolve_safe_output_path(source_path, Some(&effective_dir), "").map_err(|e| {
            let _ = fs::remove_dir_all(&temp_root);
            OfficeConvertError::output(
                format!("無法產生安全的輸出檔名：{e}"),
                "請檢查輸出資料夾路徑與檔案名稱。",
            )
        })?;

    if let Err(e) = commit_temp_to_output(&temp_pdf, &dest_path, source_path) {
        let _ = fs::remove_dir_all(&temp_root);
        return Err(OfficeConvertError::output(
            format!("無法儲存已驗證的 PDF 至目的地：{e}"),
            "請確認輸出資料夾權限及剩餘磁碟空間。",
        ));
    }

    let _ = fs::remove_dir_all(&temp_root);
    Ok((dest_path, output_bytes, page_count))
}
