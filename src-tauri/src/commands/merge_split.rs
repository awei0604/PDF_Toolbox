use crate::engines::{
    qpdf::{QpdfAdapter, QpdfInput},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{
    cleanup_temp_file, commit_temp_to_output, commit_temp_to_output_multi, create_temp_pdf_path,
    resolve_safe_merge_output_path, resolve_safe_output_path,
};
use crate::page_range::{build_split_chunks, SplitChunk, SplitMode};
use crate::tasks::TaskRegistry;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequest {
    pub job_id: Option<String>,
    pub input_paths: Vec<String>,
    pub output_dir: Option<String>,
    pub output_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeFinishedEvent {
    pub job_id: String,
    pub status: String,
    pub output_path: Option<String>,
    pub page_count: Option<u32>,
    pub size_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitRequest {
    pub job_id: Option<String>,
    pub input_path: String,
    pub mode: SplitMode,
    pub output_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitProgressEvent {
    pub job_id: String,
    pub completed: usize,
    pub total: usize,
    pub current_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitOutputItem {
    pub label: String,
    pub output_path: Option<String>,
    pub file_name: Option<String>,
    pub page_count: Option<u32>,
    pub size_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitFinishedEvent {
    pub job_id: String,
    pub cancelled: bool,
    pub outputs: Vec<SplitOutputItem>,
    pub error: Option<String>,
}

#[tauri::command]
pub fn cancel_task(registry: State<'_, TaskRegistry>, task_id: String) -> bool {
    registry.cancel(&task_id)
}

#[tauri::command]
pub async fn start_merge_job(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: MergeRequest,
) -> Result<String, String> {
    if request.input_paths.len() < 2 {
        return Err("請至少選取 2 份 PDF 檔案進行合併。".to_string());
    }

    let input_paths: Vec<PathBuf> = request.input_paths.iter().map(PathBuf::from).collect();
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);

    // Pre-validate output path & filename syntax before spawning.
    let _ = resolve_safe_merge_output_path(
        &input_paths,
        output_dir.as_deref(),
        request.output_name.as_deref(),
    )?;

    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir.clone());
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }

    let job_id = request
        .job_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let cancel_token = registry.register(job_id.clone());
    let job_id_for_task = job_id.clone();

    tauri::async_runtime::spawn(async move {
        let qpdf = QpdfAdapter::new(resource_dir);
        let outcome = execute_merge(
            &qpdf,
            &input_paths,
            output_dir.as_deref(),
            request.output_name.as_deref(),
            cancel_token,
        )
        .await;

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&job_id_for_task);
        }

        let payload = match outcome {
            Ok((dest, pages, bytes)) => MergeFinishedEvent {
                job_id: job_id_for_task,
                status: "success".to_string(),
                output_path: Some(dest.display().to_string()),
                page_count: Some(pages),
                size_bytes: Some(bytes),
                error: None,
            },
            Err(JobFailure::Cancelled) => MergeFinishedEvent {
                job_id: job_id_for_task,
                status: "cancelled".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: None,
            },
            Err(JobFailure::Error(msg)) => MergeFinishedEvent {
                job_id: job_id_for_task,
                status: "error".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: Some(msg),
            },
        };

        let _ = app.emit("merge-finished", payload);
    });

    Ok(job_id)
}

#[tauri::command]
pub async fn start_split_job(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: SplitRequest,
) -> Result<String, String> {
    let input_path = PathBuf::from(&request.input_path);
    if !input_path.is_file() {
        return Err("來源檔案不存在或無法讀取。".to_string());
    }

    let output_dir = request.output_dir.as_deref().map(PathBuf::from);
    if let Some(ref dir) = output_dir {
        if !dir.is_dir() {
            return Err("指定的輸出資料夾不存在或無法存取。".to_string());
        }
    }

    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir.clone());
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }

    let (_tx, inspect_cancel) = CancellationToken::pair();
    let total_pages = query_page_count(&qpdf, &input_path, inspect_cancel)
        .await
        .map_err(|e| match e {
            JobFailure::Cancelled => "檢查檔案已取消。".to_string(),
            JobFailure::Error(msg) => msg,
        })?;

    let chunks = build_split_chunks(&request.mode, total_pages)?;

    let job_id = request
        .job_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let cancel_token = registry.register(job_id.clone());
    let job_id_for_task = job_id.clone();

    tauri::async_runtime::spawn(async move {
        let qpdf = QpdfAdapter::new(resource_dir);
        let mut outputs = Vec::with_capacity(chunks.len());
        let mut was_cancelled = false;
        let total = chunks.len();

        for (idx, chunk) in chunks.iter().enumerate() {
            if cancel_token.is_cancelled() {
                was_cancelled = true;
                break;
            }

            let _ = app.emit(
                "split-progress",
                SplitProgressEvent {
                    job_id: job_id_for_task.clone(),
                    completed: idx,
                    total,
                    current_label: format!("頁碼 {}", chunk.qpdf_range),
                },
            );

            match execute_split_chunk(
                &qpdf,
                &input_path,
                output_dir.as_deref(),
                chunk,
                cancel_token.clone(),
            )
            .await
            {
                Ok(item) => outputs.push(item),
                Err(JobFailure::Cancelled) => {
                    was_cancelled = true;
                    break;
                }
                Err(JobFailure::Error(err_msg)) => {
                    // Isolate single-chunk failure without discarding already-produced files.
                    outputs.push(SplitOutputItem {
                        label: chunk.qpdf_range.clone(),
                        output_path: None,
                        file_name: None,
                        page_count: None,
                        size_bytes: None,
                        error: Some(err_msg),
                    });
                }
            }
        }

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&job_id_for_task);
        }

        let _ = app.emit(
            "split-finished",
            SplitFinishedEvent {
                job_id: job_id_for_task,
                cancelled: was_cancelled,
                outputs,
                error: None,
            },
        );
    });

    Ok(job_id)
}

