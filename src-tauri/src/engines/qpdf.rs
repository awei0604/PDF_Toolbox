use super::{CancellationToken, EngineError, EngineStatus, PdfEngineAdapter, VersionRequirement};
use serde::Serialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Supported qpdf operations.
#[derive(Debug, Clone)]
pub enum QpdfInput {
    /// Inspect PDF structure and verify readability (`--check`).
    Check { input_path: PathBuf },
    /// Return page count (`--show-npages`).
    ShowPageCount { input_path: PathBuf },
    /// Lossless structural optimization (object streams + flate recompression).
    OptimizeStructure {
        input_path: PathBuf,
        output_path: PathBuf,
    },
    /// Merge multiple PDFs in exact order into `output_path`.
    MergeFiles {
        input_paths: Vec<PathBuf>,
        output_path: PathBuf,
    },
    /// Extract specific validated page ranges (`1-3`, `1,3,5-7`) into `output_path`.
    ExtractPages {
        input_path: PathBuf,
        page_spec: String,
        output_path: PathBuf,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QpdfOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

pub struct QpdfAdapter {
    app_resource_dir: Option<PathBuf>,
}

impl QpdfAdapter {
    pub fn new(app_resource_dir: Option<PathBuf>) -> Self {
        Self { app_resource_dir }
    }

    fn candidate_paths(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();

        if let Some(ref res_dir) = self.app_resource_dir {
            candidates.push(res_dir.join("qpdf").join("bin").join("qpdf.exe"));
            candidates.push(res_dir.join("qpdf").join("qpdf.exe"));
        }

        // Resolve relative to the running executable (handles double-clicking target/release/pdf-toolbox.exe).
        if let Ok(exe_path) = std::env::current_exe() {
            for ancestor in exe_path.ancestors().skip(1).take(5) {
                candidates.push(ancestor.join("qpdf").join("bin").join("qpdf.exe"));
                candidates.push(
                    ancestor
                        .join("tools")
                        .join("qpdf")
                        .join("qpdf-12.4.3-msvc64")
                        .join("bin")
                        .join("qpdf.exe"),
                );
            }
        }

        // Resolve relative to current working directory as fallback.
        if let Ok(cwd) = std::env::current_dir() {
            for ancestor in cwd.ancestors().take(4) {
                candidates.push(
                    ancestor
                        .join("tools")
                        .join("qpdf")
                        .join("qpdf-12.4.3-msvc64")
                        .join("bin")
                        .join("qpdf.exe"),
                );
            }
        }

        candidates
    }

    fn parse_version(output: &str) -> Option<(String, (u32, u32, u32))> {
        for line in output.lines() {
            if let Some(rest) = line.strip_prefix("qpdf version ") {
                let ver_str = rest.trim().to_string();
                let mut parts = ver_str.split('.');
                let major = parts.next()?.parse().ok()?;
                let minor = parts.next().unwrap_or("0").parse().ok()?;
                let patch = parts.next().unwrap_or("0").parse().ok()?;
                return Some((ver_str, (major, minor, patch)));
            }
        }
        None
    }

    fn build_command(exe: &Path, args: &[OsString]) -> Command {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        cmd
    }

    async fn run_args(
        &self,
        args: &[OsString],
        mut cancel: CancellationToken,
    ) -> Result<QpdfOutput, EngineError> {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled {
                engine: self.id().to_string(),
            });
        }

        let exe = self.locate_executable().ok_or_else(|| EngineError::NotFound {
            engine: self.id().to_string(),
        })?;

        let mut child = Self::build_command(&exe, args)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| EngineError::SpawnFailed {
                engine: self.id().to_string(),
                reason: e.to_string(),
            })?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let wait_and_drain = async {
            tokio::join!(
                child.wait(),
                read_pipe_to_string(stdout_pipe),
                read_pipe_to_string(stderr_pipe),
            )
        };

        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                Err(EngineError::Cancelled {
                    engine: self.id().to_string(),
                })
            }
            (status_res, stdout, stderr) = wait_and_drain => {
                let status = status_res.map_err(|e| EngineError::SpawnFailed {
                    engine: self.id().to_string(),
                    reason: e.to_string(),
                })?;

                // qpdf exit code 0 = success, 3 = success with warnings.
                let code = status.code();
                if matches!(code, Some(0) | Some(3)) {
                    Ok(QpdfOutput {
                        stdout,
                        stderr,
                        exit_code: code,
                    })
                } else {
                    Err(EngineError::ExecutionFailed {
                        engine: self.id().to_string(),
                        code,
                        stderr: if stderr.is_empty() { stdout } else { stderr },
                    })
                }
            }
        }
    }
}

