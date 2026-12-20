use crate::engines::font_manager::{list_available_fonts, load_font_bytes_and_parse, ParsedSfnt};
use crate::engines::qpdf::{ComposePageSpec, QpdfAdapter, QpdfInput};
use crate::engines::{CancellationToken, PdfEngineAdapter};
use crate::fs_safe::{cleanup_temp_file, commit_temp_to_output_multi, create_temp_pdf_path};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::GenericImageView;
use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Document-level metadata returned when opening a PDF in the Editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorDocumentInfo {
    pub path: String,
    pub name: String,
    pub page_count: u32,
    pub encrypted: bool,
    pub has_digital_signature: bool,
    pub warnings: Vec<String>,
}

/// An existing text run extracted from a PDF page's content stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorTextRun {
    pub id: String,
    pub page_number: u32,
    pub op_index: usize,
    pub op_indices: Vec<usize>,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_resource_name: String,
    pub font_name: String,
    pub font_size: f32,
    pub matrix_scale: f32,
    #[serde(default)]
    pub line_height: f32,
    pub color: String,
    pub is_subset_font: bool,
    pub is_embedded: bool,
    pub editable: bool,
    pub editability_note: Option<String>,
}

/// An existing image XObject extracted from a PDF page's content stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorImageObject {
    pub id: String,
    pub page_number: u32,
    pub op_index: usize,
    pub xobject_name: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// Page-level inspection result for the Editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorPageObjects {
    pub page_number: u32,
    pub width: f32,
    pub height: f32,
    pub rotation: i32,
    pub text_runs: Vec<EditorTextRun>,
    pub images: Vec<EditorImageObject>,
    pub is_scanned_page: bool,
}

/// Modification to an existing native text run.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTextEdit {
    pub page_number: u32,
    pub op_index: usize,
    #[serde(default)]
    pub op_indices: Vec<usize>,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    pub new_text: String,
    pub font_path: Option<String>,
    pub font_size: f32,
    #[serde(default = "default_matrix_scale")]
    pub matrix_scale: f32,
    #[serde(default)]
    pub line_height: f32,
    pub color: String,
    pub deleted: bool,
}

fn default_matrix_scale() -> f32 {
    1.0
}

/// Modification to an existing native image XObject.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeImageEdit {
    pub page_number: u32,
    pub op_index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub deleted: bool,
}

/// A newly added text box.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedTextBox {
    pub id: String,
    pub page_number: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub text: String,
    pub font_path: Option<String>,
    pub font_size: f32,
    pub color: String,
    pub align: String, // "left" | "center" | "right"
    #[serde(default)]
    pub rotation: f32,
}

/// A newly added image object (loaded from a local PNG/JPG path).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedImageObject {
    pub id: String,
    pub page_number: u32,
    pub source_path: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub crop_top: f32,
    #[serde(default)]
    pub crop_right: f32,
    #[serde(default)]
    pub crop_bottom: f32,
    #[serde(default)]
    pub crop_left: f32,
}

/// A newly added basic vector shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedShapeObject {
    pub id: String,
    pub page_number: u32,
    pub kind: String, // "rect" | "line" | "ellipse"
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub stroke_color: String,
    pub fill_color: Option<String>,
    pub stroke_width: f32,
    #[serde(default)]
    pub rotation: f32,
}

/// A newly added PDF annotation (distinct from body content).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedAnnotationObject {
    pub id: String,
    pub page_number: u32,
    pub kind: String, // "note" | "highlight" | "freetext"
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub contents: String,
    pub color: String,
    pub author: String,
}

/// Specification for one output page in the integrated page manager / editor save payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorPageSpec {
    pub source_path: String,
    pub source_page: u32,
    #[serde(default)]
    pub rotation_delta: u16,
}

/// Complete payload sent from the frontend when saving edited PDF.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSavePayload {
    pub source_path: String,
    pub output_path: String,
    #[serde(default)]
    pub page_plan: Option<Vec<EditorPageSpec>>,
    pub text_edits: Vec<NativeTextEdit>,
    pub image_edits: Vec<NativeImageEdit>,
    pub added_texts: Vec<AddedTextBox>,
    pub added_images: Vec<AddedImageObject>,
    pub added_shapes: Vec<AddedShapeObject>,
    pub added_annotations: Vec<AddedAnnotationObject>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSaveResult {
    pub output_path: String,
    pub page_count: u32,
    pub output_bytes: u64,
    pub warnings: Vec<String>,
}

/// Font metadata resolved from a PDF page's `/Resources /Font` dictionary.
#[derive(Debug, Clone)]
struct PdfFontMeta {
    base_font: String,
    is_subset: bool,
    is_embedded: bool,
    is_identity_h: bool,
    to_unicode: HashMap<u32, String>,
    /// Glyph advance widths in 1000-unit text space (keyed by char code / CID).
    widths: HashMap<u32, f32>,
    /// Default advance width for codes not present in `widths`.
    default_width: f32,
}

impl PdfFontMeta {
    fn width_for_code(&self, code: u32, decoded_char: Option<char>) -> f32 {
        if let Some(&w) = self.widths.get(&code) {
            return w;
        }
        if let Some(ch) = decoded_char {
            return estimate_char_width_thousandths(ch, self.default_width);
        }
        self.default_width
    }
}

fn estimate_char_width_thousandths(ch: char, fallback: f32) -> f32 {
    let cp = ch as u32;
    if cp >= 0x2E80 {
        return 1000.0; // CJK / fullwidth glyphs
    }
    match ch {
        ' ' => 278.0,
        'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' => 278.0,
        'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' => 333.0,
        'm' | 'w' | 'M' | 'W' => 833.0,
        'A'..='Z' => 667.0,
        'a'..='z' => 520.0,
        '0'..='9' => 556.0,
        '-' | '_' | '/' | '\\' => 420.0,
        _ => {
            if fallback > 100.0 && fallback <= 1200.0 {
                fallback
            } else {
                556.0
            }
        }
    }
}

/// Extracts a single native PDF Image XObject at `op_index` on `page_number` and encodes it
/// as a `data:image/png;base64,...` data URL so the editor can move/resize the image body at
/// 60fps in lockstep with its selection box. Returns `Ok(None)` gracefully for exotic filters.
pub async fn extract_native_image_preview_data_url(
    source_path: &Path,
    page_number: u32,
    op_index: usize,
) -> Result<Option<String>, String> {
    if !source_path.is_file() {
        return Err("找不到指定的 PDF 檔案。".to_string());
    }
    let (_tx, cancel) = CancellationToken::pair();
    let qpdf = QpdfAdapter::new(None);
    let temp_page = create_temp_pdf_path(&format!("editor-imgprev-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立圖片預覽暫存檔：{e}"))?;

    let qres = qpdf
        .execute(
            QpdfInput::ExtractSinglePageUncompressed {
                input_path: source_path.to_path_buf(),
                page_number,
                output_path: temp_page.clone(),
            },
            cancel,
        )
        .await;
    if let Err(err) = qres {
        cleanup_temp_file(&temp_page);
        return Err(format!("無法擷取圖片頁面：{err}"));
    }

    tokio::task::spawn_blocking(move || {
        let doc = Document::load(&temp_page).map_err(|e| format!("無法解析圖片頁面：{e}"));
        cleanup_temp_file(&temp_page);
        let doc = doc?;
        let page_id = *doc
            .get_pages()
            .get(&1)
            .ok_or_else(|| "預覽頁面缺少第 1 頁。".to_string())?;
        let content_bytes = doc.get_page_content(page_id).unwrap_or_default();
        let Ok(content) = Content::decode(&content_bytes) else {
            return Ok(None);
        };
        let Some(op) = content.operations.get(op_index) else {
            return Ok(None);
        };
        if op.operator != "Do" {
            return Ok(None);
        }
        let Some(xobj_name) = op.operands.first().and_then(|o| o.as_name().ok()) else {
            return Ok(None);
        };
        let Some(stream) = lookup_page_xobject_image_stream(&doc, page_id, xobj_name) else {
            return Ok(None);
        };
        Ok(decode_pdf_image_stream_to_png_data_url(&doc, stream))
    })
    .await
    .map_err(|e| format!("圖片預覽解碼任務失敗：{e}"))?
}

fn lookup_page_xobject_image_stream<'a>(
    doc: &'a Document,
    page_id: ObjectId,
    xobj_name: &[u8],
) -> Option<&'a Stream> {
    let (res_opt, res_ids) = doc.get_page_resources(page_id).ok()?;
    let res_dict = res_opt.or_else(|| {
        res_ids
            .first()
            .and_then(|id| doc.get_object(*id).ok())
            .and_then(|o| o.as_dict().ok())
    })?;
    let xobj_dict = match res_dict.get(b"XObject").ok()? {
        Object::Dictionary(d) => d,
        Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok()?,
        _ => return None,
    };
    let stream = match xobj_dict.get(xobj_name).ok()? {
        Object::Stream(s) => s,
        Object::Reference(id) => doc.get_object(*id).ok()?.as_stream().ok()?,
        _ => return None,
    };
    let is_image = stream
        .dict
        .get(b"Subtype")
        .and_then(Object::as_name)
        .map(|s| s == b"Image")
        .unwrap_or(false);
    if is_image {
        Some(stream)
    } else {
        None
    }
}

fn decode_flate_bytes(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    if flate2::read::ZlibDecoder::new(data).read_to_end(&mut out).is_ok() && !out.is_empty() {
        return Some(out);
    }
    out.clear();
    if flate2::read::DeflateDecoder::new(data).read_to_end(&mut out).is_ok() && !out.is_empty() {
        return Some(out);
    }
    None
}

fn unfilter_png_rows(raw: &[u8], w: usize, h: usize, bpp: usize) -> Option<Vec<u8>> {
    let row_bytes = w.checked_mul(bpp)?;
    let stride = row_bytes.checked_add(1)?;
    if raw.len() < stride.checked_mul(h)? {
        return None;
    }
    let mut out = vec![0u8; row_bytes * h];
    for y in 0..h {
        let src_row = &raw[y * stride..(y + 1) * stride];
        let filter = src_row[0];
        let data = &src_row[1..];
        let dst_start = y * row_bytes;
        for x in 0..row_bytes {
            let left = if x >= bpp { out[dst_start + x - bpp] } else { 0 };
            let up = if y > 0 { out[dst_start - row_bytes + x] } else { 0 };
            let up_left = if y > 0 && x >= bpp {
                out[dst_start - row_bytes + x - bpp]
            } else {
                0
            };
            let v = match filter {
                0 => data[x],
                1 => data[x].wrapping_add(left),
                2 => data[x].wrapping_add(up),
                3 => data[x].wrapping_add(((left as u16 + up as u16) / 2) as u8),
                4 => {
                    let p = left as i32 + up as i32 - up_left as i32;
                    let pa = (p - left as i32).abs();
                    let pb = (p - up as i32).abs();
                    let pc = (p - up_left as i32).abs();
                    let pr = if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        up_left
                    };
                    data[x].wrapping_add(pr)
                }
                _ => return None,
            };
            out[dst_start + x] = v;
        }
    }
    Some(out)
}

fn decode_pdf_stream_filter(stream: &Stream) -> Option<(Vec<u8>, bool)> {
    let filter_name: Option<&[u8]> = match stream.dict.get(b"Filter").ok() {
        None => None,
        Some(Object::Name(n)) => Some(n.as_slice()),
        Some(Object::Array(arr)) if arr.len() == 1 => arr[0].as_name().ok(),
        _ => return None,
    };
    match filter_name {
        None => Some((stream.content.clone(), false)),
        Some(b"DCTDecode") => Some((stream.content.clone(), true)),
        Some(b"FlateDecode") => {
            let mut decoded = decode_flate_bytes(&stream.content)
                .or_else(|| stream.decompressed_content().ok())?;
            if let Ok(parms) = stream.dict.get(b"DecodeParms").and_then(Object::as_dict) {
                let predictor = parms
                    .get(b"Predictor")
                    .and_then(Object::as_i64)
                    .unwrap_or(1);
                if predictor >= 10 {
                    let cols = parms
                        .get(b"Columns")
                        .and_then(Object::as_i64)
                        .or_else(|_| stream.dict.get(b"Width").and_then(Object::as_i64))
                        .unwrap_or(0) as usize;
                    let colors = parms
                        .get(b"Colors")
                        .and_then(Object::as_i64)
                        .unwrap_or(3) as usize;
                    let rows = stream
                        .dict
                        .get(b"Height")
                        .and_then(Object::as_i64)
                        .unwrap_or(0) as usize;
                    if cols > 0 && rows > 0 && colors > 0 {
                        decoded = unfilter_png_rows(&decoded, cols, rows, colors)?;
                    }
                }
            }
            Some((decoded, false))
        }
        _ => None,
    }
}

fn resolve_pdf_color_space_components(doc: &Document, stream: &Stream) -> Option<(usize, bool)> {
    let cs = stream.dict.get(b"ColorSpace").ok()?;
    let resolved = match cs {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    match resolved {
        Object::Name(n) if n == b"DeviceRGB" => Some((3, false)),
        Object::Name(n) if n == b"DeviceGray" => Some((1, false)),
        Object::Name(n) if n == b"DeviceCMYK" => Some((4, true)),
        Object::Array(arr) if !arr.is_empty() => match arr[0].as_name().ok()? {
            b"ICCBased" => {
                let icc_ref = arr.get(1)?;
                let icc_stream = match icc_ref {
                    Object::Stream(s) => s,
                    Object::Reference(id) => doc.get_object(*id).ok()?.as_stream().ok()?,
                    _ => return None,
                };
                let n = icc_stream
                    .dict
                    .get(b"N")
                    .and_then(Object::as_i64)
                    .unwrap_or(0) as usize;
                match n {
                    1 => Some((1, false)),
                    3 => Some((3, false)),
                    4 => Some((4, true)),
                    _ => None,
                }
            }
            b"CalRGB" => Some((3, false)),
            b"CalGray" => Some((1, false)),
            _ => None,
        },
        _ => None,
    }
}

fn decode_pdf_image_stream_to_png_data_url(doc: &Document, stream: &Stream) -> Option<String> {
    use base64::Engine;
    let w = stream.dict.get(b"Width").and_then(Object::as_i64).ok()? as u32;
    let h = stream.dict.get(b"Height").and_then(Object::as_i64).ok()? as u32;
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return None;
    }
    let bpc = stream
        .dict
        .get(b"BitsPerComponent")
        .and_then(Object::as_i64)
        .unwrap_or(8);
    if bpc != 8 {
        return None;
    }

    let (raw, is_jpeg) = decode_pdf_stream_filter(stream)?;
    let mut rgba: image::RgbaImage = if is_jpeg {
        image::load_from_memory_with_format(&raw, image::ImageFormat::Jpeg)
            .ok()?
            .to_rgba8()
    } else {
        let (comps, is_cmyk) = resolve_pdf_color_space_components(doc, stream)?;
        let expected = (w as usize).checked_mul(h as usize)?.checked_mul(comps)?;
        if raw.len() < expected {
            return None;
        }
        let mut buf = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for px in raw[..expected].chunks_exact(comps) {
            let (r, g, b) = if comps == 1 {
                (px[0], px[0], px[0])
            } else if comps == 3 {
                (px[0], px[1], px[2])
            } else if is_cmyk {
                let c = px[0] as f32 / 255.0;
                let m = px[1] as f32 / 255.0;
                let y = px[2] as f32 / 255.0;
                let k = px[3] as f32 / 255.0;
                (
                    ((1.0 - c) * (1.0 - k) * 255.0).round() as u8,
                    ((1.0 - m) * (1.0 - k) * 255.0).round() as u8,
                    ((1.0 - y) * (1.0 - k) * 255.0).round() as u8,
                )
            } else {
                return None;
            };
            buf.extend_from_slice(&[r, g, b, 255]);
        }
        image::RgbaImage::from_raw(w, h, buf)?
    };

    // Apply optional /SMask alpha channel if present and dimensions match.
    if let Ok(smask_ref) = stream.dict.get(b"SMask").and_then(Object::as_reference) {
        if let Ok(smask_stream) = doc.get_object(smask_ref).and_then(Object::as_stream) {
            let sw = smask_stream.dict.get(b"Width").and_then(Object::as_i64).unwrap_or(0) as u32;
            let sh = smask_stream.dict.get(b"Height").and_then(Object::as_i64).unwrap_or(0) as u32;
            if sw == rgba.width() && sh == rgba.height() {
                if let Some((alpha_raw, false)) = decode_pdf_stream_filter(smask_stream) {
                    let pixels = (sw as usize) * (sh as usize);
                    if alpha_raw.len() >= pixels {
                        for (i, a) in alpha_raw[..pixels].iter().enumerate() {
                            rgba.as_mut()[i * 4 + 3] = *a;
                        }
                    }
                }
            }
        }
    }

    let mut png_bytes = Vec::new();
    let dyn_img = image::DynamicImage::ImageRgba8(rgba);
    dyn_img
        .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(format!("data:image/png;base64,{b64}"))
}

/// Transform override for a non-deleted native PDF image XObject during clean preview rendering.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewImageTransform {
    pub op_index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Builds a clean single-page PDF in memory with the specified content-stream operator indices
/// physically removed and optional native image transforms re-emitted in clean identity CTM,
/// so the Editor preview canvas never shows ghosted original text/images and reflects native
/// image moves/resizes immediately.
pub async fn build_clean_preview_page_pdf(
    source_path: &Path,
    page_number: u32,
    omit_op_indices: &[usize],
    image_transforms: &[PreviewImageTransform],
) -> Result<Vec<u8>, String> {
    if !source_path.is_file() {
        return Err("找不到指定的 PDF 檔案。".to_string());
    }
    let (_tx, cancel) = CancellationToken::pair();
    let qpdf = QpdfAdapter::new(None);
    let temp_page = create_temp_pdf_path(&format!("editor-preview-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立預覽暫存檔：{e}"))?;

    let res = qpdf
        .execute(
            QpdfInput::ExtractSinglePageUncompressed {
                input_path: source_path.to_path_buf(),
                page_number,
                output_path: temp_page.clone(),
            },
            cancel,
        )
        .await;
    if let Err(err) = res {
        cleanup_temp_file(&temp_page);
        return Err(format!("無法擷取預覽頁面：{err}"));
    }

    let omit_set: HashSet<usize> = omit_op_indices.iter().copied().collect();
    let transform_map: HashMap<usize, PreviewImageTransform> = image_transforms
        .iter()
        .cloned()
        .map(|t| (t.op_index, t))
        .collect();
    let bytes_res = tokio::task::spawn_blocking(move || {
        let mut doc =
            Document::load(&temp_page).map_err(|e| format!("無法解析預覽頁面 PDF：{e}"))?;
        cleanup_temp_file(&temp_page);

        let page_id = *doc
            .get_pages()
            .get(&1)
            .ok_or_else(|| "預覽頁面缺少第 1 頁。".to_string())?;

        if !omit_set.is_empty() || !transform_map.is_empty() {
            let content_bytes = doc
                .get_page_content(page_id)
                .map_err(|e| format!("無法讀取預覽頁面內容：{e}"))?;
            let content = Content::decode(&content_bytes)
                .map_err(|e| format!("無法解析預覽頁面內容串流：{e}"))?;
            let mut filtered: Vec<Operation> = Vec::with_capacity(content.operations.len() + 8);
            let mut deferred_images: Vec<(Operation, PreviewImageTransform)> = Vec::new();
            filtered.push(Operation::new("q", vec![]));
            for (idx, op) in content.operations.into_iter().enumerate() {
                if omit_set.contains(&idx) {
                    continue;
                }
                if let Some(tr) = transform_map.get(&idx) {
                    deferred_images.push((op, tr.clone()));
                    continue;
                }
                filtered.push(op);
            }
            filtered.push(Operation::new("Q", vec![]));
            // Re-emit transformed native images in clean identity CTM after closing Q.
            for (do_op, tr) in deferred_images {
                filtered.push(Operation::new("q", vec![]));
                filtered.push(Operation::new(
                    "cm",
                    vec![
                        Object::Real(tr.width),
                        Object::Real(0.0),
                        Object::Real(0.0),
                        Object::Real(tr.height),
                        Object::Real(tr.x),
                        Object::Real(tr.y),
                    ],
                ));
                filtered.push(do_op);
                filtered.push(Operation::new("Q", vec![]));
            }
            let encoded = Content { operations: filtered }
                .encode()
                .map_err(|e| format!("無法重新編碼預覽頁面內容：{e}"))?;
            replace_page_content_isolated(&mut doc, page_id, &encoded)?;
        }

        let mut out = Vec::new();
        doc.save_to(&mut out)
            .map_err(|e| format!("無法輸出預覽頁面 PDF：{e}"))?;
        Ok::<Vec<u8>, String>(out)
    })
    .await
    .map_err(|e| format!("預覽頁面建立任務失敗：{e}"))?;

    bytes_res
}

