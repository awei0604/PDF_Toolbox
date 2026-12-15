use crate::commands::merge_split::JobFailure;
use crate::engines::{
    qpdf::{QpdfAdapter, QpdfInput},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{
    cleanup_temp_file, commit_temp_to_output, commit_temp_to_output_multi,
    create_temp_file_with_ext, create_temp_pdf_path, resolve_safe_merge_output_path,
    resolve_safe_output_with_ext,
};
use crate::tasks::TaskRegistry;
use base64::Engine;
use flate2::{write::ZlibEncoder, Compression};
use image::{
    codecs::jpeg::JpegEncoder, ColorType, DynamicImage, ExtendedColorType, ImageFormat,
    ImageReader, RgbImage,
};
use lopdf::{dictionary, Document, Object, Stream};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

const A4_SHORT_PT: f64 = 595.28;
const A4_LONG_PT: f64 = 841.89;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageFileMeta {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
    pub format: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ImagePdfPageLayout {
    /// A4 portrait or landscape chosen automatically per image aspect ratio.
    A4Auto,
    /// Fixed A4 portrait (`595.28 x 841.89 pt`), image fitted proportionally.
    A4Portrait,
    /// Fixed A4 landscape (`841.89 x 595.28 pt`), image fitted proportionally.
    A4Landscape,
    /// Page size matches each image's original pixel aspect ratio (`96 DPI` base).
    FitImage,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagesToPdfRequest {
    pub job_id: Option<String>,
    pub input_paths: Vec<String>,
    pub layout: ImagePdfPageLayout,
    pub margin_pt: u32,
    pub output_dir: Option<String>,
    pub output_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagesToPdfProgressEvent {
    pub job_id: String,
    pub completed: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagesToPdfFinishedEvent {
    pub job_id: String,
    pub status: String,
    pub output_path: Option<String>,
    pub page_count: Option<u32>,
    pub size_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRenderedImageRequest {
    pub source_pdf_path: String,
    pub output_dir: Option<String>,
    pub page_suffix: String,
    pub format: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveExtractedTextRequest {
    pub source_pdf_path: String,
    pub output_dir: Option<String>,
    pub output_name: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedConvertFile {
    pub file_name: String,
    pub output_path: String,
    pub size_bytes: u64,
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
}

#[tauri::command]
pub fn inspect_image_files(paths: Vec<String>) -> Result<Vec<ImageFileMeta>, String> {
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
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes: 0,
                    width_px: None,
                    height_px: None,
                    format: None,
                    error: Some("檔案不存在或無法讀取。".to_string()),
                });
                continue;
            }
        };

        let size_bytes = meta.len();
        let reader_res = ImageReader::open(&path).and_then(|r| r.with_guessed_format());
        let reader = match reader_res {
            Ok(r) => r,
            Err(_) => {
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    width_px: None,
                    height_px: None,
                    format: None,
                    error: Some("無法開啟此圖片檔案。".to_string()),
                });
                continue;
            }
        };

        let fmt_label = match reader.format() {
            Some(ImageFormat::Png) => "PNG",
            Some(ImageFormat::Jpeg) => "JPG",
            Some(other) => {
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    width_px: None,
                    height_px: None,
                    format: None,
                    error: Some(format!(
                        "不支援的圖片格式（{other:?}），目前僅支援 PNG 與 JPG。"
                    )),
                });
                continue;
            }
            None => {
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    width_px: None,
                    height_px: None,
                    format: None,
                    error: Some("無法辨識圖片格式，僅支援 PNG 與 JPG。".to_string()),
                });
                continue;
            }
        };

        match reader.into_dimensions() {
            Ok((w, h)) if w > 0 && h > 0 => {
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    width_px: Some(w),
                    height_px: Some(h),
                    format: Some(fmt_label.to_string()),
                    error: None,
                });
            }
            _ => {
                results.push(ImageFileMeta {
                    path: raw_path,
                    name,
                    size_bytes,
                    width_px: None,
                    height_px: None,
                    format: Some(fmt_label.to_string()),
                    error: Some("圖片檔頭損壞或尺寸無效。".to_string()),
                });
            }
        }
    }

    Ok(results)
}

