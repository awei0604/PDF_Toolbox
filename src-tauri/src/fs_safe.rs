use serde::Serialize;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TempDirStats {
    pub path: String,
    pub file_count: usize,
    pub total_bytes: u64,
}

/// Returns the application-managed temp directory (`%TEMP%/pdf-toolbox`).
pub fn app_temp_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("pdf-toolbox");
    fs::create_dir_all(&dir).map_err(|e| format!("無法建立應用程式暫存資料夾：{e}"))?;
    Ok(dir)
}

/// Generates a unique temp PDF path inside the app-managed temp folder.
pub fn create_temp_pdf_path(job_id: &str) -> Result<PathBuf, String> {
    create_temp_file_with_ext(job_id, "pdf")
}

/// Generates a unique temp path with the given file extension inside the app-managed temp folder.
pub fn create_temp_file_with_ext(job_id: &str, ext: &str) -> Result<PathBuf, String> {
    let dir = app_temp_dir()?;
    let clean_ext = ext.trim_start_matches('.');
    Ok(dir.join(format!("tmp_{job_id}.{clean_ext}")))
}

/// Resolves a destination path that never overwrites `input` or any existing file.
pub fn resolve_safe_output_path(
    input: &Path,
    output_dir: Option<&Path>,
    suffix: &str,
) -> Result<PathBuf, String> {
    if !input.is_file() {
        return Err("來源檔案不存在或無法存取。".to_string());
    }

    let target_dir = match output_dir {
        Some(dir) => {
            if !dir.exists() {
                return Err("指定的輸出資料夾不存在，請重新選擇。".to_string());
            }
            if !dir.is_dir() {
                return Err("指定的輸出位置不是有效的資料夾。".to_string());
            }
            dir.to_path_buf()
        }
        None => input
            .parent()
            .ok_or_else(|| "無法判斷來源檔案所在資料夾。".to_string())?
            .to_path_buf(),
    };

    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("output");

    let canonical_input = fs::canonicalize(input).ok();

    for index in 0u32..10_000 {
        let candidate_name = if index == 0 {
            format!("{stem}{suffix}.pdf")
        } else {
            format!("{stem}{suffix} ({}).pdf", index + 1)
        };
        let candidate = target_dir.join(candidate_name);

        if candidate.exists() {
            continue;
        }
        if let Some(ref src) = canonical_input {
            if let Ok(dst) = fs::canonicalize(&candidate) {
                if &dst == src {
                    continue;
                }
            }
        }
        if candidate == input {
            continue;
        }
        return Ok(candidate);
    }

    Err("無法在目標資料夾建立不重複的輸出檔名。".to_string())
}

/// Resolves a destination path with an arbitrary extension (`png`, `jpg`, `txt`, `pdf`)
/// that never overwrites `source_file` or any existing file.
pub fn resolve_safe_output_with_ext(
    source_file: &Path,
    output_dir: Option<&Path>,
    suffix: &str,
    desired_name: Option<&str>,
    ext: &str,
) -> Result<PathBuf, String> {
    if !source_file.is_file() {
        return Err("來源檔案不存在或無法存取。".to_string());
    }

    let target_dir = match output_dir {
        Some(dir) => {
            if !dir.exists() {
                return Err("指定的輸出資料夾不存在，請重新選擇。".to_string());
            }
            if !dir.is_dir() {
                return Err("指定的輸出位置不是有效的資料夾。".to_string());
            }
            dir.to_path_buf()
        }
        None => source_file
            .parent()
            .ok_or_else(|| "無法判斷來源檔案所在資料夾。".to_string())?
            .to_path_buf(),
    };

    let clean_ext = ext.trim_start_matches('.').to_lowercase();
    let dot_ext = format!(".{clean_ext}");
    let upper_dot_ext = dot_ext.to_uppercase();

    let base_stem = match desired_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let stripped = raw
                .strip_suffix(&dot_ext)
                .or_else(|| raw.strip_suffix(&upper_dot_ext))
                .unwrap_or(raw)
                .trim();
            if stripped.is_empty()
                || stripped == "."
                || stripped == ".."
                || stripped.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            {
                return Err("輸出檔名包含不合法的字元，請重新輸入。".to_string());
            }
            format!("{stripped}{suffix}")
        }
        None => {
            let stem = source_file
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("output");
            format!("{stem}{suffix}")
        }
    };

    let canonical_src = fs::canonicalize(source_file).ok();

    for index in 0u32..10_000 {
        let candidate_name = if index == 0 {
            format!("{base_stem}.{clean_ext}")
        } else {
            format!("{base_stem} ({}).{clean_ext}", index + 1)
        };
        let candidate = target_dir.join(candidate_name);

        if candidate.exists() || candidate == source_file {
            continue;
        }
        if let Some(ref src) = canonical_src {
            if let Ok(dst) = fs::canonicalize(&candidate) {
                if &dst == src {
                    continue;
                }
            }
        }
        return Ok(candidate);
    }

    Err("無法在目標資料夾建立不重複的輸出檔名。".to_string())
}