#[derive(Debug)]
pub(crate) enum JobFailure {
    Cancelled,
    Error(String),
}

async fn query_page_count(
    qpdf: &QpdfAdapter,
    path: &Path,
    cancel: CancellationToken,
) -> Result<u32, JobFailure> {
    let display_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("PDF");

    match qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: path.to_path_buf(),
            },
            cancel,
        )
        .await
    {
        Ok(out) => out
            .stdout
            .trim()
            .parse::<u32>()
            .map_err(|_| JobFailure::Error(format!("無法讀取「{display_name}」的頁數。"))),
        Err(EngineError::Cancelled { .. }) => Err(JobFailure::Cancelled),
        Err(EngineError::ExecutionFailed { stderr, .. }) => {
            let lower = stderr.to_lowercase();
            if lower.contains("invalid password") || lower.contains("encrypted") {
                Err(JobFailure::Error(format!(
                    "「{display_name}」受密碼保護，無法處理。"
                )))
            } else {
                Err(JobFailure::Error(format!(
                    "「{display_name}」已損壞或格式不正確。"
                )))
            }
        }
        Err(other) => Err(JobFailure::Error(other.to_string())),
    }
}

pub(crate) async fn execute_merge(
    qpdf: &QpdfAdapter,
    input_paths: &[PathBuf],
    output_dir: Option<&Path>,
    output_name: Option<&str>,
    cancel: CancellationToken,
) -> Result<(PathBuf, u32, u64), JobFailure> {
    let mut expected_pages = 0u32;
    for path in input_paths {
        if cancel.is_cancelled() {
            return Err(JobFailure::Cancelled);
        }
        let count = query_page_count(qpdf, path, cancel.clone()).await?;
        expected_pages = expected_pages.saturating_add(count);
    }

    let dest_path = resolve_safe_merge_output_path(input_paths, output_dir, output_name)
        .map_err(JobFailure::Error)?;

    let temp_id = uuid::Uuid::new_v4().to_string();
    let temp_path = create_temp_pdf_path(&temp_id).map_err(JobFailure::Error)?;

    if let Err(err) = qpdf
        .execute(
            QpdfInput::MergeFiles {
                input_paths: input_paths.to_vec(),
                output_path: temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            EngineError::ExecutionFailed { stderr, .. } => {
                Err(JobFailure::Error(format!("合併失敗：{stderr}")))
            }
            other => Err(JobFailure::Error(other.to_string())),
        };
    }

    // Verify merged PDF is openable and has the exact expected total page count.
    if let Err(err) = qpdf
        .execute(
            QpdfInput::Check {
                input_path: temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            other => Err(JobFailure::Error(format!("合併輸出驗證失敗：{other}"))),
        };
    }

    let actual_pages = match query_page_count(qpdf, &temp_path, cancel).await {
        Ok(p) => p,
        Err(e) => {
            cleanup_temp_file(&temp_path);
            return Err(e);
        }
    };

    if actual_pages != expected_pages {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(format!(
            "合併後頁數不符：預期 {expected_pages} 頁，實際 {actual_pages} 頁。"
        )));
    }

    let size_bytes = fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0);
    if size_bytes == 0 {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error("產生的合併檔案為空。".to_string()));
    }

    if let Err(err) = commit_temp_to_output_multi(&temp_path, &dest_path, input_paths) {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(err));
    }

    Ok((dest_path, actual_pages, size_bytes))
}

