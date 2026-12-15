use crate::engines::{
    ghostscript::{GhostscriptAdapter, GhostscriptCompressInput, GhostscriptPreset},
    pdf_image::{
        ImageCompressParams, ImageProgressCallback, NativeImageCompressInput,
        NativePdfImageAdapter,
    },
    qpdf::{QpdfAdapter, QpdfInput},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{
    cleanup_temp_file, commit_temp_to_output, create_temp_pdf_path, resolve_safe_output_path,
};
use crate::tasks::TaskRegistry;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfFileMeta {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub page_count: Option<u32>,
    pub encrypted: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum CompressionMode {
    /// Lossless structural optimization via qpdf (always available).
    StructureOnly,
    /// Lossy image downsampling via optional local Ghostscript.
    Light,
    Standard,
    Strong,
    Custom { dpi: u32, jpeg_quality: u32 },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressionItemRequest {
    pub id: String,
    pub input_path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressionBatchRequest {
    pub batch_id: Option<String>,
    pub items: Vec<CompressionItemRequest>,
    pub mode: CompressionMode,
    pub output_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressionProgressEvent {
    pub batch_id: String,
    pub item_id: String,
    pub status: String,
    pub stage: Option<String>,
    pub original_bytes: u64,
    pub output_bytes: Option<u64>,
    pub saved_bytes: Option<i64>,
    pub saved_percent: Option<f64>,
    pub reduced: Option<bool>,
    pub output_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFinishedEvent {
    pub batch_id: String,
    pub cancelled: bool,
}

#[tauri::command]
pub async fn inspect_pdf_files(
    app: AppHandle,
    paths: Vec<String>,
) -> Result<Vec<PdfFileMeta>, String> {
    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir);
    let mut results = Vec::with_capacity(paths.len());

    for raw_path in paths {
        let path = PathBuf::from(&raw_path);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&raw_path)
            .to_string();

        let meta = match fs::metadata(&path) {
            Ok(m) if m.is_file() => m,
            _ => {
                results.push(PdfFileMeta {
                    path: raw_path,
                    name,
                    size_bytes: 0,
                    page_count: None,
                    encrypted: false,
                    error: Some("檔案不存在或無法讀取。".to_string()),
                });
                continue;
            }
        };

        let size_bytes = meta.len();
        let (_tx, cancel) = CancellationToken::pair();
        match qpdf
            .execute(QpdfInput::ShowPageCount { input_path: path }, cancel)
            .await
        {
            Ok(out) => {
                let page_count = out.stdout.trim().parse::<u32>().ok();
                results.push(PdfFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    page_count,
                    encrypted: false,
                    error: None,
                });
            }
            Err(EngineError::ExecutionFailed { stderr, .. }) => {
                let lower = stderr.to_lowercase();
                let encrypted = lower.contains("invalid password") || lower.contains("encrypted");
                let error_msg = if encrypted {
                    "此 PDF 受密碼保護，目前壓縮流程不支援加密文件。".to_string()
                } else {
                    "無法解析此 PDF，檔案可能已損壞或格式不正確。".to_string()
                };
                results.push(PdfFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    page_count: None,
                    encrypted,
                    error: Some(error_msg),
                });
            }
            Err(err) => {
                results.push(PdfFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    page_count: None,
                    encrypted: false,
                    error: Some(format!("檢查檔案失敗：{err}")),
                });
            }
        }
    }

    Ok(results)
}

#[tauri::command]
pub async fn start_compression_batch(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: CompressionBatchRequest,
) -> Result<String, String> {
    if request.items.is_empty() {
        return Err("請至少選取一份 PDF 檔案。".to_string());
    }

    if let Some(ref dir_str) = request.output_dir {
        let dir = Path::new(dir_str);
        if !dir.is_dir() {
            return Err("指定的輸出資料夾不存在或無法存取。".to_string());
        }
    }

    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir.clone());
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }

    let batch_id = request
        .batch_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let cancel_token = registry.register(batch_id.clone());
    let batch_id_for_task = batch_id.clone();

    tauri::async_runtime::spawn(async move {
        run_batch(app, batch_id_for_task, resource_dir, request, cancel_token).await;
    });

    Ok(batch_id)
}

