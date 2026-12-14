use crate::commands::merge_split::JobFailure;
use crate::engines::{
    qpdf::{ComposePageSpec, QpdfAdapter, QpdfInput},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{
    cleanup_temp_file, commit_temp_to_output_multi, create_temp_pdf_path,
    resolve_safe_merge_output_path,
};
use crate::preview_protocol::PreviewRegistry;
use crate::tasks::TaskRegistry;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDocMeta {
    pub doc_id: String,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub page_count: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageComposeItemRequest {
    pub source_path: String,
    pub source_page: u32,
    pub rotation_delta: u16,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageComposeRequest {
    pub job_id: Option<String>,
    pub primary_source_path: String,
    pub pages: Vec<PageComposeItemRequest>,
    pub output_dir: Option<String>,
    pub output_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageComposeFinishedEvent {
    pub job_id: String,
    pub status: String,
    pub output_path: Option<String>,
    pub page_count: Option<u32>,
    pub size_bytes: Option<u64>,
    pub error: Option<String>,
}

#[tauri::command]
pub async fn open_preview_pdf(
    app: AppHandle,
    preview_registry: State<'_, PreviewRegistry>,
    path: String,
) -> Result<PreviewDocMeta, String> {
    let file_path = PathBuf::from(&path);
    let meta = fs::metadata(&file_path)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| "檔案不存在或無法讀取。".to_string())?;

    let name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&path)
        .to_string();

    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir);
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }

    let (_tx, cancel) = CancellationToken::pair();
    let page_count = inspect_page_count(&qpdf, &file_path, cancel)
        .await
        .map_err(|e| match e {
            JobFailure::Cancelled => "讀取已取消。".to_string(),
            JobFailure::Error(msg) => msg,
        })?;

    if page_count == 0 {
        return Err("此 PDF 檔案不包含任何頁面。".to_string());
    }

    let doc_id = preview_registry.register_file(file_path);

    Ok(PreviewDocMeta {
        doc_id,
        path,
        name,
        size_bytes: meta.len(),
        page_count,
    })
}

#[tauri::command]
pub fn release_preview_pdfs(preview_registry: State<'_, PreviewRegistry>, doc_ids: Vec<String>) {
    for id in doc_ids {
        preview_registry.unregister(&id);
    }
}

#[tauri::command]
pub async fn start_page_compose_job(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: PageComposeRequest,
) -> Result<String, String> {
    if request.pages.is_empty() {
        return Err("輸出文件至少需要保留 1 頁。".to_string());
    }

    let primary_path = PathBuf::from(&request.primary_source_path);
    let specs: Vec<ComposePageSpec> = request
        .pages
        .iter()
        .map(|p| ComposePageSpec {
            source_path: PathBuf::from(&p.source_path),
            source_page: p.source_page,
            rotation_delta: p.rotation_delta,
        })
        .collect();

    let distinct_sources = collect_distinct_sources(&primary_path, &specs);
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);
    let desired_name = resolve_desired_edit_name(&primary_path, request.output_name.as_deref());

    // Pre-validate output path & filename before spawning background job.
    let _ = resolve_safe_merge_output_path(
        &distinct_sources,
        output_dir.as_deref(),
        Some(&desired_name),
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
        let outcome = execute_page_compose(
            &qpdf,
            &primary_path,
            &specs,
            output_dir.as_deref(),
            request.output_name.as_deref(),
            cancel_token,
        )
        .await;

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&job_id_for_task);
        }

        let payload = match outcome {
            Ok((dest, pages, bytes)) => PageComposeFinishedEvent {
                job_id: job_id_for_task,
                status: "success".to_string(),
                output_path: Some(dest.display().to_string()),
                page_count: Some(pages),
                size_bytes: Some(bytes),
                error: None,
            },
            Err(JobFailure::Cancelled) => PageComposeFinishedEvent {
                job_id: job_id_for_task,
                status: "cancelled".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: None,
            },
            Err(JobFailure::Error(msg)) => PageComposeFinishedEvent {
                job_id: job_id_for_task,
                status: "error".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: Some(msg),
            },
        };

        let _ = app.emit("page-compose-finished", payload);
    });

    Ok(job_id)
}