/// Normalizes a PDF via `qpdf --object-streams=disable` into a managed temp file
/// so `lopdf` can inspect and edit all objects reliably.
async fn normalize_pdf_for_lopdf(
    source_path: &Path,
    cancel: CancellationToken,
) -> Result<PathBuf, String> {
    let qpdf = QpdfAdapter::new(None);
    let temp_norm = create_temp_pdf_path(&format!("editor-norm-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立編輯暫存檔：{e}"))?;

    let res = qpdf
        .execute(
            QpdfInput::DisableObjectStreams {
                input_path: source_path.to_path_buf(),
                output_path: temp_norm.clone(),
            },
            cancel,
        )
        .await;

    if let Err(err) = res {
        cleanup_temp_file(&temp_norm);
        return Err(format!("無法載入 PDF 結構（可能已加密或檔案損毀）：{err}"));
    }

    Ok(temp_norm)
}

/// Inspects document-level editor metadata (page count, encryption, digital signatures).
pub async fn inspect_editor_document(source_path: &Path) -> Result<EditorDocumentInfo, String> {
    if !source_path.is_file() {
        return Err("找不到指定的 PDF 檔案。".to_string());
    }
    let name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("document.pdf")
        .to_string();

    let (_tx, cancel) = CancellationToken::pair();
    let qpdf = QpdfAdapter::new(None);

    // Check encryption & basic validity
    let page_count_res = qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: source_path.to_path_buf(),
            },
            cancel.clone(),
        )
        .await;

    let page_count = match page_count_res {
        Ok(out) => out.stdout.trim().parse::<u32>().unwrap_or(0),
        Err(err) => {
            let msg = err.to_string();
            if msg.to_lowercase().contains("password") || msg.to_lowercase().contains("encrypted") {
                return Ok(EditorDocumentInfo {
                    path: source_path.to_string_lossy().to_string(),
                    name,
                    page_count: 0,
                    encrypted: true,
                    has_digital_signature: false,
                    warnings: vec![
                        "此 PDF 受密碼保護或權限限制。請先透過「PDF 安全」解除密碼後再進行內容編輯。"
                            .to_string(),
                    ],
                });
            }
            return Err(format!("無法開啟 PDF：{msg}"));
        }
    };

    if page_count == 0 {
        return Err("此 PDF 不包含任何頁面。".to_string());
    }

    let temp_norm = normalize_pdf_for_lopdf(source_path, cancel).await?;
    let doc_res = Document::load(&temp_norm);
    cleanup_temp_file(&temp_norm);

    let doc = doc_res.map_err(|e| format!("無法解析 PDF 內容結構：{e}"))?;
    let has_digital_signature = detect_digital_signature(&doc);

    let mut warnings = Vec::new();
    if has_digital_signature {
        warnings.push(
            "此 PDF 包含數位簽章。儲存任何修改將會使原有的數位簽章失效。".to_string(),
        );
    }

    Ok(EditorDocumentInfo {
        path: source_path.to_string_lossy().to_string(),
        name,
        page_count,
        encrypted: false,
        has_digital_signature,
        warnings,
    })
}

/// Inspects a single page's native text runs and image XObjects.
/// Uses `ExtractSinglePageUncompressed` so the parsed `op_indices` match
/// `build_clean_preview_page_pdf` 1:1 while avoiding full-document normalization.
pub async fn inspect_editor_page(
    source_path: &Path,
    page_number: u32,
) -> Result<EditorPageObjects, String> {
    if !source_path.is_file() {
        return Err("找不到指定的 PDF 檔案。".to_string());
    }
    let (_tx, cancel) = CancellationToken::pair();
    let qpdf = QpdfAdapter::new(None);
    let temp_page = create_temp_pdf_path(&format!("editor-inspect-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立頁面解析暫存檔：{e}"))?;

    let qres = qpdf
        .execute(
            QpdfInput::ExtractSinglePageUncompressed {
                input_path: source_path.to_path_buf(),
                page_number,
                output_path: temp_page.clone(),
            },
            cancel,
        )
        .await;
    if let Err(err) = qres {
        cleanup_temp_file(&temp_page);
        return Err(format!("無法載入第 {page_number} 頁結構（可能已加密或檔案損毀）：{err}"));
    }

    let res = tokio::task::spawn_blocking(move || {
        let doc = Document::load(&temp_page)
            .map_err(|e| format!("無法解析 PDF 頁面：{e}"));
        cleanup_temp_file(&temp_page);
        let doc = doc?;
        let mut out = extract_page_objects(&doc, 1)?;
        out.page_number = page_number;
        Ok::<EditorPageObjects, String>(out)
    })
    .await
    .map_err(|e| format!("頁面解析任務失敗：{e}"))?;

    res
}

fn detect_digital_signature(doc: &Document) -> bool {
    for obj in doc.objects.values() {
        if let Ok(dict) = obj.as_dict() {
            if let Ok(t) = dict.get(b"Type").and_then(Object::as_name) {
                if t == b"Sig" {
                    return true;
                }
            }
            if let Ok(ft) = dict.get(b"FT").and_then(Object::as_name) {
                if ft == b"Sig" {
                    return true;
                }
            }
            if dict.has(b"SigFlags") {
                return true;
            }
        }
    }
    false
}

