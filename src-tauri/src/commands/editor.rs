use crate::engines::font_manager::{import_user_font, list_available_fonts, FontInfo};
use crate::engines::pdf_editor::{
    inspect_editor_document, inspect_editor_page, save_editor_document, EditorDocumentInfo,
    EditorPageObjects, EditorSavePayload, EditorSaveResult,
};
use base64::Engine;
use image::GenericImageView;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePreviewInfo {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

#[tauri::command]
pub async fn editor_read_image_preview(path: String) -> Result<ImagePreviewInfo, String> {
    let pb = PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        let bytes = std::fs::read(&pb).map_err(|e| format!("無法讀取圖片：{e}"))?;
        let img = image::load_from_memory(&bytes).map_err(|e| format!("無法解碼圖片：{e}"))?;
        let (width, height) = img.dimensions();
        let mime = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
            "image/jpeg"
        } else {
            "image/png"
        };
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(ImagePreviewInfo {
            data_url: format!("data:{mime};base64,{b64}"),
            width,
            height,
        })
    })
    .await
    .map_err(|e| format!("圖片載入任務失敗：{e}"))?
}

#[tauri::command]
pub async fn editor_inspect_document(path: String) -> Result<EditorDocumentInfo, String> {
    inspect_editor_document(&PathBuf::from(path)).await
}

#[tauri::command]
pub async fn editor_inspect_page(
    path: String,
    page_number: u32,
) -> Result<EditorPageObjects, String> {
    inspect_editor_page(&PathBuf::from(path), page_number).await
}

#[tauri::command]
pub async fn editor_list_fonts() -> Result<Vec<FontInfo>, String> {
    tokio::task::spawn_blocking(list_available_fonts)
        .await
        .map_err(|e| format!("無法取得字型清單：{e}"))
}

#[tauri::command]
pub async fn editor_import_font(path: String) -> Result<FontInfo, String> {
    let pb = PathBuf::from(path);
    tokio::task::spawn_blocking(move || import_user_font(&pb))
        .await
        .map_err(|e| format!("匯入字型失敗：{e}"))?
}

#[tauri::command]
pub async fn editor_save_document(payload: EditorSavePayload) -> Result<EditorSaveResult, String> {
    save_editor_document(payload).await
}