/// Sanitizes a user-provided filename stem and resolves a non-overwriting output path
/// for multi-input operations such as PDF merge.
pub fn resolve_safe_merge_output_path(
    inputs: &[PathBuf],
    output_dir: Option<&Path>,
    desired_name: Option<&str>,
) -> Result<PathBuf, String> {
    let first = inputs
        .first()
        .ok_or_else(|| "請至少選取兩份 PDF 檔案。".to_string())?;
    if !first.is_file() {
        return Err("來源檔案不存在或無法存取。".to_string());
    }

    let target_dir = match output_dir {
        Some(dir) => {
            if !dir.exists() {
                return Err("指定的輸出資料夾不存在，請重新選擇。".to_string());
            }
            if !dir.is_dir() {
                return Err("指定的輸出位置不是有效的資料夾。".to_string());
            }
            dir.to_path_buf()
        }
        None => first
            .parent()
            .ok_or_else(|| "無法判斷來源檔案所在資料夾。".to_string())?
            .to_path_buf(),
    };

    let base_stem = match desired_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let without_ext = raw
                .strip_suffix(".pdf")
                .or_else(|| raw.strip_suffix(".PDF"))
                .unwrap_or(raw)
                .trim();
            if without_ext.is_empty()
                || without_ext == "."
                || without_ext == ".."
                || without_ext.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            {
                return Err("輸出檔名包含不合法的字元，請重新輸入。".to_string());
            }
            without_ext.to_string()
        }
        None => {
            let stem = first
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("merged");
            format!("{stem}_merged")
        }
    };

    let canonical_inputs: Vec<PathBuf> = inputs
        .iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect();

    for index in 0u32..10_000 {
        let candidate_name = if index == 0 {
            format!("{base_stem}.pdf")
        } else {
            format!("{base_stem} ({}).pdf", index + 1)
        };
        let candidate = target_dir.join(candidate_name);

        if candidate.exists() || inputs.iter().any(|p| p == &candidate) {
            continue;
        }
        if let Ok(dst) = fs::canonicalize(&candidate) {
            if canonical_inputs.contains(&dst) {
                continue;
            }
        }
        return Ok(candidate);
    }

    Err("無法在目標資料夾建立不重複的輸出檔名。".to_string())
}

/// Commits a temp file to destination while checking against multiple source files.
pub fn commit_temp_to_output_multi(
    temp_path: &Path,
    dest_path: &Path,
    source_paths: &[PathBuf],
) -> Result<(), String> {
    for src in source_paths {
        if dest_path == src {
            return Err("安全防護：拒絕覆蓋來源檔案。".to_string());
        }
        if let (Ok(c_src), Ok(c_dst)) = (fs::canonicalize(src), fs::canonicalize(dest_path)) {
            if c_src == c_dst {
                return Err("安全防護：拒絕覆蓋來源檔案。".to_string());
            }
        }
    }
    let first = source_paths
        .first()
        .ok_or_else(|| "缺少來源檔案資訊。".to_string())?;
    commit_temp_to_output(temp_path, dest_path, first)
}

/// Safely moves a validated temp file to its final destination, falling back to
/// copy + remove across volumes, and refusing to overwrite the source file.
pub fn commit_temp_to_output(
    temp_path: &Path,
    dest_path: &Path,
    source_path: &Path,
) -> Result<(), String> {
    if dest_path == source_path {
        return Err("安全防護：拒絕覆蓋來源檔案。".to_string());
    }
    if let (Ok(src), Ok(dst)) = (fs::canonicalize(source_path), fs::canonicalize(dest_path)) {
        if src == dst {
            return Err("安全防護：拒絕覆蓋來源檔案。".to_string());
        }
    }

    if !temp_path.is_file() {
        return Err("暫存輸出檔不存在，無法完成寫入。".to_string());
    }

    match fs::rename(temp_path, dest_path) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            // Cross-device / cross-drive move on Windows fails with OS error 17.
            match fs::copy(temp_path, dest_path) {
                Ok(_) => {
                    let _ = fs::remove_file(temp_path);
                    Ok(())
                }
                Err(copy_err) => {
                    let _ = fs::remove_file(dest_path);
                    Err(format_io_error(
                        "無法寫入選取的資料夾。",
                        &copy_err,
                        Some(&rename_err),
                    ))
                }
            }
        }
    }
}

