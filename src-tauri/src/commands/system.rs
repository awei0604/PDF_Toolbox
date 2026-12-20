use crate::engines::{
    ghostscript::GhostscriptAdapter, libreoffice::LibreOfficeAdapter,
    pdf_image::NativePdfImageAdapter, qpdf::QpdfAdapter, EngineStatus, PdfEngineAdapter,
};
use crate::fs_safe::{clear_temp_dir, inspect_temp_dir, TempDirStats};
use crate::tasks::TaskRegistry;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{Manager, State};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemHealthResponse {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub engines: Vec<EngineStatus>,
}

#[tauri::command]
pub async fn inspect_system_health(app: tauri::AppHandle) -> Result<SystemHealthResponse, String> {
    let resource_dir = app.path().resource_dir().ok();
    let qpdf = QpdfAdapter::new(resource_dir.clone());
    let native_img = NativePdfImageAdapter::new(resource_dir);
    let gs = GhostscriptAdapter::new();
    let lo = LibreOfficeAdapter::new();

    let (qpdf_status, native_img_status, gs_status, lo_status) =
        tokio::join!(qpdf.inspect(), native_img.inspect(), gs.inspect(), lo.inspect());

    Ok(SystemHealthResponse {
        app_version: app.package_info().version.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        engines: vec![qpdf_status, native_img_status, gs_status, lo_status],
    })
}

#[tauri::command]
pub fn get_temp_dir_stats() -> Result<TempDirStats, String> {
    inspect_temp_dir()
}

#[tauri::command]
pub fn clear_temp_files(registry: State<'_, TaskRegistry>) -> Result<TempDirStats, String> {
    if registry.has_active_tasks() {
        return Err("目前有正在執行的背景任務，請待任務完成或取消後再清理暫存檔。".to_string());
    }
    clear_temp_dir()
}

/// Normalizes a filesystem path into standard Win32 format (`E:\folder\file.pdf`)
/// without extended-length `\\?\` prefixes or forward slashes, which break Windows Shell APIs.
#[cfg(windows)]
fn normalize_windows_shell_path(target: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let raw = resolved.to_string_lossy();

    let cleaned = if let Some(unc_rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc_rest}")
    } else if let Some(drive_rest) = raw.strip_prefix(r"\\?\") {
        drive_rest.to_string()
    } else {
        raw.replace('/', r"\")
    };

    PathBuf::from(cleaned)
}

#[cfg(windows)]
mod win_shell {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;
    use std::ptr;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *const c_void, dw_coinit: u32) -> i32;
        fn CoUninitialize();
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ILCreateFromPathW(psz_path: *const u16) -> *mut c_void;
        fn ILFree(pidl: *mut c_void);
        fn SHOpenFolderAndSelectItems(
            pidl_folder: *const c_void,
            cidl: u32,
            apidl: *const *const c_void,
            dw_flags: u32,
        ) -> i32;
    }

    /// Opens Windows Explorer and highlights `clean_path` using native Shell API,
    /// falling back to `explorer.exe /select,"..."` via `raw_arg` if needed.
    pub fn reveal_path(clean_path: &Path) -> Result<(), String> {
        let wide: Vec<u16> = clean_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        // Run Shell COM API on a dedicated STA thread so we never conflict with Tokio/WebView COM mode.
        let shell_res = std::thread::spawn(move || unsafe {
            let hr_init = CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED);
            let should_uninit = hr_init == 0 || hr_init == 1;

            let pidl = ILCreateFromPathW(wide.as_ptr());
            let result = if pidl.is_null() {
                Err("ILCreateFromPathW returned null".to_string())
            } else {
                let hr = SHOpenFolderAndSelectItems(pidl, 0, ptr::null(), 0);
                ILFree(pidl);
                if hr >= 0 {
                    Ok(())
                } else {
                    Err(format!("SHOpenFolderAndSelectItems failed: 0x{hr:08x}"))
                }
            };

            if should_uninit {
                CoUninitialize();
            }
            result
        })
        .join()
        .map_err(|_| "開啟檔案總管執行緒發生異常。".to_string())?;

        if shell_res.is_ok() {
            return Ok(());
        }

        // Fallback: explorer.exe requires `/select,"C:\path with spaces\file.pdf"` without outer quotes around `/select,`.
        let path_str = clean_path.display().to_string().replace('"', "");
        Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{path_str}\""))
            .spawn()
            .map_err(|e| format!("無法開啟檔案總管：{e}"))?;
        Ok(())
    }
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    let target = Path::new(&path);
    if !target.exists() {
        return Err("輸出檔案不存在或已被移動。".to_string());
    }

    #[cfg(windows)]
    {
        let clean = normalize_windows_shell_path(target);
        win_shell::reveal_path(&clean)
    }

    #[cfg(not(windows))]
    {
        Err("目前僅支援 Windows 檔案總管。".to_string())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::fs_safe::app_temp_dir;

    #[test]
    fn normalize_windows_shell_path_strips_verbatim_prefix_and_preserves_spaces() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("reveal test {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("中文 輸出_p01.pdf");
        std::fs::write(&file, b"%PDF-1.4\n").unwrap();

        let clean = normalize_windows_shell_path(&file);
        let clean_str = clean.display().to_string();
        assert!(
            !clean_str.starts_with(r"\\?\"),
            "verbatim prefix must be stripped: {clean_str}"
        );
        assert!(
            !clean_str.contains('/'),
            "forward slashes must be normalized: {clean_str}"
        );
        assert!(clean.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let allowed = trimmed.starts_with("https://github.com/")
        || trimmed.starts_with("https://api.github.com/")
        || trimmed.starts_with("https://objects.githubusercontent.com/");
    if !allowed {
        return Err("僅允許開啟官方 GitHub HTTPS 連結。".to_string());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("無法開啟瀏覽器：{e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("目前僅支援 Windows 平台開啟外部連結。".to_string())
    }
}