pub(crate) async fn execute_split_chunk(
    qpdf: &QpdfAdapter,
    input_path: &Path,
    output_dir: Option<&Path>,
    chunk: &SplitChunk,
    cancel: CancellationToken,
) -> Result<SplitOutputItem, JobFailure> {
    let dest_path = resolve_safe_output_path(input_path, output_dir, &chunk.suffix)
        .map_err(JobFailure::Error)?;

    let temp_id = uuid::Uuid::new_v4().to_string();
    let temp_path = create_temp_pdf_path(&temp_id).map_err(JobFailure::Error)?;

    if let Err(err) = qpdf
        .execute(
            QpdfInput::ExtractPages {
                input_path: input_path.to_path_buf(),
                page_spec: chunk.qpdf_range.clone(),
                output_path: temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            EngineError::ExecutionFailed { stderr, .. } => {
                Err(JobFailure::Error(format!("分割失敗：{stderr}")))
            }
            other => Err(JobFailure::Error(other.to_string())),
        };
    }

    if let Err(err) = qpdf
        .execute(
            QpdfInput::Check {
                input_path: temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            other => Err(JobFailure::Error(format!("分割輸出驗證失敗：{other}"))),
        };
    }

    let actual_pages = match query_page_count(qpdf, &temp_path, cancel).await {
        Ok(p) => p,
        Err(e) => {
            cleanup_temp_file(&temp_path);
            return Err(e);
        }
    };

    if actual_pages != chunk.expected_pages {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(format!(
            "分割頁數不符：預期 {} 頁，實際 {} 頁。",
            chunk.expected_pages, actual_pages
        )));
    }

    let size_bytes = fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0);
    if size_bytes == 0 {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error("產生的分割檔案為空。".to_string()));
    }

    if let Err(err) = commit_temp_to_output(&temp_path, &dest_path, input_path) {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(err));
    }

    let file_name = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToString::to_string);

    Ok(SplitOutputItem {
        label: chunk.qpdf_range.clone(),
        output_path: Some(dest_path.display().to_string()),
        file_name,
        page_count: Some(actual_pages),
        size_bytes: Some(size_bytes),
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_safe::app_temp_dir;

    /// Builds a valid minimal 1-page PDF with the specified MediaBox dimensions.
    fn write_single_page_pdf(path: &Path, width: u32, height: u32) {
        let body = format!(
            "%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n\
trailer\n<< /Root 1 0 R >>\n%%EOF\n"
        );
        // Use qpdf itself to normalize xref table cleanly so all tools accept it without warnings.
        let raw_path = path.with_extension("raw.pdf");
        fs::write(&raw_path, body.as_bytes()).unwrap();
        let qpdf = QpdfAdapter::new(None);
        let exe = qpdf.locate_executable().expect("qpdf.exe required for tests");
        let status = std::process::Command::new(exe)
            .arg(&raw_path)
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        let _ = fs::remove_file(&raw_path);
        assert!(
            matches!(status.code(), Some(0) | Some(3)),
            "failed to normalize fixture PDF"
        );
    }

    #[tokio::test]
    async fn merge_and_split_preserve_page_counts_mixed_sizes_and_safe_names() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("merge_split_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let letter_p1 = dir.join("第一份_Letter.pdf");
        let a4_p1 = dir.join("第二份_A4_1.pdf");
        let a4_p2 = dir.join("第二份_A4_2.pdf");
        write_single_page_pdf(&letter_p1, 612, 792);
        write_single_page_pdf(&a4_p1, 595, 842);
        write_single_page_pdf(&a4_p2, 595, 842);

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        // First merge two A4 pages into a 2-page A4 document.
        let (two_page_a4, pages_a4, _) = execute_merge(
            &qpdf,
            &[a4_p1.clone(), a4_p2.clone()],
            Some(&dir),
            Some("二頁A4"),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|_| panic!("expected 2-page A4 merge to succeed"));
        assert_eq!(pages_a4, 2);

        // Merge 2-page A4 + 1-page Letter (mixed page sizes) and attempt colliding name with letter_p1.
        let (merged_3p, pages_3p, _) = execute_merge(
            &qpdf,
            &[two_page_a4.clone(), letter_p1.clone()],
            Some(&dir),
            Some("第一份_Letter.pdf"),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|_| panic!("expected mixed-size 3-page merge to succeed"));
        assert_eq!(pages_3p, 3);
        // Must NOT overwrite source file `第一份_Letter.pdf`!
        assert_ne!(merged_3p, letter_p1);

        // Split the 3-page document by ranges: "1-2, 3"
        let chunks = build_split_chunks(
            &SplitMode::Ranges {
                spec: "1-2, 3".to_string(),
            },
            3,
        )
        .unwrap();
        assert_eq!(chunks.len(), 2);

        let out_first = execute_split_chunk(&qpdf, &merged_3p, Some(&dir), &chunks[0], cancel.clone())
            .await
            .unwrap_or_else(|_| panic!("split chunk 1-2 failed"));
        assert_eq!(out_first.page_count, Some(2));

        let out_second = execute_split_chunk(&qpdf, &merged_3p, Some(&dir), &chunks[1], cancel.clone())
            .await
            .unwrap_or_else(|_| panic!("split chunk 3 failed"));
        assert_eq!(out_second.page_count, Some(1));

        // Extract non-contiguous reordered pages "3, 1" into a single 2-page PDF.
        let extract_chunks = build_split_chunks(
            &SplitMode::ExtractPages {
                spec: "3, 1".to_string(),
            },
            3,
        )
        .unwrap();
        let extracted = execute_split_chunk(
            &qpdf,
            &merged_3p,
            Some(&dir),
            &extract_chunks[0],
            cancel,
        )
        .await
        .unwrap_or_else(|_| panic!("extract pages failed"));
        assert_eq!(extracted.page_count, Some(2));

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn merge_reports_clear_error_on_corrupt_input() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("merge_corrupt_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let valid = dir.join("正常.pdf");
        let corrupt = dir.join("損壞.pdf");
        write_single_page_pdf(&valid, 612, 792);
        fs::write(&corrupt, b"corrupt pdf bytes").unwrap();

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        let res = execute_merge(&qpdf, &[valid, corrupt], Some(&dir), None, cancel).await;
        match res {
            Err(JobFailure::Error(msg)) => {
                assert!(msg.contains("損壞.pdf"), "expected file name in error: {msg}");
            }
            _ => panic!("expected error for corrupt PDF"),
        }

        let _ = fs::remove_dir_all(&dir);
    }
}