fn extract_page_objects(doc: &Document, page_number: u32) -> Result<EditorPageObjects, String> {
    let pages = doc.get_pages();
    let page_id = pages
        .get(&page_number)
        .copied()
        .ok_or_else(|| format!("找不到第 {page_number} 頁。"))?;

    let (width, height, rotation) = get_page_box_and_rotation(doc, page_id);
    let fonts = resolve_page_fonts(doc, page_id);
    let xobject_images = resolve_page_image_xobjects(doc, page_id);

    let content_bytes = doc
        .get_page_content(page_id)
        .unwrap_or_default();
    let content = Content::decode(&content_bytes).unwrap_or(Content {
        operations: Vec::new(),
    });

    let mut text_runs = Vec::new();
    let mut images = Vec::new();

    // Graphics state tracking
    let mut ctm: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut ctm_stack: Vec<[f32; 6]> = Vec::new();
    let mut gs_stack: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut tm: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut current_font_res = String::new();
    let mut current_font_size: f32 = 12.0;
    let mut text_leading: f32 = 14.0;
    let mut char_space: f32 = 0.0;
    let mut word_space: f32 = 0.0;
    let mut horiz_scale: f32 = 100.0;
    let mut fill_color = "#111111".to_string();

    for (op_index, op) in content.operations.iter().enumerate() {
        match op.operator.as_str() {
            "q" => {
                ctm_stack.push(ctm);
                gs_stack.push((char_space, word_space, horiz_scale, text_leading));
            }
            "Q" => {
                if let Some(prev) = ctm_stack.pop() {
                    ctm = prev;
                }
                if let Some((tc, tw, tz, tl)) = gs_stack.pop() {
                    char_space = tc;
                    word_space = tw;
                    horiz_scale = tz;
                    text_leading = tl;
                }
            }
            "Tc" => {
                if let Some(v) = op.operands.first().and_then(obj_as_f32) {
                    char_space = v;
                }
            }
            "Tw" => {
                if let Some(v) = op.operands.first().and_then(obj_as_f32) {
                    word_space = v;
                }
            }
            "Tz" => {
                if let Some(v) = op.operands.first().and_then(obj_as_f32) {
                    horiz_scale = v.max(1.0);
                }
            }
            "cm" => {
                if op.operands.len() == 6 {
                    let m = [
                        obj_as_f32(&op.operands[0]).unwrap_or(1.0),
                        obj_as_f32(&op.operands[1]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[2]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[3]).unwrap_or(1.0),
                        obj_as_f32(&op.operands[4]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[5]).unwrap_or(0.0),
                    ];
                    ctm = multiply_matrix(m, ctm);
                }
            }
            "BT" => {
                tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                tlm = tm;
            }
            "ET" => {}
            "Tf" => {
                if op.operands.len() >= 2 {
                    if let Ok(name) = op.operands[0].as_name() {
                        current_font_res = String::from_utf8_lossy(name).to_string();
                    }
                    if let Some(sz) = obj_as_f32(&op.operands[1]) {
                        current_font_size = sz.abs().max(1.0);
                    }
                }
            }
            "TL" => {
                if let Some(tl) = op.operands.first().and_then(obj_as_f32) {
                    text_leading = tl;
                }
            }
            "Tm" => {
                if op.operands.len() == 6 {
                    tm = [
                        obj_as_f32(&op.operands[0]).unwrap_or(1.0),
                        obj_as_f32(&op.operands[1]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[2]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[3]).unwrap_or(1.0),
                        obj_as_f32(&op.operands[4]).unwrap_or(0.0),
                        obj_as_f32(&op.operands[5]).unwrap_or(0.0),
                    ];
                    tlm = tm;
                }
            }
            "Td" => {
                if op.operands.len() >= 2 {
                    let tx = obj_as_f32(&op.operands[0]).unwrap_or(0.0);
                    let ty = obj_as_f32(&op.operands[1]).unwrap_or(0.0);
                    tlm = multiply_matrix([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
            }
            "TD" => {
                if op.operands.len() >= 2 {
                    let tx = obj_as_f32(&op.operands[0]).unwrap_or(0.0);
                    let ty = obj_as_f32(&op.operands[1]).unwrap_or(0.0);
                    text_leading = -ty;
                    tlm = multiply_matrix([1.0, 0.0, 0.0, 1.0, tx, ty], tlm);
                    tm = tlm;
                }
            }
            "T*" => {
                tlm = multiply_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -text_leading], tlm);
                tm = tlm;
            }
            "rg" => {
                if op.operands.len() == 3 {
                    let r = (obj_as_f32(&op.operands[0]).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    let g = (obj_as_f32(&op.operands[1]).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    let b = (obj_as_f32(&op.operands[2]).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0)
                        .round() as u8;
                    fill_color = format!("#{r:02X}{g:02X}{b:02X}");
                }
            }
            "g" => {
                if let Some(gray) = op.operands.first().and_then(obj_as_f32) {
                    let v = (gray.clamp(0.0, 1.0) * 255.0).round() as u8;
                    fill_color = format!("#{v:02X}{v:02X}{v:02X}");
                }
            }
            "k" => {
                if op.operands.len() == 4 {
                    let c = obj_as_f32(&op.operands[0]).unwrap_or(0.0).clamp(0.0, 1.0);
                    let m = obj_as_f32(&op.operands[1]).unwrap_or(0.0).clamp(0.0, 1.0);
                    let y = obj_as_f32(&op.operands[2]).unwrap_or(0.0).clamp(0.0, 1.0);
                    let k = obj_as_f32(&op.operands[3]).unwrap_or(0.0).clamp(0.0, 1.0);
                    let r = ((1.0 - c) * (1.0 - k) * 255.0).round() as u8;
                    let g = ((1.0 - m) * (1.0 - k) * 255.0).round() as u8;
                    let b = ((1.0 - y) * (1.0 - k) * 255.0).round() as u8;
                    fill_color = format!("#{r:02X}{g:02X}{b:02X}");
                }
            }
            "Tj" | "TJ" | "'" | "\"" => {
                if op.operator == "'" || op.operator == "\"" {
                    if op.operator == "\"" && op.operands.len() >= 3 {
                        if let Some(aw) = obj_as_f32(&op.operands[0]) {
                            word_space = aw;
                        }
                        if let Some(ac) = obj_as_f32(&op.operands[1]) {
                            char_space = ac;
                        }
                    }
                    tlm = multiply_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -text_leading], tlm);
                    tm = tlm;
                }
                let font_meta = fonts.get(&current_font_res);
                let decoded = decode_text_operator(op, font_meta);
                let tx_advance = compute_text_op_advance(
                    op,
                    font_meta,
                    current_font_size,
                    char_space,
                    word_space,
                    horiz_scale,
                );
                if !decoded.trim().is_empty() {
                    let combined = multiply_matrix(tm, ctm);
                    let x = combined[4];
                    let y = combined[5];
                    let scale_x =
                        (combined[0] * combined[0] + combined[1] * combined[1]).sqrt().max(0.01);
                    let scale_y =
                        (combined[2] * combined[2] + combined[3] * combined[3]).sqrt().max(0.01);
                    let effective_size = (current_font_size * scale_y).max(4.0);
                    let raw_width = tx_advance.abs() * scale_x;
                    let fallback_w = decoded
                        .chars()
                        .map(|c| estimate_char_width_thousandths(c, 556.0) / 1000.0)
                        .sum::<f32>()
                        * effective_size;
                    let est_width = if raw_width > 0.5 {
                        raw_width
                    } else {
                        fallback_w.max(effective_size * 0.4)
                    };
                    let descent = effective_size * 0.22;
                    let est_height = effective_size * 1.18;

                    let (font_name, is_subset, is_embedded) = match font_meta {
                        Some(m) => (m.base_font.clone(), m.is_subset, m.is_embedded),
                        None => (current_font_res.clone(), false, false),
                    };

                    let editability_note = if is_subset {
                        Some("原文字使用子集字型，修改時若包含未嵌入字元，將替換為選取的系統／匯入字型並嵌入 PDF。".to_string())
                    } else if !is_embedded {
                        Some("原字型未嵌入 PDF，修改後將使用所選字型重新寫入。".to_string())
                    } else {
                        None
                    };

                    text_runs.push(EditorTextRun {
                        id: format!("p{page_number}-op{op_index}"),
                        page_number,
                        op_index,
                        op_indices: vec![op_index],
                        text: decoded,
                        x,
                        y: y - descent,
                        width: est_width,
                        height: est_height,
                        font_resource_name: current_font_res.clone(),
                        font_name,
                        font_size: (effective_size * 10.0).round() / 10.0,
                        matrix_scale: scale_y,
                        line_height: (effective_size * 1.25 * 10.0).round() / 10.0,
                        color: fill_color.clone(),
                        is_subset_font: is_subset,
                        is_embedded,
                        editable: true,
                        editability_note,
                    });
                }
                // Advance the text matrix horizontally per PDF spec so consecutive Tj/TJ ops
                // without an explicit Td/Tm do not collapse onto the same X coordinate.
                if tx_advance.abs() > 0.0 {
                    tm = multiply_matrix([1.0, 0.0, 0.0, 1.0, tx_advance, 0.0], tm);
                }
            }
            "Do" => {
                if let Some(Ok(name_bytes)) = op.operands.first().map(Object::as_name) {
                    let xobj_name = String::from_utf8_lossy(name_bytes).to_string();
                    if let Some(&(pw, ph)) = xobject_images.get(&xobj_name) {
                        let w = (ctm[0] * ctm[0] + ctm[1] * ctm[1]).sqrt();
                        let h = (ctm[2] * ctm[2] + ctm[3] * ctm[3]).sqrt();
                        let x = ctm[4];
                        let y = ctm[5];
                        if w > 1.0 && h > 1.0 {
                            images.push(EditorImageObject {
                                id: format!("p{page_number}-img-{op_index}"),
                                page_number,
                                op_index,
                                xobject_name: xobj_name,
                                x,
                                y,
                                width: w,
                                height: h,
                                pixel_width: pw,
                                pixel_height: ph,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let merged_text_runs = group_text_runs_into_blocks(text_runs);
    let is_scanned_page = merged_text_runs.is_empty() && !images.is_empty();

    Ok(EditorPageObjects {
        page_number,
        width,
        height,
        rotation,
        text_runs: merged_text_runs,
        images,
        is_scanned_page,
    })
}

/// Computes horizontal displacement (in text-space units) caused by a text-showing operator
/// using the font's real `/Widths` or `/W` metrics, `Tc`, `Tw`, `Tz`, and `TJ` kerning adjustments.
fn compute_text_op_advance(
    op: &Operation,
    font_meta: Option<&PdfFontMeta>,
    font_size: f32,
    char_space: f32,
    word_space: f32,
    horiz_scale: f32,
) -> f32 {
    let tz = horiz_scale / 100.0;
    let measure_bytes = |bytes: &[u8]| -> f32 {
        let mut total = 0.0_f32;
        if let Some(meta) = font_meta {
            if meta.is_identity_h && bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
                for chunk in bytes.as_chunks::<2>().0 {
                    let code = u16::from_be_bytes(*chunk) as u32;
                    let ch = meta.to_unicode.get(&code).and_then(|s| s.chars().next());
                    let w = meta.width_for_code(code, ch);
                    let space_extra = if code == 0x20 || ch == Some(' ') {
                        word_space
                    } else {
                        0.0
                    };
                    total += ((w / 1000.0) * font_size + char_space + space_extra) * tz;
                }
                return total;
            }
            for &b in bytes {
                let code = b as u32;
                let ch = meta
                    .to_unicode
                    .get(&code)
                    .and_then(|s| s.chars().next())
                    .or_else(|| {
                        if (0x20..=0x7E).contains(&b) {
                            Some(b as char)
                        } else {
                            None
                        }
                    });
                let w = meta.width_for_code(code, ch);
                let space_extra = if b == b' ' { word_space } else { 0.0 };
                total += ((w / 1000.0) * font_size + char_space + space_extra) * tz;
            }
            return total;
        }
        // No font metadata: fall back to printable ASCII/UTF-8 estimation.
        for &b in bytes {
            let ch = if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                ' '
            };
            let w = estimate_char_width_thousandths(ch, 556.0);
            let space_extra = if b == b' ' { word_space } else { 0.0 };
            total += ((w / 1000.0) * font_size + char_space + space_extra) * tz;
        }
        total
    };

    match op.operator.as_str() {
        "Tj" | "'" => {
            if let Some(Object::String(bytes, _)) = op.operands.first() {
                measure_bytes(bytes)
            } else {
                0.0
            }
        }
        "\"" => {
            if let Some(Object::String(bytes, _)) = op.operands.get(2) {
                measure_bytes(bytes)
            } else {
                0.0
            }
        }
        "TJ" => {
            let mut total = 0.0_f32;
            if let Some(Object::Array(items)) = op.operands.first() {
                for item in items {
                    if let Object::String(bytes, _) = item {
                        total += measure_bytes(bytes);
                    } else if let Some(adj) = obj_as_f32(item) {
                        total += (-adj / 1000.0) * font_size * tz;
                    }
                }
            }
            total
        }
        _ => 0.0,
    }
}

/// Two-stage layout-aware text block grouping:
/// 1. Strictly merges adjacent glyphs/words on the same baseline only when gaps are word-sized,
///    preserving separate columns, table cells, and distinct same-line headings as independent blocks.
/// 2. Merges consecutive vertically-stacked lines into complete paragraph blocks when font, size,
///    color, line spacing, and alignment indicate a single flowing paragraph without column collisions.
fn group_text_runs_into_blocks(mut runs: Vec<EditorTextRun>) -> Vec<EditorTextRun> {
    if runs.len() <= 1 {
        return runs;
    }

    // --- Stage 1: Same-line tight word/segment merge ---
    runs.sort_by(|a, b| {
        b.y.partial_cmp(&a.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut line_groups: Vec<Vec<EditorTextRun>> = Vec::new();
    for run in runs {
        let base_tol = (run.font_size * 0.35).max(1.5);
        if let Some(line) = line_groups.iter_mut().find(|l| {
            let ref_run = &l[0];
            let fs_tol = (ref_run.font_size * 0.15).max(1.5);
            (ref_run.y - run.y).abs() <= base_tol
                && (ref_run.font_size - run.font_size).abs() <= fs_tol
                && ref_run.color == run.color
        }) {
            line.push(run);
        } else {
            line_groups.push(vec![run]);
        }
    }

    let mut line_segments: Vec<EditorTextRun> = Vec::new();
    for mut line in line_groups {
        line.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        let mut iter = line.into_iter();
        let Some(mut acc) = iter.next() else {
            continue;
        };
        for next in iter {
            let acc_right = acc.x + acc.width;
            let gap = next.x - acc_right;
            let max_word_gap = (acc.font_size.min(next.font_size) * 1.15).max(4.0);
            let min_overlap_gap = -acc.font_size.min(next.font_size) * 0.4;
            let same_style = acc.color == next.color
                && (acc.font_size - next.font_size).abs() <= (acc.font_size * 0.15).max(1.5);

            if same_style && gap >= min_overlap_gap && gap <= max_word_gap {
                if gap > acc.font_size * 0.22
                    && !acc.text.ends_with(' ')
                    && !next.text.starts_with(' ')
                {
                    acc.text.push(' ');
                }
                acc.text.push_str(&next.text);
                let new_right = acc_right.max(next.x + next.width);
                let new_top = (acc.y + acc.height).max(next.y + next.height);
                acc.y = acc.y.min(next.y);
                acc.width = (new_right - acc.x).max(acc.width);
                acc.height = (new_top - acc.y).max(acc.height);
                acc.op_indices.extend(next.op_indices);
                acc.is_subset_font = acc.is_subset_font || next.is_subset_font;
                if acc.editability_note.is_none() {
                    acc.editability_note = next.editability_note;
                }
            } else {
                line_segments.push(acc);
                acc = next;
            }
        }
        line_segments.push(acc);
    }

    // --- Stage 2: Multi-line paragraph block merge ---
    line_segments.sort_by(|a, b| {
        let a_top = a.y + a.height;
        let b_top = b.y + b.height;
        b_top
            .partial_cmp(&a_top)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });

    struct BlockAcc {
        run: EditorTextRun,
        first_line_x: f32,
        last_line_top: f32,
        last_line_x: f32,
        last_line_right: f32,
        line_count: usize,
        leading_sum: f32,
    }

    let mut blocks: Vec<BlockAcc> = Vec::new();
    for seg in line_segments {
        let seg_top = seg.y + seg.height;
        let seg_right = seg.x + seg.width;
        let seg_center = (seg.x + seg_right) / 2.0;

        let mut best_idx: Option<usize> = None;
        let mut best_dy = f32::MAX;
        for (idx, b) in blocks.iter().enumerate() {
            let ref_fs = b.run.font_size.max(seg.font_size);
            let fs_tol = (ref_fs * 0.12).max(1.0);
            if (b.run.font_size - seg.font_size).abs() > fs_tol {
                continue;
            }
            if b.run.color != seg.color {
                continue;
            }
            if b.run.font_name != seg.font_name
                && b.run.font_resource_name != seg.font_resource_name
            {
                continue;
            }
            let dy = b.last_line_top - seg_top;
            let min_dy = ref_fs * 0.95;
            let max_dy = ref_fs * 1.85;
            if dy < min_dy || dy > max_dy {
                continue;
            }
            if b.line_count >= 2 {
                let avg_lead = b.leading_sum / ((b.line_count - 1) as f32);
                if (dy - avg_lead).abs() > (ref_fs * 0.45).max(3.0) {
                    continue;
                }
            }
            let overlap = b.run.x + b.run.width - seg.x;
            let rev_overlap = seg_right - b.run.x;
            if overlap <= 0.0 || rev_overlap <= 0.0 {
                continue;
            }
            let b_center = (b.last_line_x + b.last_line_right) / 2.0;
            let left_ok = (b.last_line_x - seg.x).abs() <= ref_fs * 2.2
                || (b.first_line_x - seg.x).abs() <= ref_fs * 2.2;
            let center_ok = (b_center - seg_center).abs() <= ref_fs * 1.0;
            let right_ok = (b.last_line_right - seg_right).abs() <= ref_fs * 1.0;
            if !(left_ok || center_ok || right_ok) {
                continue;
            }
            let block_same_band_conflict = blocks.iter().enumerate().any(|(oi, ob)| {
                if oi == idx {
                    return false;
                }
                let ob_top = ob.last_line_top;
                if (ob_top - seg_top).abs() > ref_fs * 0.45 {
                    return false;
                }
                let left_bound = b.run.x.min(seg.x);
                let right_bound = (b.run.x + b.run.width).max(seg_right);
                let ob_right = ob.run.x + ob.run.width;
                ob.run.x < right_bound && ob_right > left_bound
            });
            if block_same_band_conflict {
                continue;
            }

            if dy < best_dy {
                best_dy = dy;
                best_idx = Some(idx);
            }
        }

        if let Some(idx) = best_idx {
            let b = &mut blocks[idx];
            let dy = b.last_line_top - seg_top;
            let new_x = b.run.x.min(seg.x);
            let new_right = (b.run.x + b.run.width).max(seg_right);
            let new_y = b.run.y.min(seg.y);
            let new_top = (b.run.y + b.run.height).max(seg_top);

            b.run.text.push('\n');
            b.run.text.push_str(&seg.text);
            b.run.x = new_x;
            b.run.y = new_y;
            b.run.width = new_right - new_x;
            b.run.height = new_top - new_y;
            b.run.op_indices.extend(seg.op_indices);
            b.run.is_subset_font = b.run.is_subset_font || seg.is_subset_font;
            if b.run.editability_note.is_none() {
                b.run.editability_note = seg.editability_note;
            }
            b.leading_sum += dy;
            b.line_count += 1;
            b.last_line_top = seg_top;
            b.last_line_x = seg.x;
            b.last_line_right = seg_right;
            b.run.line_height =
                ((b.leading_sum / ((b.line_count - 1) as f32)) * 10.0).round() / 10.0;
        } else {
            blocks.push(BlockAcc {
                first_line_x: seg.x,
                last_line_top: seg_top,
                last_line_x: seg.x,
                last_line_right: seg_right,
                line_count: 1,
                leading_sum: 0.0,
                run: seg,
            });
        }
    }

    blocks.into_iter().map(|b| b.run).collect()
}

/// Applies page composition (reorder/rotate/duplicate/delete/insert) plus all native edits,
/// added texts/images/shapes, and annotations, writes to a managed temp file, verifies with
/// `qpdf --check`, and moves to `output_path`.
pub async fn save_editor_document(payload: EditorSavePayload) -> Result<EditorSaveResult, String> {
    let source = PathBuf::from(&payload.source_path);
    let output = PathBuf::from(&payload.output_path);

    if !source.is_file() {
        return Err("找不到原始 PDF 檔案。".to_string());
    }

    // Collect all source files referenced by page_plan so none can ever be overwritten.
    let mut distinct_sources = vec![source.clone()];
    if let Some(ref plan) = payload.page_plan {
        if plan.is_empty() {
            return Err("輸出文件至少需要保留 1 頁。".to_string());
        }
        for spec in plan {
            let p = PathBuf::from(&spec.source_path);
            if !p.is_file() {
                return Err(format!("找不到插入的來源 PDF 檔案：{}", spec.source_path));
            }
            if !distinct_sources.iter().any(|s| s == &p) {
                distinct_sources.push(p);
            }
        }
    }

    for src in &distinct_sources {
        if src == &output {
            return Err("為保護原始文件，編輯器預設另存新檔，請選擇不同的輸出檔名或位置。".to_string());
        }
    }

    let (_tx, cancel) = CancellationToken::pair();
    let qpdf = QpdfAdapter::new(None);

    let has_content_edits = !payload.text_edits.is_empty()
        || !payload.image_edits.is_empty()
        || !payload.added_texts.is_empty()
        || !payload.added_images.is_empty()
        || !payload.added_shapes.is_empty()
        || !payload.added_annotations.is_empty();

    // Determine whether page_plan differs from original source document order/rotation.
    let orig_page_count = qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: source.clone(),
            },
            cancel.clone(),
        )
        .await
        .ok()
        .and_then(|o| o.stdout.trim().parse::<u32>().ok())
        .unwrap_or(0);

    let needs_page_compose = if let Some(ref plan) = payload.page_plan {
        if plan.len() as u32 != orig_page_count {
            true
        } else {
            plan.iter().enumerate().any(|(i, spec)| {
                PathBuf::from(&spec.source_path) != source
                    || spec.source_page != (i as u32) + 1
                    || (spec.rotation_delta % 360) != 0
            })
        }
    } else {
        false
    };

    let temp_edited = create_temp_pdf_path(&format!("editor-save-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立輸出暫存檔：{e}"))?;

    let warnings = if !needs_page_compose && !has_content_edits {
        // Pure zero-edit export: copy original bytes verbatim (100% lossless preservation).
        std::fs::copy(&source, &temp_edited)
            .map_err(|e| format!("無法複製原始 PDF：{e}"))?;
        Vec::new()
    } else {
        // Optional step 1: compose pages with qpdf if page order/rotation/sources changed.
        let (working_source, temp_composed_opt) = if needs_page_compose {
            let plan = payload.page_plan.as_ref().unwrap();
            let specs: Vec<ComposePageSpec> = plan
                .iter()
                .map(|p| ComposePageSpec {
                    source_path: PathBuf::from(&p.source_path),
                    source_page: p.source_page,
                    rotation_delta: p.rotation_delta % 360,
                })
                .collect();
            let temp_composed =
                create_temp_pdf_path(&format!("editor-compose-{}", uuid::Uuid::new_v4()))
                    .map_err(|e| format!("無法建立頁面重組暫存檔：{e}"))?;
            if let Err(err) = qpdf
                .execute(
                    QpdfInput::ComposePages {
                        pages: specs,
                        output_path: temp_composed.clone(),
                    },
                    cancel.clone(),
                )
                .await
            {
                cleanup_temp_file(&temp_composed);
                cleanup_temp_file(&temp_edited);
                return Err(format!("頁面重組失敗：{err}"));
            }
            (temp_composed.clone(), Some(temp_composed))
        } else {
            (source.clone(), None)
        };

        if !has_content_edits {
            // Only page management changes (no content overlays): move composed PDF directly.
            let composed = temp_composed_opt.unwrap();
            if let Err(e) = std::fs::rename(&composed, &temp_edited) {
                if let Err(ce) = std::fs::copy(&composed, &temp_edited) {
                    cleanup_temp_file(&composed);
                    cleanup_temp_file(&temp_edited);
                    return Err(format!("無法準備輸出暫存檔：{e} / {ce}"));
                }
                cleanup_temp_file(&composed);
            }
            Vec::new()
        } else {
            let temp_norm = match normalize_pdf_for_lopdf(&working_source, cancel.clone()).await {
                Ok(p) => p,
                Err(e) => {
                    if let Some(tc) = temp_composed_opt {
                        cleanup_temp_file(&tc);
                    }
                    cleanup_temp_file(&temp_edited);
                    return Err(e);
                }
            };
            if let Some(tc) = temp_composed_opt {
                cleanup_temp_file(&tc);
            }

            let payload_clone = payload.clone();
            let temp_edited_clone = temp_edited.clone();

            let warnings_res = tokio::task::spawn_blocking(move || {
                let res = apply_edits_to_lopdf(&temp_norm, &temp_edited_clone, &payload_clone);
                cleanup_temp_file(&temp_norm);
                res
            })
            .await
            .map_err(|e| format!("PDF 寫入任務失敗：{e}"))?;

            match warnings_res {
                Ok(w) => w,
                Err(e) => {
                    cleanup_temp_file(&temp_edited);
                    return Err(e);
                }
            }
        }
    };

    // Verify with qpdf --check & --show-npages before moving to destination
    let check_res = qpdf
        .execute(
            QpdfInput::Check {
                input_path: temp_edited.clone(),
            },
            cancel.clone(),
        )
        .await;
    if let Err(err) = check_res {
        cleanup_temp_file(&temp_edited);
        return Err(format!("輸出 PDF 結構驗證失敗，已取消儲存：{err}"));
    }

    let page_count = qpdf
        .execute(
            QpdfInput::ShowPageCount {
                input_path: temp_edited.clone(),
            },
            cancel,
        )
        .await
        .ok()
        .and_then(|o| o.stdout.trim().parse::<u32>().ok())
        .unwrap_or(0);

    let output_bytes = std::fs::metadata(&temp_edited).map(|m| m.len()).unwrap_or(0);

    commit_temp_to_output_multi(&temp_edited, &output, &distinct_sources)
        .map_err(|e| format!("無法將已驗證的 PDF 移至目標位置：{e}"))?;

    Ok(EditorSaveResult {
        output_path: output.to_string_lossy().to_string(),
        page_count,
        output_bytes,
        warnings,
    })
}

fn apply_edits_to_lopdf(
    input_path: &Path,
    output_path: &Path,
    payload: &EditorSavePayload,
) -> Result<Vec<String>, String> {
    let mut doc = Document::load(input_path).map_err(|e| format!("無法載入 PDF 進行寫入：{e}"))?;
    let pages = doc.get_pages();
    let mut warnings = Vec::new();

    // Cache embedded font resources per (page_id, font_path) -> (resource_name, ParsedSfnt)
    let mut font_cache: HashMap<String, (Vec<u8>, ParsedSfnt)> = HashMap::new();
    let mut embedded_font_ids: HashMap<String, ObjectId> = HashMap::new();

    // Group edits by page_number; secondary op_indices in a merged line are omitted
    let mut text_edits_by_page: HashMap<u32, HashMap<usize, &NativeTextEdit>> = HashMap::new();
    let mut text_omit_ops_by_page: HashMap<u32, HashSet<usize>> = HashMap::new();
    for te in &payload.text_edits {
        text_edits_by_page
            .entry(te.page_number)
            .or_default()
            .insert(te.op_index, te);
        for &idx in &te.op_indices {
            if idx != te.op_index {
                text_omit_ops_by_page
                    .entry(te.page_number)
                    .or_default()
                    .insert(idx);
            }
        }
    }

    let mut image_edits_by_page: HashMap<u32, HashMap<usize, &NativeImageEdit>> = HashMap::new();
    for ie in &payload.image_edits {
        image_edits_by_page
            .entry(ie.page_number)
            .or_default()
            .insert(ie.op_index, ie);
    }

    let mut added_texts_by_page: HashMap<u32, Vec<&AddedTextBox>> = HashMap::new();
    for at in &payload.added_texts {
        added_texts_by_page
            .entry(at.page_number)
            .or_default()
            .push(at);
    }

    let mut added_images_by_page: HashMap<u32, Vec<&AddedImageObject>> = HashMap::new();
    for ai in &payload.added_images {
        added_images_by_page
            .entry(ai.page_number)
            .or_default()
            .push(ai);
    }

    let mut added_shapes_by_page: HashMap<u32, Vec<&AddedShapeObject>> = HashMap::new();
    for sh in &payload.added_shapes {
        added_shapes_by_page
            .entry(sh.page_number)
            .or_default()
            .push(sh);
    }

    let mut added_annots_by_page: HashMap<u32, Vec<&AddedAnnotationObject>> = HashMap::new();
    for an in &payload.added_annotations {
        added_annots_by_page
            .entry(an.page_number)
            .or_default()
            .push(an);
    }

    let mut touched_pages: HashSet<u32> = HashSet::new();
    touched_pages.extend(text_edits_by_page.keys());
    touched_pages.extend(image_edits_by_page.keys());
    touched_pages.extend(added_texts_by_page.keys());
    touched_pages.extend(added_images_by_page.keys());
    touched_pages.extend(added_shapes_by_page.keys());
    touched_pages.extend(added_annots_by_page.keys());

    let mut page_nums: Vec<u32> = touched_pages.into_iter().collect();
    page_nums.sort();

    for page_num in page_nums {
        let Some(&page_id) = pages.get(&page_num) else {
            continue;
        };

        let page_text_edits = text_edits_by_page.get(&page_num);
        let page_image_edits = image_edits_by_page.get(&page_num);
        let page_added_texts = added_texts_by_page.get(&page_num);
        let page_added_images = added_images_by_page.get(&page_num);
        let page_added_shapes = added_shapes_by_page.get(&page_num);
        let page_added_annots = added_annots_by_page.get(&page_num);

        let has_native_edits = page_text_edits.is_some() || page_image_edits.is_some();
        let has_added_overlays = page_added_texts.is_some()
            || page_added_images.is_some()
            || page_added_shapes.is_some();

        let fallback_cjk_font_path: Option<String> = {
            let fonts = list_available_fonts();
            fonts
                .iter()
                .find(|f| f.format == "ttf" && f.embedding_allowed && f.supports_cjk)
                .or_else(|| fonts.iter().find(|f| f.format == "ttf" && f.embedding_allowed))
                .map(|f| f.path.clone())
        };

        if has_native_edits || has_added_overlays {
            let mut overlay_ops: Vec<Operation> = Vec::with_capacity(64);
            let mut deferred_native_texts: Vec<&NativeTextEdit> = Vec::new();
            let mut deferred_native_images: Vec<(Operation, &NativeImageEdit)> = Vec::new();
            let mut rewritten_base_ops: Option<Vec<Operation>> = None;

            if has_native_edits {
                // Only decode & rewrite the original content stream when modifying/deleting native objects.
                // Never silently replace an unreadable content stream with an empty one.
                let content_bytes = doc
                    .get_page_content(page_id)
                    .map_err(|e| format!("無法讀取第 {page_num} 頁原始內容串流：{e}"))?;
                let content = Content::decode(&content_bytes)
                    .map_err(|e| format!("第 {page_num} 頁內容串流格式複雜或無法解析，已取消修改以避免損壞原有文字：{e}"))?;

                let mut base_ops: Vec<Operation> = Vec::with_capacity(content.operations.len() + 4);
                base_ops.push(Operation::new("q", vec![]));

                for (op_index, op) in content.operations.into_iter().enumerate() {
                    if text_omit_ops_by_page
                        .get(&page_num)
                        .is_some_and(|set| set.contains(&op_index))
                    {
                        continue;
                    }
                    if let Some(te) = page_text_edits.and_then(|m| m.get(&op_index)) {
                        if !te.deleted && !te.new_text.is_empty() {
                            deferred_native_texts.push(te);
                        }
                        continue;
                    }
                    if let Some(ie) = page_image_edits.and_then(|m| m.get(&op_index)) {
                        if !ie.deleted {
                            deferred_native_images.push((op, ie));
                        }
                        continue;
                    }
                    base_ops.push(op);
                }
                base_ops.push(Operation::new("Q", vec![]));
                rewritten_base_ops = Some(base_ops);
            }

            // 2.5 Draw modified native text runs (single or multi-line paragraph blocks) in clean identity CTM
            for te in deferred_native_texts {
                let (r, g, b) = parse_hex_color(&te.color);
                let lines: Vec<&str> = te.new_text.split('\n').collect();
                let line_step = if te.line_height > te.font_size * 0.8 {
                    te.line_height
                } else {
                    te.font_size * 1.25
                };
                // Anchor the last line at `te.y + descent`, so multi-line blocks grow upward
                // cleanly matching the original block's top baseline.
                let first_baseline_y =
                    te.y + te.font_size * 0.22 + ((lines.len().saturating_sub(1)) as f32) * line_step;
                let chosen_fp = te
                    .font_path
                    .as_deref()
                    .or(if !te.new_text.is_ascii() {
                        fallback_cjk_font_path.as_deref()
                    } else {
                        None
                    });

                for (line_idx, line) in lines.iter().enumerate() {
                    if line.is_empty() {
                        continue;
                    }
                    let line_y = first_baseline_y - (line_idx as f32) * line_step;
                    if let Some(fp) = chosen_fp {
                        emit_text_with_font_fallback(
                            &mut doc,
                            page_id,
                            page_num,
                            &mut overlay_ops,
                            line,
                            te.x,
                            line_y,
                            te.font_size,
                            (r, g, b),
                            fp,
                            fallback_cjk_font_path.as_deref(),
                            "left",
                            0.0,
                            0.0,
                            &mut font_cache,
                            &mut embedded_font_ids,
                            &mut warnings,
                        )?;
                    } else {
                        let res_name = ensure_page_helvetica(&mut doc, page_id)?;
                        overlay_ops.push(Operation::new("q", vec![]));
                        overlay_ops.push(Operation::new(
                            "rg",
                            vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                        ));
                        overlay_ops.push(Operation::new("BT", vec![]));
                        overlay_ops.push(Operation::new(
                            "Tf",
                            vec![Object::Name(res_name.into_bytes()), Object::Real(te.font_size)],
                        ));
                        overlay_ops.push(Operation::new(
                            "Tm",
                            vec![
                                Object::Real(1.0),
                                Object::Real(0.0),
                                Object::Real(0.0),
                                Object::Real(1.0),
                                Object::Real(te.x),
                                Object::Real(line_y),
                            ],
                        ));
                        overlay_ops.push(Operation::new(
                            "Tj",
                            vec![Object::String(
                                line.as_bytes().to_vec(),
                                StringFormat::Literal,
                            )],
                        ));
                        overlay_ops.push(Operation::new("ET", vec![]));
                        overlay_ops.push(Operation::new("Q", vec![]));
                    }
                }
            }

            // 2.6 Draw modified/moved/resized native images in clean identity CTM
            for (do_op, ie) in deferred_native_images {
                overlay_ops.push(Operation::new("q", vec![]));
                overlay_ops.push(Operation::new(
                    "cm",
                    vec![
                        Object::Real(ie.width),
                        Object::Real(0.0),
                        Object::Real(0.0),
                        Object::Real(ie.height),
                        Object::Real(ie.x),
                        Object::Real(ie.y),
                    ],
                ));
                overlay_ops.push(do_op);
                overlay_ops.push(Operation::new("Q", vec![]));
            }

            // 3. Append added vector shapes
            if let Some(shapes) = page_added_shapes {
                for sh in shapes {
                    append_shape_ops(&mut overlay_ops, sh);
                }
            }

            // 4. Append added images (preserving alpha transparency via /SMask)
            if let Some(imgs) = page_added_images {
                for (idx, img) in imgs.iter().enumerate() {
                    let base_xobj_name = format!("EdImg{page_num}_{idx}");
                    let ct = img.crop_top.clamp(0.0, 0.9);
                    let cb = img.crop_bottom.clamp(0.0, 0.9 - ct);
                    let cl = img.crop_left.clamp(0.0, 0.9);
                    let cr = img.crop_right.clamp(0.0, 0.9 - cl);
                    let xobj_id = embed_image_xobject(
                        &mut doc,
                        Path::new(&img.source_path),
                        [ct, cr, cb, cl],
                    )?;
                    let xobj_name = ensure_page_resource_entry(
                        &mut doc,
                        page_id,
                        b"XObject",
                        &base_xobj_name,
                        xobj_id,
                    )?;
                    let draw_x = img.x + img.width * cl;
                    let draw_y = img.y + img.height * cb;
                    let draw_w = (img.width * (1.0 - cl - cr)).max(1.0);
                    let draw_h = (img.height * (1.0 - ct - cb)).max(1.0);
                    overlay_ops.push(Operation::new("q", vec![]));
                    push_rotation_cm(
                        &mut overlay_ops,
                        img.x + img.width / 2.0,
                        img.y + img.height / 2.0,
                        img.rotation,
                    );
                    overlay_ops.push(Operation::new(
                        "cm",
                        vec![
                            Object::Real(draw_w),
                            Object::Real(0.0),
                            Object::Real(0.0),
                            Object::Real(draw_h),
                            Object::Real(draw_x),
                            Object::Real(draw_y),
                        ],
                    ));
                    overlay_ops.push(Operation::new(
                        "Do",
                        vec![Object::Name(xobj_name.into_bytes())],
                    ));
                    overlay_ops.push(Operation::new("Q", vec![]));
                }
            }

            // 5. Append added text boxes
            if let Some(texts) = page_added_texts {
                for tb in texts {
                    if tb.text.is_empty() {
                        continue;
                    }
                    let (r, g, b) = parse_hex_color(&tb.color);
                    let line_height = tb.font_size * 1.25;
                    let lines: Vec<&str> = tb.text.split('\n').collect();
                    // Automatically pick a CJK TrueType font if non-ASCII text has no explicit font selected.
                    let chosen_fp = tb
                        .font_path
                        .as_deref()
                        .or(if !tb.text.is_ascii() {
                            fallback_cjk_font_path.as_deref()
                        } else {
                            None
                        });

                    if let Some(fp) = chosen_fp {
                        overlay_ops.push(Operation::new("q", vec![]));
                        push_rotation_cm(
                            &mut overlay_ops,
                            tb.x + tb.width / 2.0,
                            tb.y + tb.height / 2.0,
                            tb.rotation,
                        );
                        for (line_idx, line) in lines.iter().enumerate() {
                            if line.is_empty() {
                                continue;
                            }
                            let line_y =
                                tb.y + tb.height - tb.font_size - (line_idx as f32) * line_height;
                            emit_text_with_font_fallback(
                                &mut doc,
                                page_id,
                                page_num,
                                &mut overlay_ops,
                                line,
                                tb.x,
                                line_y,
                                tb.font_size,
                                (r, g, b),
                                fp,
                                fallback_cjk_font_path.as_deref(),
                                &tb.align,
                                tb.width,
                                0.0,
                                &mut font_cache,
                                &mut embedded_font_ids,
                                &mut warnings,
                            )?;
                        }
                        overlay_ops.push(Operation::new("Q", vec![]));
                    } else {
                        // Standard 14 Helvetica fallback for pure ASCII
                        let res_name = ensure_page_helvetica(&mut doc, page_id)?;
                        overlay_ops.push(Operation::new("q", vec![]));
                        push_rotation_cm(
                            &mut overlay_ops,
                            tb.x + tb.width / 2.0,
                            tb.y + tb.height / 2.0,
                            tb.rotation,
                        );
                        overlay_ops.push(Operation::new(
                            "rg",
                            vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                        ));
                        overlay_ops.push(Operation::new("BT", vec![]));
                        overlay_ops.push(Operation::new(
                            "Tf",
                            vec![Object::Name(res_name.into_bytes()), Object::Real(tb.font_size)],
                        ));
                        for (line_idx, line) in lines.iter().enumerate() {
                            let line_y =
                                tb.y + tb.height - tb.font_size - (line_idx as f32) * line_height;
                            overlay_ops.push(Operation::new(
                                "Tm",
                                vec![
                                    Object::Real(1.0),
                                    Object::Real(0.0),
                                    Object::Real(0.0),
                                    Object::Real(1.0),
                                    Object::Real(tb.x),
                                    Object::Real(line_y),
                                ],
                            ));
                            overlay_ops.push(Operation::new(
                                "Tj",
                                vec![Object::String(
                                    line.as_bytes().to_vec(),
                                    StringFormat::Literal,
                                )],
                            ));
                        }
                        overlay_ops.push(Operation::new("ET", vec![]));
                        overlay_ops.push(Operation::new("Q", vec![]));
                    }
                }
            }

            if let Some(mut base_ops) = rewritten_base_ops {
                base_ops.extend(overlay_ops);
                let encoded = Content { operations: base_ops }
                    .encode()
                    .map_err(|e| format!("無法編碼第 {page_num} 頁內容串流：{e}"))?;
                replace_page_content_isolated(&mut doc, page_id, &encoded)?;
            } else if !overlay_ops.is_empty() {
                // Preserve original /Contents stream bytes untouched by wrapping in [q, <orig>, Q + overlay].
                let overlay_bytes = Content {
                    operations: overlay_ops,
                }
                .encode()
                .map_err(|e| format!("無法編碼第 {page_num} 頁疊加內容：{e}"))?;
                append_overlay_streams_to_page(&mut doc, page_id, &overlay_bytes)?;
            }
        }

        // 6. Append real PDF Annotations to page `/Annots`
        if let Some(annots) = page_added_annots {
            for an in annots {
                append_pdf_annotation(&mut doc, page_id, an)?;
            }
        }
    }

    doc.save(output_path)
        .map_err(|e| format!("無法儲存編輯後的 PDF：{e}"))?;

    Ok(warnings)
}

fn push_rotation_cm(ops: &mut Vec<Operation>, cx: f32, cy: f32, degrees_cw: f32) {
    if degrees_cw.abs() < 0.01 {
        return;
    }
    // CSS clockwise degrees -> PDF counter-clockwise radians
    let rad = (-degrees_cw).to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let tx = cx - cx * cos + cy * sin;
    let ty = cy - cx * sin - cy * cos;
    ops.push(Operation::new(
        "cm",
        vec![
            Object::Real(cos),
            Object::Real(sin),
            Object::Real(-sin),
            Object::Real(cos),
            Object::Real(tx),
            Object::Real(ty),
        ],
    ));
}

fn append_shape_ops(ops: &mut Vec<Operation>, sh: &AddedShapeObject) {
    let (sr, sg, sb) = parse_hex_color(&sh.stroke_color);
    ops.push(Operation::new("q", vec![]));
    push_rotation_cm(
        ops,
        sh.x + sh.width / 2.0,
        sh.y + sh.height / 2.0,
        sh.rotation,
    );
    ops.push(Operation::new("w", vec![Object::Real(sh.stroke_width.max(0.5))]));
    ops.push(Operation::new(
        "RG",
        vec![Object::Real(sr), Object::Real(sg), Object::Real(sb)],
    ));

    let has_fill = if let Some(ref fc) = sh.fill_color {
        if !fc.is_empty() && fc != "transparent" {
            let (fr, fg, fb) = parse_hex_color(fc);
            ops.push(Operation::new(
                "rg",
                vec![Object::Real(fr), Object::Real(fg), Object::Real(fb)],
            ));
            true
        } else {
            false
        }
    } else {
        false
    };

    match sh.kind.as_str() {
        "line" => {
            ops.push(Operation::new("m", vec![Object::Real(sh.x), Object::Real(sh.y)]));
            ops.push(Operation::new(
                "l",
                vec![Object::Real(sh.x + sh.width), Object::Real(sh.y + sh.height)],
            ));
            ops.push(Operation::new("S", vec![]));
        }
        "ellipse" => {
            let cx = sh.x + sh.width / 2.0;
            let cy = sh.y + sh.height / 2.0;
            let rx = (sh.width / 2.0).abs();
            let ry = (sh.height / 2.0).abs();
            let k: f32 = 0.552_284_8;
            let ox = rx * k;
            let oy = ry * k;
            ops.push(Operation::new("m", vec![Object::Real(cx + rx), Object::Real(cy)]));
            ops.push(Operation::new(
                "c",
                vec![
                    Object::Real(cx + rx),
                    Object::Real(cy + oy),
                    Object::Real(cx + ox),
                    Object::Real(cy + ry),
                    Object::Real(cx),
                    Object::Real(cy + ry),
                ],
            ));
            ops.push(Operation::new(
                "c",
                vec![
                    Object::Real(cx - ox),
                    Object::Real(cy + ry),
                    Object::Real(cx - rx),
                    Object::Real(cy + oy),
                    Object::Real(cx - rx),
                    Object::Real(cy),
                ],
            ));
            ops.push(Operation::new(
                "c",
                vec![
                    Object::Real(cx - rx),
                    Object::Real(cy - oy),
                    Object::Real(cx - ox),
                    Object::Real(cy - ry),
                    Object::Real(cx),
                    Object::Real(cy - ry),
                ],
            ));
            ops.push(Operation::new(
                "c",
                vec![
                    Object::Real(cx + ox),
                    Object::Real(cy - ry),
                    Object::Real(cx + rx),
                    Object::Real(cy - oy),
                    Object::Real(cx + rx),
                    Object::Real(cy),
                ],
            ));
            ops.push(Operation::new(if has_fill { "B" } else { "S" }, vec![]));
        }
        _ => {
            // "rect"
            ops.push(Operation::new(
                "re",
                vec![
                    Object::Real(sh.x),
                    Object::Real(sh.y),
                    Object::Real(sh.width),
                    Object::Real(sh.height),
                ],
            ));
            ops.push(Operation::new(if has_fill { "B" } else { "S" }, vec![]));
        }
    }

    ops.push(Operation::new("Q", vec![]));
}

fn append_pdf_annotation(
    doc: &mut Document,
    page_id: ObjectId,
    an: &AddedAnnotationObject,
) -> Result<(), String> {
    let (r, g, b) = parse_hex_color(&an.color);
    let x1 = an.x;
    let y1 = an.y;
    let x2 = an.x + an.width.max(16.0);
    let y2 = an.y + an.height.max(16.0);

    // Encode contents as UTF-16BE with BOM for full Traditional Chinese / Japanese support in PDF annotations
    let mut contents_bytes = vec![0xFE, 0xFF];
    for u in an.contents.encode_utf16() {
        contents_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let mut author_bytes = vec![0xFE, 0xFF];
    for u in an.author.encode_utf16() {
        author_bytes.extend_from_slice(&u.to_be_bytes());
    }

    let annot_dict = match an.kind.as_str() {
        "highlight" => dictionary! {
            "Type" => "Annot",
            "Subtype" => "Highlight",
            "Rect" => vec![Object::Real(x1), Object::Real(y1), Object::Real(x2), Object::Real(y2)],
            "QuadPoints" => vec![
                Object::Real(x1), Object::Real(y2),
                Object::Real(x2), Object::Real(y2),
                Object::Real(x1), Object::Real(y1),
                Object::Real(x2), Object::Real(y1),
            ],
            "C" => vec![Object::Real(r), Object::Real(g), Object::Real(b)],
            "Contents" => Object::String(contents_bytes, StringFormat::Hexadecimal),
            "T" => Object::String(author_bytes, StringFormat::Hexadecimal),
            "F" => 4,
        },
        "freetext" => dictionary! {
            "Type" => "Annot",
            "Subtype" => "FreeText",
            "Rect" => vec![Object::Real(x1), Object::Real(y1), Object::Real(x2), Object::Real(y2)],
            "C" => vec![Object::Real(r), Object::Real(g), Object::Real(b)],
            "Contents" => Object::String(contents_bytes, StringFormat::Hexadecimal),
            "DA" => Object::String(b"/Helv 11 Tf 0 0 0 rg".to_vec(), StringFormat::Literal),
            "T" => Object::String(author_bytes, StringFormat::Hexadecimal),
            "F" => 4,
        },
        _ => dictionary! {
            "Type" => "Annot",
            "Subtype" => "Text",
            "Name" => "Comment",
            "Rect" => vec![Object::Real(x1), Object::Real(y1), Object::Real(x1 + 24.0), Object::Real(y1 + 24.0)],
            "C" => vec![Object::Real(r), Object::Real(g), Object::Real(b)],
            "Contents" => Object::String(contents_bytes, StringFormat::Hexadecimal),
            "T" => Object::String(author_bytes, StringFormat::Hexadecimal),
            "Open" => false,
            "F" => 4,
        },
    };

    let annot_id = doc.add_object(Object::Dictionary(annot_dict));
    let mut annots: Vec<Object> = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .ok()
        .and_then(|d| d.get(b"Annots").ok())
        .and_then(|obj| match obj {
            Object::Array(arr) => Some(arr.clone()),
            Object::Reference(rid) => doc
                .get_object(*rid)
                .and_then(Object::as_array)
                .ok()
                .cloned(),
            _ => None,
        })
        .unwrap_or_default();
    annots.push(Object::Reference(annot_id));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法取得頁面字典以加入註解：{e}"))?;
    page_dict.set("Annots", Object::Array(annots));
    Ok(())
}

/// Embeds a PNG/JPG image as a PDF Image XObject, applying optional fractional crop [top, right, bottom, left].
fn embed_image_xobject(
    doc: &mut Document,
    image_path: &Path,
    crop: [f32; 4],
) -> Result<ObjectId, String> {
    let raw = std::fs::read(image_path).map_err(|e| format!("無法讀取圖片檔案：{e}"))?;
    let has_crop = crop.iter().any(|&v| v > 0.001);
    let is_jpg = !has_crop && raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xD8;

    let mut img = image::load_from_memory(&raw).map_err(|e| format!("無法解碼圖片：{e}"))?;
    let (orig_w, orig_h) = img.dimensions();

    if has_crop {
        let [ct, cr, cb, cl] = crop;
        let cx = ((orig_w as f32) * cl).round() as u32;
        let cy = ((orig_h as f32) * ct).round() as u32;
        let cw = ((orig_w as f32) * (1.0 - cl - cr)).round().max(1.0) as u32;
        let ch = ((orig_h as f32) * (1.0 - ct - cb)).round().max(1.0) as u32;
        img = img.crop_imm(
            cx.min(orig_w.saturating_sub(1)),
            cy.min(orig_h.saturating_sub(1)),
            cw.min(orig_w.saturating_sub(cx)),
            ch.min(orig_h.saturating_sub(cy)),
        );
    }

    let (w, h) = img.dimensions();

    if is_jpg {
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
            raw,
        );
        Ok(doc.add_object(Object::Stream(stream)))
    } else {
        // Preserve full RGBA alpha channel via a separate DeviceGray /SMask stream
        // instead of compositing over white.
        let rgba = img.to_rgba8();
        let pixel_count = (w * h) as usize;
        let mut rgb_buf = Vec::with_capacity(pixel_count * 3);
        let mut alpha_buf = Vec::with_capacity(pixel_count);
        let mut has_transparency = false;
        for px in rgba.pixels() {
            rgb_buf.push(px[0]);
            rgb_buf.push(px[1]);
            rgb_buf.push(px[2]);
            let a = px[3];
            if a < 255 {
                has_transparency = true;
            }
            alpha_buf.push(a);
        }

        let smask_id = if has_transparency {
            let mut alpha_enc = ZlibEncoder::new(Vec::new(), Compression::default());
            alpha_enc
                .write_all(&alpha_buf)
                .map_err(|e| format!("圖片透明遮罩壓縮失敗：{e}"))?;
            let alpha_compressed = alpha_enc
                .finish()
                .map_err(|e| format!("圖片透明遮罩壓縮失敗：{e}"))?;
            let smask_stream = Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => w as i64,
                    "Height" => h as i64,
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8,
                    "Filter" => "FlateDecode",
                },
                alpha_compressed,
            );
            Some(doc.add_object(Object::Stream(smask_stream)))
        } else {
            None
        };

        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&rgb_buf)
            .map_err(|e| format!("圖片壓縮失敗：{e}"))?;
        let compressed = encoder
            .finish()
            .map_err(|e| format!("圖片壓縮失敗：{e}"))?;
        let mut img_dict = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => w as i64,
            "Height" => h as i64,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
            "Filter" => "FlateDecode",
        };
        if let Some(id) = smask_id {
            img_dict.set("SMask", Object::Reference(id));
        }
        let stream = Stream::new(img_dict, compressed);
        Ok(doc.add_object(Object::Stream(stream)))
    }
}

/// Embeds a TrueType/OpenType font as a PDF Type0 / CIDFontType2 / Identity-H font
/// with `/ToUnicode` CMap so Traditional Chinese, Japanese, and Unicode text renders reliably.
fn ensure_page_embedded_font(
    doc: &mut Document,
    page_id: ObjectId,
    font_path: &str,
    font_cache: &mut HashMap<String, (Vec<u8>, ParsedSfnt)>,
    embedded_font_ids: &mut HashMap<String, ObjectId>,
) -> Result<(String, ParsedSfnt), String> {
    if !font_cache.contains_key(font_path) {
        let loaded = load_font_bytes_and_parse(Path::new(font_path))?;
        font_cache.insert(font_path.to_string(), loaded);
    }
    let (font_bytes, parsed) = font_cache.get(font_path).unwrap().clone();

    let type0_id = if let Some(&id) = embedded_font_ids.get(font_path) {
        id
    } else {
        // Compress font stream
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&font_bytes)
            .map_err(|e| format!("字型壓縮失敗：{e}"))?;
        let compressed_font = encoder
            .finish()
            .map_err(|e| format!("字型壓縮失敗：{e}"))?;

        let font_file_key = if parsed.is_truetype_outlines {
            "FontFile2"
        } else {
            "FontFile3"
        };
        let mut ff_dict = dictionary! {
            "Length1" => font_bytes.len() as i64,
            "Filter" => "FlateDecode",
        };
        if !parsed.is_truetype_outlines {
            ff_dict.set("Subtype", "OpenType");
        }
        let font_stream_id = doc.add_object(Object::Stream(Stream::new(ff_dict, compressed_font)));

        let upm = parsed.units_per_em.max(1) as f32;
        let scale = 1000.0 / upm;
        let mut descriptor = dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => parsed.postscript_name.as_str(),
            "Flags" => 4,
            "FontBBox" => vec![
                Object::Integer((parsed.bbox[0] as f32 * scale) as i64),
                Object::Integer((parsed.bbox[1] as f32 * scale) as i64),
                Object::Integer((parsed.bbox[2] as f32 * scale) as i64),
                Object::Integer((parsed.bbox[3] as f32 * scale) as i64),
            ],
            "ItalicAngle" => 0,
            "Ascent" => (parsed.ascent as f32 * scale) as i64,
            "Descent" => (parsed.descent as f32 * scale) as i64,
            "CapHeight" => (parsed.ascent as f32 * scale * 0.9) as i64,
            "StemV" => 80,
        };
        descriptor.set(font_file_key, Object::Reference(font_stream_id));
        let descriptor_id = doc.add_object(Object::Dictionary(descriptor));

        // Build /ToUnicode CMap mapping GID -> Unicode (supports non-BMP via UTF-16BE surrogates)
        let tounicode_raw = build_tounicode_cmap(&parsed);
        let mut tu_enc = ZlibEncoder::new(Vec::new(), Compression::default());
        tu_enc
            .write_all(&tounicode_raw)
            .map_err(|e| format!("ToUnicode 壓縮失敗：{e}"))?;
        let tounicode_compressed = tu_enc
            .finish()
            .map_err(|e| format!("ToUnicode 壓縮失敗：{e}"))?;
        let tounicode_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! { "Filter" => "FlateDecode" },
            tounicode_compressed,
        )));

        // Build /W array for common glyphs (ASCII + CJK mapped glyphs)
        let w_array = build_cid_widths_array(&parsed);

        let cid_subtype = if parsed.is_truetype_outlines {
            "CIDFontType2"
        } else {
            "CIDFontType0"
        };
        let mut cid_dict = dictionary! {
            "Type" => "Font",
            "Subtype" => cid_subtype,
            "BaseFont" => parsed.postscript_name.as_str(),
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::String(b"Adobe".to_vec(), StringFormat::Literal),
                "Ordering" => Object::String(b"Identity".to_vec(), StringFormat::Literal),
                "Supplement" => 0,
            },
            "FontDescriptor" => Object::Reference(descriptor_id),
            "DW" => 1000,
            "W" => Object::Array(w_array),
        };
        if parsed.is_truetype_outlines {
            cid_dict.set("CIDToGIDMap", "Identity");
        }
        let cid_font_id = doc.add_object(Object::Dictionary(cid_dict));

        let type0 = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => parsed.postscript_name.as_str(),
            "Encoding" => "Identity-H",
            "DescendantFonts" => vec![Object::Reference(cid_font_id)],
            "ToUnicode" => Object::Reference(tounicode_id),
        }));

        embedded_font_ids.insert(font_path.to_string(), type0);
        type0
    };

    let base_res_name = format!("EdF{}", type0_id.0);
    let res_name = ensure_page_resource_entry(doc, page_id, b"Font", &base_res_name, type0_id)?;
    Ok((res_name, parsed))
}