async fn run_batch(
    app: AppHandle,
    batch_id: String,
    resource_dir: Option<PathBuf>,
    request: CompressionBatchRequest,
    cancel: CancellationToken,
) {
    let qpdf = QpdfAdapter::new(resource_dir.clone());
    let native_img = NativePdfImageAdapter::new(resource_dir);
    let gs = GhostscriptAdapter::new();
    let use_gs = gs.inspect().await.available;
    let output_dir_path = request.output_dir.as_deref().map(PathBuf::from);
    let mut was_cancelled = false;

    for item in &request.items {
        let input_path = PathBuf::from(&item.input_path);
        let original_bytes = fs::metadata(&input_path).map(|m| m.len()).unwrap_or(0);

        if cancel.is_cancelled() {
            was_cancelled = true;
            let _ = app.emit(
                "compression-progress",
                CompressionProgressEvent {
                    batch_id: batch_id.clone(),
                    item_id: item.id.clone(),
                    status: "cancelled".to_string(),
                    stage: Some("已取消".to_string()),
                    original_bytes,
                    output_bytes: None,
                    saved_bytes: None,
                    saved_percent: None,
                    reduced: None,
                    output_path: None,
                    error: None,
                },
            );
            continue;
        }

        let stage_label = match request.mode {
            CompressionMode::StructureOnly => "正在進行結構最佳化...",
            _ if use_gs => "正在進行圖片重新取樣與壓縮...",
            _ => "正在解析文件與壓縮內嵌圖片...",
        };

        let _ = app.emit(
            "compression-progress",
            CompressionProgressEvent {
                batch_id: batch_id.clone(),
                item_id: item.id.clone(),
                status: "processing".to_string(),
                stage: Some(stage_label.to_string()),
                original_bytes,
                output_bytes: None,
                saved_bytes: None,
                saved_percent: None,
                reduced: None,
                output_path: None,
                error: None,
            },
        );

        let app_for_cb = app.clone();
        let batch_for_cb = batch_id.clone();
        let item_for_cb = item.id.clone();
        let progress_cb: ImageProgressCallback = Arc::new(move |current, total| {
            let _ = app_for_cb.emit(
                "compression-progress",
                CompressionProgressEvent {
                    batch_id: batch_for_cb.clone(),
                    item_id: item_for_cb.clone(),
                    status: "processing".to_string(),
                    stage: Some(format!("正在壓縮圖片 {current} / {total}...")),
                    original_bytes,
                    output_bytes: None,
                    saved_bytes: None,
                    saved_percent: None,
                    reduced: None,
                    output_path: None,
                    error: None,
                },
            );
        });

        let result = process_single_file(
            &qpdf,
            &native_img,
            &gs,
            use_gs,
            &input_path,
            output_dir_path.as_deref(),
            &request.mode,
            Some(progress_cb),
            cancel.clone(),
        )
        .await;

        match result {
            Ok((dest_path, output_bytes)) => {
                let saved_bytes = (original_bytes as i64) - (output_bytes as i64);
                let saved_percent = if original_bytes > 0 {
                    (saved_bytes as f64 / original_bytes as f64) * 100.0
                } else {
                    0.0
                };
                let reduced = output_bytes < original_bytes;

                let _ = app.emit(
                    "compression-progress",
                    CompressionProgressEvent {
                        batch_id: batch_id.clone(),
                        item_id: item.id.clone(),
                        status: "success".to_string(),
                        stage: Some(if reduced {
                            "壓縮完成".to_string()
                        } else {
                            "已完成 · 檔案未縮小".to_string()
                        }),
                        original_bytes,
                        output_bytes: Some(output_bytes),
                        saved_bytes: Some(saved_bytes),
                        saved_percent: Some(saved_percent),
                        reduced: Some(reduced),
                        output_path: Some(dest_path.display().to_string()),
                        error: None,
                    },
                );
            }
            Err(SingleFileError::Cancelled) => {
                was_cancelled = true;
                let _ = app.emit(
                    "compression-progress",
                    CompressionProgressEvent {
                        batch_id: batch_id.clone(),
                        item_id: item.id.clone(),
                        status: "cancelled".to_string(),
                        stage: Some("使用者已取消".to_string()),
                        original_bytes,
                        output_bytes: None,
                        saved_bytes: None,
                        saved_percent: None,
                        reduced: None,
                        output_path: None,
                        error: None,
                    },
                );
            }
            Err(SingleFileError::Failed(msg)) => {
                let _ = app.emit(
                    "compression-progress",
                    CompressionProgressEvent {
                        batch_id: batch_id.clone(),
                        item_id: item.id.clone(),
                        status: "error".to_string(),
                        stage: Some("處理失敗".to_string()),
                        original_bytes,
                        output_bytes: None,
                        saved_bytes: None,
                        saved_percent: None,
                        reduced: None,
                        output_path: None,
                        error: Some(msg),
                    },
                );
            }
        }
    }

    if let Some(registry) = app.try_state::<TaskRegistry>() {
        registry.unregister(&batch_id);
    }

    let _ = app.emit(
        "compression-batch-finished",
        BatchFinishedEvent {
            batch_id,
            cancelled: was_cancelled,
        },
    );
}

enum SingleFileError {
    Cancelled,
    Failed(String),
}

