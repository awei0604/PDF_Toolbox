use super::{CancellationToken, EngineError, EngineStatus, PdfEngineAdapter, VersionRequirement};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const DEFAULT_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OfficeDocKind {
    Word,
    PowerPoint,
}

impl OfficeDocKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "doc" | "docx" => Some(Self::Word),
            "ppt" | "pptx" => Some(Self::PowerPoint),
            _ => None,
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Word => "Word",
            Self::PowerPoint => "PowerPoint",
        }
    }

    pub fn export_filter(self) -> &'static str {
        match self {
            Self::Word => "pdf:writer_pdf_Export",
            Self::PowerPoint => "pdf:impress_pdf_Export",
        }
    }
}

/// Structured error categories for Office -> PDF conversion failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OfficeErrorCategory {
    Environment,
    Engine,
    Document,
    Output,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficeConvertError {
    pub category: OfficeErrorCategory,
    pub message: String,
    pub suggestion: String,
}

impl OfficeConvertError {
    pub fn new(category: OfficeErrorCategory, message: impl Into<String>, suggestion: impl Into<String>) -> Self {
        Self {
            category,
            message: message.into(),
            suggestion: suggestion.into(),
        }
    }

    pub fn environment(msg: impl Into<String>, sug: impl Into<String>) -> Self {
        Self::new(OfficeErrorCategory::Environment, msg, sug)
    }

    pub fn engine(msg: impl Into<String>, sug: impl Into<String>) -> Self {
        Self::new(OfficeErrorCategory::Engine, msg, sug)
    }

    pub fn document(msg: impl Into<String>, sug: impl Into<String>) -> Self {
        Self::new(OfficeErrorCategory::Document, msg, sug)
    }

    pub fn output(msg: impl Into<String>, sug: impl Into<String>) -> Self {
        Self::new(OfficeErrorCategory::Output, msg, sug)
    }

    pub fn cancelled() -> Self {
        Self::new(
            OfficeErrorCategory::Cancelled,
            "使用者已取消轉換。",
            "如需重新處理，請再次點擊開始轉換。",
        )
    }
}