fn ensure_page_helvetica(doc: &mut Document, page_id: ObjectId) -> Result<String, String> {
    let font_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    }));
    let base_res_name = format!("EdHelv{}", font_id.0);
    ensure_page_resource_entry(doc, page_id, b"Font", &base_res_name, font_id)
}

/// Emits a single line of text with glyph-level fallback splitting so missing glyphs
/// (e.g., Traditional Chinese or symbols in a Latin font) automatically render using
/// `fallback_font_path` instead of tofu/X boxes.
#[allow(clippy::too_many_arguments)]
fn emit_text_with_font_fallback(
    doc: &mut Document,
    page_id: ObjectId,
    page_num: u32,
    ops: &mut Vec<Operation>,
    text: &str,
    start_x: f32,
    baseline_y: f32,
    font_size: f32,
    color: (f32, f32, f32),
    primary_font_path: &str,
    fallback_font_path: Option<&str>,
    align: &str,
    box_width: f32,
    _extra: f32,
    font_cache: &mut HashMap<String, (Vec<u8>, ParsedSfnt)>,
    embedded_font_ids: &mut HashMap<String, ObjectId>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let (primary_res, primary_parsed) =
        ensure_page_embedded_font(doc, page_id, primary_font_path, font_cache, embedded_font_ids)?;

    // Determine whether any character is missing in the primary font.
    let missing_chars = primary_parsed.missing_chars(text);
    let can_fallback = !missing_chars.is_empty()
        && fallback_font_path.is_some_and(|fp| fp != primary_font_path);

    let fallback_loaded = if can_fallback {
        let fb_path = fallback_font_path.unwrap();
        ensure_page_embedded_font(doc, page_id, fb_path, font_cache, embedded_font_ids).ok()
    } else {
        None
    };

    if !missing_chars.is_empty() {
        if let Some((_, ref fb_parsed)) = fallback_loaded {
            let still_missing: Vec<char> = missing_chars
                .iter()
                .copied()
                .filter(|&ch| fb_parsed.glyph_id(ch) == 0)
                .collect();
            if !still_missing.is_empty() {
                warnings.push(format!(
                    "第 {page_num} 頁字型「{}」（含回退字型「{}」）缺少部分字元（例如：{}）。",
                    primary_parsed.family,
                    fb_parsed.family,
                    still_missing.iter().take(3).collect::<String>()
                ));
            }
        } else {
            warnings.push(format!(
                "第 {page_num} 頁字型「{}」缺少部分字元（例如：{}）。",
                primary_parsed.family,
                missing_chars.iter().take(3).collect::<String>()
            ));
        }
    }

    // Split text into contiguous runs selecting primary or fallback font per character.
    let mut runs: Vec<(bool, String)> = Vec::new();
    for ch in text.chars() {
        let use_fallback = if let Some((_, ref fb_parsed)) = fallback_loaded {
            ch != ' '
                && !ch.is_control()
                && primary_parsed.glyph_id(ch) == 0
                && fb_parsed.glyph_id(ch) != 0
        } else {
            false
        };
        if let Some(last) = runs.last_mut() {
            if last.0 == use_fallback {
                last.1.push(ch);
                continue;
            }
        }
        runs.push((use_fallback, ch.to_string()));
    }

    let total_width: f32 = runs
        .iter()
        .map(|(use_fb, s)| {
            if *use_fb {
                fallback_loaded
                    .as_ref()
                    .map(|(_, p)| p.measure_text_width(s, font_size))
                    .unwrap_or(0.0)
            } else {
                primary_parsed.measure_text_width(s, font_size)
            }
        })
        .sum();

    let mut cur_x = if box_width > 0.0 {
        match align {
            "center" => start_x + (box_width - total_width).max(0.0) / 2.0,
            "right" => start_x + (box_width - total_width).max(0.0),
            _ => start_x,
        }
    } else {
        start_x
    };

    ops.push(Operation::new("q", vec![]));
    ops.push(Operation::new(
        "rg",
        vec![
            Object::Real(color.0),
            Object::Real(color.1),
            Object::Real(color.2),
        ],
    ));
    ops.push(Operation::new("BT", vec![]));

    for (use_fb, seg) in runs {
        let (res_name, parsed) = if use_fb {
            let (ref rn, ref p) = fallback_loaded.as_ref().unwrap();
            (rn.as_str(), p)
        } else {
            (primary_res.as_str(), &primary_parsed)
        };
        let seg_w = parsed.measure_text_width(&seg, font_size);
        let gid_bytes = encode_text_as_gid_bytes(&seg, parsed);
        ops.push(Operation::new(
            "Tf",
            vec![
                Object::Name(res_name.as_bytes().to_vec()),
                Object::Real(font_size),
            ],
        ));
        ops.push(Operation::new(
            "Tm",
            vec![
                Object::Real(1.0),
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(1.0),
                Object::Real(cur_x),
                Object::Real(baseline_y),
            ],
        ));
        ops.push(Operation::new(
            "Tj",
            vec![Object::String(gid_bytes, StringFormat::Hexadecimal)],
        ));
        cur_x += seg_w;
    }

    ops.push(Operation::new("ET", vec![]));
    ops.push(Operation::new("Q", vec![]));
    Ok(())
}

