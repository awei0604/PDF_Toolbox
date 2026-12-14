use super::pdf_metadata::{read_editable, EditableMetadata};
use crate::engines::{
    qpdf::{EncryptPermissions, QpdfAdapter, QpdfInput, Secret},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{cleanup_temp_file, commit_temp_to_output, create_temp_pdf_path, resolve_safe_output_path};
use crate::tasks::TaskRegistry;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

/// PDF 2.0 AES-256 (R=6) limits the UTF-8 encoded password to 127 bytes.
const MAX_PASSWORD_BYTES: usize = 127;

// ---------------------------------------------------------------------------
// Document information
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSizeGroup {
    pub width_pt: f64,
    pub height_pt: f64,
    pub count: u32,
    pub first_page: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsInfo {
    pub print_high: bool,
    pub print_low: bool,
    pub extract: bool,
    pub modify: bool,
    pub modify_annotations: bool,
    pub modify_forms: bool,
    pub modify_assembly: bool,
    pub modify_other: bool,
    pub accessibility: bool,
}

impl PermissionsInfo {
    /// True when nothing other than accessibility access is restricted.
    pub(crate) fn is_unrestricted(&self) -> bool {
        self.print_high
            && self.print_low
            && self.extract
            && self.modify
            && self.modify_annotations
            && self.modify_forms
            && self.modify_assembly
            && self.modify_other
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptionInfo {
    pub encrypted: bool,
    /// Key length in bits (40 / 128 / 256) when readable.
    pub bits: Option<u32>,
    pub method: Option<String>,
    pub revision: Option<u32>,
    pub owner_password_matched: bool,
    pub user_password_matched: bool,
    pub permissions: Option<PermissionsInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfInfoResult {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    /// `ok`, `needsPassword`, `wrongPassword` or `error`.
    pub status: String,
    pub error: Option<String>,
    pub page_count: Option<u32>,
    pub page_sizes: Vec<PageSizeGroup>,
    pub pdf_version: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub modification_date: Option<String>,
    pub encryption: Option<EncryptionInfo>,
    /// Editable properties (only for documents that could be read).
    pub metadata: Option<EditableMetadata>,
}

impl PdfInfoResult {
    fn empty(path: &Path, status: &str, error: Option<String>) -> Self {
        let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Self {
            path: path.display().to_string(),
            file_name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("PDF")
                .to_string(),
            size_bytes,
            status: status.to_string(),
            error,
            page_count: None,
            page_sizes: Vec::new(),
            pdf_version: None,
            title: None,
            author: None,
            subject: None,
            creator: None,
            producer: None,
            creation_date: None,
            modification_date: None,
            encryption: None,
            metadata: None,
        }
    }
}

fn is_password_error(stderr: &str) -> bool {
    stderr.to_lowercase().contains("invalid password")
}

pub(crate) fn parse_encryption(root: &Value) -> EncryptionInfo {
    let enc = &root["encrypt"];
    let caps = &enc["capabilities"];
    let cap = |key: &str| caps[key].as_bool().unwrap_or(true);
    let encrypted = enc["encrypted"].as_bool().unwrap_or(false);
    let params = &enc["parameters"];

    EncryptionInfo {
        encrypted,
        bits: params["bits"].as_u64().filter(|b| *b > 0).map(|b| b as u32),
        method: params["method"]
            .as_str()
            .filter(|m| *m != "none")
            .map(ToString::to_string),
        revision: params["R"].as_u64().filter(|r| *r > 0).map(|r| r as u32),
        owner_password_matched: enc["ownerpasswordmatched"].as_bool().unwrap_or(false),
        user_password_matched: enc["userpasswordmatched"].as_bool().unwrap_or(false),
        permissions: encrypted.then(|| PermissionsInfo {
            print_high: cap("printhigh"),
            print_low: cap("printlow"),
            extract: cap("extract"),
            modify: cap("modify"),
            modify_annotations: cap("modifyannotations"),
            modify_forms: cap("modifyforms"),
            modify_assembly: cap("modifyassembly"),
            modify_other: cap("modifyother"),
            accessibility: cap("accessibility"),
        }),
    }
}

/// Decodes a qpdf JSON string. Only `u:` (text string) values are shown; binary strings are skipped.
pub(crate) fn json_text(value: &Value) -> Option<String> {
    let text = value.as_str()?.strip_prefix("u:")?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Formats a PDF date string (`D:YYYYMMDDHHmmSS+08'00'`) as `YYYY-MM-DD HH:mm:ss (UTC+08:00)`.
pub(crate) fn format_pdf_date(raw: &str) -> String {
    let body = raw.strip_prefix("D:").unwrap_or(raw);
    let digit_count = body.chars().take_while(char::is_ascii_digit).count();
    let digits = &body[..digit_count];
    if digits.len() < 4 {
        return raw.to_string();
    }

    let part = |from: usize, len: usize, default: &str| -> String {
        if digits.len() >= from + len {
            digits[from..from + len].to_string()
        } else {
            default.to_string()
        }
    };
    let mut out = format!("{}-{}-{}", &digits[..4], part(4, 2, "01"), part(6, 2, "01"));
    if digits.len() >= 10 {
        out.push_str(&format!(
            " {}:{}:{}",
            part(8, 2, "00"),
            part(10, 2, "00"),
            part(12, 2, "00")
        ));
    }

    let tz = &body[digit_count..];
    if tz == "Z" || tz.starts_with("Z0") {
        out.push_str(" (UTC)");
    } else if let Some(sign) = tz.chars().next().filter(|c| *c == '+' || *c == '-') {
        let nums: String = tz.chars().skip(1).filter(char::is_ascii_digit).collect();
        if nums.len() >= 2 {
            let mm = if nums.len() >= 4 { &nums[2..4] } else { "00" };
            out.push_str(&format!(" (UTC{sign}{}:{mm})", &nums[..2]));
        }
    }
    out
}

pub(crate) fn dict_of<'a>(objects: &'a Value, reference: &str) -> Option<&'a Value> {
    let entry = &objects[format!("obj:{reference}")];
    let value = &entry["value"];
    if value.is_object() {
        Some(value)
    } else {
        // Page objects are never streams, but fall back to a stream dictionary just in case.
        let stream = &entry["stream"]["dict"];
        stream.is_object().then_some(stream)
    }
}

fn number_array(value: &Value) -> Option<Vec<f64>> {
    let arr = value.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    arr.iter().map(Value::as_f64).collect()
}

/// Looks up an inheritable page attribute by walking `/Parent`.
fn inherited<'a>(objects: &'a Value, page_ref: &str, key: &str) -> Option<&'a Value> {
    let mut current = page_ref.to_string();
    for _ in 0..32 {
        let dict = dict_of(objects, &current)?;
        if let Some(v) = dict.get(key) {
            return Some(v);
        }
        current = dict.get("/Parent")?.as_str()?.to_string();
    }
    None
}

fn collect_page_sizes(root: &Value, objects: &Value) -> Vec<PageSizeGroup> {
    let Some(pages) = root["pages"].as_array() else {
        return Vec::new();
    };

    // Keyed by size in 0.1 pt units (after rotation) so near-identical sizes group together.
    let mut order: Vec<(i64, i64)> = Vec::new();
    let mut groups: HashMap<(i64, i64), PageSizeGroup> = HashMap::new();

    for (idx, page) in pages.iter().enumerate() {
        let Some(reference) = page["object"].as_str() else {
            continue;
        };
        let boxv = inherited(objects, reference, "/CropBox")
            .and_then(number_array)
            .or_else(|| inherited(objects, reference, "/MediaBox").and_then(number_array));
        let Some(b) = boxv else {
            continue;
        };
        let mut w = (b[2] - b[0]).abs();
        let mut h = (b[3] - b[1]).abs();
        let rotate = inherited(objects, reference, "/Rotate")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .rem_euclid(360);
        if rotate == 90 || rotate == 270 {
            std::mem::swap(&mut w, &mut h);
        }

        let key = ((w * 10.0).round() as i64, (h * 10.0).round() as i64);
        groups
            .entry(key)
            .and_modify(|g| g.count += 1)
            .or_insert_with(|| {
                order.push(key);
                PageSizeGroup {
                    width_pt: (w * 10.0).round() / 10.0,
                    height_pt: (h * 10.0).round() / 10.0,
                    count: 1,
                    first_page: (idx + 1) as u32,
                }
            });
    }

    order.into_iter().filter_map(|k| groups.remove(&k)).collect()
}

fn parse_info_json(path: &Path, root: &Value) -> PdfInfoResult {
    let mut result = PdfInfoResult::empty(path, "ok", None);
    let objects = &root["qpdf"][1];

    result.page_count = root["pages"].as_array().map(|p| p.len() as u32);
    result.pdf_version = root["qpdf"][0]["pdfversion"]
        .as_str()
        .map(ToString::to_string);
    result.encryption = Some(parse_encryption(root));
    result.page_sizes = collect_page_sizes(root, objects);
    result.metadata = Some(read_editable(root));

    let info_dict = objects["trailer"]["value"]["/Info"]
        .as_str()
        .and_then(|r| dict_of(objects, r));
    if let Some(info) = info_dict {
        result.title = json_text(&info["/Title"]);
        result.author = json_text(&info["/Author"]);
        result.subject = json_text(&info["/Subject"]);
        result.creator = json_text(&info["/Creator"]);
        result.producer = json_text(&info["/Producer"]);
        result.creation_date = json_text(&info["/CreationDate"]).map(|d| format_pdf_date(&d));
        result.modification_date = json_text(&info["/ModDate"]).map(|d| format_pdf_date(&d));
    }
    result
}

pub(crate) async fn read_pdf_info(
    qpdf: &QpdfAdapter,
    path: &Path,
    password: Option<Secret>,
    cancel: CancellationToken,
) -> PdfInfoResult {
    let had_password = password.as_ref().is_some_and(|p| !p.is_empty());
    let outcome = qpdf
        .execute(
            QpdfInput::InspectJson {
                input_path: path.to_path_buf(),
                password,
                full: true,
            },
            cancel,
        )
        .await;

    match outcome {
        Ok(out) => match serde_json::from_str::<Value>(&out.stdout) {
            Ok(root) => parse_info_json(path, &root),
            Err(_) => PdfInfoResult::empty(
                path,
                "error",
                Some("無法解析文件資訊，檔案可能已損壞。".to_string()),
            ),
        },
        Err(EngineError::ExecutionFailed { stderr, .. }) if is_password_error(&stderr) => {
            let mut res = PdfInfoResult::empty(
                path,
                if had_password {
                    "wrongPassword"
                } else {
                    "needsPassword"
                },
                Some(if had_password {
                    "密碼不正確，請重新輸入。".to_string()
                } else {
                    "此文件已加密，需要密碼才能讀取詳細資訊。".to_string()
                }),
            );
            res.encryption = Some(EncryptionInfo {
                encrypted: true,
                bits: None,
                method: None,
                revision: None,
                owner_password_matched: false,
                user_password_matched: false,
                permissions: None,
            });
            res
        }
        Err(EngineError::ExecutionFailed { .. }) => PdfInfoResult::empty(
            path,
            "error",
            Some("檔案已損壞或不是有效的 PDF。".to_string()),
        ),
        Err(other) => PdfInfoResult::empty(path, "error", Some(other.to_string())),
    }
}

#[tauri::command]
pub async fn inspect_pdf_info(
    app: AppHandle,
    path: String,
    password: Option<Secret>,
) -> Result<PdfInfoResult, String> {
    let input = PathBuf::from(&path);
    if !input.is_file() {
        return Err("來源檔案不存在或無法讀取。".to_string());
    }
    let qpdf = QpdfAdapter::new(app.path().resource_dir().ok());
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }
    let (_tx, cancel) = CancellationToken::pair();
    Ok(read_pdf_info(&qpdf, &input, password, cancel).await)
}

// ---------------------------------------------------------------------------
// Encrypt / decrypt job
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum SecurityAction {
    #[serde(rename_all = "camelCase")]
    Encrypt {
        user_password: Secret,
        owner_password: Secret,
        permissions: EncryptPermissions,
    },
    Decrypt,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityRequest {
    pub job_id: Option<String>,
    pub input_path: String,
    pub output_dir: Option<String>,
    /// Password needed to open the source file, when it is already encrypted.
    pub source_password: Option<Secret>,
    #[serde(flatten)]
    pub action: SecurityAction,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityFinishedEvent {
    pub job_id: String,
    pub action: String,
    /// `success`, `cancelled` or `error`.
    pub status: String,
    pub output_path: Option<String>,
    pub page_count: Option<u32>,
    pub size_bytes: Option<u64>,
    /// `needsPassword`, `wrongPassword`, `restricted`, `notEncrypted` or `other` on errors.
    pub error_kind: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug)]
pub(crate) enum SecurityFailure {
    Cancelled,
    Failed { kind: &'static str, message: String },
}

impl SecurityFailure {
    fn other(message: impl Into<String>) -> Self {
        Self::Failed {
            kind: "other",
            message: message.into(),
        }
    }
}

pub(crate) struct SecurityOutcome {
    pub output_path: PathBuf,
    pub page_count: u32,
    pub size_bytes: u64,
}

fn validate_password(label: &str, secret: &Secret) -> Result<(), String> {
    let text = secret.expose();
    if text.contains('\n') || text.contains('\r') {
        return Err(format!("{label}不可包含換行字元。"));
    }
    if text.len() > MAX_PASSWORD_BYTES {
        return Err(format!(
            "{label}過長（AES-256 上限為 {MAX_PASSWORD_BYTES} 位元組，中文字約佔 3 位元組）。"
        ));
    }
    Ok(())
}

/// Checks encryption settings before any job is spawned and fills in the owner password when the
/// user left it blank without requesting restrictions. Returns the effective owner password.
pub(crate) fn validate_encrypt_settings(
    user: &Secret,
    owner: &Secret,
    permissions: &EncryptPermissions,
) -> Result<Secret, String> {
    validate_password("開啟密碼", user)?;
    validate_password("擁有者密碼", owner)?;

    let restricted = permissions.has_restrictions();
    if user.is_empty() && !restricted {
        return Err("請設定開啟密碼，或設定擁有者密碼並勾選至少一項權限限制。".to_string());
    }
    if restricted && owner.is_empty() {
        return Err("設定權限限制時必須提供擁有者密碼，否則限制可被任何人移除。".to_string());
    }
    if restricted && owner.expose() == user.expose() {
        return Err("擁有者密碼不可與開啟密碼相同，否則持有開啟密碼的人可移除限制。".to_string());
    }
    if owner.is_empty() {
        // No restrictions requested: the owner password is irrelevant for the user; use a random,
        // never-displayed value because qpdf treats an empty owner password as insecure.
        let random = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        return Ok(Secret::new(random));
    }
    Ok(owner.clone())
}

fn map_engine_error(err: EngineError, context: &str) -> SecurityFailure {
    match err {
        EngineError::Cancelled { .. } => SecurityFailure::Cancelled,
        EngineError::ExecutionFailed { stderr, .. } if is_password_error(&stderr) => {
            SecurityFailure::Failed {
                kind: "wrongPassword",
                message: "密碼不正確。".to_string(),
            }
        }
        EngineError::ExecutionFailed { stderr, .. } => {
            SecurityFailure::other(format!("{context}：{stderr}"))
        }
        other => SecurityFailure::other(other.to_string()),
    }
}

async fn read_encryption(
    qpdf: &QpdfAdapter,
    path: &Path,
    password: Option<Secret>,
    cancel: CancellationToken,
) -> Result<EncryptionInfo, SecurityFailure> {
    let had_password = password.as_ref().is_some_and(|p| !p.is_empty());
    match qpdf
        .execute(
            QpdfInput::InspectJson {
                input_path: path.to_path_buf(),
                password,
                full: false,
            },
            cancel,
        )
        .await
    {
        Ok(out) => {
            let root: Value = serde_json::from_str(&out.stdout)
                .map_err(|_| SecurityFailure::other("無法解析文件加密資訊。"))?;
            Ok(parse_encryption(&root))
        }
        Err(EngineError::ExecutionFailed { stderr, .. }) if is_password_error(&stderr) => {
            Err(SecurityFailure::Failed {
                kind: if had_password {
                    "wrongPassword"
                } else {
                    "needsPassword"
                },
                message: if had_password {
                    "密碼不正確，請重新輸入。".to_string()
                } else {
                    "此文件已加密，請輸入開啟密碼。".to_string()
                },
            })
        }
        Err(EngineError::ExecutionFailed { .. }) => {
            Err(SecurityFailure::other("檔案已損壞或不是有效的 PDF。"))
        }
        Err(other) => Err(map_engine_error(other, "讀取文件加密資訊失敗")),
    }
}

async fn page_count(
    qpdf: &QpdfAdapter,
    path: &Path,
    password: Option<Secret>,
    cancel: CancellationToken,
) -> Result<u32, SecurityFailure> {
    let out = qpdf
        .execute(
            QpdfInput::PageCountWithPassword {
                input_path: path.to_path_buf(),
                password,
            },
            cancel,
        )
        .await
        .map_err(|e| map_engine_error(e, "讀取頁數失敗"))?;
    out.stdout
        .trim()
        .parse::<u32>()
        .map_err(|_| SecurityFailure::other("無法讀取文件頁數。"))
}

/// Runs the whole encrypt / decrypt pipeline. The source file is never modified.
pub(crate) async fn execute_security(
    qpdf: &QpdfAdapter,
    input: &Path,
    output_dir: Option<&Path>,
    source_password: Option<Secret>,
    action: &SecurityAction,
    cancel: CancellationToken,
) -> Result<SecurityOutcome, SecurityFailure> {
    // Validate settings first so mistakes are reported before touching the engine.
    let encrypt_plan = match action {
        SecurityAction::Encrypt {
            user_password,
            owner_password,
            permissions,
        } => Some((
            user_password.clone(),
            validate_encrypt_settings(user_password, owner_password, permissions)
                .map_err(SecurityFailure::other)?,
            *permissions,
        )),
        SecurityAction::Decrypt => None,
    };
    if let Some(ref pw) = source_password {
        validate_password("來源密碼", pw).map_err(SecurityFailure::other)?;
    }

    let source_enc = read_encryption(qpdf, input, source_password.clone(), cancel.clone()).await?;

    // Permission gate: qpdf itself would happily strip restrictions when opened with the user
    // password, so enforce the document's owner permissions here.
    if source_enc.encrypted {
        let unrestricted = source_enc
            .permissions
            .as_ref()
            .is_some_and(PermissionsInfo::is_unrestricted);
        if !source_enc.owner_password_matched && !unrestricted {
            return Err(SecurityFailure::Failed {
                kind: "restricted",
                message: "此文件設有使用限制，需要輸入「擁有者密碼」才能變更加密設定或移除密碼。\
                          為遵守文件權限，已拒絕處理。"
                    .to_string(),
            });
        }
    } else if matches!(action, SecurityAction::Decrypt) {
        return Err(SecurityFailure::Failed {
            kind: "notEncrypted",
            message: "此文件沒有加密，不需要移除密碼。".to_string(),
        });
    }

    if cancel.is_cancelled() {
        return Err(SecurityFailure::Cancelled);
    }

    let expected_pages = page_count(qpdf, input, source_password.clone(), cancel.clone()).await?;

    let suffix = if encrypt_plan.is_some() {
        "_encrypted"
    } else {
        "_decrypted"
    };
    let dest = resolve_safe_output_path(input, output_dir, suffix).map_err(SecurityFailure::other)?;
    let temp = create_temp_pdf_path(&uuid::Uuid::new_v4().to_string()).map_err(SecurityFailure::other)?;

    let result = run_and_verify(
        qpdf,
        input,
        &temp,
        source_password,
        encrypt_plan,
        expected_pages,
        cancel,
    )
    .await;

    let (pages, size) = match result {
        Ok(v) => v,
        Err(e) => {
            cleanup_temp_file(&temp);
            return Err(e);
        }
    };

    if let Err(err) = commit_temp_to_output(&temp, &dest, input) {
        cleanup_temp_file(&temp);
        return Err(SecurityFailure::other(err));
    }

    Ok(SecurityOutcome {
        output_path: dest,
        page_count: pages,
        size_bytes: size,
    })
}

async fn run_and_verify(
    qpdf: &QpdfAdapter,
    input: &Path,
    temp: &Path,
    source_password: Option<Secret>,
    encrypt_plan: Option<(Secret, Secret, EncryptPermissions)>,
    expected_pages: u32,
    cancel: CancellationToken,
) -> Result<(u32, u64), SecurityFailure> {
    let encrypting = encrypt_plan.is_some();
    let open_with: Option<Secret>;

    match encrypt_plan {
        Some((user, owner, permissions)) => {
            qpdf.execute(
                QpdfInput::Encrypt {
                    input_path: input.to_path_buf(),
                    output_path: temp.to_path_buf(),
                    open_password: source_password,
                    user_password: user.clone(),
                    owner_password: owner,
                    permissions,
                },
                cancel.clone(),
            )
            .await
            .map_err(|e| map_engine_error(e, "加密失敗"))?;
            open_with = (!user.is_empty()).then_some(user);
        }
        None => {
            qpdf.execute(
                QpdfInput::Decrypt {
                    input_path: input.to_path_buf(),
                    output_path: temp.to_path_buf(),
                    password: source_password,
                },
                cancel.clone(),
            )
            .await
            .map_err(|e| map_engine_error(e, "移除密碼失敗"))?;
            open_with = None;
        }
    }

    // The result must open with exactly the password the user chose.
    qpdf.execute(
        QpdfInput::CheckWithPassword {
            input_path: temp.to_path_buf(),
            password: open_with.clone(),
        },
        cancel.clone(),
    )
    .await
    .map_err(|e| match e {
        EngineError::Cancelled { .. } => SecurityFailure::Cancelled,
        other => SecurityFailure::other(format!("輸出檔案驗證失敗：{other}")),
    })?;

    let actual_pages = page_count(qpdf, temp, open_with.clone(), cancel.clone()).await?;
    if actual_pages != expected_pages {
        return Err(SecurityFailure::other(format!(
            "輸出頁數不符：預期 {expected_pages} 頁，實際 {actual_pages} 頁。"
        )));
    }

    let out_enc = read_encryption(qpdf, temp, open_with.clone(), cancel.clone()).await?;
    if encrypting {
        if !out_enc.encrypted || out_enc.bits != Some(256) {
            return Err(SecurityFailure::other("輸出檔案未正確套用 AES-256 加密。"));
        }
        if open_with.is_some() {
            // A file protected by an open password must refuse to open without it.
            match read_encryption(qpdf, temp, None, cancel.clone()).await {
                Err(SecurityFailure::Failed { kind: "needsPassword", .. }) => {}
                Err(SecurityFailure::Cancelled) => return Err(SecurityFailure::Cancelled),
                _ => {
                    return Err(SecurityFailure::other(
                        "驗證失敗：輸出檔案在未輸入密碼時仍可開啟。",
                    ))
                }
            }
        }
    } else if out_enc.encrypted {
        return Err(SecurityFailure::other("驗證失敗：輸出檔案仍處於加密狀態。"));
    }

    let size = fs::metadata(temp).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err(SecurityFailure::other("產生的輸出檔案為空。"));
    }
    Ok((actual_pages, size))
}

#[tauri::command]
pub async fn start_security_job(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: SecurityRequest,
) -> Result<String, String> {
    let input = PathBuf::from(&request.input_path);
    if !input.is_file() {
        return Err("來源檔案不存在或無法讀取。".to_string());
    }
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);
    if let Some(ref dir) = output_dir {
        if !dir.is_dir() {
            return Err("指定的輸出資料夾不存在或無法存取。".to_string());
        }
    }
    // Reject invalid encryption settings immediately, before registering a job.
    if let SecurityAction::Encrypt {
        user_password,
        owner_password,
        permissions,
    } = &request.action
    {
        validate_encrypt_settings(user_password, owner_password, permissions)?;
    }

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
    let action_label = match request.action {
        SecurityAction::Encrypt { .. } => "encrypt",
        SecurityAction::Decrypt => "decrypt",
    };

    tauri::async_runtime::spawn(async move {
        let qpdf = QpdfAdapter::new(resource_dir);
        let outcome = execute_security(
            &qpdf,
            &input,
            output_dir.as_deref(),
            request.source_password,
            &request.action,
            cancel_token,
        )
        .await;

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&job_id_for_task);
        }

        let mut event = SecurityFinishedEvent {
            job_id: job_id_for_task,
            action: action_label.to_string(),
            status: "success".to_string(),
            output_path: None,
            page_count: None,
            size_bytes: None,
            error_kind: None,
            error: None,
        };
        match outcome {
            Ok(done) => {
                event.output_path = Some(done.output_path.display().to_string());
                event.page_count = Some(done.page_count);
                event.size_bytes = Some(done.size_bytes);
            }
            Err(SecurityFailure::Cancelled) => event.status = "cancelled".to_string(),
            Err(SecurityFailure::Failed { kind, message }) => {
                event.status = "error".to_string();
                event.error_kind = Some(kind.to_string());
                event.error = Some(message);
            }
        }
        let _ = app.emit("security-finished", event);
    });

    Ok(job_id)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engines::qpdf::PrintPermission;
    use crate::fs_safe::app_temp_dir;

    pub(crate) fn write_fixture(path: &Path, width: u32, height: u32, with_info: bool) {
        let info = if with_info {
            "5 0 obj\n<< /Title (Quarterly Report) /Author (Test Author) /CreationDate (D:20240102030405+08'00') >>\nendobj\n"
        } else {
            ""
        };
        let trailer_info = if with_info { " /Info 5 0 R" } else { "" };
        let body = format!(
            "%PDF-1.4\n\
1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents 4 0 R >>\nendobj\n\
4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n\
{info}trailer\n<< /Root 1 0 R{trailer_info} >>\n%%EOF\n"
        );
        let raw = path.with_extension("raw.pdf");
        fs::write(&raw, body.as_bytes()).unwrap();
        let qpdf = QpdfAdapter::new(None);
        let exe = qpdf.locate_executable().expect("qpdf.exe required for tests");
        let status = std::process::Command::new(exe)
            .arg(&raw)
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        let _ = fs::remove_file(&raw);
        assert!(matches!(status.code(), Some(0) | Some(3)), "fixture normalize failed");
    }

    pub(crate) fn test_dir(tag: &str) -> PathBuf {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("security_{tag}_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn encrypt_action(user: &str, owner: &str, permissions: EncryptPermissions) -> SecurityAction {
        SecurityAction::Encrypt {
            user_password: Secret::new(user),
            owner_password: Secret::new(owner),
            permissions,
        }
    }

    fn failure_kind(res: Result<SecurityOutcome, SecurityFailure>) -> String {
        match res {
            Err(SecurityFailure::Failed { kind, .. }) => kind.to_string(),
            Err(SecurityFailure::Cancelled) => "cancelled".to_string(),
            Ok(_) => "ok".to_string(),
        }
    }

    #[test]
    fn pdf_date_is_formatted_readably() {
        assert_eq!(
            format_pdf_date("D:20240102030405+08'00'"),
            "2024-01-02 03:04:05 (UTC+08:00)"
        );
        assert_eq!(format_pdf_date("D:20240102"), "2024-01-02");
        assert_eq!(format_pdf_date("D:20240102030405Z"), "2024-01-02 03:04:05 (UTC)");
    }

    #[test]
    fn secret_is_redacted_in_debug_output() {
        let secret = Secret::new("super-secret");
        assert!(!format!("{secret:?}").contains("super-secret"));
        let action = encrypt_action("pw-user", "pw-owner", EncryptPermissions::unrestricted());
        let text = format!("{action:?}");
        assert!(!text.contains("pw-user") && !text.contains("pw-owner"));
    }

    #[test]
    fn encrypt_settings_validation_rules() {
        let none = EncryptPermissions::unrestricted();
        let restricted = EncryptPermissions {
            print: PrintPermission::None,
            ..none
        };
        assert!(validate_encrypt_settings(&Secret::new(""), &Secret::new(""), &none).is_err());
        assert!(validate_encrypt_settings(&Secret::new("a"), &Secret::new(""), &restricted).is_err());
        assert!(validate_encrypt_settings(&Secret::new("a"), &Secret::new("a"), &restricted).is_err());
        assert!(validate_encrypt_settings(&Secret::new("a\nb"), &Secret::new("o"), &none).is_err());
        assert!(validate_encrypt_settings(&Secret::new("a".repeat(128)), &Secret::new("o"), &none).is_err());
        let owner = validate_encrypt_settings(&Secret::new("a"), &Secret::new(""), &none).unwrap();
        assert!(owner.expose().len() >= 32, "random owner password expected");
        assert!(validate_encrypt_settings(&Secret::new(""), &Secret::new("o"), &restricted).is_ok());
    }

    #[tokio::test]
    async fn reads_metadata_page_size_and_encryption_state() {
        let dir = test_dir("info");
        let pdf = dir.join("報告 範例.pdf");
        write_fixture(&pdf, 595, 842, true);

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let info = read_pdf_info(&qpdf, &pdf, None, cancel).await;

        assert_eq!(info.status, "ok");
        assert_eq!(info.page_count, Some(1));
        assert_eq!(info.page_sizes.len(), 1);
        assert_eq!(info.page_sizes[0].width_pt, 595.0);
        assert_eq!(info.page_sizes[0].height_pt, 842.0);
        assert_eq!(info.title.as_deref(), Some("Quarterly Report"));
        assert_eq!(info.author.as_deref(), Some("Test Author"));
        assert_eq!(info.creation_date.as_deref(), Some("2024-01-02 03:04:05 (UTC+08:00)"));
        assert!(!info.encryption.as_ref().unwrap().encrypted);
        assert!(info.size_bytes > 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypt_requires_correct_password_and_decrypt_round_trips() {
        let dir = test_dir("roundtrip");
        let src = dir.join("原始 文件.pdf");
        write_fixture(&src, 612, 792, true);
        let src_bytes = fs::read(&src).unwrap();

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        // Chinese + space password, no restrictions.
        let pw = "密碼 測試!";
        let enc = execute_security(
            &qpdf,
            &src,
            Some(&dir),
            None,
            &encrypt_action(pw, "", EncryptPermissions::unrestricted()),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("encrypt failed: {e:?}"));
        assert_eq!(enc.page_count, 1);
        assert_ne!(enc.output_path, src);
        assert_eq!(fs::read(&src).unwrap(), src_bytes, "source must stay untouched");

        // Without password -> needs password; wrong password -> wrong password; right -> AES-256.
        let none = read_pdf_info(&qpdf, &enc.output_path, None, cancel.clone()).await;
        assert_eq!(none.status, "needsPassword");
        let wrong = read_pdf_info(&qpdf, &enc.output_path, Some(Secret::new("錯誤")), cancel.clone()).await;
        assert_eq!(wrong.status, "wrongPassword");
        let good = read_pdf_info(&qpdf, &enc.output_path, Some(Secret::new(pw)), cancel.clone()).await;
        assert_eq!(good.status, "ok");
        let enc_info = good.encryption.unwrap();
        assert!(enc_info.encrypted);
        assert_eq!(enc_info.bits, Some(256));
        assert_eq!(good.title.as_deref(), Some("Quarterly Report"));

        // Decrypting with a wrong password reports the right error and writes nothing.
        let before: Vec<_> = fs::read_dir(&dir).unwrap().collect();
        let res = execute_security(
            &qpdf,
            &enc.output_path,
            Some(&dir),
            Some(Secret::new("錯誤")),
            &SecurityAction::Decrypt,
            cancel.clone(),
        )
        .await;
        assert_eq!(failure_kind(res), "wrongPassword");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), before.len());

        // No password at all.
        let res = execute_security(&qpdf, &enc.output_path, Some(&dir), None, &SecurityAction::Decrypt, cancel.clone()).await;
        assert_eq!(failure_kind(res), "needsPassword");

        // Correct password: user-only encryption has no restrictions, so removal is allowed.
        let dec = execute_security(
            &qpdf,
            &enc.output_path,
            Some(&dir),
            Some(Secret::new(pw)),
            &SecurityAction::Decrypt,
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("decrypt failed: {e:?}"));
        let plain = read_pdf_info(&qpdf, &dec.output_path, None, cancel.clone()).await;
        assert_eq!(plain.status, "ok");
        assert!(!plain.encryption.unwrap().encrypted);
        assert_eq!(plain.page_count, Some(1));

        // Decrypting a plain file is refused with a clear reason.
        let res = execute_security(&qpdf, &src, Some(&dir), None, &SecurityAction::Decrypt, cancel).await;
        assert_eq!(failure_kind(res), "notEncrypted");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn restricted_documents_need_the_owner_password() {
        let dir = test_dir("restricted");
        let src = dir.join("restricted_src.pdf");
        write_fixture(&src, 595, 842, false);

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        let perms = EncryptPermissions {
            print: PrintPermission::Low,
            extract: false,
            modify: false,
            annotate: true,
            assemble: true,
        };
        let enc = execute_security(
            &qpdf,
            &src,
            Some(&dir),
            None,
            &encrypt_action("user1", "owner1", perms),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("encrypt failed: {e:?}"));

        // Permissions are reported accurately when opened with the user password.
        let info = read_pdf_info(&qpdf, &enc.output_path, Some(Secret::new("user1")), cancel.clone()).await;
        let p = info.encryption.unwrap().permissions.unwrap();
        assert!(!p.extract && !p.modify_other && p.print_low && !p.print_high);

        // The user password alone must NOT be enough to strip the restrictions.
        let res = execute_security(
            &qpdf,
            &enc.output_path,
            Some(&dir),
            Some(Secret::new("user1")),
            &SecurityAction::Decrypt,
            cancel.clone(),
        )
        .await;
        assert_eq!(failure_kind(res), "restricted");

        // Re-encrypting with weaker settings via the user password is refused as well.
        let res = execute_security(
            &qpdf,
            &enc.output_path,
            Some(&dir),
            Some(Secret::new("user1")),
            &encrypt_action("x", "y", EncryptPermissions::unrestricted()),
            cancel.clone(),
        )
        .await;
        assert_eq!(failure_kind(res), "restricted");

        // The owner password may remove protection.
        let dec = execute_security(
            &qpdf,
            &enc.output_path,
            Some(&dir),
            Some(Secret::new("owner1")),
            &SecurityAction::Decrypt,
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("owner decrypt failed: {e:?}"));
        let plain = read_pdf_info(&qpdf, &dec.output_path, None, cancel).await;
        assert!(!plain.encryption.unwrap().encrypted);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn restriction_only_encryption_opens_without_password() {
        let dir = test_dir("owner_only");
        let src = dir.join("owner_only_src.pdf");
        write_fixture(&src, 595, 842, false);

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let perms = EncryptPermissions {
            print: PrintPermission::None,
            ..EncryptPermissions::unrestricted()
        };
        let enc = execute_security(
            &qpdf,
            &src,
            Some(&dir),
            None,
            &encrypt_action("", "owner-only", perms),
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("encrypt failed: {e:?}"));

        let info = read_pdf_info(&qpdf, &enc.output_path, None, cancel).await;
        assert_eq!(info.status, "ok");
        let e = info.encryption.unwrap();
        assert!(e.encrypted);
        assert!(!e.permissions.unwrap().print_low);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn corrupt_file_reports_error_not_password_prompt() {
        let dir = test_dir("corrupt");
        let bad = dir.join("損壞.pdf");
        fs::write(&bad, b"not a pdf").unwrap();
        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let info = read_pdf_info(&qpdf, &bad, None, cancel).await;
        assert_eq!(info.status, "error");
        let _ = fs::remove_dir_all(&dir);
    }
}