/// Replaces `dest` (an existing, user-approved file) with a verified temp file.
/// The content is first copied next to `dest` and then renamed over it, so a failure while
/// copying leaves the original untouched and the swap itself is a single rename.
pub fn replace_file_with_temp(temp_path: &Path, dest: &Path) -> Result<(), String> {
    if !temp_path.is_file() {
        return Err("暫存輸出檔不存在，無法完成寫入。".to_string());
    }
    let dir = dest
        .parent()
        .ok_or_else(|| "無法判斷檔案所在資料夾。".to_string())?;
    let sibling = dir.join(format!(".pdftoolbox-{}.tmp", uuid::Uuid::new_v4().simple()));

    if let Err(err) = fs::copy(temp_path, &sibling) {
        let _ = fs::remove_file(&sibling);
        return Err(format_io_error("無法寫入檔案所在資料夾，原始檔案未被修改。", &err, None));
    }
    if let Err(err) = fs::rename(&sibling, dest) {
        let _ = fs::remove_file(&sibling);
        return Err(format_io_error(
            "無法覆寫原始檔案（可能唯讀或被其他程式開啟），原始檔案未被修改。",
            &err,
            None,
        ));
    }
    let _ = fs::remove_file(temp_path);
    Ok(())
}

/// Removes a temp file only if it resides inside the app-managed temp directory.
pub fn cleanup_temp_file(path: &Path) {
    let Ok(base) = app_temp_dir() else {
        return;
    };
    if path.starts_with(&base) && path.is_file() {
        let _ = fs::remove_file(path);
    }
}

/// Inspects the app-managed temp directory for the Settings screen.
pub fn inspect_temp_dir() -> Result<TempDirStats, String> {
    let dir = app_temp_dir()?;
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;

    let entries = fs::read_dir(&dir).map_err(|e| format!("無法讀取暫存資料夾：{e}"))?;
    for entry in entries.flatten() {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                file_count += 1;
                total_bytes += meta.len();
            }
        }
    }

    Ok(TempDirStats {
        path: dir.display().to_string(),
        file_count,
        total_bytes,
    })
}

/// Clears all files inside the app-managed temp directory.
pub fn clear_temp_dir() -> Result<TempDirStats, String> {
    let dir = app_temp_dir()?;
    let entries = fs::read_dir(&dir).map_err(|e| format!("無法讀取暫存資料夾：{e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let _ = fs::remove_file(path);
        }
    }
    inspect_temp_dir()
}

pub(crate) fn format_io_error(
    prefix: &str,
    err: &std::io::Error,
    _fallback: Option<&std::io::Error>,
) -> String {
    match err.kind() {
        ErrorKind::PermissionDenied => {
            format!("{prefix} 請選擇其他位置或確認資料夾寫入權限。")
        }
        ErrorKind::StorageFull => {
            format!("{prefix} 磁碟空間不足，請清理空間或選擇其他磁碟。")
        }
        _ => {
            // Windows ERROR_DISK_FULL (112)
            if err.raw_os_error() == Some(112) {
                format!("{prefix} 磁碟空間不足，請清理空間或選擇其他磁碟。")
            } else {
                format!("{prefix}（{err}）")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_safe_output_never_overwrites_source_or_existing() {
        let dir = app_temp_dir().unwrap().join(format!("test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("測試 文件.pdf");
        fs::write(&src, b"%PDF-1.4\n").unwrap();

        let first = resolve_safe_output_path(&src, None, "_compressed").unwrap();
        assert_ne!(first, src);
        assert_eq!(first.file_name().unwrap(), "測試 文件_compressed.pdf");

        fs::write(&first, b"existing").unwrap();
        let second = resolve_safe_output_path(&src, None, "_compressed").unwrap();
        assert_eq!(second.file_name().unwrap(), "測試 文件_compressed (2).pdf");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_full_and_permission_denied_io_errors_produce_actionable_messages() {
        let storage_full = std::io::Error::from(ErrorKind::StorageFull);
        assert!(format_io_error("無法寫入選取的資料夾。", &storage_full, None).contains("磁碟空間不足"));

        let win_disk_full = std::io::Error::from_raw_os_error(112);
        assert!(format_io_error("無法寫入選取的資料夾。", &win_disk_full, None).contains("磁碟空間不足"));

        let perm_denied = std::io::Error::from(ErrorKind::PermissionDenied);
        assert!(format_io_error("無法寫入選取的資料夾。", &perm_denied, None).contains("權限"));
    }

    #[test]
    fn readonly_destination_fails_safely_and_cleans_sibling_temp() {
        let dir = app_temp_dir().unwrap().join(format!("readonly_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("readonly_target.pdf");
        let temp = dir.join("verified_new.pdf");
        fs::write(&target, b"ORIGINAL_CONTENT").unwrap();
        fs::write(&temp, b"NEW_CONTENT").unwrap();

        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&target, perms).unwrap();

        let result = replace_file_with_temp(&temp, &target);
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"ORIGINAL_CONTENT");

        let leftover_tmp: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".pdftoolbox-"))
            .collect();
        assert!(leftover_tmp.is_empty());

        let mut perms = fs::metadata(&target).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&target, perms).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