#[derive(Debug, Clone)]
pub struct LibreOfficeConvertInput {
    pub input_path: PathBuf,
    pub output_dir: PathBuf,
    pub doc_kind: OfficeDocKind,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct LibreOfficeConvertOutput {
    pub temp_pdf_path: PathBuf,
    pub temp_root_dir: PathBuf,
    pub stderr: String,
}

/// Validates a source Office document's existence, readability, extension, size,
/// and basic magic bytes without reading full file content.
pub fn validate_office_source_file(path: &Path) -> Result<(OfficeDocKind, u64), OfficeConvertError> {
    if !path.exists() {
        return Err(OfficeConvertError::document(
            "找不到指定的 Office 檔案。",
            "請確認檔案是否被移動、重新命名或位於未連線的磁碟。",
        ));
    }
    let meta = fs::metadata(path).map_err(|e| {
        OfficeConvertError::document(
            format!("無法讀取檔案資訊：{e}"),
            "請確認您具有此檔案的讀取權限。",
        )
    })?;
    if !meta.is_file() {
        return Err(OfficeConvertError::document(
            "選取的路徑不是一般檔案。",
            "請選取 .doc、.docx、.ppt 或 .pptx 文件檔案。",
        ));
    }
    let Some(kind) = OfficeDocKind::from_path(path) else {
        return Err(OfficeConvertError::document(
            "不支援的檔案格式。",
            "目前僅支援 Word（.doc、.docx）與 PowerPoint（.ppt、.pptx）。",
        ));
    };
    let size = meta.len();
    if size == 0 {
        return Err(OfficeConvertError::document(
            "檔案為空白（0 位元組），無法轉換。",
            "請確認檔案是否損毀或尚未儲存完成。",
        ));
    }

    let mut file = fs::File::open(path).map_err(|e| {
        OfficeConvertError::document(
            format!("無法開啟檔案進行讀取：{e}"),
            "請確認檔案未受系統鎖定且具備讀取權限。",
        )
    })?;
    let mut header = [0u8; 8];
    let n = file.read(&mut header).map_err(|e| {
        OfficeConvertError::document(
            format!("讀取檔案標頭失敗：{e}"),
            "檔案可能已損毀或位於不穩定的儲存裝置。",
        )
    })?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let header_ok = match ext.as_str() {
        "docx" | "pptx" => n >= 2 && header[0] == 0x50 && header[1] == 0x4B, // ZIP/OOXML
        "doc" | "ppt" => {
            // Standard OLE2 Compound File, or RTF/XML files saved with .doc extension
            let is_ole2 = n >= 4
                && header[0] == 0xD0
                && header[1] == 0xCF
                && header[2] == 0x11
                && header[3] == 0xE0;
            let is_rtf = n >= 5 && header.starts_with(b"{\\rtf");
            let is_xml_or_html = n >= 1 && header[0] == b'<';
            let is_zip = n >= 2 && header[0] == 0x50 && header[1] == 0x4B;
            is_ole2 || is_rtf || is_xml_or_html || is_zip
        }
        _ => false,
    };

    if !header_ok {
        return Err(OfficeConvertError::document(
            format!("「.{ext}」檔案內容格式不符或可能已損毀。"),
            "請以 Word / PowerPoint 開啟並確認檔案是否正常，或重新另存新檔後再試。",
        ));
    }

    Ok((kind, size))
}

/// Checks that `dir` exists and is writable by creating and immediately removing a probe file.
pub fn validate_output_dir_writable(dir: &Path) -> Result<(), OfficeConvertError> {
    if !dir.exists() {
        return Err(OfficeConvertError::output(
            format!("輸出資料夾不存在：{}", dir.display()),
            "請重新選擇有效的輸出資料夾。",
        ));
    }
    if !dir.is_dir() {
        return Err(OfficeConvertError::output(
            format!("輸出路徑不是資料夾：{}", dir.display()),
            "請選擇可寫入的資料夾路徑。",
        ));
    }
    let probe = dir.join(format!(".pdftoolbox-write-check-{}", uuid::Uuid::new_v4()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(OfficeConvertError::output(
            format!("輸出資料夾無法寫入：{e}"),
            "請確認資料夾權限、唯讀狀態或磁碟剩餘空間，或改選其他資料夾。",
        )),
    }
}

/// Formats a Windows path as a `file:///` URI suitable for LibreOffice `-env:UserInstallation=...`.
fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let cleaned = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|s| format!(r"\\{s}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(|s| s.to_string()))
        .unwrap_or_else(|| raw.to_string())
        .replace('\\', "/");

    let mut encoded = String::with_capacity(cleaned.len() + 16);
    for b in cleaned.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                encoded.push(b as char);
            }
            _ => encoded.push_str(&format!("%{b:02X}")),
        }
    }
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

/// Appends a sanitized error entry to `%LOCALAPPDATA%\PDFToolbox\logs\office-convert.log`.
/// Never records document contents or passwords.
fn append_office_error_log(
    engine_version: Option<&str>,
    ext: &str,
    exit_code: Option<i32>,
    category: OfficeErrorCategory,
    message: &str,
    stderr: &str,
) {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let log_dir = base.join("PDFToolbox").join("logs");
    if fs::create_dir_all(&log_dir).is_err() {
        return;
    }
    let log_path = log_dir.join("office-convert.log");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let truncated_stderr: String = stderr
        .replace(['\r', '\n'], " ")
        .chars()
        .take(300)
        .collect();
    let line = format!(
        "[{ts}] ver={} ext={} code={exit_code:?} cat={category:?} msg=\"{}\" stderr=\"{truncated_stderr}\"\n",
        engine_version.unwrap_or("unknown"),
        ext,
        message.replace('"', "'"),
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path) {
        let _ = f.write_all(line.as_bytes());
    }
}

/// LibreOffice adapter for local offline Word (`.doc`/`.docx`) and PowerPoint (`.ppt`/`.pptx`)
/// to PDF conversion. LibreOffice is licensed under MPL-2.0 and is used as an externally
/// installed system engine (not bundled inside the PDF Toolbox installer).
pub struct LibreOfficeAdapter {
    #[cfg(test)]
    override_exe: Option<PathBuf>,
}