fn collect_distinct_sources(primary: &Path, specs: &[ComposePageSpec]) -> Vec<PathBuf> {
    let mut sources = vec![primary.to_path_buf()];
    for s in specs {
        if !sources.iter().any(|p| p == &s.source_path) {
            sources.push(s.source_path.clone());
        }
    }
    sources
}

fn resolve_desired_edit_name(primary: &Path, user_name: Option<&str>) -> String {
    if let Some(trimmed) = user_name.map(str::trim).filter(|s| !s.is_empty()) {
        trimmed.to_string()
    } else {
        let stem = primary
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("document");
        format!("{stem}_edited")
    }
}

async fn inspect_page_count(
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
                    "「{display_name}」受密碼保護，目前頁面管理不支援加密文件。"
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

pub(crate) async fn execute_page_compose(
    qpdf: &QpdfAdapter,
    primary_path: &Path,
    specs: &[ComposePageSpec],
    output_dir: Option<&Path>,
    output_name: Option<&str>,
    cancel: CancellationToken,
) -> Result<(PathBuf, u32, u64), JobFailure> {
    if specs.is_empty() {
        return Err(JobFailure::Error(
            "輸出文件至少需要保留 1 頁。".to_string(),
        ));
    }

    let distinct_sources = collect_distinct_sources(primary_path, specs);
    let mut source_counts: HashMap<PathBuf, u32> = HashMap::new();
    for src in &distinct_sources {
        if cancel.is_cancelled() {
            return Err(JobFailure::Cancelled);
        }
        let count = inspect_page_count(qpdf, src, cancel.clone()).await?;
        source_counts.insert(src.clone(), count);
    }

    for spec in specs {
        let max_pages = source_counts.get(&spec.source_path).copied().unwrap_or(0);
        if spec.source_page == 0 || spec.source_page > max_pages {
            return Err(JobFailure::Error(format!(
                "頁碼 {} 超出範圍（1–{}）。",
                spec.source_page, max_pages
            )));
        }
    }

    let desired_name = resolve_desired_edit_name(primary_path, output_name);
    let dest_path = resolve_safe_merge_output_path(&distinct_sources, output_dir, Some(&desired_name))
        .map_err(JobFailure::Error)?;

    let temp_id = uuid::Uuid::new_v4().to_string();
    let temp_path = create_temp_pdf_path(&temp_id).map_err(JobFailure::Error)?;

    if let Err(err) = qpdf
        .execute(
            QpdfInput::ComposePages {
                pages: specs.to_vec(),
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
                Err(JobFailure::Error(format!("儲存新 PDF 失敗：{stderr}")))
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
            other => Err(JobFailure::Error(format!("輸出檔案驗證失敗：{other}"))),
        };
    }

    let actual_pages = match inspect_page_count(qpdf, &temp_path, cancel).await {
        Ok(p) => p,
        Err(e) => {
            cleanup_temp_file(&temp_path);
            return Err(e);
        }
    };

    let expected_pages = specs.len() as u32;
    if actual_pages != expected_pages {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(format!(
            "輸出頁數不符：預期 {expected_pages} 頁，實際 {actual_pages} 頁。"
        )));
    }

    let size_bytes = fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0);
    if size_bytes == 0 {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error("產生的 PDF 檔案為空。".to_string()));
    }

    if let Err(err) = commit_temp_to_output_multi(&temp_path, &dest_path, &distinct_sources) {
        cleanup_temp_file(&temp_path);
        return Err(JobFailure::Error(err));
    }

    Ok((dest_path, actual_pages, size_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::merge_split::execute_merge;
    use crate::fs_safe::app_temp_dir;

    fn write_single_page_pdf(path: &Path, width: u32, height: u32) {
        let body = format!(
            "%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n\
trailer\n<< /Root 1 0 R >>\n%%EOF\n"
        );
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
        assert!(matches!(status.code(), Some(0) | Some(3)));
    }

    #[tokio::test]
    async fn compose_reorders_rotates_deletes_duplicates_inserts_without_mutating_sources() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("page_compose_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("p1.pdf");
        let p2 = dir.join("p2.pdf");
        let p3 = dir.join("p3.pdf");
        write_single_page_pdf(&p1, 612, 792);
        write_single_page_pdf(&p2, 595, 842);
        write_single_page_pdf(&p3, 500, 500);

        let ins1 = dir.join("ins1.pdf");
        let ins2 = dir.join("ins2.pdf");
        write_single_page_pdf(&ins1, 400, 600);
        write_single_page_pdf(&ins2, 800, 600);

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        let (primary_pdf, _, _) = execute_merge(
            &qpdf,
            &[p1, p2, p3],
            Some(&dir),
            Some("主文件"),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|_| panic!("failed to create 3-page primary fixture"));

        let (insert_pdf, _, _) = execute_merge(
            &qpdf,
            &[ins1, ins2],
            Some(&dir),
            Some("插入來源"),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|_| panic!("failed to create 2-page insert fixture"));

        let primary_before = fs::read(&primary_pdf).unwrap();
        let insert_before = fs::read(&insert_pdf).unwrap();

        // Compose:
        // 1. Primary p.3 (500x500, 0 deg)  [reordered to front; Primary p.2 deleted]
        // 2. Insert  p.2 (800x600, +180 deg) [inserted from second PDF & rotated]
        // 3. Primary p.1 (612x792, 0 deg)
        // 4. Primary p.1 (612x792, +90 deg)  [duplicated with distinct rotation]
        let specs = vec![
            ComposePageSpec {
                source_path: primary_pdf.clone(),
                source_page: 3,
                rotation_delta: 0,
            },
            ComposePageSpec {
                source_path: insert_pdf.clone(),
                source_page: 2,
                rotation_delta: 180,
            },
            ComposePageSpec {
                source_path: primary_pdf.clone(),
                source_page: 1,
                rotation_delta: 0,
            },
            ComposePageSpec {
                source_path: primary_pdf.clone(),
                source_page: 1,
                rotation_delta: 90,
            },
        ];

        // Even if user passes colliding output name "插入來源.pdf", source must never be overwritten!
        let (out_path, out_pages, _) = execute_page_compose(
            &qpdf,
            &primary_pdf,
            &specs,
            Some(&dir),
            Some("插入來源.pdf"),
            cancel,
        )
        .await
        .unwrap_or_else(|_| panic!("execute_page_compose failed"));

        assert_eq!(out_pages, 4);
        assert_ne!(out_path, primary_pdf);
        assert_ne!(out_path, insert_pdf);
        assert_eq!(fs::read(&primary_pdf).unwrap(), primary_before);
        assert_eq!(fs::read(&insert_pdf).unwrap(), insert_before);

        // Inspect qpdf --json to verify exact page order (MediaBox widths) and exact rotations!
        let exe = qpdf.locate_executable().unwrap();
        let json_out = std::process::Command::new(exe)
            .arg("--json")
            .arg(&out_path)
            .output()
            .unwrap();
        assert!(json_out.status.success());

        let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
        let pages_arr = parsed["pages"].as_array().unwrap();
        assert_eq!(pages_arr.len(), 4);

        let objects = &parsed["qpdf"][1];
        let mut widths = Vec::new();
        let mut rotations = Vec::new();

        for p_entry in pages_arr {
            let obj_ref = format!("obj:{}", p_entry["object"].as_str().unwrap());
            let dict = &objects[&obj_ref]["value"];
            let width = dict["/MediaBox"][2].as_i64().unwrap();
            let rot = dict["/Rotate"].as_i64().unwrap_or(0);
            widths.push(width);
            rotations.push(rot);
        }

        assert_eq!(widths, vec![500, 800, 612, 612]);
        assert_eq!(rotations, vec![0, 180, 0, 90]);

        let _ = fs::remove_dir_all(&dir);
    }
}