#[tauri::command]
pub async fn save_rendered_page_image(
    request: SaveRenderedImageRequest,
) -> Result<SavedConvertFile, String> {
    let source_path = PathBuf::from(&request.source_pdf_path);
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);

    let (ext, expected_fmt) = match request.format.to_lowercase().as_str() {
        "png" => ("png", ImageFormat::Png),
        "jpg" | "jpeg" => ("jpg", ImageFormat::Jpeg),
        other => return Err(format!("不支援的輸出圖片格式：{other}")),
    };

    let payload = request
        .data_base64
        .split_once(',')
        .map(|(_, b64)| b64)
        .unwrap_or(&request.data_base64);

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|e| format!("解碼渲染圖片資料失敗：{e}"))?;

    if bytes.is_empty() {
        return Err("渲染產生的圖片資料為空。".to_string());
    }

    // Verify image bytes and read actual pixel dimensions before writing.
    let reader = ImageReader::with_format(Cursor::new(&bytes), expected_fmt);
    let (width_px, height_px) = reader
        .into_dimensions()
        .map_err(|_| "產生的圖片格式驗證失敗。".to_string())?;

    let dest_path = resolve_safe_output_with_ext(
        &source_path,
        output_dir.as_deref(),
        &request.page_suffix,
        None,
        ext,
    )?;

    let temp_id = format!("render_{}", uuid::Uuid::new_v4());
    let temp_path = create_temp_file_with_ext(&temp_id, ext)?;

    if let Err(e) = fs::write(&temp_path, &bytes) {
        cleanup_temp_file(&temp_path);
        return Err(format!("寫入暫存圖片失敗：{e}"));
    }

    if let Err(err) = commit_temp_to_output(&temp_path, &dest_path, &source_path) {
        cleanup_temp_file(&temp_path);
        return Err(err);
    }

    let size_bytes = fs::metadata(&dest_path).map(|m| m.len()).unwrap_or(bytes.len() as u64);
    let file_name = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("output")
        .to_string();

    Ok(SavedConvertFile {
        file_name,
        output_path: dest_path.display().to_string(),
        size_bytes,
        width_px: Some(width_px),
        height_px: Some(height_px),
    })
}

#[tauri::command]
pub async fn save_extracted_text(
    request: SaveExtractedTextRequest,
) -> Result<SavedConvertFile, String> {
    if request.text.trim().is_empty() {
        return Err(
            "此 PDF 未偵測到可擷取的內嵌文字層，可能為純圖片掃描檔（需另外使用 OCR 工具辨識）。"
                .to_string(),
        );
    }

    let source_path = PathBuf::from(&request.source_pdf_path);
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);
    let dest_path = resolve_safe_output_with_ext(
        &source_path,
        output_dir.as_deref(),
        "",
        request.output_name.as_deref(),
        "txt",
    )?;

    let temp_id = format!("txt_{}", uuid::Uuid::new_v4());
    let temp_path = create_temp_file_with_ext(&temp_id, "txt")?;

    if let Err(e) = fs::write(&temp_path, request.text.as_bytes()) {
        cleanup_temp_file(&temp_path);
        return Err(format!("寫入暫存文字檔失敗：{e}"));
    }

    if let Err(err) = commit_temp_to_output(&temp_path, &dest_path, &source_path) {
        cleanup_temp_file(&temp_path);
        return Err(err);
    }

    let size_bytes = fs::metadata(&dest_path)
        .map(|m| m.len())
        .unwrap_or(request.text.len() as u64);
    let file_name = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("output.txt")
        .to_string();

    Ok(SavedConvertFile {
        file_name,
        output_path: dest_path.display().to_string(),
        size_bytes,
        width_px: None,
        height_px: None,
    })
}