async fn read_pipe_to_string<R: tokio::io::AsyncRead + Unpin>(pipe: Option<R>) -> String {
    use tokio::io::AsyncReadExt;
    let Some(mut reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    if reader.read_to_end(&mut buf).await.is_ok() {
        String::from_utf8_lossy(&buf).trim().to_string()
    } else {
        String::new()
    }
}

impl PdfEngineAdapter for QpdfAdapter {
    type Input = QpdfInput;
    type Output = QpdfOutput;

    fn id(&self) -> &'static str {
        "qpdf"
    }

    fn name(&self) -> &'static str {
        "qpdf"
    }

    fn min_version(&self) -> VersionRequirement {
        VersionRequirement::new(11, 0, 0)
    }

    fn locate_executable(&self) -> Option<PathBuf> {
        for candidate in self.candidate_paths() {
            if candidate.is_file() {
                return Some(candidate);
            }
        }

        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join("qpdf.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        None
    }

    async fn inspect(&self) -> EngineStatus {
        let Some(exe) = self.locate_executable() else {
            return EngineStatus {
                id: self.id().to_string(),
                name: self.name().to_string(),
                available: false,
                version: None,
                executable_path: None,
                license: "Apache-2.0".to_string(),
                bundled: false,
                note: Some("找不到 qpdf.exe。請確認 tools/qpdf 或系統 PATH。".to_string()),
            };
        };

        let (_tx, cancel) = CancellationToken::pair();
        match self.run_args(&[OsString::from("--version")], cancel).await {
            Ok(out) => {
                let parsed = Self::parse_version(&out.stdout);
                let version_str = parsed.as_ref().map(|(s, _)| s.clone());
                let meets_req = parsed
                    .as_ref()
                    .map(|(_, tuple)| self.min_version().is_satisfied_by(*tuple))
                    .unwrap_or(false);

                EngineStatus {
                    id: self.id().to_string(),
                    name: self.name().to_string(),
                    available: meets_req,
                    version: version_str,
                    executable_path: Some(exe.display().to_string()),
                    license: "Apache-2.0".to_string(),
                    bundled: true,
                    note: if meets_req {
                        None
                    } else {
                        Some("qpdf 版本低於最低需求 11.0.0。".to_string())
                    },
                }
            }
            Err(err) => EngineStatus {
                id: self.id().to_string(),
                name: self.name().to_string(),
                available: false,
                version: None,
                executable_path: Some(exe.display().to_string()),
                license: "Apache-2.0".to_string(),
                bundled: false,
                note: Some(err.to_string()),
            },
        }
    }

    async fn execute(
        &self,
        input: Self::Input,
        cancel: CancellationToken,
    ) -> Result<Self::Output, EngineError> {
        match input {
            QpdfInput::Check { input_path } => {
                let args = vec![OsString::from("--check"), input_path.into_os_string()];
                self.run_args(&args, cancel).await
            }
            QpdfInput::ShowPageCount { input_path } => {
                let args = vec![OsString::from("--show-npages"), input_path.into_os_string()];
                self.run_args(&args, cancel).await
            }
            QpdfInput::OptimizeStructure {
                input_path,
                output_path,
            } => {
                let args = vec![
                    OsString::from("--compress-streams=y"),
                    OsString::from("--recompress-flate"),
                    OsString::from("--object-streams=generate"),
                    input_path.into_os_string(),
                    output_path.into_os_string(),
                ];
                self.run_args(&args, cancel).await
            }
            QpdfInput::MergeFiles {
                input_paths,
                output_path,
            } => {
                if input_paths.len() < 2 {
                    return Err(EngineError::InvalidInput(
                        "合併至少需要 2 份 PDF 檔案。".to_string(),
                    ));
                }
                let mut args = Vec::with_capacity(4 + input_paths.len() * 2);
                args.push(OsString::from("--empty"));
                args.push(OsString::from("--pages"));
                for p in input_paths {
                    args.push(p.into_os_string());
                    args.push(OsString::from("1-z"));
                }
                args.push(OsString::from("--"));
                args.push(output_path.into_os_string());
                self.run_args(&args, cancel).await
            }
            QpdfInput::ExtractPages {
                input_path,
                page_spec,
                output_path,
            } => {
                let args = vec![
                    OsString::from("--empty"),
                    OsString::from("--pages"),
                    input_path.into_os_string(),
                    OsString::from(page_spec),
                    OsString::from("--"),
                    output_path.into_os_string(),
                ];
                self.run_args(&args, cancel).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn qpdf_inspect_reports_available_and_version() {
        let adapter = QpdfAdapter::new(None);
        let status = adapter.inspect().await;
        assert!(
            status.available,
            "expected qpdf to be available, note: {:?}",
            status.note
        );
        assert_eq!(status.license, "Apache-2.0");
        assert!(
            status
                .version
                .as_deref()
                .is_some_and(|v| v.starts_with("12.")),
            "unexpected qpdf version: {:?}",
            status.version
        );
    }

    #[tokio::test]
    async fn qpdf_optimizes_valid_pdf_with_chinese_path_and_verifies_output() {
        let adapter = QpdfAdapter::new(None);
        let test_dir = std::env::temp_dir()
            .join("pdf-toolbox")
            .join(format!("qpdf_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&test_dir).unwrap();

        let src = test_dir.join("中文 測試 (範例).pdf");
        let dst = test_dir.join("中文 測試 (範例)_out.pdf");

        // Minimal valid 1-page PDF 1.4 document.
        let minimal_pdf = b"%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n\
xref\n0 5\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000115 00000 n \n\
0000000198 00000 n \n\
trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n247\n%%EOF\n";
        std::fs::write(&src, minimal_pdf).unwrap();

        let (_tx, cancel) = CancellationToken::pair();
        let pages_res = adapter
            .execute(QpdfInput::ShowPageCount { input_path: src.clone() }, cancel.clone())
            .await;
        assert_eq!(pages_res.unwrap().stdout.trim(), "1");

        let opt_res = adapter
            .execute(
                QpdfInput::OptimizeStructure {
                    input_path: src.clone(),
                    output_path: dst.clone(),
                },
                cancel.clone(),
            )
            .await;
        assert!(opt_res.is_ok(), "optimize failed: {opt_res:?}");
        assert!(dst.is_file());

        let check_res = adapter
            .execute(QpdfInput::Check { input_path: dst.clone() }, cancel)
            .await;
        assert!(check_res.is_ok(), "output check failed: {check_res:?}");

        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