#[allow(clippy::too_many_arguments)]
async fn process_single_file(
    qpdf: &QpdfAdapter,
    native_img: &NativePdfImageAdapter,
    gs: &GhostscriptAdapter,
    use_gs: bool,
    input_path: &Path,
    output_dir: Option<&Path>,
    mode: &CompressionMode,
    on_progress: Option<ImageProgressCallback>,
    cancel: CancellationToken,
) -> Result<(PathBuf, u64), SingleFileError> {
    let dest_path = resolve_safe_output_path(input_path, output_dir, "_compressed")
        .map_err(SingleFileError::Failed)?;

    let temp_id = uuid::Uuid::new_v4().to_string();
    let temp_path = create_temp_pdf_path(&temp_id).map_err(SingleFileError::Failed)?;

    let exec_res = match mode {
        CompressionMode::StructureOnly => qpdf
            .execute(
                QpdfInput::OptimizeStructure {
                    input_path: input_path.to_path_buf(),
                    output_path: temp_path.clone(),
                },
                cancel.clone(),
            )
            .await
            .map(|_| ()),
        _ if use_gs => {
            let preset = match mode {
                CompressionMode::Light => GhostscriptPreset::Light,
                CompressionMode::Standard => GhostscriptPreset::Standard,
                CompressionMode::Strong => GhostscriptPreset::Strong,
                CompressionMode::Custom { dpi, jpeg_quality } => GhostscriptPreset::Custom {
                    dpi: *dpi,
                    jpeg_quality: *jpeg_quality,
                },
                CompressionMode::StructureOnly => unreachable!(),
            };
            gs.execute(
                GhostscriptCompressInput {
                    input_path: input_path.to_path_buf(),
                    output_path: temp_path.clone(),
                    preset,
                },
                cancel.clone(),
            )
            .await
            .map(|_| ())
        }
        _ => {
            let params = match mode {
                CompressionMode::Light => ImageCompressParams::light(),
                CompressionMode::Standard => ImageCompressParams::standard(),
                CompressionMode::Strong => ImageCompressParams::strong(),
                CompressionMode::Custom { dpi, jpeg_quality } => {
                    ImageCompressParams::custom(*dpi, *jpeg_quality)
                }
                CompressionMode::StructureOnly => unreachable!(),
            };
            native_img
                .execute(
                    NativeImageCompressInput {
                        input_path: input_path.to_path_buf(),
                        output_path: temp_path.clone(),
                        params,
                        on_progress,
                    },
                    cancel.clone(),
                )
                .await
                .map(|_| ())
        }
    };

    if let Err(err) = exec_res {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(SingleFileError::Cancelled),
            EngineError::ExecutionFailed { stderr, .. } => {
                let lower = stderr.to_lowercase();
                if lower.contains("invalid password") || lower.contains("encrypted") {
                    Err(SingleFileError::Failed(
                        "此 PDF 受密碼保護，無法直接壓縮。".to_string(),
                    ))
                } else {
                    Err(SingleFileError::Failed(format!("引擎處理失敗：{stderr}")))
                }
            }
            other => Err(SingleFileError::Failed(other.to_string())),
        };
    }

    // Validate the generated temp PDF before moving it to destination.
    if let Err(err) = qpdf
        .execute(
            QpdfInput::Check {
                input_path: temp_path.clone(),
            },
            cancel,
        )
        .await
    {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(SingleFileError::Cancelled),
            other => Err(SingleFileError::Failed(format!(
                "輸出檔案驗證失敗，已取消寫入：{other}"
            ))),
        };
    }

    let output_bytes = fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0);
    if output_bytes == 0 {
        cleanup_temp_file(&temp_path);
        return Err(SingleFileError::Failed(
            "產生的輸出檔案為空，已取消寫入。".to_string(),
        ));
    }

    if let Err(err) = commit_temp_to_output(&temp_path, &dest_path, input_path) {
        cleanup_temp_file(&temp_path);
        return Err(SingleFileError::Failed(err));
    }

    Ok((dest_path, output_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_safe::app_temp_dir;

    #[tokio::test]
    async fn process_single_file_rejects_corrupt_pdf_and_cleans_temp() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("corrupt_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let corrupt_pdf = dir.join("損壞 檔案.pdf");
        fs::write(&corrupt_pdf, b"not a valid pdf content").unwrap();

        let qpdf = QpdfAdapter::new(None);
        let native_img = NativePdfImageAdapter::new(None);
        let gs = GhostscriptAdapter::new();
        let (_tx, cancel) = CancellationToken::pair();

        let res = process_single_file(
            &qpdf,
            &native_img,
            &gs,
            false,
            &corrupt_pdf,
            Some(&dir),
            &CompressionMode::StructureOnly,
            None,
            cancel,
        )
        .await;

        assert!(matches!(res, Err(SingleFileError::Failed(_))));
        // Source file must remain untouched.
        assert_eq!(fs::read(&corrupt_pdf).unwrap(), b"not a valid pdf content");
        // No output file should be created.
        assert!(!dir.join("損壞 檔案_compressed.pdf").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn process_single_file_honors_cancellation_without_creating_output() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("cancel_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("sample.pdf");
        fs::write(&src, b"%PDF-1.4\n").unwrap();

        let qpdf = QpdfAdapter::new(None);
        let native_img = NativePdfImageAdapter::new(None);
        let gs = GhostscriptAdapter::new();
        let (tx, cancel) = CancellationToken::pair();
        let _ = tx.send(true);

        let res = process_single_file(
            &qpdf,
            &native_img,
            &gs,
            false,
            &src,
            Some(&dir),
            &CompressionMode::StructureOnly,
            None,
            cancel,
        )
        .await;

        assert!(matches!(res, Err(SingleFileError::Cancelled)));
        assert!(!dir.join("sample_compressed.pdf").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}