#[tauri::command]
pub async fn start_images_to_pdf_job(
    app: AppHandle,
    registry: State<'_, TaskRegistry>,
    request: ImagesToPdfRequest,
) -> Result<String, String> {
    if request.input_paths.is_empty() {
        return Err("請至少選取 1 張 PNG 或 JPG 圖片。".to_string());
    }

    let input_paths: Vec<PathBuf> = request.input_paths.iter().map(PathBuf::from).collect();
    let output_dir = request.output_dir.as_deref().map(PathBuf::from);
    let desired_name = resolve_desired_images_pdf_name(&input_paths[0], request.output_name.as_deref());

    // Pre-validate output path & filename before spawning.
    let _ = resolve_safe_merge_output_path(
        &input_paths,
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
        let app_for_progress = app.clone();
        let job_for_progress = job_id_for_task.clone();

        let outcome = execute_images_to_pdf(
            &qpdf,
            &input_paths,
            request.layout,
            request.margin_pt,
            output_dir.as_deref(),
            request.output_name.as_deref(),
            Some(Box::new(move |completed, total| {
                let _ = app_for_progress.emit(
                    "convert-images-progress",
                    ImagesToPdfProgressEvent {
                        job_id: job_for_progress.clone(),
                        completed,
                        total,
                    },
                );
            })),
            cancel_token,
        )
        .await;

        if let Some(reg) = app.try_state::<TaskRegistry>() {
            reg.unregister(&job_id_for_task);
        }

        let payload = match outcome {
            Ok((dest, pages, bytes)) => ImagesToPdfFinishedEvent {
                job_id: job_id_for_task,
                status: "success".to_string(),
                output_path: Some(dest.display().to_string()),
                page_count: Some(pages),
                size_bytes: Some(bytes),
                error: None,
            },
            Err(JobFailure::Cancelled) => ImagesToPdfFinishedEvent {
                job_id: job_id_for_task,
                status: "cancelled".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: None,
            },
            Err(JobFailure::Error(msg)) => ImagesToPdfFinishedEvent {
                job_id: job_id_for_task,
                status: "error".to_string(),
                output_path: None,
                page_count: None,
                size_bytes: None,
                error: Some(msg),
            },
        };

        let _ = app.emit("convert-images-finished", payload);
    });

    Ok(job_id)
}

fn resolve_desired_images_pdf_name(first_image: &Path, user_name: Option<&str>) -> String {
    if let Some(trimmed) = user_name.map(str::trim).filter(|s| !s.is_empty()) {
        trimmed.to_string()
    } else {
        first_image
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("images")
            .to_string()
    }
}

/// Computes `(page_width_pt, page_height_pt, draw_x, draw_y, draw_w, draw_h)` for an image.
pub fn compute_image_page_placement(
    img_w: u32,
    img_h: u32,
    layout: ImagePdfPageLayout,
    margin_pt: u32,
) -> (f64, f64, f64, f64, f64, f64) {
    let w = (img_w.max(1)) as f64;
    let h = (img_h.max(1)) as f64;

    if layout == ImagePdfPageLayout::FitImage {
        // 96 DPI base (`px * 72 / 96`), clamped within PDF 1.4+ architectural limits (18..=14400 pt).
        let mut page_w = w * 72.0 / 96.0;
        let mut page_h = h * 72.0 / 96.0;
        let max_dim = page_w.max(page_h);
        if max_dim > 14400.0 {
            let s = 14400.0 / max_dim;
            page_w *= s;
            page_h *= s;
        }
        let min_dim = page_w.min(page_h);
        if min_dim < 18.0 {
            let s = 18.0 / min_dim;
            page_w *= s;
            page_h *= s;
        }
        return (page_w, page_h, 0.0, 0.0, page_w, page_h);
    }

    let (page_w, page_h) = match layout {
        ImagePdfPageLayout::A4Auto => {
            if w > h {
                (A4_LONG_PT, A4_SHORT_PT)
            } else {
                (A4_SHORT_PT, A4_LONG_PT)
            }
        }
        ImagePdfPageLayout::A4Portrait => (A4_SHORT_PT, A4_LONG_PT),
        ImagePdfPageLayout::A4Landscape => (A4_LONG_PT, A4_SHORT_PT),
        ImagePdfPageLayout::FitImage => unreachable!(),
    };

    let m = (margin_pt.min(96)) as f64;
    let avail_w = (page_w - 2.0 * m).max(36.0);
    let avail_h = (page_h - 2.0 * m).max(36.0);
    let scale = (avail_w / w).min(avail_h / h);
    let draw_w = w * scale;
    let draw_h = h * scale;
    let draw_x = (page_w - draw_w) / 2.0;
    let draw_y = (page_h - draw_h) / 2.0;

    (page_w, page_h, draw_x, draw_y, draw_w, draw_h)
}