impl LibreOfficeAdapter {
    pub fn new() -> Self {
        Self {
            #[cfg(test)]
            override_exe: None,
        }
    }

    #[cfg(test)]
    pub fn with_override_exe(path: PathBuf) -> Self {
        Self {
            override_exe: Some(path),
        }
    }

    fn candidate_paths(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        // Prefer Windows console launcher `soffice.com` over GUI launcher `soffice.exe`
        // so headless piped invocations exit cleanly and never hang.
        let names = ["soffice.com", "soffice.exe"];
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in names {
                    let c = dir.join(name);
                    if c.is_file() {
                        candidates.push(c);
                    }
                }
            }
        }
        for base in [
            r"C:\Program Files\LibreOffice\program",
            r"C:\Program Files (x86)\LibreOffice\program",
        ] {
            for name in names {
                candidates.push(PathBuf::from(base).join(name));
            }
        }

        #[cfg(windows)]
        if let Some(reg_path) = query_libreoffice_registry_path() {
            candidates.push(reg_path);
        }

        candidates
    }

    fn parse_version(output: &str) -> Option<(String, (u32, u32, u32))> {
        // Output example: "LibreOffice 24.8.3.2 48a6bac9e7e268aeb4c3483fcf825c94556d9f92"
        for line in output.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("LibreOffice ") {
                let token = rest.split_whitespace().next()?;
                let mut parts = token.split('.');
                let major = parts.next()?.parse().ok()?;
                let minor = parts.next().unwrap_or("0").parse().ok()?;
                let patch = parts.next().unwrap_or("0").parse().ok()?;
                return Some((token.to_string(), (major, minor, patch)));
            }
        }
        None
    }

    /// Runs full pre-flight checks on engine executable, dependencies, version, input file,
    /// and output directory before launching LibreOffice.
    pub async fn preflight_check(
        &self,
        input_path: &Path,
        output_dir: &Path,
    ) -> Result<(PathBuf, Option<String>, OfficeDocKind, u64), OfficeConvertError> {
        let Some(exe) = self.locate_executable() else {
            return Err(OfficeConvertError::environment(
                "未偵測到本機 LibreOffice 轉換引擎（soffice.exe）。",
                "請先安裝 LibreOffice 7.0 或更新版本（官方免費開源軟體），安裝完成後點擊「重新檢查引擎」。",
            ));
        };
        if !exe.is_file() {
            return Err(OfficeConvertError::environment(
                format!("轉換引擎路徑無效或無法存取：{}", exe.display()),
                "請確認 LibreOffice 安裝是否完整並具有讀取與執行權限。",
            ));
        }

        // Verify essential sibling binary dependency exists on Windows.
        if let Some(parent) = exe.parent() {
            let bin = parent.join("soffice.bin");
            if !bin.is_file() && parent.to_string_lossy().to_lowercase().contains("libreoffice") {
                return Err(OfficeConvertError::environment(
                    format!("LibreOffice 必要元件缺失：{}", bin.display()),
                    "請重新安裝或修復 LibreOffice 後再試。",
                ));
            }
        }

        // Query version to verify executable launch permission & minimum version.
        let mut ver_cmd = Command::new(&exe);
        ver_cmd
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        ver_cmd.creation_flags(CREATE_NO_WINDOW);

        let ver_out = tokio::time::timeout(Duration::from_secs(15), ver_cmd.output())
            .await
            .map_err(|_| {
                OfficeConvertError::engine(
                    "檢查 LibreOffice 版本逾時。",
                    "請確認系統未阻擋 LibreOffice 執行，或嘗試重新啟動應用程式。",
                )
            })?
            .map_err(|e| {
                OfficeConvertError::environment(
                    format!("無法啟動 LibreOffice 執行檔：{e}"),
                    "請確認防毒軟體或系統權限未封鎖 soffice.exe，並檢查安裝完整性。",
                )
            })?;

        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&ver_out.stdout),
            String::from_utf8_lossy(&ver_out.stderr)
        );
        let parsed_ver = Self::parse_version(&combined);
        let version_str = parsed_ver.as_ref().map(|(s, _)| s.clone());
        if let Some((ref ver, tuple)) = parsed_ver {
            if !self.min_version().is_satisfied_by(tuple) {
                return Err(OfficeConvertError::environment(
                    format!(
                        "LibreOffice 版本過舊（偵測到 {ver}，最低需求 {}.{}.{}）。",
                        self.min_version().major,
                        self.min_version().minor,
                        self.min_version().patch
                    ),
                    "請更新至 LibreOffice 7.0 或更新版本後再執行轉換。",
                ));
            }
        }

        let (doc_kind, size_bytes) = validate_office_source_file(input_path)?;
        validate_output_dir_writable(output_dir)?;

        Ok((exe, version_str, doc_kind, size_bytes))
    }

    /// Executes a single Office -> PDF conversion inside an isolated temporary profile and output dir.
    /// Caller is responsible for verifying the resulting PDF with qpdf, moving it safely to its
    /// destination, and removing `output.temp_root_dir`.
    pub async fn convert_single(
        &self,
        input: &LibreOfficeConvertInput,
        mut cancel: CancellationToken,
    ) -> Result<LibreOfficeConvertOutput, OfficeConvertError> {
        if cancel.is_cancelled() {
            return Err(OfficeConvertError::cancelled());
        }

        let ext = input
            .input_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let (exe, version_str, _kind, _size) = self
            .preflight_check(&input.input_path, &input.output_dir)
            .await
            .inspect_err(|err| {
                append_office_error_log(None, &ext, None, err.category, &err.message, "");
            })?;

        let temp_root = crate::fs_safe::app_temp_dir()
            .map_err(|e| {
                OfficeConvertError::output(
                    format!("無法建立暫存工作目錄：{e}"),
                    "請檢查磁碟空間與 %LOCALAPPDATA% 寫入權限。",
                )
            })?
            .join(format!("office-{}", uuid::Uuid::new_v4()));
        let profile_dir = temp_root.join("profile");
        let out_dir = temp_root.join("out");
        if let Err(e) = fs::create_dir_all(&profile_dir).and_then(|_| fs::create_dir_all(&out_dir)) {
            let _ = fs::remove_dir_all(&temp_root);
            return Err(OfficeConvertError::output(
                format!("無法建立暫存轉換資料夾：{e}"),
                "請確認磁碟空間充足且具寫入權限。",
            ));
        }

        let profile_uri = path_to_file_uri(&profile_dir);
        let args: Vec<OsString> = vec![
            OsString::from(format!("-env:UserInstallation={profile_uri}")),
            OsString::from("--headless"),
            OsString::from("--nologo"),
            OsString::from("--nodefault"),
            OsString::from("--norestore"),
            OsString::from("--nolockcheck"),
            OsString::from("--invisible"),
            OsString::from("--convert-to"),
            OsString::from(input.doc_kind.export_filter()),
            OsString::from("--outdir"),
            out_dir.clone().into_os_string(),
            input.input_path.clone().into_os_string(),
        ];

        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_root);
                let err = OfficeConvertError::engine(
                    format!("無法啟動 LibreOffice 程序：{e}"),
                    "請確認系統資源充足且防毒軟體未攔截 LibreOffice。",
                );
                append_office_error_log(
                    version_str.as_deref(),
                    &ext,
                    None,
                    err.category,
                    &err.message,
                    "",
                );
                return Err(err);
            }
        };

        let timeout_dur = Duration::from_secs(input.timeout_secs.max(10));
        let sleep = tokio::time::sleep(timeout_dur);
        tokio::pin!(sleep);

        enum WaitOutcome {
            Exited(std::io::Result<std::process::ExitStatus>),
            Cancelled,
            TimedOut,
        }

        let outcome = tokio::select! {
            status = child.wait() => WaitOutcome::Exited(status),
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                WaitOutcome::Cancelled
            }
            _ = &mut sleep => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                WaitOutcome::TimedOut
            }
        };

        let mut stderr_str = String::new();
        if let Some(mut se) = child.stderr.take() {
            use tokio::io::AsyncReadExt;
            let mut buf = Vec::new();
            let _ = se.read_to_end(&mut buf).await;
            stderr_str = String::from_utf8_lossy(&buf).trim().to_string();
        }

        match outcome {
            WaitOutcome::Cancelled => {
                let _ = fs::remove_dir_all(&temp_root);
                return Err(OfficeConvertError::cancelled());
            }
            WaitOutcome::TimedOut => {
                let _ = fs::remove_dir_all(&temp_root);
                let err = OfficeConvertError::engine(
                    format!("轉換逾時（超過 {timeout_dur:?}）。"),
                    "檔案可能過大或包含複雜物件／缺失字型，建議拆分文件後再試。",
                );
                append_office_error_log(
                    version_str.as_deref(),
                    &ext,
                    None,
                    err.category,
                    &err.message,
                    &stderr_str,
                );
                return Err(err);
            }
            WaitOutcome::Exited(Err(e)) => {
                let _ = fs::remove_dir_all(&temp_root);
                let err = OfficeConvertError::engine(
                    format!("等待 LibreOffice 結束時發生錯誤：{e}"),
                    "請重試轉換，若持續發生請檢查 LibreOffice 安裝狀態。",
                );
                append_office_error_log(
                    version_str.as_deref(),
                    &ext,
                    None,
                    err.category,
                    &err.message,
                    &stderr_str,
                );
                return Err(err);
            }
            WaitOutcome::Exited(Ok(status)) => {
                if !status.success() {
                    let _ = fs::remove_dir_all(&temp_root);
                    let err = classify_libreoffice_failure(status.code(), &stderr_str);
                    append_office_error_log(
                        version_str.as_deref(),
                        &ext,
                        status.code(),
                        err.category,
                        &err.message,
                        &stderr_str,
                    );
                    return Err(err);
                }
            }
        }

        // Locate the generated PDF inside the isolated temp output directory.
        let mut found_pdf: Option<PathBuf> = None;
        if let Ok(entries) = fs::read_dir(&out_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                {
                    found_pdf = Some(p);
                    break;
                }
            }
        }

        let Some(temp_pdf_path) = found_pdf else {
            let _ = fs::remove_dir_all(&temp_root);
            let err = classify_libreoffice_failure(None, &stderr_str);
            append_office_error_log(
                version_str.as_deref(),
                &ext,
                Some(0),
                err.category,
                "LibreOffice 未產生輸出 PDF 檔案。",
                &stderr_str,
            );
            return Err(OfficeConvertError::engine(
                if stderr_str.is_empty() {
                    "轉換程序結束但未產生 PDF 檔案。".to_string()
                } else {
                    format!("轉換程序結束但未產生 PDF 檔案：{stderr_str}")
                },
                "檔案可能已加密、損毀或含 LibreOffice 不支援的內容，請嘗試以原軟體開啟並另存新檔。",
            ));
        };

        Ok(LibreOfficeConvertOutput {
            temp_pdf_path,
            temp_root_dir: temp_root,
            stderr: stderr_str,
        })
    }
}