/// Resolves the effective `/Resources` dictionary for `page_id` (including inherited `/Parent`
/// dictionaries), deep-clones both `/Resources` and the target sub-dictionary (`Font`/`XObject`)
/// so shared or inherited resources are never overwritten, resolves any key collisions, inserts
/// `obj_id`, and returns the final unique resource name.
fn ensure_page_resource_entry(
    doc: &mut Document,
    page_id: ObjectId,
    category: &[u8],
    base_name: &str,
    obj_id: ObjectId,
) -> Result<String, String> {
    // 1. Find effective /Resources dict (check page first, then walk /Parent chain).
    let mut resolved_res_dict: Option<lopdf::Dictionary> = None;
    let mut cursor = Some(page_id);
    let mut visited = HashSet::new();
    while let Some(cid) = cursor {
        if !visited.insert(cid) {
            break;
        }
        let Ok(d) = doc.get_object(cid).and_then(Object::as_dict) else {
            break;
        };
        if let Ok(res_entry) = d.get(b"Resources") {
            match res_entry {
                Object::Dictionary(rd) => {
                    resolved_res_dict = Some(rd.clone());
                    break;
                }
                Object::Reference(rid) => {
                    if let Ok(rd) = doc.get_object(*rid).and_then(Object::as_dict) {
                        resolved_res_dict = Some(rd.clone());
                        break;
                    }
                }
                _ => {}
            }
        }
        cursor = d.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    }

    let mut res_dict = resolved_res_dict.unwrap_or_default();

    // 2. Clone the target category sub-dictionary (inline or indirect Reference).
    let mut cat_dict: lopdf::Dictionary = match res_dict.get(category) {
        Ok(Object::Dictionary(d)) => d.clone(),
        Ok(Object::Reference(rid)) => doc
            .get_object(*rid)
            .and_then(Object::as_dict)
            .cloned()
            .unwrap_or_default(),
        _ => lopdf::Dictionary::new(),
    };

    // 3. Pick a collision-free resource name.
    let mut final_name = base_name.to_string();
    let mut suffix = 1u32;
    while cat_dict.has(final_name.as_bytes()) {
        final_name = format!("{base_name}_{suffix}");
        suffix += 1;
    }

    // 4. Write the new entry into the cloned sub-dict, attach to cloned /Resources, and assign
    //    the isolated /Resources directly onto this page without mutating any shared objects.
    cat_dict.set(final_name.as_str(), Object::Reference(obj_id));
    let cat_key = String::from_utf8_lossy(category).into_owned();
    res_dict.set(cat_key, Object::Dictionary(cat_dict));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法更新頁面資源字典：{e}"))?;
    page_dict.set("Resources", Object::Dictionary(res_dict));

    Ok(final_name)
}

/// Replaces a page's `/Contents` with a brand-new independent FlateDecode stream object
/// instead of mutating any existing `/Contents` stream in place.
///
/// Duplicated pages produced by `qpdf --pages ... 1,1` share the same `/Contents` stream
/// ObjectId; calling `lopdf::Document::change_page_content` mutates that shared stream
/// in place, causing edits on one page to leak into its duplicated siblings.
fn replace_page_content_isolated(
    doc: &mut Document,
    page_id: ObjectId,
    content_bytes: &[u8],
) -> Result<(), String> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(content_bytes)
        .map_err(|e| format!("頁面內容串流壓縮失敗：{e}"))?;
    let compressed = encoder
        .finish()
        .map_err(|e| format!("頁面內容串流壓縮失敗：{e}"))?;
    let new_stream_id = doc.add_object(Object::Stream(Stream::new(
        dictionary! { "Filter" => "FlateDecode" },
        compressed,
    )));
    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法更新頁面內容參照：{e}"))?;
    page_dict.set("Contents", Object::Reference(new_stream_id));
    Ok(())
}

/// Appends overlay drawing operations to a page WITHOUT decoding or modifying its original
/// `/Contents` stream bytes, by wrapping existing streams with `q` ... `Q <overlay>`.
fn append_overlay_streams_to_page(
    doc: &mut Document,
    page_id: ObjectId,
    overlay_bytes: &[u8],
) -> Result<(), String> {
    let mut full_overlay = Vec::with_capacity(overlay_bytes.len() + 4);
    full_overlay.extend_from_slice(b"Q\n");
    full_overlay.extend_from_slice(overlay_bytes);

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&full_overlay)
        .map_err(|e| format!("疊加內容壓縮失敗：{e}"))?;
    let compressed_overlay = encoder
        .finish()
        .map_err(|e| format!("疊加內容壓縮失敗：{e}"))?;
    let overlay_stream_id = doc.add_object(Object::Stream(Stream::new(
        dictionary! { "Filter" => "FlateDecode" },
        compressed_overlay,
    )));

    let existing_contents: Vec<Object> = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .ok()
        .and_then(|d| d.get(b"Contents").ok())
        .map(|obj| match obj {
            Object::Reference(rid) => {
                // Reference may point to either a Stream or an Array of Stream references.
                if let Ok(arr) = doc.get_object(*rid).and_then(Object::as_array) {
                    arr.clone()
                } else {
                    vec![Object::Reference(*rid)]
                }
            }
            Object::Array(arr) => arr.clone(),
            other => vec![other.clone()],
        })
        .unwrap_or_default();

    if existing_contents.is_empty() {
        // Empty page: just attach the overlay stream without leading Q.
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(overlay_bytes)
            .map_err(|e| format!("疊加內容壓縮失敗：{e}"))?;
        let comp = enc
            .finish()
            .map_err(|e| format!("疊加內容壓縮失敗：{e}"))?;
        let only_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! { "Filter" => "FlateDecode" },
            comp,
        )));
        let page_dict = doc
            .get_object_mut(page_id)
            .and_then(Object::as_dict_mut)
            .map_err(|e| format!("無法更新頁面內容：{e}"))?;
        page_dict.set("Contents", Object::Reference(only_id));
        return Ok(());
    }

    let q_stream_id = doc.add_object(Object::Stream(Stream::new(dictionary! {}, b"q\n".to_vec())));
    let mut new_arr = Vec::with_capacity(existing_contents.len() + 2);
    new_arr.push(Object::Reference(q_stream_id));
    new_arr.extend(existing_contents);
    new_arr.push(Object::Reference(overlay_stream_id));

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法更新頁面內容陣列：{e}"))?;
    page_dict.set("Contents", Object::Array(new_arr));
    Ok(())
}

fn encode_text_as_gid_bytes(text: &str, parsed: &ParsedSfnt) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() * 2);
    for ch in text.chars() {
        let gid = parsed.glyph_id(ch);
        bytes.extend_from_slice(&gid.to_be_bytes());
    }
    bytes
}

fn tounicode_cp_priority(cp: u32) -> (u8, u32) {
    // Prefer canonical printable ASCII, then CJK Unified Ideographs / regular BMP text,
    // deprioritizing Kangxi Radicals (U+2E80..=U+2FDF), CJK Strokes (U+31C0..=U+31EF),
    // Compatibility Ideographs (U+F900..=U+FAFF), and non-BMP planes so shared GIDs
    // always map back to the canonical Unicode character (e.g. '一' U+4E00 over '㇐' U+31D0).
    let tier = if (0x0020..=0x007E).contains(&cp) {
        0
    } else if (0x4E00..=0x9FFF).contains(&cp) {
        1
    } else if (0x2E80..=0x2FDF).contains(&cp)
        || (0x31C0..=0x31EF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
    {
        3
    } else if cp <= 0xFFFF {
        2
    } else {
        4
    };
    (tier, cp)
}

fn build_tounicode_cmap(parsed: &ParsedSfnt) -> Vec<u8> {
    // Invert cmap: GID -> canonical Unicode (deterministic across HashMap seeds;
    // supports both BMP and non-BMP via UTF-16BE surrogate pairs).
    let mut gid_to_best: BTreeMap<u16, (u32, String)> = BTreeMap::new();
    for (&cp, &gid) in &parsed.cmap {
        if gid == 0 {
            continue;
        }
        if let Some(ch) = char::from_u32(cp) {
            let replace = match gid_to_best.get(&gid) {
                None => true,
                Some((existing_cp, _)) => {
                    tounicode_cp_priority(cp) < tounicode_cp_priority(*existing_cp)
                }
            };
            if replace {
                let mut buf = [0u16; 2];
                let encoded = ch.encode_utf16(&mut buf);
                let mut hex = String::with_capacity(encoded.len() * 4);
                for u in encoded.iter() {
                    hex.push_str(&format!("{u:04X}"));
                }
                gid_to_best.insert(gid, (cp, hex));
            }
        }
    }

    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <0000> <FFFF>\n\
         endcodespacerange\n",
    );

    let entries: Vec<(u16, String)> = gid_to_best
        .into_iter()
        .map(|(gid, (_, hex))| (gid, hex))
        .collect();
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, uni_hex) in chunk {
            out.push_str(&format!("<{gid:04X}> <{uni_hex}>\n"));
        }
        out.push_str("endbfchar\n");
    }

    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out.into_bytes()
}