fn flatten_onto_white_rgb(img: DynamicImage) -> RgbImage {
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px[3] as u16;
        if a == 255 {
            rgb.put_pixel(x, y, image::Rgb([px[0], px[1], px[2]]));
        } else if a == 0 {
            rgb.put_pixel(x, y, image::Rgb([255, 255, 255]));
        } else {
            let inv = 255 - a;
            let r = ((px[0] as u16 * a + 255 * inv) / 255) as u8;
            let g = ((px[1] as u16 * a + 255 * inv) / 255) as u8;
            let b = ((px[2] as u16 * a + 255 * inv) / 255) as u8;
            rgb.put_pixel(x, y, image::Rgb([r, g, b]));
        }
    }
    rgb
}

fn encode_image_xobject_stream(img_path: &Path) -> Result<(Stream, u32, u32), String> {
    let display_name = img_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("圖片");

    let reader = ImageReader::open(img_path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|_| format!("無法讀取圖片「{display_name}」。"))?;

    let fmt = reader
        .format()
        .ok_or_else(|| format!("無法辨識「{display_name}」的圖片格式（僅支援 PNG 與 JPG）。"))?;

    let decoded = reader
        .decode()
        .map_err(|e| format!("解碼圖片「{display_name}」失敗：{e}"))?;

    let (w, h) = (decoded.width(), decoded.height());
    if w == 0 || h == 0 {
        return Err(format!("圖片「{display_name}」尺寸無效。"));
    }

    match fmt {
        ImageFormat::Jpeg => {
            // If standard 8-bit RGB or Grayscale JPEG, check if raw file can be re-encoded or embedded cleanly.
            let is_gray = matches!(decoded.color(), ColorType::L8);
            let mut jpeg_buf = Vec::new();
            let mut enc = JpegEncoder::new_with_quality(&mut jpeg_buf, 92);
            if is_gray {
                let gray = decoded.into_luma8();
                enc.encode(gray.as_raw(), w, h, ExtendedColorType::L8)
                    .map_err(|e| format!("編碼圖片失敗：{e}"))?;
                let stream = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => w as i64,
                        "Height" => h as i64,
                        "ColorSpace" => "DeviceGray",
                        "BitsPerComponent" => 8,
                        "Filter" => "DCTDecode",
                    },
                    jpeg_buf,
                );
                Ok((stream, w, h))
            } else {
                let rgb = decoded.into_rgb8();
                enc.encode(rgb.as_raw(), w, h, ExtendedColorType::Rgb8)
                    .map_err(|e| format!("編碼圖片失敗：{e}"))?;
                let stream = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => w as i64,
                        "Height" => h as i64,
                        "ColorSpace" => "DeviceRGB",
                        "BitsPerComponent" => 8,
                        "Filter" => "DCTDecode",
                    },
                    jpeg_buf,
                );
                Ok((stream, w, h))
            }
        }
        ImageFormat::Png => {
            // Preserve PNG lossless sharpness via FlateDecode, flattening any alpha onto white paper.
            let has_alpha = decoded.color().has_alpha();
            let is_gray_no_alpha = matches!(decoded.color(), ColorType::L8 | ColorType::L16);

            if is_gray_no_alpha && !has_alpha {
                let gray = decoded.into_luma8();
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder
                    .write_all(gray.as_raw())
                    .map_err(|e| format!("壓縮 PNG 串流失敗：{e}"))?;
                let compressed = encoder
                    .finish()
                    .map_err(|e| format!("完成 PNG 串流壓縮失敗：{e}"))?;

                let stream = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => w as i64,
                        "Height" => h as i64,
                        "ColorSpace" => "DeviceGray",
                        "BitsPerComponent" => 8,
                        "Filter" => "FlateDecode",
                    },
                    compressed,
                );
                Ok((stream, w, h))
            } else {
                let rgb = if has_alpha {
                    flatten_onto_white_rgb(decoded)
                } else {
                    decoded.into_rgb8()
                };
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
                encoder
                    .write_all(rgb.as_raw())
                    .map_err(|e| format!("壓縮 PNG 串流失敗：{e}"))?;
                let compressed = encoder
                    .finish()
                    .map_err(|e| format!("完成 PNG 串流壓縮失敗：{e}"))?;

                let stream = Stream::new(
                    dictionary! {
                        "Type" => "XObject",
                        "Subtype" => "Image",
                        "Width" => w as i64,
                        "Height" => h as i64,
                        "ColorSpace" => "DeviceRGB",
                        "BitsPerComponent" => 8,
                        "Filter" => "FlateDecode",
                    },
                    compressed,
                );
                Ok((stream, w, h))
            }
        }
        other => Err(format!(
            "不支援「{display_name}」的格式（{other:?}），目前僅支援 PNG 與 JPG。"
        )),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_images_to_pdf(
    qpdf: &QpdfAdapter,
    input_paths: &[PathBuf],
    layout: ImagePdfPageLayout,
    margin_pt: u32,
    output_dir: Option<&Path>,
    output_name: Option<&str>,
    on_progress: Option<Box<dyn Fn(usize, usize) + Send + Sync>>,
    cancel: CancellationToken,
) -> Result<(PathBuf, u32, u64), JobFailure> {
    if input_paths.is_empty() {
        return Err(JobFailure::Error(
            "請至少選取 1 張 PNG 或 JPG 圖片。".to_string(),
        ));
    }

    let desired_name = resolve_desired_images_pdf_name(&input_paths[0], output_name);
    let dest_path = resolve_safe_merge_output_path(input_paths, output_dir, Some(&desired_name))
        .map_err(JobFailure::Error)?;

    let stage_id = format!("img2pdf_stage_{}", uuid::Uuid::new_v4());
    let stage_path = create_temp_pdf_path(&stage_id).map_err(JobFailure::Error)?;
    let final_id = format!("img2pdf_final_{}", uuid::Uuid::new_v4());
    let final_temp_path = create_temp_pdf_path(&final_id).map_err(JobFailure::Error)?;

    let paths_owned = input_paths.to_vec();
    let stage_for_worker = stage_path.clone();
    let cancel_for_worker = cancel.clone();

    let build_res = tokio::task::spawn_blocking(move || -> Result<u32, JobFailure> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let total = paths_owned.len();
        let mut page_kids: Vec<Object> = Vec::with_capacity(total);

        for (idx, img_path) in paths_owned.iter().enumerate() {
            if cancel_for_worker.is_cancelled() {
                return Err(JobFailure::Cancelled);
            }
            if let Some(ref cb) = on_progress {
                cb(idx + 1, total);
            }

            let (img_stream, img_w, img_h) =
                encode_image_xobject_stream(img_path).map_err(JobFailure::Error)?;
            let img_id = doc.add_object(img_stream);

            let (page_w, page_h, draw_x, draw_y, draw_w, draw_h) =
                compute_image_page_placement(img_w, img_h, layout, margin_pt);

            let content_ops = format!(
                "q\n{draw_w:.3} 0 0 {draw_h:.3} {draw_x:.3} {draw_y:.3} cm\n/Im0 Do\nQ\n"
            );
            let content_id = doc.add_object(Stream::new(dictionary! {}, content_ops.into_bytes()));

            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Real(page_w as f32),
                    Object::Real(page_h as f32),
                ],
                "Contents" => content_id,
                "Resources" => dictionary! {
                    "XObject" => dictionary! {
                        "Im0" => img_id,
                    }
                },
            });

            page_kids.push(page_id.into());
        }

        let expected_pages = page_kids.len() as u32;
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => page_kids,
                "Count" => expected_pages as i64,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        if cancel_for_worker.is_cancelled() {
            return Err(JobFailure::Cancelled);
        }

        doc.save(&stage_for_worker)
            .map_err(|e| JobFailure::Error(format!("寫入 PDF 暫存檔失敗：{e}")))?;
        drop(doc);
        Ok(expected_pages)
    })
    .await
    .map_err(|e| JobFailure::Error(format!("背景執行緒錯誤：{e}")))?;

    let expected_pages = match build_res {
        Ok(p) => p,
        Err(err) => {
            cleanup_temp_file(&stage_path);
            cleanup_temp_file(&final_temp_path);
            return Err(err);
        }
    };

    if let Err(err) = qpdf
        .execute(
            QpdfInput::OptimizeStructure {
                input_path: stage_path.clone(),
                output_path: final_temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&stage_path);
        cleanup_temp_file(&final_temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            other => Err(JobFailure::Error(format!("整理輸出 PDF 結構失敗：{other}"))),
        };
    }
    cleanup_temp_file(&stage_path);

    if let Err(err) = qpdf
        .execute(
            QpdfInput::Check {
                input_path: final_temp_path.clone(),
            },
            cancel.clone(),
        )
        .await
    {
        cleanup_temp_file(&final_temp_path);
        return match err {
            EngineError::Cancelled { .. } => Err(JobFailure::Cancelled),
            other => Err(JobFailure::Error(format!("輸出 PDF 驗證失敗：{other}"))),
        };
    }

    let npages_out = qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: final_temp_path.clone(),
            },
            cancel,
        )
        .await
        .map_err(|e| {
            cleanup_temp_file(&final_temp_path);
            match e {
                EngineError::Cancelled { .. } => JobFailure::Cancelled,
                other => JobFailure::Error(other.to_string()),
            }
        })?;

    let actual_pages = npages_out.stdout.trim().parse::<u32>().unwrap_or(0);
    if actual_pages != expected_pages {
        cleanup_temp_file(&final_temp_path);
        return Err(JobFailure::Error(format!(
            "合併圖片頁數不符：預期 {expected_pages} 頁，實際 {actual_pages} 頁。"
        )));
    }

    let size_bytes = fs::metadata(&final_temp_path).map(|m| m.len()).unwrap_or(0);
    if size_bytes == 0 {
        cleanup_temp_file(&final_temp_path);
        return Err(JobFailure::Error("產生的 PDF 檔案為空。".to_string()));
    }

    if let Err(err) = commit_temp_to_output_multi(&final_temp_path, &dest_path, input_paths) {
        cleanup_temp_file(&final_temp_path);
        return Err(JobFailure::Error(err));
    }

    Ok((dest_path, actual_pages, size_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{codecs::png::PngEncoder, ImageEncoder, Rgba, RgbaImage};

    #[test]
    fn test_compute_image_page_placement_orientations_and_fit() {
        let (pw, ph, dx, dy, dw, dh) =
            compute_image_page_placement(1600, 900, ImagePdfPageLayout::A4Auto, 24);
        assert!(pw > ph, "landscape image should choose A4 landscape");
        assert!((pw - A4_LONG_PT).abs() < 0.01);
        assert!((ph - A4_SHORT_PT).abs() < 0.01);
        assert!(dx >= 23.9 && dy >= 23.9);
        assert!(((dw / dh) - (1600.0 / 900.0)).abs() < 0.001);

        let (pw2, ph2, _, _, _, _) =
            compute_image_page_placement(900, 1600, ImagePdfPageLayout::A4Auto, 24);
        assert!(ph2 > pw2, "portrait image should choose A4 portrait");

        let (fw, fh, fdx, fdy, fdw, fdh) =
            compute_image_page_placement(1200, 800, ImagePdfPageLayout::FitImage, 24);
        assert!((fw - 900.0).abs() < 0.01);
        assert!((fh - 600.0).abs() < 0.01);
        assert_eq!(fdx, 0.0);
        assert_eq!(fdy, 0.0);
        assert_eq!(fdw, fw);
        assert_eq!(fdh, fh);
    }

    #[tokio::test]
    async fn test_images_to_pdf_chinese_paths_rgba_png_and_jpg() {
        let qpdf = QpdfAdapter::new(None);
        assert!(
            qpdf.inspect().await.available,
            "qpdf binary must be available for conversion tests"
        );

        let test_dir = std::env::temp_dir()
            .join("pdf-toolbox-tests")
            .join(format!("轉換 測試_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&test_dir).unwrap();

        // 1. Landscape RGBA PNG (800 x 400) with semi-transparent pixels
        let png_path = test_dir.join("橫幅_透明圖片.png");
        let mut rgba = RgbaImage::new(800, 400);
        for (x, y, px) in rgba.enumerate_pixels_mut() {
            *px = Rgba([(x % 256) as u8, (y % 256) as u8, 160, 128]);
        }
        let mut png_bytes = Vec::new();
        PngEncoder::new(&mut png_bytes)
            .write_image(rgba.as_raw(), 800, 400, ExtendedColorType::Rgba8)
            .unwrap();
        fs::write(&png_path, &png_bytes).unwrap();

        // 2. Portrait RGB JPG (400 x 600)
        let jpg_path = test_dir.join("直向_照片.jpg");
        let mut rgb = RgbImage::new(400, 600);
        for (x, y, px) in rgb.enumerate_pixels_mut() {
            *px = image::Rgb([(x % 256) as u8, 120, (y % 256) as u8]);
        }
        let mut jpg_bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg_bytes, 85)
            .encode(rgb.as_raw(), 400, 600, ExtendedColorType::Rgb8)
            .unwrap();
        fs::write(&jpg_path, &jpg_bytes).unwrap();

        // 3. Unsupported text file posing as image
        let invalid_path = test_dir.join("不支援格式.txt");
        fs::write(&invalid_path, b"not an image").unwrap();

        let inspected = inspect_image_files(vec![
            png_path.display().to_string(),
            jpg_path.display().to_string(),
            invalid_path.display().to_string(),
        ])
        .unwrap();
        assert_eq!(inspected.len(), 3);
        assert_eq!(inspected[0].width_px, Some(800));
        assert_eq!(inspected[0].height_px, Some(400));
        assert_eq!(inspected[0].format.as_deref(), Some("PNG"));
        assert!(inspected[0].error.is_none());

        assert_eq!(inspected[1].width_px, Some(400));
        assert_eq!(inspected[1].height_px, Some(600));
        assert_eq!(inspected[1].format.as_deref(), Some("JPG"));
        assert!(inspected[1].error.is_none());

        assert!(inspected[2].error.is_some());

        // 4. Convert ordered [landscape PNG, portrait JPG] -> PDF with A4Auto
        let (_tx, cancel) = CancellationToken::pair();
        let (out_pdf, page_count, size_bytes) = execute_images_to_pdf(
            &qpdf,
            &[png_path.clone(), jpg_path.clone()],
            ImagePdfPageLayout::A4Auto,
            24,
            Some(&test_dir),
            Some("合併圖片成果"),
            None,
            cancel,
        )
        .await
        .expect("execute_images_to_pdf should succeed");

        assert_eq!(page_count, 2);
        assert!(size_bytes > 0);
        assert!(out_pdf.exists());
        assert_eq!(
            out_pdf.file_name().and_then(|s| s.to_str()),
            Some("合併圖片成果.pdf")
        );

        // Verify page orientations in generated PDF via lopdf MediaBox
        let doc = Document::load(&out_pdf).expect("generated PDF should load cleanly");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 2);

        let page1_dict = doc.get_object(*pages.get(&1).unwrap()).unwrap().as_dict().unwrap();
        let mb1 = page1_dict.get(b"MediaBox").unwrap().as_array().unwrap();
        let w1 = object_to_f64(&mb1[2]);
        let h1 = object_to_f64(&mb1[3]);
        assert!(w1 > h1, "page 1 (landscape PNG) MediaBox should be landscape: {w1} x {h1}");

        let page2_dict = doc.get_object(*pages.get(&2).unwrap()).unwrap().as_dict().unwrap();
        let mb2 = page2_dict.get(b"MediaBox").unwrap().as_array().unwrap();
        let w2 = object_to_f64(&mb2[2]);
        let h2 = object_to_f64(&mb2[3]);
        assert!(h2 > w2, "page 2 (portrait JPG) MediaBox should be portrait: {w2} x {h2}");

        let _ = fs::remove_dir_all(&test_dir);
    }

    fn object_to_f64(obj: &Object) -> f64 {
        match obj {
            Object::Real(v) => *v as f64,
            Object::Integer(v) => *v as f64,
            _ => 0.0,
        }
    }

    #[tokio::test]
    async fn test_save_rendered_page_image_and_extracted_text() {
        let test_dir = std::env::temp_dir()
            .join("pdf-toolbox-tests")
            .join(format!("匯出_圖片文字_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&test_dir).unwrap();

        let dummy_source_pdf = test_dir.join("報告 2026（機密）.pdf");
        fs::write(&dummy_source_pdf, b"%PDF-1.5 dummy").unwrap();

        // Create a 300 x 200 PNG encoded as Data URL
        let mut rgb = RgbImage::new(300, 200);
        for (_, _, px) in rgb.enumerate_pixels_mut() {
            *px = image::Rgb([30, 90, 180]);
        }
        let mut png_bytes = Vec::new();
        PngEncoder::new(&mut png_bytes)
            .write_image(rgb.as_raw(), 300, 200, ExtendedColorType::Rgb8)
            .unwrap();
        let data_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png_bytes)
        );

        let saved1 = save_rendered_page_image(SaveRenderedImageRequest {
            source_pdf_path: dummy_source_pdf.display().to_string(),
            output_dir: Some(test_dir.display().to_string()),
            page_suffix: "_page_001".to_string(),
            format: "png".to_string(),
            data_base64: data_url.clone(),
        })
        .await
        .expect("first image save should succeed");

        assert_eq!(saved1.width_px, Some(300));
        assert_eq!(saved1.height_px, Some(200));
        assert_eq!(saved1.file_name, "報告 2026（機密）_page_001.png");

        // Second save to same folder must auto-increment without overwriting
        let saved2 = save_rendered_page_image(SaveRenderedImageRequest {
            source_pdf_path: dummy_source_pdf.display().to_string(),
            output_dir: Some(test_dir.display().to_string()),
            page_suffix: "_page_001".to_string(),
            format: "png".to_string(),
            data_base64: data_url,
        })
        .await
        .expect("second image save should auto-increment");

        assert_eq!(saved2.file_name, "報告 2026（機密）_page_001 (2).png");

        // Empty text extraction must return clear OCR notice
        let empty_res = save_extracted_text(SaveExtractedTextRequest {
            source_pdf_path: dummy_source_pdf.display().to_string(),
            output_dir: Some(test_dir.display().to_string()),
            output_name: None,
            text: "   \n\t  ".to_string(),
        })
        .await;
        assert!(empty_res.is_err());
        assert!(empty_res.unwrap_err().contains("OCR"));

        // Valid Chinese + special characters text
        let sample_text = "=== 第 1 頁 ===\n繁體中文測試、特殊字元：★ ₹ € — 「引號」\n";
        let saved_txt = save_extracted_text(SaveExtractedTextRequest {
            source_pdf_path: dummy_source_pdf.display().to_string(),
            output_dir: Some(test_dir.display().to_string()),
            output_name: None,
            text: sample_text.to_string(),
        })
        .await
        .expect("valid text save should succeed");

        assert_eq!(saved_txt.file_name, "報告 2026（機密）.txt");
        let read_back = fs::read_to_string(&saved_txt.output_path).unwrap();
        assert_eq!(read_back, sample_text);

        let _ = fs::remove_dir_all(&test_dir);
    }
}