impl Default for LibreOfficeAdapter {
    fn default() -> Self {
        Self::new()
    }
}

fn classify_libreoffice_failure(code: Option<i32>, stderr: &str) -> OfficeConvertError {
    let lower = stderr.to_lowercase();
    if lower.contains("password") || lower.contains("encrypted") {
        return OfficeConvertError::document(
            "文件受密碼保護或加密，無法自動轉換。",
            "請先以 Office 解除密碼並另存未加密檔案後再轉換。",
        );
    }
    if lower.contains("could not load")
        || lower.contains("corrupt")
        || lower.contains("source file could not be loaded")
        || lower.contains("unsupported")
    {
        return OfficeConvertError::document(
            "LibreOffice 無法讀取此文件（可能損毀或格式不相容）。",
            "請確認原始文件可正常開啟，並嘗試重新另存為 .docx 或 .pptx 後再試。",
        );
    }
    if lower.contains("permission denied") || lower.contains("cannot create") || lower.contains("no space") {
        return OfficeConvertError::output(
            "輸出檔案寫入失敗（權限不足或磁碟空間不足）。",
            "請確認輸出資料夾權限及可用磁碟空間。",
        );
    }
    let detail = if stderr.is_empty() {
        format!("LibreOffice 異常結束（錯誤碼：{code:?}）。")
    } else {
        let short: String = stderr.chars().take(180).collect();
        format!("LibreOffice 轉換失敗（錯誤碼：{code:?}）：{short}")
    };
    OfficeConvertError::engine(
        detail,
        "請確認文件是否包含特殊物件或缺少字型，或檢查 %LOCALAPPDATA%\\PDFToolbox\\logs\\office-convert.log。",
    )
}