fn build_cid_widths_array(parsed: &ParsedSfnt) -> Vec<Object> {
    let mut widths: BTreeMap<u16, u16> = BTreeMap::new();
    for &gid in parsed.cmap.values() {
        if gid != 0 {
            let w = parsed.pdf_width(gid);
            if w != 1000 {
                widths.insert(gid, w);
            }
        }
    }
    let mut arr = Vec::new();
    let mut iter = widths.into_iter().peekable();
    while let Some((start_gid, first_w)) = iter.next() {
        let mut run = vec![Object::Integer(first_w as i64)];
        let mut last_gid = start_gid;
        while let Some(&(next_gid, next_w)) = iter.peek() {
            if next_gid == last_gid + 1 && run.len() < 64 {
                run.push(Object::Integer(next_w as i64));
                last_gid = next_gid;
                iter.next();
            } else {
                break;
            }
        }
        arr.push(Object::Integer(start_gid as i64));
        arr.push(Object::Array(run));
    }
    arr
}

fn get_page_box_and_rotation(doc: &Document, page_id: ObjectId) -> (f32, f32, i32) {
    let mut width = 595.28_f32;
    let mut height = 841.89_f32;
    let mut rotation = 0_i32;

    if let Ok(page_dict) = doc.get_object(page_id).and_then(Object::as_dict) {
        if let Ok(rot) = page_dict.get(b"Rotate").and_then(Object::as_i64) {
            rotation = (rot as i32).rem_euclid(360);
        }
        let box_obj = page_dict
            .get(b"CropBox")
            .or_else(|_| page_dict.get(b"MediaBox"))
            .ok();
        if let Some(arr) = box_obj.and_then(|o| resolve_array(doc, o)) {
            if arr.len() == 4 {
                let x0 = obj_as_f32(&arr[0]).unwrap_or(0.0);
                let y0 = obj_as_f32(&arr[1]).unwrap_or(0.0);
                let x1 = obj_as_f32(&arr[2]).unwrap_or(595.28);
                let y1 = obj_as_f32(&arr[3]).unwrap_or(841.89);
                width = (x1 - x0).abs().max(1.0);
                height = (y1 - y0).abs().max(1.0);
            }
        }
    }
    (width, height, rotation)
}

fn resolve_array<'a>(doc: &'a Document, obj: &'a Object) -> Option<&'a Vec<Object>> {
    match obj {
        Object::Array(a) => Some(a),
        Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_array().ok()),
        _ => None,
    }
}

fn resolve_page_fonts(doc: &Document, page_id: ObjectId) -> HashMap<String, PdfFontMeta> {
    let mut out = HashMap::new();
    let Ok((res_opt, res_ids)) = doc.get_page_resources(page_id) else {
        return out;
    };
    let res_dict = match res_opt {
        Some(d) => d,
        None => match res_ids
            .first()
            .and_then(|id| doc.get_object(*id).ok())
            .and_then(|o| o.as_dict().ok())
        {
            Some(d) => d,
            None => return out,
        },
    };
    let Ok(font_obj) = res_dict.get(b"Font") else {
        return out;
    };
    let font_dict = match font_obj {
        Object::Dictionary(d) => d,
        Object::Reference(id) => match doc.get_object(*id).and_then(Object::as_dict) {
            Ok(d) => d,
            Err(_) => return out,
        },
        _ => return out,
    };

    for (name_bytes, val) in font_dict.iter() {
        let res_name = String::from_utf8_lossy(name_bytes).to_string();
        let fdict = match val {
            Object::Dictionary(d) => d,
            Object::Reference(id) => match doc.get_object(*id).and_then(Object::as_dict) {
                Ok(d) => d,
                Err(_) => continue,
            },
            _ => continue,
        };
        let base_font = fdict
            .get(b"BaseFont")
            .and_then(Object::as_name)
            .map(|b| String::from_utf8_lossy(b).to_string())
            .unwrap_or_else(|_| res_name.clone());

        let is_subset = base_font.len() > 7
            && base_font.as_bytes()[6] == b'+'
            && base_font.as_bytes()[..6].iter().all(|b| b.is_ascii_uppercase());

        let is_identity_h = fdict
            .get(b"Encoding")
            .and_then(Object::as_name)
            .map(|e| e == b"Identity-H" || e == b"Identity-V")
            .unwrap_or(false);

        let is_embedded = check_font_embedded(doc, fdict);
        let to_unicode = parse_font_tounicode(doc, fdict);
        let (widths, default_width) = parse_font_widths(doc, fdict);

        out.insert(
            res_name,
            PdfFontMeta {
                base_font,
                is_subset,
                is_embedded,
                is_identity_h,
                to_unicode,
                widths,
                default_width,
            },
        );
    }
    out
}

