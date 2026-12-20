use super::{CancellationToken, EngineError, EngineStatus, PdfEngineAdapter, VersionRequirement};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A password that never appears in `Debug` output, logs, or error messages.
/// It is handed to qpdf through stdin (`@-` argument file) so it is also absent
/// from the process command line.
#[derive(Clone, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrintPermission {
    None,
    Low,
    Full,
}

/// Usage restrictions for AES-256 encryption. `true` means the action stays allowed.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptPermissions {
    pub print: PrintPermission,
    pub extract: bool,
    pub modify: bool,
    pub annotate: bool,
    pub assemble: bool,
}

impl EncryptPermissions {
    pub fn unrestricted() -> Self {
        Self {
            print: PrintPermission::Full,
            extract: true,
            modify: true,
            annotate: true,
            assemble: true,
        }
    }

    pub fn has_restrictions(&self) -> bool {
        self.print != PrintPermission::Full
            || !self.extract
            || !self.modify
            || !self.annotate
            || !self.assemble
    }
}

fn yn(allowed: bool) -> &'static str {
    if allowed {
        "y"
    } else {
        "n"
    }
}

#[derive(Debug, Clone)]
pub struct ComposePageSpec {
    pub source_path: PathBuf,
    pub source_page: u32,
    /// Relative clockwise rotation in degrees: 0, 90, 180, or 270.
    pub rotation_delta: u16,
}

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
    /// Unpacks PDF 1.5+ object streams (`--object-streams=disable`) so `lopdf` can parse cleanly.
    DisableObjectStreams {
        input_path: PathBuf,
        output_path: PathBuf,
    },
    /// Extracts a single page with object streams disabled for clean fast editor previews.
    ExtractSinglePageUncompressed {
        input_path: PathBuf,
        page_number: u32,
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
    /// Compose an arbitrary sequence of pages from one or more source PDFs with per-page relative rotations.
    ComposePages {
        pages: Vec<ComposePageSpec>,
        output_path: PathBuf,
    },
    /// `--check` for a possibly password-protected file.
    CheckWithPassword {
        input_path: PathBuf,
        password: Option<Secret>,
    },
    /// `--show-npages` for a possibly password-protected file.
    PageCountWithPassword {
        input_path: PathBuf,
        password: Option<Secret>,
    },
    /// qpdf JSON (`encrypt` only, or `pages` + `encrypt` + object dump when `full`).
    InspectJson {
        input_path: PathBuf,
        password: Option<Secret>,
        full: bool,
    },
    /// Re-write the file with AES-256 encryption. `open_password` unlocks an already encrypted source.
    Encrypt {
        input_path: PathBuf,
        output_path: PathBuf,
        open_password: Option<Secret>,
        user_password: Secret,
        owner_password: Secret,
        permissions: EncryptPermissions,
    },
    /// Write an unencrypted copy of a password-protected file.
    Decrypt {
        input_path: PathBuf,
        output_path: PathBuf,
        password: Option<Secret>,
    },
    /// Apply a qpdf JSON patch (`--update-from-json`); keeps encryption and all other objects.
    UpdateFromJson {
        input_path: PathBuf,
        output_path: PathBuf,
        json_path: PathBuf,
        password: Option<Secret>,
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
    #[cfg(test)]
    override_exe: Option<PathBuf>,
}

impl QpdfAdapter {
    pub fn new(app_resource_dir: Option<PathBuf>) -> Self {
        Self {
            app_resource_dir,
            #[cfg(test)]
            override_exe: None,
        }
    }

    #[cfg(test)]
    pub fn with_override_exe(path: PathBuf) -> Self {
        Self {
            app_resource_dir: None,
            override_exe: Some(path),
        }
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

    fn build_command(exe: &Path, args: &[OsString], piped_stdin: bool) -> Command {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(if piped_stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        cmd
    }

    /// Formats a sequence of 1-based page numbers, collapsing consecutive ascending runs
    /// (e.g. `[1, 2, 3, 5, 5, 7, 8]` -> `"1-3,5,5,7-8"`) to keep CLI arguments compact.
    fn format_page_run(nums: &[u32]) -> String {
        let mut tokens: Vec<String> = Vec::new();
        let mut i = 0;
        while i < nums.len() {
            let start = nums[i];
            let mut end = start;
            while i + 1 < nums.len() && nums[i + 1] == end + 1 {
                end = nums[i + 1];
                i += 1;
            }
            if end > start {
                tokens.push(format!("{start}-{end}"));
            } else {
                tokens.push(start.to_string());
            }
            i += 1;
        }
        tokens.join(",")
    }

    pub fn build_compose_args(
        pages: &[ComposePageSpec],
        output_path: &Path,
    ) -> Result<Vec<OsString>, EngineError> {
        if pages.is_empty() {
            return Err(EngineError::InvalidInput(
                "輸出文件至少需要保留 1 頁。".to_string(),
            ));
        }

        let mut args = Vec::new();
        args.push(OsString::from("--empty"));
        args.push(OsString::from("--pages"));

        // Coalesce consecutive pages sharing the same source PDF path.
        let mut idx = 0;
        while idx < pages.len() {
            let current_source = &pages[idx].source_path;
            let mut run_pages = Vec::new();
            while idx < pages.len() && &pages[idx].source_path == current_source {
                if pages[idx].source_page == 0 {
                    return Err(EngineError::InvalidInput(
                        "頁碼必須從 1 開始。".to_string(),
                    ));
                }
                run_pages.push(pages[idx].source_page);
                idx += 1;
            }
            args.push(current_source.clone().into_os_string());
            args.push(OsString::from(Self::format_page_run(&run_pages)));
        }

        args.push(OsString::from("--"));

        // Group 1-based output page indices by relative clockwise rotation angle.
        let mut rot_90 = Vec::new();
        let mut rot_180 = Vec::new();
        let mut rot_270 = Vec::new();

        for (i, item) in pages.iter().enumerate() {
            let out_page = (i + 1) as u32;
            match item.rotation_delta % 360 {
                0 => {}
                90 => rot_90.push(out_page),
                180 => rot_180.push(out_page),
                270 => rot_270.push(out_page),
                other => {
                    return Err(EngineError::InvalidInput(format!(
                        "不支援的旋轉角度：{other}（僅支援 90 度倍數）。"
                    )));
                }
            }
        }

        if !rot_90.is_empty() {
            args.push(OsString::from(format!(
                "--rotate=+90:{}",
                Self::format_page_run(&rot_90)
            )));
        }
        if !rot_180.is_empty() {
            args.push(OsString::from(format!(
                "--rotate=+180:{}",
                Self::format_page_run(&rot_180)
            )));
        }
        if !rot_270.is_empty() {
            args.push(OsString::from(format!(
                "--rotate=+270:{}",
                Self::format_page_run(&rot_270)
            )));
        }

        args.push(output_path.as_os_str().to_os_string());
        Ok(args)
    }

    /// Builds `[plain flags..., @-, files...]` plus the stdin argument file holding every secret.
    /// Returns no stdin payload when nothing secret is needed.
    fn secret_args(
        plain_flags: &[&str],
        open_password: Option<&Secret>,
        extra_secret_lines: Vec<String>,
        files: &[OsString],
    ) -> Result<(Vec<OsString>, Option<Vec<u8>>), EngineError> {
        let mut lines: Vec<String> = Vec::new();
        if let Some(pw) = open_password.filter(|p| !p.is_empty()) {
            lines.push(format!("--password={}", pw.expose()));
        }
        lines.extend(extra_secret_lines);

        for line in &lines {
            if line.contains('\n') || line.contains('\r') {
                return Err(EngineError::InvalidInput(
                    "密碼不可包含換行字元。".to_string(),
                ));
            }
        }

        let mut args: Vec<OsString> = plain_flags.iter().map(OsString::from).collect();
        let stdin = if lines.is_empty() {
            None
        } else {
            args.push(OsString::from("@-"));
            let mut payload = lines.join("\n");
            payload.push('\n');
            Some(payload.into_bytes())
        };
        args.extend(files.iter().cloned());
        Ok((args, stdin))
    }

    async fn run_args(
        &self,
        args: &[OsString],
        cancel: CancellationToken,
    ) -> Result<QpdfOutput, EngineError> {
        self.run_args_stdin(args, None, cancel).await
    }

    /// Runs qpdf, optionally feeding an argument file through stdin (`@-` must then be in `args`).
    async fn run_args_stdin(
        &self,
        args: &[OsString],
        stdin_data: Option<Vec<u8>>,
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

        let mut child = Self::build_command(&exe, args, stdin_data.is_some())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| EngineError::SpawnFailed {
                engine: self.id().to_string(),
                reason: e.to_string(),
            })?;

        if let Some(data) = stdin_data {
            use tokio::io::AsyncWriteExt;
            if let Some(mut stdin) = child.stdin.take() {
                // qpdf may exit before reading everything (e.g. bad input file); that is not an error here.
                let _ = stdin.write_all(&data).await;
                let _ = stdin.shutdown().await;
            }
        }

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
        #[cfg(test)]
        if let Some(ref forced) = self.override_exe {
            return if forced.is_file() {
                Some(forced.clone())
            } else {
                None
            };
        }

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
            QpdfInput::DisableObjectStreams {
                input_path,
                output_path,
            } => {
                let args = vec![
                    OsString::from("--object-streams=disable"),
                    input_path.into_os_string(),
                    output_path.into_os_string(),
                ];
                self.run_args(&args, cancel).await
            }
            QpdfInput::ExtractSinglePageUncompressed {
                input_path,
                page_number,
                output_path,
            } => {
                let args = vec![
                    OsString::from("--empty"),
                    OsString::from("--pages"),
                    input_path.into_os_string(),
                    OsString::from(page_number.to_string()),
                    OsString::from("--"),
                    OsString::from("--object-streams=disable"),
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
            QpdfInput::ComposePages { pages, output_path } => {
                let args = Self::build_compose_args(&pages, &output_path)?;
                self.run_args(&args, cancel).await
            }
            QpdfInput::CheckWithPassword {
                input_path,
                password,
            } => {
                let (args, stdin) = Self::secret_args(
                    &["--check"],
                    password.as_ref(),
                    Vec::new(),
                    &[input_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
            }
            QpdfInput::PageCountWithPassword {
                input_path,
                password,
            } => {
                let (args, stdin) = Self::secret_args(
                    &["--show-npages"],
                    password.as_ref(),
                    Vec::new(),
                    &[input_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
            }
            QpdfInput::InspectJson {
                input_path,
                password,
                full,
            } => {
                let mut plain = vec!["--json=2"];
                if full {
                    plain.extend(["--json-key=pages", "--json-key=encrypt", "--json-key=qpdf"]);
                } else {
                    plain.push("--json-key=encrypt");
                }
                let (args, stdin) = Self::secret_args(
                    &plain,
                    password.as_ref(),
                    Vec::new(),
                    &[input_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
            }
            QpdfInput::Encrypt {
                input_path,
                output_path,
                open_password,
                user_password,
                owner_password,
                permissions,
            } => {
                let secret_lines = vec![
                    "--encrypt".to_string(),
                    format!("--user-password={}", user_password.expose()),
                    format!("--owner-password={}", owner_password.expose()),
                    "--bits=256".to_string(),
                    format!(
                        "--print={}",
                        match permissions.print {
                            PrintPermission::None => "none",
                            PrintPermission::Low => "low",
                            PrintPermission::Full => "full",
                        }
                    ),
                    format!("--extract={}", yn(permissions.extract)),
                    format!("--modify-other={}", yn(permissions.modify)),
                    format!("--annotate={}", yn(permissions.annotate)),
                    format!("--form={}", yn(permissions.annotate)),
                    format!("--assemble={}", yn(permissions.assemble)),
                    "--".to_string(),
                ];
                let (args, stdin) = Self::secret_args(
                    &[],
                    open_password.as_ref(),
                    secret_lines,
                    &[input_path.into_os_string(), output_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
            }
            QpdfInput::UpdateFromJson {
                input_path,
                output_path,
                json_path,
                password,
            } => {
                let mut flag = OsString::from("--update-from-json=");
                flag.push(json_path.as_os_str());
                let (args, stdin) = Self::secret_args(
                    &[],
                    password.as_ref(),
                    Vec::new(),
                    &[flag, input_path.into_os_string(), output_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
            }
            QpdfInput::Decrypt {
                input_path,
                output_path,
                password,
            } => {
                let (args, stdin) = Self::secret_args(
                    &["--decrypt"],
                    password.as_ref(),
                    Vec::new(),
                    &[input_path.into_os_string(), output_path.into_os_string()],
                )?;
                self.run_args_stdin(&args, stdin, cancel).await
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

    #[tokio::test]
    async fn missing_and_unlaunchable_external_engine_handled_gracefully() {
        let dir = std::env::temp_dir()
            .join("pdf-toolbox")
            .join(format!("qpdf_missing_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let missing_adapter = QpdfAdapter::with_override_exe(dir.join("nonexistent_qpdf.exe"));
        let status = missing_adapter.inspect().await;
        assert!(!status.available);
        assert!(status.executable_path.is_none());

        let (_tx, cancel) = CancellationToken::pair();
        let err = missing_adapter
            .execute(
                QpdfInput::Check {
                    input_path: dir.join("dummy.pdf"),
                },
                cancel.clone(),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::NotFound { .. }));

        let fake_exe = dir.join("broken_qpdf.exe");
        std::fs::write(&fake_exe, b"not a valid PE executable").unwrap();
        let broken_adapter = QpdfAdapter::with_override_exe(fake_exe);
        assert!(!broken_adapter.inspect().await.available);

        let err2 = broken_adapter
            .execute(
                QpdfInput::Check {
                    input_path: dir.join("dummy.pdf"),
                },
                cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err2,
            EngineError::SpawnFailed { .. } | EngineError::ExecutionFailed { .. }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