#[cfg(windows)]
fn query_libreoffice_registry_path() -> Option<PathBuf> {
    use std::process::Command as StdCommand;
    for key in [
        r"HKLM\SOFTWARE\LibreOffice\UNO\InstallPath",
        r"HKLM\SOFTWARE\WOW6432Node\LibreOffice\UNO\InstallPath",
    ] {
        let mut cmd = StdCommand::new("reg.exe");
        cmd.args(["query", key, "/ve"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(pos) = line.find("REG_SZ") {
                        let val = line[pos + "REG_SZ".len()..].trim();
                        for name in ["soffice.com", "soffice.exe"] {
                            let exe = PathBuf::from(val).join(name);
                            if exe.is_file() {
                                return Some(exe);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

impl PdfEngineAdapter for LibreOfficeAdapter {
    type Input = LibreOfficeConvertInput;
    type Output = LibreOfficeConvertOutput;

    fn id(&self) -> &'static str {
        "libreoffice"
    }

    fn name(&self) -> &'static str {
        "LibreOffice"
    }

    fn min_version(&self) -> VersionRequirement {
        VersionRequirement::new(7, 0, 0)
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
                license: "MPL-2.0".to_string(),
                bundled: false,
                note: Some(
                    "未偵測到本機 LibreOffice；Word / PowerPoint 轉 PDF 需由使用者自行安裝 LibreOffice（不納入預設安裝包）。"
                        .to_string(),
                ),
            };
        };

        let mut cmd = Command::new(&exe);
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        match tokio::time::timeout(Duration::from_secs(10), cmd.output()).await {
            Ok(Ok(out)) => {
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                let parsed = Self::parse_version(&text);
                if let Some((ver, tuple)) = parsed {
                    let ok = self.min_version().is_satisfied_by(tuple);
                    EngineStatus {
                        id: self.id().to_string(),
                        name: self.name().to_string(),
                        available: ok,
                        version: Some(ver),
                        executable_path: Some(exe.display().to_string()),
                        license: "MPL-2.0".to_string(),
                        bundled: false,
                        note: Some(if ok {
                            "偵測到本機 LibreOffice，支援離線轉換 .doc / .docx / .ppt / .pptx 為 PDF。".to_string()
                        } else {
                            "偵測到的 LibreOffice 版本過舊，請更新至 7.0 或更新版本。".to_string()
                        }),
                    }
                } else {
                    EngineStatus {
                        id: self.id().to_string(),
                        name: self.name().to_string(),
                        available: false,
                        version: None,
                        executable_path: Some(exe.display().to_string()),
                        license: "MPL-2.0".to_string(),
                        bundled: false,
                        note: Some("無法解析 LibreOffice 版本資訊，請確認安裝是否完整。".to_string()),
                    }
                }
            }
            _ => EngineStatus {
                id: self.id().to_string(),
                name: self.name().to_string(),
                available: false,
                version: None,
                executable_path: Some(exe.display().to_string()),
                license: "MPL-2.0".to_string(),
                bundled: false,
                note: Some("找到 soffice.exe 但無法啟動或回應逾時，請檢查執行權限。".to_string()),
            },
        }
    }

    async fn execute(
        &self,
        input: Self::Input,
        cancel: CancellationToken,
    ) -> Result<Self::Output, EngineError> {
        self.convert_single(&input, cancel).await.map_err(|e| match e.category {
            OfficeErrorCategory::Cancelled => EngineError::Cancelled {
                engine: self.name().to_string(),
            },
            OfficeErrorCategory::Environment => EngineError::NotFound {
                engine: format!("{}: {}", self.name(), e.message),
            },
            _ => EngineError::ExecutionFailed {
                engine: self.name().to_string(),
                code: None,
                stderr: e.message,
            },
        })
    }
}

pub fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::office_convert::convert_single_office_file_verified;
    use crate::engines::qpdf::QpdfAdapter;

    #[test]
    fn validates_extensions_headers_and_output_dir() {
        let dir = std::env::temp_dir().join(format!("lo-val-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let txt = dir.join("bad.txt");
        fs::write(&txt, b"hello").unwrap();
        let err = validate_office_source_file(&txt).unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Document);

        let empty = dir.join("empty.docx");
        fs::write(&empty, b"").unwrap();
        let err = validate_office_source_file(&empty).unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Document);

        let corrupt = dir.join("corrupt.docx");
        fs::write(&corrupt, b"NOT_A_ZIP_FILE").unwrap();
        let err = validate_office_source_file(&corrupt).unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Document);

        let missing_dir = dir.join("does_not_exist");
        let err = validate_output_dir_writable(&missing_dir).unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Output);

        assert!(validate_output_dir_writable(&dir).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn missing_engine_reports_environment_category() {
        let dir = std::env::temp_dir().join(format!("lo-miss-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let rtf = dir.join("sample.doc");
        fs::write(&rtf, b"{\\rtf1\\ansi Hello World\\par}").unwrap();

        let adapter = LibreOfficeAdapter::with_override_exe(dir.join("missing_soffice.exe"));
        let status = adapter.inspect().await;
        assert!(!status.available);

        let (_tx, cancel) = CancellationToken::pair();
        let err = adapter
            .preflight_check(&rtf, &dir)
            .await
            .unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Environment);
        let _ = cancel;

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn converts_real_word_rtf_doc_and_handles_conflict_and_cancel() {
        let adapter = LibreOfficeAdapter::new();
        let status = adapter.inspect().await;
        if !status.available {
            eprintln!("Skipping live LibreOffice test: soffice.exe not installed.");
            return;
        }

        let dir = std::env::temp_dir().join(format!("lo-live-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let out_dir = dir.join("out");
        fs::create_dir_all(&out_dir).unwrap();

        // Create a valid 2-page RTF Word document (.doc)
        let doc_path = dir.join("report.doc");
        fs::write(
            &doc_path,
            b"{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0 Arial;}}\\f0\\fs28 Page One Title\\par\\page Page Two Content\\par}",
        )
        .unwrap();

        // Pre-create a conflicting sample output file to verify safe conflict renaming.
        let conflict_pdf = out_dir.join("report.pdf");
        fs::write(&conflict_pdf, b"%PDF-1.4 existing").unwrap();

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let (dest, bytes, pages) =
            convert_single_office_file_verified(&adapter, &qpdf, &doc_path, Some(&out_dir), cancel)
                .await
                .unwrap();

        assert_ne!(dest, conflict_pdf, "must never overwrite existing report.pdf");
        assert!(dest.is_file());
        assert!(bytes > 0);
        assert_eq!(pages, 2);
        assert_eq!(
            fs::read(&conflict_pdf).unwrap(),
            b"%PDF-1.4 existing",
            "existing PDF must stay untouched"
        );

        // Cancellation test
        let (tx, cancel_now) = CancellationToken::pair();
        let _ = tx.send(true);
        let err = convert_single_office_file_verified(
            &adapter,
            &qpdf,
            &doc_path,
            Some(&out_dir),
            cancel_now,
        )
        .await
        .unwrap_err();
        assert_eq!(err.category, OfficeErrorCategory::Cancelled);

        let _ = fs::remove_dir_all(&dir);
    }
}