/// Parses glyph advance widths (in 1000-unit text space) from either simple fonts
/// (`/FirstChar` + `/Widths`) or composite Type0 fonts (`/DescendantFonts[0]` `/DW` + `/W`).
fn parse_font_widths(doc: &Document, fdict: &lopdf::Dictionary) -> (HashMap<u32, f32>, f32) {
    let mut map = HashMap::new();
    let mut default_w = 556.0_f32;

    // 1. Simple font (/FirstChar + /Widths)
    if let (Ok(first_char), Ok(widths_obj)) = (
        fdict.get(b"FirstChar").and_then(Object::as_i64),
        fdict.get(b"Widths"),
    ) {
        if let Some(arr) = resolve_array(doc, widths_obj) {
            for (i, item) in arr.iter().enumerate() {
                if let Some(w) = obj_as_f32(item) {
                    map.insert((first_char.max(0) as u32) + (i as u32), w);
                }
            }
            return (map, default_w);
        }
    }

    // 2. Composite Type0 font (/DescendantFonts -> [CIDFont] -> /DW, /W)
    if let Ok(desc_obj) = fdict.get(b"DescendantFonts") {
        if let Some(desc_arr) = resolve_array(doc, desc_obj) {
            if let Some(first_desc) = desc_arr.first() {
                let cid_dict = match first_desc {
                    Object::Dictionary(d) => Some(d),
                    Object::Reference(id) => doc.get_object(*id).and_then(Object::as_dict).ok(),
                    _ => None,
                };
                if let Some(cd) = cid_dict {
                    default_w = cd
                        .get(b"DW")
                        .ok()
                        .and_then(obj_as_f32)
                        .unwrap_or(1000.0);
                    if let Ok(w_obj) = cd.get(b"W") {
                        if let Some(w_arr) = resolve_array(doc, w_obj) {
                            let mut i = 0;
                            while i < w_arr.len() {
                                let Some(start_cid) =
                                    w_arr[i].as_i64().ok().map(|v| v.max(0) as u32)
                                else {
                                    break;
                                };
                                if i + 1 >= w_arr.len() {
                                    break;
                                }
                                if let Some(sub_arr) = resolve_array(doc, &w_arr[i + 1]) {
                                    // Format: [c [w1 w2 ...]]
                                    for (offset, item) in sub_arr.iter().enumerate() {
                                        if let Some(w) = obj_as_f32(item) {
                                            map.insert(start_cid + (offset as u32), w);
                                        }
                                    }
                                    i += 2;
                                } else if i + 2 < w_arr.len() {
                                    // Format: [c_first c_last w]
                                    if let (Ok(end_cid), Some(w)) =
                                        (w_arr[i + 1].as_i64(), obj_as_f32(&w_arr[i + 2]))
                                    {
                                        let end_u = end_cid.max(start_cid as i64) as u32;
                                        let capped = end_u.min(start_cid.saturating_add(4096));
                                        for c in start_cid..=capped {
                                            map.insert(c, w);
                                        }
                                    }
                                    i += 3;
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                    return (map, default_w);
                }
            }
        }
    }

    (map, default_w)
}

fn check_font_embedded(doc: &Document, fdict: &lopdf::Dictionary) -> bool {
    if let Ok(fd_obj) = fdict.get(b"FontDescriptor") {
        let fd = match fd_obj {
            Object::Dictionary(d) => Some(d),
            Object::Reference(id) => doc.get_object(*id).and_then(Object::as_dict).ok(),
            _ => None,
        };
        if let Some(d) = fd {
            if d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3") {
                return true;
            }
        }
    }
    if let Ok(desc_obj) = fdict.get(b"DescendantFonts") {
        if let Some(arr) = resolve_array(doc, desc_obj) {
            for item in arr {
                if let Object::Reference(id) = item {
                    if let Ok(cid_dict) = doc.get_object(*id).and_then(Object::as_dict) {
                        if check_font_embedded(doc, cid_dict) {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

fn parse_font_tounicode(doc: &Document, fdict: &lopdf::Dictionary) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(tu_obj) = fdict.get(b"ToUnicode") else {
        return map;
    };
    let stream = match tu_obj {
        Object::Stream(s) => s,
        Object::Reference(id) => match doc.get_object(*id).and_then(Object::as_stream) {
            Ok(s) => s,
            Err(_) => return map,
        },
        _ => return map,
    };
    let bytes = stream
        .decompressed_content()
        .unwrap_or_else(|_| stream.content.clone());
    let text = String::from_utf8_lossy(&bytes);

    let mut in_bfchar = false;
    let mut in_bfrange = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.ends_with("beginbfchar") {
            in_bfchar = true;
            continue;
        }
        if line == "endbfchar" {
            in_bfchar = false;
            continue;
        }
        if line.ends_with("beginbfrange") {
            in_bfrange = true;
            continue;
        }
        if line == "endbfrange" {
            in_bfrange = false;
            continue;
        }

        if in_bfchar {
            let hexes = extract_angle_hexes(line);
            if hexes.len() >= 2 {
                if let (Some(src), Some(dst)) = (u32::from_str_radix(&hexes[0], 16).ok(), decode_hex_utf16(&hexes[1])) {
                    map.insert(src, dst);
                }
            }
        } else if in_bfrange {
            let hexes = extract_angle_hexes(line);
            if hexes.len() >= 3 {
                if let (Ok(start), Ok(end), Ok(mut dst_start)) = (
                    u32::from_str_radix(&hexes[0], 16),
                    u32::from_str_radix(&hexes[1], 16),
                    u32::from_str_radix(&hexes[2], 16),
                ) {
                    let count = end.saturating_sub(start).min(2048);
                    for d in 0..=count {
                        if let Some(ch) = char::from_u32(dst_start) {
                            map.insert(start + d, ch.to_string());
                        }
                        dst_start = dst_start.saturating_add(1);
                    }
                }
            }
        }
    }

    map
}

fn extract_angle_hexes(line: &str) -> Vec<String> {
    let mut res = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut hex = String::new();
            while let Some(&nc) = chars.peek() {
                chars.next();
                if nc == '>' {
                    break;
                }
                if nc.is_ascii_hexdigit() {
                    hex.push(nc);
                }
            }
            if !hex.is_empty() {
                res.push(hex);
            }
        }
    }
    res
}

fn decode_hex_utf16(hex: &str) -> Option<String> {
    if hex.len().is_multiple_of(4) && !hex.is_empty() {
        let mut u16s = Vec::new();
        for i in (0..hex.len()).step_by(4) {
            let v = u16::from_str_radix(&hex[i..i + 4], 16).ok()?;
            u16s.push(v);
        }
        return Some(String::from_utf16_lossy(&u16s));
    }
    if let Ok(cp) = u32::from_str_radix(hex, 16) {
        return char::from_u32(cp).map(|c| c.to_string());
    }
    None
}

fn decode_text_operator(op: &Operation, font_meta: Option<&PdfFontMeta>) -> String {
    let mut out = String::new();
    match op.operator.as_str() {
        "Tj" | "'" => {
            if let Some(Object::String(bytes, _)) = op.operands.first() {
                out.push_str(&decode_pdf_bytes(bytes, font_meta));
            }
        }
        "\"" => {
            if let Some(Object::String(bytes, _)) = op.operands.get(2) {
                out.push_str(&decode_pdf_bytes(bytes, font_meta));
            }
        }
        "TJ" => {
            if let Some(Object::Array(items)) = op.operands.first() {
                for item in items {
                    if let Object::String(bytes, _) = item {
                        out.push_str(&decode_pdf_bytes(bytes, font_meta));
                    } else if let Some(adj) = obj_as_f32(item) {
                        if adj < -200.0 && !out.ends_with(' ') {
                            out.push(' ');
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn decode_pdf_bytes(bytes: &[u8], font_meta: Option<&PdfFontMeta>) -> String {
    if let Some(meta) = font_meta {
        if !meta.to_unicode.is_empty() {
            let mut out = String::new();
            if meta.is_identity_h && bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
                for chunk in bytes.as_chunks::<2>().0 {
                    let code = u16::from_be_bytes(*chunk) as u32;
                    if let Some(s) = meta.to_unicode.get(&code) {
                        out.push_str(s);
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            } else {
                for &b in bytes {
                    if let Some(s) = meta.to_unicode.get(&(b as u32)) {
                        out.push_str(s);
                    } else if (0x20..=0x7E).contains(&b) {
                        out.push(b as char);
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
    }
    // Fallback: UTF-16BE BOM or WinAnsi/Latin1
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u16s: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    bytes
        .iter()
        .filter_map(|&b| {
            if (0x20..=0x7E).contains(&b) || b >= 0xA0 {
                Some(b as char)
            } else {
                None
            }
        })
        .collect()
}

fn resolve_page_image_xobjects(doc: &Document, page_id: ObjectId) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    let Ok((res_opt, res_ids)) = doc.get_page_resources(page_id) else {
        return out;
    };
    let res_dict = match res_opt {
        Some(d) => d,
        None => match res_ids
            .first()
            .and_then(|id| doc.get_object(*id).ok())
            .and_then(|o| o.as_dict().ok())
        {
            Some(d) => d,
            None => return out,
        },
    };
    let Ok(xobj_entry) = res_dict.get(b"XObject") else {
        return out;
    };
    let xobj_dict = match xobj_entry {
        Object::Dictionary(d) => d,
        Object::Reference(id) => match doc.get_object(*id).and_then(Object::as_dict) {
            Ok(d) => d,
            Err(_) => return out,
        },
        _ => return out,
    };

    for (name_bytes, val) in xobj_dict.iter() {
        let stream = match val {
            Object::Stream(s) => s,
            Object::Reference(id) => match doc.get_object(*id).and_then(Object::as_stream) {
                Ok(s) => s,
                Err(_) => continue,
            },
            _ => continue,
        };
        if stream
            .dict
            .get(b"Subtype")
            .and_then(Object::as_name)
            .map(|s| s == b"Image")
            .unwrap_or(false)
        {
            let w = stream
                .dict
                .get(b"Width")
                .and_then(Object::as_i64)
                .unwrap_or(0) as u32;
            let h = stream
                .dict
                .get(b"Height")
                .and_then(Object::as_i64)
                .unwrap_or(0) as u32;
            out.insert(String::from_utf8_lossy(name_bytes).to_string(), (w, h));
        }
    }
    out
}

fn obj_as_f32(obj: &Object) -> Option<f32> {
    match obj {
        Object::Real(r) => Some(*r),
        Object::Integer(i) => Some(*i as f32),
        _ => None,
    }
}

fn multiply_matrix(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn parse_hex_color(hex: &str) -> (f32, f32, f32) {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0) as f32 / 255.0;
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0) as f32 / 255.0;
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0) as f32 / 255.0;
        return (r, g, b);
    }
    (0.0, 0.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_sample_pdf(path: &Path) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 14.into()]),
                Operation::new("Td", vec![72.into(), 720.into()]),
                Operation::new("Tj", vec![Object::string_literal("Hello World")]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc.save(path).unwrap();
    }

    #[tokio::test]
    async fn native_text_edit_shape_and_annotation_save_without_overwriting_source() {
        let dir = std::env::temp_dir().join(format!("pdf-editor-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("source.pdf");
        let out = dir.join("edited.pdf");
        create_sample_pdf(&src);
        let original_bytes = std::fs::read(&src).unwrap();

        let info = inspect_editor_document(&src).await.unwrap();
        assert_eq!(info.page_count, 1);
        assert!(!info.encrypted);

        let page_objs = inspect_editor_page(&src, 1).await.unwrap();
        assert_eq!(page_objs.text_runs.len(), 1);
        assert_eq!(page_objs.text_runs[0].text, "Hello World");

        let payload = EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![NativeTextEdit {
                page_number: 1,
                op_index: page_objs.text_runs[0].op_index,
                op_indices: page_objs.text_runs[0].op_indices.clone(),
                x: page_objs.text_runs[0].x,
                y: page_objs.text_runs[0].y,
                new_text: "繁體中文測試 Updated Text".to_string(),
                font_path: None,
                font_size: 14.0,
                matrix_scale: 1.0,
                line_height: 0.0,
                color: "#1D4ED8".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![AddedTextBox {
                id: "tb1".to_string(),
                page_number: 1,
                x: 72.0,
                y: 650.0,
                width: 200.0,
                height: 30.0,
                text: "Added Box".to_string(),
                font_path: None,
                font_size: 12.0,
                color: "#111111".to_string(),
                align: "left".to_string(),
                rotation: 0.0,
            }],
            added_images: vec![],
            added_shapes: vec![AddedShapeObject {
                id: "sh1".to_string(),
                page_number: 1,
                kind: "rect".to_string(),
                x: 72.0,
                y: 500.0,
                width: 120.0,
                height: 60.0,
                stroke_color: "#DC2626".to_string(),
                fill_color: None,
                stroke_width: 1.5,
                rotation: 0.0,
            }],
            added_annotations: vec![AddedAnnotationObject {
                id: "an1".to_string(),
                page_number: 1,
                kind: "note".to_string(),
                x: 300.0,
                y: 700.0,
                width: 24.0,
                height: 24.0,
                contents: "測試註解".to_string(),
                color: "#F59E0B".to_string(),
                author: "PDF Toolbox".to_string(),
            }],
        };

        let result = save_editor_document(payload).await.unwrap();
        assert_eq!(result.page_count, 1);
        assert!(out.is_file());
        // Original file is completely untouched
        assert_eq!(std::fs::read(&src).unwrap(), original_bytes);

        // Verify edited PDF actually contains updated native text and added text
        let edited_objs = inspect_editor_page(&out, 1).await.unwrap();
        let all_texts: Vec<&str> = edited_objs.text_runs.iter().map(|t| t.text.as_str()).collect();
        assert!(
            all_texts.contains(&"繁體中文測試 Updated Text"),
            "expected '繁體中文測試 Updated Text', got: {:?}",
            all_texts
        );
        assert!(all_texts.contains(&"Added Box"));
        assert!(!all_texts.contains(&"Hello World"));

        // Verify overwriting source directly is rejected
        let same_path_payload = EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: src.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        };
        assert!(save_editor_document(same_path_payload).await.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn create_two_page_inherited_resources_pdf(path: &Path) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        // Indirect /Font dict inside inherited /Parent /Resources to catch resource clobbering bugs.
        let font_dict_id = doc.add_object(dictionary! {
            "F1" => font_id,
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => font_dict_id,
        });
        let content1 = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 14.into()]),
                Operation::new("Td", vec![72.into(), 720.into()]),
                Operation::new("Tj", vec![Object::string_literal("Original Page One")]),
                Operation::new("ET", vec![]),
            ],
        };
        let content2 = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 14.into()]),
                Operation::new("Td", vec![72.into(), 720.into()]),
                Operation::new("Tj", vec![Object::string_literal("Original Page Two")]),
                Operation::new("ET", vec![]),
            ],
        };
        let c1 = doc.add_object(Stream::new(dictionary! {}, content1.encode().unwrap()));
        let c2 = doc.add_object(Stream::new(dictionary! {}, content2.encode().unwrap()));
        let p1 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => c1,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        let p2 = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => c2,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![p1.into(), p2.into()],
                "Count" => 2,
                "Resources" => resources_id,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc.save(path).unwrap();
    }

    fn create_transparent_png(path: &Path) {
        let mut img = image::RgbaImage::new(8, 8);
        for (x, y, px) in img.enumerate_pixels_mut() {
            if x < 4 && y < 4 {
                *px = image::Rgba([255, 0, 0, 0]); // fully transparent corner
            } else if x >= 4 && y >= 4 {
                *px = image::Rgba([0, 128, 255, 128]); // semi-transparent
            } else {
                *px = image::Rgba([16, 185, 129, 255]); // opaque
            }
        }
        img.save(path).unwrap();
    }

    #[tokio::test]
    async fn export_matrix_preserves_inherited_fonts_smask_and_page_plan() {
        let dir = std::env::temp_dir().join(format!("pdf-editor-matrix-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("multi_inherited.pdf");
        let png_path = dir.join("alpha.png");
        create_two_page_inherited_resources_pdf(&src);
        create_transparent_png(&png_path);
        let orig_bytes = std::fs::read(&src).unwrap();

        // Case 1: zero-edit export must preserve exact source bytes.
        let out_noop = dir.join("out_noop.pdf");
        let res_noop = save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_noop.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
        assert_eq!(res_noop.page_count, 2);
        assert_eq!(std::fs::read(&out_noop).unwrap(), orig_bytes);

        // Case 2: add single CJK + symbols + ASCII text box on page 1 (auto-picks CJK font).
        let out_single = dir.join("out_single.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_single.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![AddedTextBox {
                id: "t1".to_string(),
                page_number: 1,
                x: 72.0,
                y: 660.0,
                width: 300.0,
                height: 36.0,
                text: "繁體中文 ★ ABC 123".to_string(),
                font_path: None,
                font_size: 14.0,
                color: "#111111".to_string(),
                align: "left".to_string(),
                rotation: 0.0,
            }],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
        let p1_single = inspect_editor_page(&out_single, 1).await.unwrap();
        let t1_list: Vec<&str> = p1_single.text_runs.iter().map(|r| r.text.as_str()).collect();
        assert!(
            t1_list.iter().any(|t| t.contains("Original Page One")),
            "original page 1 text lost: {t1_list:?}"
        );
        assert!(
            t1_list.iter().any(|t| t.contains("繁體中文") && t.contains("ABC 123")),
            "added CJK text missing: {t1_list:?}"
        );

        // Case 3: multiple texts + transparent PNG + shapes + untouched page 2 check.
        let out_multi = dir.join("out_multi.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_multi.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![
                AddedTextBox {
                    id: "m1".to_string(),
                    page_number: 1,
                    x: 72.0,
                    y: 620.0,
                    width: 240.0,
                    height: 32.0,
                    text: "第一段繁中文字".to_string(),
                    font_path: None,
                    font_size: 12.0,
                    color: "#1D4ED8".to_string(),
                    align: "left".to_string(),
                    rotation: 0.0,
                },
                AddedTextBox {
                    id: "m2".to_string(),
                    page_number: 1,
                    x: 72.0,
                    y: 580.0,
                    width: 240.0,
                    height: 32.0,
                    text: "Second Block English".to_string(),
                    font_path: None,
                    font_size: 12.0,
                    color: "#DC2626".to_string(),
                    align: "center".to_string(),
                    rotation: 0.0,
                },
            ],
            added_images: vec![AddedImageObject {
                id: "img1".to_string(),
                page_number: 1,
                source_path: png_path.to_string_lossy().to_string(),
                x: 120.0,
                y: 420.0,
                width: 80.0,
                height: 80.0,
                rotation: 0.0,
                crop_top: 0.0,
                crop_right: 0.0,
                crop_bottom: 0.0,
                crop_left: 0.0,
            }],
            added_shapes: vec![
                AddedShapeObject {
                    id: "s1".to_string(),
                    page_number: 1,
                    kind: "rect".to_string(),
                    x: 240.0,
                    y: 420.0,
                    width: 80.0,
                    height: 60.0,
                    stroke_color: "#1D4ED8".to_string(),
                    fill_color: Some("#DBEAFE".to_string()),
                    stroke_width: 1.5,
                    rotation: 0.0,
                },
                AddedShapeObject {
                    id: "s2".to_string(),
                    page_number: 1,
                    kind: "ellipse".to_string(),
                    x: 340.0,
                    y: 420.0,
                    width: 70.0,
                    height: 50.0,
                    stroke_color: "#059669".to_string(),
                    fill_color: None,
                    stroke_width: 1.5,
                    rotation: 0.0,
                },
            ],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        let p1_multi = inspect_editor_page(&out_multi, 1).await.unwrap();
        let p2_multi = inspect_editor_page(&out_multi, 2).await.unwrap();
        let p1_texts: Vec<&str> = p1_multi.text_runs.iter().map(|r| r.text.as_str()).collect();
        let p2_texts: Vec<&str> = p2_multi.text_runs.iter().map(|r| r.text.as_str()).collect();
        assert!(
            p1_texts.iter().any(|t| t.contains("Original Page One")),
            "p1 original lost: {p1_texts:?}"
        );
        assert!(
            p1_texts.iter().any(|t| t.contains("第一段繁中文字")),
            "p1 CJK missing: {p1_texts:?}"
        );
        assert!(
            p2_texts.iter().any(|t| t.contains("Original Page Two")),
            "p2 untouched text lost: {p2_texts:?}"
        );

        // Verify the embedded PNG actually has a DeviceGray /SMask stream (alpha preserved).
        let multi_doc = Document::load(&out_multi).unwrap();
        let mut found_smask = false;
        for obj in multi_doc.objects.values() {
            if let Ok(stream) = obj.as_stream() {
                if let Ok(smask_ref) = stream.dict.get(b"SMask").and_then(Object::as_reference) {
                    if let Ok(smask_stream) = multi_doc.get_object(smask_ref).and_then(Object::as_stream) {
                        let cs = smask_stream.dict.get(b"ColorSpace").and_then(Object::as_name).ok();
                        if cs == Some(b"DeviceGray") {
                            found_smask = true;
                        }
                    }
                }
            }
        }
        assert!(found_smask, "expected transparent PNG to preserve DeviceGray /SMask");

        // Verify /Contents was wrapped (Array) rather than rewritten when only adding overlays.
        let p1_id = *multi_doc.get_pages().get(&1).unwrap();
        let p1_dict = multi_doc.get_object(p1_id).unwrap().as_dict().unwrap();
        assert!(
            matches!(p1_dict.get(b"Contents"), Ok(Object::Array(_))),
            "expected overlay-only page to use /Contents array preserving original stream"
        );

        // Case 4: page_plan reorder + duplicate + rotate + content overlay on new page 1.
        let out_plan = dir.join("out_plan.pdf");
        let res_plan = save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_plan.to_string_lossy().to_string(),
            page_plan: Some(vec![
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 2,
                    rotation_delta: 90,
                },
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 1,
                    rotation_delta: 0,
                },
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 2,
                    rotation_delta: 180,
                },
            ]),
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![AddedTextBox {
                id: "pl1".to_string(),
                page_number: 1,
                x: 72.0,
                y: 660.0,
                width: 240.0,
                height: 30.0,
                text: "After Reorder".to_string(),
                font_path: None,
                font_size: 12.0,
                color: "#111111".to_string(),
                align: "left".to_string(),
                rotation: 0.0,
            }],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
        assert_eq!(res_plan.page_count, 3);
        let plan_p1 = inspect_editor_page(&out_plan, 1).await.unwrap();
        assert_eq!(plan_p1.rotation, 90);
        let plan_p1_texts: Vec<&str> = plan_p1.text_runs.iter().map(|r| r.text.as_str()).collect();
        assert!(plan_p1_texts.iter().any(|t| t.contains("Original Page Two")));
        assert!(plan_p1_texts.iter().any(|t| t.contains("After Reorder")));

        let plan_p2 = inspect_editor_page(&out_plan, 2).await.unwrap();
        assert!(plan_p2.text_runs.iter().any(|r| r.text.contains("Original Page One")));

        let plan_p3 = inspect_editor_page(&out_plan, 3).await.unwrap();
        assert_eq!(plan_p3.rotation, 180);

        // Source PDF must remain completely untouched.
        assert_eq!(std::fs::read(&src).unwrap(), orig_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn create_layout_test_pdf(path: &Path) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let f_helv = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let f_times = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Times-Roman",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => f_helv, "F2" => f_times },
        });
        let ops = vec![
            // 1. Heading (different font size & font)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F2".into(), 18.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 780.into()]),
            Operation::new("Tj", vec![Object::string_literal("Document Title")]),
            Operation::new("ET", vec![]),
            // 2. Two independent blocks on the SAME horizontal row (wide gap!)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 740.into()]),
            Operation::new("Tj", vec![Object::string_literal("Left Header")]),
            Operation::new("ET", vec![]),
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 420.into(), 740.into()]),
            Operation::new("Tj", vec![Object::string_literal("2026-12-20")]),
            Operation::new("ET", vec![]),
            // 3. Multi-line flowing paragraph (normal 15pt leading for 12pt font)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 680.into()]),
            Operation::new("Tj", vec![Object::string_literal("Paragraph line one starts here.")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 665.into()]),
            Operation::new("Tj", vec![Object::string_literal("Paragraph line two continues here.")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 650.into()]),
            Operation::new("Tj", vec![Object::string_literal("Paragraph line three ends here.")]),
            Operation::new("ET", vec![]),
            // 4. Second paragraph separated by large vertical gap (must stay distinct!)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 600.into()]),
            Operation::new("Tj", vec![Object::string_literal("Separate second paragraph.")]),
            Operation::new("ET", vec![]),
            // 5. Two-column layout (must merge vertically within each column, NOT horizontally!)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 11.into()]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 520.into()]),
            Operation::new("Tj", vec![Object::string_literal("Col A line one")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 506.into()]),
            Operation::new("Tj", vec![Object::string_literal("Col A line two")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 320.into(), 520.into()]),
            Operation::new("Tj", vec![Object::string_literal("Col B line one")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 320.into(), 506.into()]),
            Operation::new("Tj", vec![Object::string_literal("Col B line two")]),
            Operation::new("ET", vec![]),
        ];
        let content_id =
            doc.add_object(Stream::new(dictionary! {}, Content { operations: ops }.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc.save(path).unwrap();
    }

    #[tokio::test]
    async fn layout_aware_grouping_and_clean_preview_remove_ghost_text() {
        let dir = std::env::temp_dir().join(format!("pdf-layout-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("layout.pdf");
        create_layout_test_pdf(&src);

        let page_objs = inspect_editor_page(&src, 1).await.unwrap();
        let texts: Vec<&str> = page_objs.text_runs.iter().map(|r| r.text.as_str()).collect();

        // 1. Heading stays distinct
        assert!(texts.contains(&"Document Title"), "missing heading: {texts:?}");
        // 2. Same-line wide-gap blocks stay INDEPENDENT (never merged!)
        assert!(texts.contains(&"Left Header"), "Left Header merged unexpectedly: {texts:?}");
        assert!(texts.contains(&"2026-12-20"), "Date merged unexpectedly: {texts:?}");
        // 3. Multi-line flowing paragraph merges into 1 coherent block
        let para_block = page_objs
            .text_runs
            .iter()
            .find(|r| r.text.contains("Paragraph line one"))
            .expect("missing paragraph block");
        assert!(
            para_block.text.contains("Paragraph line two")
                && para_block.text.contains("Paragraph line three"),
            "paragraph lines did not merge: {:?}",
            para_block.text
        );
        assert_eq!(para_block.op_indices.len(), 3);
        assert!(para_block.line_height > 12.0 && para_block.line_height < 20.0);
        // 4. Separate paragraph stays distinct
        assert!(
            texts.contains(&"Separate second paragraph."),
            "second paragraph merged unexpectedly: {texts:?}"
        );
        // 5. Multi-column blocks merge vertically per column, NEVER horizontally across columns
        let col_a = page_objs
            .text_runs
            .iter()
            .find(|r| r.text.contains("Col A line one"))
            .expect("missing Col A");
        assert!(col_a.text.contains("Col A line two"));
        assert!(!col_a.text.contains("Col B"), "columns merged horizontally: {:?}", col_a.text);
        let col_b = page_objs
            .text_runs
            .iter()
            .find(|r| r.text.contains("Col B line one"))
            .expect("missing Col B");
        assert!(col_b.text.contains("Col B line two"));
        assert!(!col_b.text.contains("Col A"), "columns merged horizontally: {:?}", col_b.text);

        // 6. Clean preview PDF physically removes ALL 3 ops of the edited paragraph block
        //    with ZERO ghosting, while leaving untouched blocks intact.
        let clean_bytes = build_clean_preview_page_pdf(&src, 1, &para_block.op_indices, &[])
            .await
            .unwrap();
        let clean_path = dir.join("clean_preview.pdf");
        std::fs::write(&clean_path, &clean_bytes).unwrap();
        let clean_objs = inspect_editor_page(&clean_path, 1).await.unwrap();
        let clean_texts: Vec<&str> = clean_objs.text_runs.iter().map(|r| r.text.as_str()).collect();
        assert!(
            !clean_texts.iter().any(|t| t.contains("Paragraph line")),
            "ghost text remained in clean preview: {clean_texts:?}"
        );
        assert!(clean_texts.contains(&"Document Title"));
        assert!(clean_texts.contains(&"Left Header"));
        assert!(clean_texts.contains(&"Col A line one\nCol A line two"));

        // 7. Multi-line native paragraph edit saves and reloads cleanly.
        let out_edited = dir.join("edited_para.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_edited.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![NativeTextEdit {
                page_number: 1,
                op_index: para_block.op_index,
                op_indices: para_block.op_indices.clone(),
                x: para_block.x,
                y: para_block.y,
                new_text: "Updated Line 1\nUpdated Line 2".to_string(),
                font_path: None,
                font_size: para_block.font_size,
                matrix_scale: para_block.matrix_scale,
                line_height: para_block.line_height,
                color: "#1D4ED8".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        let edited_objs = inspect_editor_page(&out_edited, 1).await.unwrap();
        let edited_all = edited_objs
            .text_runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n---\n");
        assert!(edited_all.contains("Updated Line 1"), "missing Updated Line 1: {edited_all}");
        assert!(edited_all.contains("Updated Line 2"), "missing Updated Line 2: {edited_all}");
        assert!(!edited_all.contains("Paragraph line one"), "old text lingered: {edited_all}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    #[ignore]
    async fn generate_pdfjs_verification_outputs() {
        let out_dir = std::path::PathBuf::from(
            std::env::var("PDFTB_VERIFY_DIR").expect("PDFTB_VERIFY_DIR must be set"),
        );
        std::fs::create_dir_all(&out_dir).unwrap();
        let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("TEST_PDF")
            .join("test_compressed.pdf");
        assert!(src.is_file(), "missing TEST_PDF/test_compressed.pdf");

        let png_path = out_dir.join("alpha.png");
        create_transparent_png(&png_path);

        // 1. Zero-edit export
        let out_noop = out_dir.join("1_noop.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_noop.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        // 2. Single CJK + symbol + ASCII text box
        let out_single = out_dir.join("2_single_text.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_single.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![AddedTextBox {
                id: "t1".to_string(),
                page_number: 1,
                x: 72.0,
                y: 720.0,
                width: 320.0,
                height: 36.0,
                text: "繁體中文測試 ★ ABC 123".to_string(),
                font_path: None,
                font_size: 16.0,
                color: "#1D4ED8".to_string(),
                align: "left".to_string(),
                rotation: 0.0,
            }],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        // 3. Multiple texts + transparent PNG + shapes
        let out_multi = out_dir.join("3_multi_objects.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_multi.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![],
            added_texts: vec![
                AddedTextBox {
                    id: "m1".to_string(),
                    page_number: 1,
                    x: 72.0,
                    y: 700.0,
                    width: 300.0,
                    height: 36.0,
                    text: "多物件繁中文字一 ★".to_string(),
                    font_path: None,
                    font_size: 14.0,
                    color: "#DC2626".to_string(),
                    align: "left".to_string(),
                    rotation: 0.0,
                },
                AddedTextBox {
                    id: "m2".to_string(),
                    page_number: 1,
                    x: 72.0,
                    y: 660.0,
                    width: 300.0,
                    height: 36.0,
                    text: "Multi-object English Text 2026".to_string(),
                    font_path: None,
                    font_size: 14.0,
                    color: "#059669".to_string(),
                    align: "center".to_string(),
                    rotation: 0.0,
                },
            ],
            added_images: vec![AddedImageObject {
                id: "img1".to_string(),
                page_number: 1,
                source_path: png_path.to_string_lossy().to_string(),
                x: 200.0,
                y: 400.0,
                width: 120.0,
                height: 120.0,
                rotation: 0.0,
                crop_top: 0.0,
                crop_right: 0.0,
                crop_bottom: 0.0,
                crop_left: 0.0,
            }],
            added_shapes: vec![
                AddedShapeObject {
                    id: "s1".to_string(),
                    page_number: 1,
                    kind: "rect".to_string(),
                    x: 60.0,
                    y: 400.0,
                    width: 100.0,
                    height: 60.0,
                    stroke_color: "#1D4ED8".to_string(),
                    fill_color: Some("#DBEAFE".to_string()),
                    stroke_width: 2.0,
                    rotation: 0.0,
                },
                AddedShapeObject {
                    id: "s2".to_string(),
                    page_number: 1,
                    kind: "line".to_string(),
                    x: 60.0,
                    y: 380.0,
                    width: 240.0,
                    height: 0.0,
                    stroke_color: "#111111".to_string(),
                    fill_color: None,
                    stroke_width: 1.5,
                    rotation: 0.0,
                },
            ],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        // 4. Modify existing native text on page 1
        let p1 = inspect_editor_page(&src, 1).await.unwrap();
        let target = &p1.text_runs[0];
        let out_edit = out_dir.join("4_edit_native.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_edit.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![NativeTextEdit {
                page_number: 1,
                op_index: target.op_index,
                op_indices: target.op_indices.clone(),
                x: target.x,
                y: target.y,
                new_text: "已修改原生文字 Modified OK".to_string(),
                font_path: None,
                font_size: target.font_size,
                matrix_scale: target.matrix_scale,
                line_height: 0.0,
                color: "#1D4ED8".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn native_image_delete_and_resize_preview_and_export_use_identity_ctm() {
        let dir = std::env::temp_dir().join(format!("pdf-toolbox-img-ctm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("native_img.pdf");

        // Build a 1-page PDF with an RGB image XObject drawn inside an outer nested `cm` transform
        // (to catch any double-CTM multiplication bug).
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let mut img_dict = lopdf::Dictionary::new();
        img_dict.set("Type", "XObject");
        img_dict.set("Subtype", "Image");
        img_dict.set("Width", 2);
        img_dict.set("Height", 2);
        img_dict.set("ColorSpace", "DeviceRGB");
        img_dict.set("BitsPerComponent", 8);
        let pixels = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
        let img_id = doc.add_object(Stream::new(img_dict, pixels));
        let mut xobjs = lopdf::Dictionary::new();
        xobjs.set("Im0", img_id);
        let resources_id = doc.add_object(dictionary! { "XObject" => xobjs });

        // Outer transform translates by (50, 100) and scales by (2, 2); inner scales by (40, 20)
        // Effective native image rect: x=50, y=100, width=80, height=40.
        let ops = vec![
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![
                    Object::Real(2.0),
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(2.0),
                    Object::Real(50.0),
                    Object::Real(100.0),
                ],
            ),
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![
                    Object::Real(40.0),
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(20.0),
                    Object::Real(0.0),
                    Object::Real(0.0),
                ],
            ),
            Operation::new("Do", vec![Object::Name(b"Im0".to_vec())]),
            Operation::new("Q", vec![]),
            Operation::new("Q", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        doc.save(&src).unwrap();

        let p1 = inspect_editor_page(&src, 1).await.unwrap();
        assert_eq!(p1.images.len(), 1);
        let img = &p1.images[0];
        assert!((img.x - 50.0).abs() < 0.1);
        assert!((img.y - 100.0).abs() < 0.1);
        assert!((img.width - 80.0).abs() < 0.1);
        assert!((img.height - 40.0).abs() < 0.1);

        // 1. Delete native image -> clean preview and export both have 0 images
        let del_preview_bytes = build_clean_preview_page_pdf(&src, 1, &[img.op_index], &[])
            .await
            .unwrap();
        let del_preview_path = dir.join("del_preview.pdf");
        std::fs::write(&del_preview_path, &del_preview_bytes).unwrap();
        assert_eq!(inspect_editor_page(&del_preview_path, 1).await.unwrap().images.len(), 0);

        let out_del = dir.join("export_del.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_del.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![NativeImageEdit {
                page_number: 1,
                op_index: img.op_index,
                x: img.x,
                y: img.y,
                width: img.width,
                height: img.height,
                deleted: true,
            }],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
        assert_eq!(inspect_editor_page(&out_del, 1).await.unwrap().images.len(), 0);

        // 2. Resize & move native image -> clean preview and export both report exact identity-CTM coords
        let new_x = 120.0f32;
        let new_y = 260.0f32;
        let new_w = 160.0f32;
        let new_h = 80.0f32;
        let tr = PreviewImageTransform {
            op_index: img.op_index,
            x: new_x,
            y: new_y,
            width: new_w,
            height: new_h,
        };
        let rsz_preview_bytes = build_clean_preview_page_pdf(&src, 1, &[], &[tr])
            .await
            .unwrap();
        let rsz_preview_path = dir.join("rsz_preview.pdf");
        std::fs::write(&rsz_preview_path, &rsz_preview_bytes).unwrap();
        let prev_imgs = inspect_editor_page(&rsz_preview_path, 1).await.unwrap().images;
        assert_eq!(prev_imgs.len(), 1);
        assert!((prev_imgs[0].x - new_x).abs() < 0.2, "preview x={}", prev_imgs[0].x);
        assert!((prev_imgs[0].y - new_y).abs() < 0.2, "preview y={}", prev_imgs[0].y);
        assert!((prev_imgs[0].width - new_w).abs() < 0.2, "preview w={}", prev_imgs[0].width);
        assert!((prev_imgs[0].height - new_h).abs() < 0.2, "preview h={}", prev_imgs[0].height);

        let out_rsz = dir.join("export_rsz.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_rsz.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![],
            image_edits: vec![NativeImageEdit {
                page_number: 1,
                op_index: img.op_index,
                x: new_x,
                y: new_y,
                width: new_w,
                height: new_h,
                deleted: false,
            }],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();
        let exp_imgs = inspect_editor_page(&out_rsz, 1).await.unwrap().images;
        assert_eq!(exp_imgs.len(), 1);
        assert!((exp_imgs[0].x - new_x).abs() < 0.2, "export x={}", exp_imgs[0].x);
        assert!((exp_imgs[0].y - new_y).abs() < 0.2, "export y={}", exp_imgs[0].y);
        assert!((exp_imgs[0].width - new_w).abs() < 0.2, "export w={}", exp_imgs[0].width);
        assert!((exp_imgs[0].height - new_h).abs() < 0.2, "export h={}", exp_imgs[0].height);

        // Validate exported PDF passes qpdf --check
        let (_tx, cancel) = CancellationToken::pair();
        let qpdf = QpdfAdapter::new(None);
        qpdf.execute(QpdfInput::Check { input_path: out_rsz }, cancel)
            .await
            .expect("resized PDF must pass qpdf --check");

        // 3. Verify native image preview extractor returns a valid PNG data URL
        let data_url = extract_native_image_preview_data_url(&src, 1, img.op_index)
            .await
            .expect("preview extract should succeed")
            .expect("RGB raw image should decode to PNG data URL");
        assert!(data_url.starts_with("data:image/png;base64,"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn long_multiline_mixed_text_and_columns_stay_aligned_on_export() {
        let dir = std::env::temp_dir().join(format!("pdf-toolbox-long-txt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("long_mixed.pdf");

        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });

        let line_ops = vec![
            // Long 3-line left paragraph at x=50, baselines 750, 734, 718 (leading 16pt, fs=12pt)
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), Object::Real(12.0)]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 750.into()]),
            Operation::new("Tj", vec![Object::string_literal("Long paragraph line one with mixed numbers 123456")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 734.into()]),
            Operation::new("Tj", vec![Object::string_literal("Line two continues clearly without shifting offset")]),
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 718.into()]),
            Operation::new("Tj", vec![Object::string_literal("Line three closes the block cleanly at the bottom")]),
            // Separate right-column label on the exact same baseline y=750 at x=380
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 380.into(), 750.into()]),
            Operation::new("Tj", vec![Object::string_literal("RightCol")]),
            // Short standalone line further down at x=50, y=640
            Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 50.into(), 640.into()]),
            Operation::new("Tj", vec![Object::string_literal("Short")]),
            Operation::new("ET", vec![]),
        ];
        let content_id = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: line_ops }.encode().unwrap(),
        ));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        doc.save(&src).unwrap();

        let p1 = inspect_editor_page(&src, 1).await.unwrap();
        let long_block = p1
            .text_runs
            .iter()
            .find(|r| r.text.contains("Long paragraph line one"))
            .expect("long paragraph block missing");
        let right_col = p1
            .text_runs
            .iter()
            .find(|r| r.text == "RightCol")
            .expect("right column must stay independent");
        let short_block = p1
            .text_runs
            .iter()
            .find(|r| r.text == "Short")
            .expect("short block missing");

        assert!(long_block.text.contains("Line two") && long_block.text.contains("Line three"));
        assert!(!long_block.text.contains("RightCol"), "right column merged into long block");
        assert!(long_block.height > long_block.font_size * 2.5, "height must span all 3 lines");
        assert!(right_col.x > 370.0 && short_block.width < long_block.width * 0.3);

        // Simulate Enter adding a 4th line using the same top-anchored Y calculation as EditorPage.tsx
        let orig_top = long_block.y + long_block.height;
        let line_h = 16.0f32;
        let fs = long_block.font_size;
        let new_text = "Edited line 1\nEdited line 2\nEdited line 3\nAdded line 4 via Enter";
        let needed_h = (4.0 - 1.0) * line_h + fs * 1.22;
        let anchored_y = orig_top - needed_h;

        let out_pdf = dir.join("long_mixed_edited.pdf");
        save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_pdf.to_string_lossy().to_string(),
            page_plan: None,
            text_edits: vec![NativeTextEdit {
                page_number: 1,
                op_index: long_block.op_index,
                op_indices: long_block.op_indices.clone(),
                x: long_block.x,
                y: anchored_y,
                new_text: new_text.to_string(),
                font_path: None,
                font_size: fs,
                matrix_scale: long_block.matrix_scale,
                line_height: line_h,
                color: "#111111".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        let (_tx, cancel) = CancellationToken::pair();
        let qpdf = QpdfAdapter::new(None);
        qpdf.execute(QpdfInput::Check { input_path: out_pdf.clone() }, cancel)
            .await
            .expect("exported PDF must pass qpdf --check");

        let re = inspect_editor_page(&out_pdf, 1).await.unwrap();
        let edited_block = re
            .text_runs
            .iter()
            .find(|r| r.text.contains("Edited line 1"))
            .expect("edited 4-line block missing after reload");
        assert!(edited_block.text.contains("Added line 4 via Enter"));
        // Line 1 top edge must remain anchored near orig_top (within 2pt)
        let new_top = edited_block.y + edited_block.height;
        assert!(
            (new_top - orig_top).abs() < 2.5,
            "top edge drifted: orig_top={orig_top}, new_top={new_top}"
        );
        // Untouched right column & short block must remain intact
        assert!(re.text_runs.iter().any(|r| r.text == "RightCol"));
        assert!(re.text_runs.iter().any(|r| r.text == "Short"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn duplicate_page_edits_stay_fully_isolated() {
        let dir = std::env::temp_dir().join(format!("pdftoolbox_dup_iso_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Build a real 2-page PDF with distinct native text on page 1 and page 2
        let src = dir.join("two_page_source.pdf");
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });

        let make_page = |doc: &mut Document, text: &str| -> ObjectId {
            let ops = vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), Object::Real(14.0)]),
                Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), 72.into(), 720.into()]),
                Operation::new("Tj", vec![Object::string_literal(text)]),
                Operation::new("ET", vec![]),
            ];
            let content_id = doc.add_object(Stream::new(
                dictionary! {},
                Content { operations: ops }.encode().unwrap(),
            ));
            doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
                "Resources" => resources_id,
                "Contents" => content_id,
            })
        };

        let p1_id = make_page(&mut doc, "OriginalPage1Native");
        let p2_id = make_page(&mut doc, "OriginalPage2Native");
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![p1_id.into(), p2_id.into()],
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        doc.save(&src).unwrap();

        // Create a real PNG image to insert on the duplicated page
        let img_path = dir.join("dup_stamp.png");
        let mut img_buf = image::RgbaImage::new(32, 32);
        for px in img_buf.pixels_mut() {
            *px = image::Rgba([220, 40, 40, 255]);
        }
        img_buf.save(&img_path).unwrap();

        let p1_objs = inspect_editor_page(&src, 1).await.unwrap();
        let p1_run = p1_objs
            .text_runs
            .iter()
            .find(|r| r.text.contains("OriginalPage1Native"))
            .expect("page 1 native text run missing");

        // Scenario A: Duplicate page 1 -> [page1(orig), page1(dup), page2]
        // - Original page 1 (out page 1): add text + modify native text + add annotation
        // - Duplicated page (out page 2): add image only (must retain untouched OriginalPage1Native)
        let out_a = dir.join("scenario_a.pdf");
        let res_a = save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_a.to_string_lossy().to_string(),
            page_plan: Some(vec![
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 1,
                    rotation_delta: 0,
                },
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 1,
                    rotation_delta: 0,
                },
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 2,
                    rotation_delta: 0,
                },
            ]),
            text_edits: vec![NativeTextEdit {
                page_number: 1,
                op_index: p1_run.op_index,
                op_indices: p1_run.op_indices.clone(),
                x: p1_run.x,
                y: p1_run.y,
                new_text: "ModifiedOriginalP1".to_string(),
                font_path: None,
                font_size: p1_run.font_size,
                matrix_scale: p1_run.matrix_scale,
                line_height: p1_run.font_size * 1.25,
                color: "#111111".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![AddedTextBox {
                id: "txt-p1".to_string(),
                page_number: 1,
                x: 80.0,
                y: 500.0,
                width: 220.0,
                height: 36.0,
                text: "OnlyOnOriginalPage1".to_string(),
                font_path: None,
                font_size: 14.0,
                color: "#0000FF".to_string(),
                align: "left".to_string(),
                rotation: 0.0,
            }],
            added_images: vec![AddedImageObject {
                id: "img-p2".to_string(),
                page_number: 2,
                source_path: img_path.to_string_lossy().to_string(),
                x: 120.0,
                y: 300.0,
                width: 80.0,
                height: 80.0,
                rotation: 0.0,
                crop_top: 0.0,
                crop_right: 0.0,
                crop_bottom: 0.0,
                crop_left: 0.0,
            }],
            added_shapes: vec![],
            added_annotations: vec![AddedAnnotationObject {
                id: "ann-p1".to_string(),
                page_number: 1,
                kind: "note".to_string(),
                x: 100.0,
                y: 400.0,
                width: 120.0,
                height: 36.0,
                contents: "OnlyOnPage1Annot".to_string(),
                color: "#F59E0B".to_string(),
                author: "Tester".to_string(),
            }],
        })
        .await
        .unwrap();

        assert_eq!(res_a.page_count, 3);

        let out_a_p1 = inspect_editor_page(&out_a, 1).await.unwrap();
        let out_a_p2 = inspect_editor_page(&out_a, 2).await.unwrap();
        let out_a_p3 = inspect_editor_page(&out_a, 3).await.unwrap();

        let p1_texts: String = out_a_p1.text_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" | ");
        let p2_texts: String = out_a_p2.text_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" | ");
        let p3_texts: String = out_a_p3.text_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" | ");

        // Page 1: modified native text + added text, NO image
        assert!(p1_texts.contains("ModifiedOriginalP1"), "p1 missing modified native text: {p1_texts}");
        assert!(p1_texts.contains("OnlyOnOriginalPage1"), "p1 missing added text: {p1_texts}");
        assert!(!p1_texts.contains("OriginalPage1Native"), "p1 still contains old native text: {p1_texts}");
        assert!(out_a_p1.images.is_empty(), "p1 must not contain p2's added image");

        // Page 2 (duplicate): untouched native text + added image, NO p1 edits
        assert!(p2_texts.contains("OriginalPage1Native"), "p2 lost untouched native text: {p2_texts}");
        assert!(!p2_texts.contains("ModifiedOriginalP1"), "p1 native edit leaked into p2: {p2_texts}");
        assert!(!p2_texts.contains("OnlyOnOriginalPage1"), "p1 added text leaked into p2: {p2_texts}");
        assert_eq!(out_a_p2.images.len(), 1, "p2 must contain its added image");

        // Page 3: untouched original page 2
        assert!(p3_texts.contains("OriginalPage2Native"), "p3 lost its native text: {p3_texts}");
        assert!(out_a_p3.images.is_empty(), "p3 must not contain images");

        // Verify /Annots exists on page 1 ONLY, not on duplicated page 2
        let loaded_a = Document::load(&out_a).unwrap();
        let loaded_pages_a = loaded_a.get_pages();
        let p1_has_annots = loaded_a
            .get_object(*loaded_pages_a.get(&1).unwrap())
            .and_then(Object::as_dict)
            .is_ok_and(|d| d.has(b"Annots"));
        let p2_has_annots = loaded_a
            .get_object(*loaded_pages_a.get(&2).unwrap())
            .and_then(Object::as_dict)
            .is_ok_and(|d| d.has(b"Annots"));
        assert!(p1_has_annots, "p1 should have /Annots");
        assert!(!p2_has_annots, "p2 must not inherit p1's /Annots");

        // Scenario B: Duplicate page 1, reorder (dup before orig), delete original page 2
        // -> final plan: [dup(source=1), orig(source=1)]
        // - out page 1 (dup): add text only
        // - out page 2 (orig): modify native text + add different text
        let out_b = dir.join("scenario_b.pdf");
        let res_b = save_editor_document(EditorSavePayload {
            source_path: src.to_string_lossy().to_string(),
            output_path: out_b.to_string_lossy().to_string(),
            page_plan: Some(vec![
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 1,
                    rotation_delta: 0,
                },
                EditorPageSpec {
                    source_path: src.to_string_lossy().to_string(),
                    source_page: 1,
                    rotation_delta: 0,
                },
            ]),
            text_edits: vec![NativeTextEdit {
                page_number: 2,
                op_index: p1_run.op_index,
                op_indices: p1_run.op_indices.clone(),
                x: p1_run.x,
                y: p1_run.y,
                new_text: "OrigAfterReorder".to_string(),
                font_path: None,
                font_size: p1_run.font_size,
                matrix_scale: p1_run.matrix_scale,
                line_height: p1_run.font_size * 1.25,
                color: "#111111".to_string(),
                deleted: false,
            }],
            image_edits: vec![],
            added_texts: vec![
                AddedTextBox {
                    id: "txt-dup-b".to_string(),
                    page_number: 1,
                    x: 80.0,
                    y: 420.0,
                    width: 220.0,
                    height: 36.0,
                    text: "DupOnlyAfterReorder".to_string(),
                    font_path: None,
                    font_size: 14.0,
                    color: "#008000".to_string(),
                    align: "left".to_string(),
                    rotation: 0.0,
                },
                AddedTextBox {
                    id: "txt-orig-b".to_string(),
                    page_number: 2,
                    x: 80.0,
                    y: 420.0,
                    width: 220.0,
                    height: 36.0,
                    text: "OrigOnlyAfterReorder".to_string(),
                    font_path: None,
                    font_size: 14.0,
                    color: "#800000".to_string(),
                    align: "left".to_string(),
                    rotation: 0.0,
                },
            ],
            added_images: vec![],
            added_shapes: vec![],
            added_annotations: vec![],
        })
        .await
        .unwrap();

        assert_eq!(res_b.page_count, 2);

        let out_b_p1 = inspect_editor_page(&out_b, 1).await.unwrap();
        let out_b_p2 = inspect_editor_page(&out_b, 2).await.unwrap();
        let b_p1_texts: String = out_b_p1.text_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" | ");
        let b_p2_texts: String = out_b_p2.text_runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join(" | ");

        // Out page 1 (dup) must NOT be corrupted by out page 2's native edit!
        assert!(b_p1_texts.contains("OriginalPage1Native"), "b_p1 lost native text: {b_p1_texts}");
        assert!(b_p1_texts.contains("DupOnlyAfterReorder"), "b_p1 missing its added text: {b_p1_texts}");
        assert!(!b_p1_texts.contains("OrigAfterReorder"), "b_p2 native edit leaked into b_p1: {b_p1_texts}");
        assert!(!b_p1_texts.contains("OrigOnlyAfterReorder"), "b_p2 added text leaked into b_p1: {b_p1_texts}");

        // Out page 2 (orig) must have its modified native text + added text only
        assert!(b_p2_texts.contains("OrigAfterReorder"), "b_p2 missing modified native text: {b_p2_texts}");
        assert!(b_p2_texts.contains("OrigOnlyAfterReorder"), "b_p2 missing its added text: {b_p2_texts}");
        assert!(!b_p2_texts.contains("OriginalPage1Native"), "b_p2 still has old native text: {b_p2_texts}");
        assert!(!b_p2_texts.contains("DupOnlyAfterReorder"), "b_p1 added text leaked into b_p2: {b_p2_texts}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
