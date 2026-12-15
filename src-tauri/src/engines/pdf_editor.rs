use crate::engines::font_manager::{list_available_fonts, load_font_bytes_and_parse, ParsedSfnt};
use crate::engines::qpdf::{QpdfAdapter, QpdfInput};
use crate::engines::{CancellationToken, PdfEngineAdapter};
use crate::fs_safe::{cleanup_temp_file, commit_temp_to_output, create_temp_pdf_path};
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

/// Complete payload sent from the frontend when saving edited PDF.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSavePayload {
    pub source_path: String,
    pub output_path: String,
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
pub async fn inspect_editor_page(
    source_path: &Path,
    page_number: u32,
) -> Result<EditorPageObjects, String> {
    let (_tx, cancel) = CancellationToken::pair();
    let temp_norm = normalize_pdf_for_lopdf(source_path, cancel).await?;
    let res = tokio::task::spawn_blocking(move || {
        let doc = Document::load(&temp_norm)
            .map_err(|e| format!("無法解析 PDF 頁面：{e}"))?;
        let out = extract_page_objects(&doc, page_number);
        cleanup_temp_file(&temp_norm);
        out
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
    let mut tm: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut tlm: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut current_font_res = String::new();
    let mut current_font_size: f32 = 12.0;
    let mut text_leading: f32 = 14.0;
    let mut fill_color = "#111111".to_string();

    for (op_index, op) in content.operations.iter().enumerate() {
        match op.operator.as_str() {
            "q" => ctm_stack.push(ctm),
            "Q" => {
                if let Some(prev) = ctm_stack.pop() {
                    ctm = prev;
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
                    tlm = multiply_matrix([1.0, 0.0, 0.0, 1.0, 0.0, -text_leading], tlm);
                    tm = tlm;
                }
                let font_meta = fonts.get(&current_font_res);
                let decoded = decode_text_operator(op, font_meta);
                if !decoded.trim().is_empty() {
                    let combined = multiply_matrix(tm, ctm);
                    let x = combined[4];
                    let y = combined[5];
                    let scale_y = (combined[2] * combined[2] + combined[3] * combined[3]).sqrt().max(0.01);
                    let effective_size = (current_font_size * scale_y).max(4.0);
                    let char_count = decoded.chars().count().max(1) as f32;
                    let cjk_ratio = decoded
                        .chars()
                        .filter(|c| (*c as u32) > 0x2E80)
                        .count() as f32
                        / char_count;
                    let avg_glyph_factor = 0.68 * (1.0 - cjk_ratio) + 1.08 * cjk_ratio;
                    // Account for TJ kerning/spacing adjustments
                    let mut tj_extra_thousandths: f32 = 0.0;
                    if op.operator == "TJ" {
                        if let Some(Object::Array(items)) = op.operands.first() {
                            for item in items {
                                if let Some(adj) = obj_as_f32(item) {
                                    tj_extra_thousandths += -adj;
                                }
                            }
                        }
                    }
                    let tj_extra_pt = (tj_extra_thousandths / 1000.0) * effective_size;
                    let est_width = (char_count * effective_size * avg_glyph_factor
                        + tj_extra_pt.max(0.0)
                        + effective_size * 0.4)
                        .max(effective_size);
                    let descent = effective_size * 0.22;
                    let est_height = effective_size * 1.28;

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
                        color: fill_color.clone(),
                        is_subset_font: is_subset,
                        is_embedded,
                        editable: true,
                        editability_note,
                    });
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

    let merged_text_runs = merge_text_runs_by_line(text_runs);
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

/// Groups fragmented `Tj`/`TJ` text runs on the same horizontal baseline into whole-line runs.
fn merge_text_runs_by_line(mut runs: Vec<EditorTextRun>) -> Vec<EditorTextRun> {
    if runs.len() <= 1 {
        return runs;
    }
    // Sort top-to-bottom (descending y), then left-to-right (ascending x)
    runs.sort_by(|a, b| {
        b.y.partial_cmp(&a.y)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut lines: Vec<Vec<EditorTextRun>> = Vec::new();
    for run in runs {
        let tol = (run.font_size * 0.45).max(3.0);
        if let Some(line) = lines.iter_mut().find(|l| (l[0].y - run.y).abs() <= tol) {
            line.push(run);
        } else {
            lines.push(vec![run]);
        }
    }

    let mut merged = Vec::new();
    for mut line in lines {
        line.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        let mut iter = line.into_iter();
        let Some(mut acc) = iter.next() else {
            continue;
        };
        for next in iter {
            let acc_right = acc.x + acc.width;
            let gap = next.x - acc_right;
            // Merge into the same line unless there is a very large column gap
            if gap <= acc.font_size * 5.0 {
                if gap > acc.font_size * 0.25 && !acc.text.ends_with(' ') && !next.text.starts_with(' ') {
                    acc.text.push(' ');
                }
                acc.text.push_str(&next.text);
                let new_right = acc_right.max(next.x + next.width);
                acc.width = (new_right - acc.x).max(acc.width);
                acc.height = acc.height.max(next.height);
                acc.op_indices.extend(next.op_indices);
                acc.is_subset_font = acc.is_subset_font || next.is_subset_font;
                if acc.editability_note.is_none() {
                    acc.editability_note = next.editability_note;
                }
            } else {
                merged.push(acc);
                acc = next;
            }
        }
        merged.push(acc);
    }
    merged
}

/// Applies all native edits, added texts/images/shapes, and annotations,
/// writes to a managed temp file, verifies with `qpdf --check`, and moves to `output_path`.
pub async fn save_editor_document(payload: EditorSavePayload) -> Result<EditorSaveResult, String> {
    let source = PathBuf::from(&payload.source_path);
    let output = PathBuf::from(&payload.output_path);

    if !source.is_file() {
        return Err("找不到原始 PDF 檔案。".to_string());
    }
    if source == output {
        return Err("為保護原始文件，編輯器預設另存新檔，請選擇不同的輸出檔名或位置。".to_string());
    }

    let (_tx, cancel) = CancellationToken::pair();
    let temp_norm = normalize_pdf_for_lopdf(&source, cancel.clone()).await?;
    let temp_edited = create_temp_pdf_path(&format!("editor-save-{}", uuid::Uuid::new_v4()))
        .map_err(|e| format!("無法建立輸出暫存檔：{e}"))?;

    let payload_clone = payload.clone();
    let temp_edited_clone = temp_edited.clone();

    let warnings_res = tokio::task::spawn_blocking(move || {
        let res = apply_edits_to_lopdf(&temp_norm, &temp_edited_clone, &payload_clone);
        cleanup_temp_file(&temp_norm);
        res
    })
    .await
    .map_err(|e| format!("PDF 寫入任務失敗：{e}"))?;

    let warnings = match warnings_res {
        Ok(w) => w,
        Err(e) => {
            cleanup_temp_file(&temp_edited);
            return Err(e);
        }
    };

    // Verify with qpdf --check & --show-npages before moving to destination
    let qpdf = QpdfAdapter::new(None);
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

    commit_temp_to_output(&temp_edited, &output, &source)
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

        let needs_content_rewrite = page_text_edits.is_some()
            || page_image_edits.is_some()
            || page_added_texts.is_some()
            || page_added_images.is_some()
            || page_added_shapes.is_some();

        if needs_content_rewrite {
            let content_bytes = doc.get_page_content(page_id).unwrap_or_default();
            let content = Content::decode(&content_bytes).unwrap_or(Content {
                operations: Vec::new(),
            });

            let mut new_ops: Vec<Operation> = Vec::with_capacity(content.operations.len() + 32);
            let has_replacement_texts = page_text_edits
                .is_some_and(|m| m.values().any(|te| !te.deleted && !te.new_text.is_empty()));
            let has_appended_overlays = has_replacement_texts
                || page_added_shapes.is_some()
                || page_added_images.is_some()
                || page_added_texts.is_some();
            if has_appended_overlays {
                // Isolate existing page content stream graphics state (CTM, colors, Tc/Tw/Tz)
                // so replacement native texts and appended images/shapes/texts always draw
                // in clean identity PDF user-space coordinates without corrupting original text.
                new_ops.push(Operation::new("q", vec![]));
            }

            let mut deferred_native_texts: Vec<&NativeTextEdit> = Vec::new();

            for (op_index, op) in content.operations.into_iter().enumerate() {
                // Omit secondary operators that belonged to a merged line edit
                if text_omit_ops_by_page
                    .get(&page_num)
                    .is_some_and(|set| set.contains(&op_index))
                {
                    continue;
                }
                // 1. Native text operator edit or deletion:
                //    Remove the original text-showing operator from the stream cleanly.
                //    If modified (not deleted), queue it to be drawn in clean identity CTM below.
                if let Some(te) = page_text_edits.and_then(|m| m.get(&op_index)) {
                    if !te.deleted && !te.new_text.is_empty() {
                        deferred_native_texts.push(te);
                    }
                    continue;
                }

                // 2. Native image operator edit or deletion
                if let Some(ie) = page_image_edits.and_then(|m| m.get(&op_index)) {
                    if ie.deleted {
                        continue;
                    }
                    // Wrap with updated transform
                    new_ops.push(Operation::new("q", vec![]));
                    new_ops.push(Operation::new(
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
                    new_ops.push(op);
                    new_ops.push(Operation::new("Q", vec![]));
                    continue;
                }

                new_ops.push(op);
            }

            if has_appended_overlays {
                // Close the original content stream's graphics state so appended objects start in identity CTM
                new_ops.push(Operation::new("Q", vec![]));
            }

            // 2.5 Draw modified native text runs in clean identity CTM with verified TrueType (.ttf) font
            for te in deferred_native_texts {
                let (r, g, b) = parse_hex_color(&te.color);
                // Prefer user-selected TTF font; otherwise pick an available Windows TrueType CJK font
                let fallback_ttf = || {
                    let fonts = list_available_fonts();
                    fonts
                        .iter()
                        .find(|f| f.format == "ttf" && f.embedding_allowed && f.supports_cjk)
                        .or_else(|| fonts.iter().find(|f| f.format == "ttf" && f.embedding_allowed))
                        .map(|f| f.path.clone())
                };
                let chosen_fp = te
                    .font_path
                    .clone()
                    .filter(|p| {
                        let lower = p.to_ascii_lowercase();
                        lower.ends_with(".ttf") || lower.ends_with(".ttc")
                    })
                    .or_else(fallback_ttf);

                if let Some(fp) = chosen_fp.as_deref() {
                    let (res_name, parsed) = ensure_page_embedded_font(
                        &mut doc,
                        page_id,
                        fp,
                        &mut font_cache,
                        &mut embedded_font_ids,
                    )?;
                    let missing = parsed.missing_chars(&te.new_text);
                    if !missing.is_empty() {
                        warnings.push(format!(
                            "第 {page_num} 頁修改文字時，字型「{}」缺少部分字元（例如：{}）。",
                            parsed.family,
                            missing.iter().take(3).collect::<String>()
                        ));
                    }
                    let gid_bytes = encode_text_as_gid_bytes(&te.new_text, &parsed);
                    let baseline_y = te.y + te.font_size * 0.22;
                    new_ops.push(Operation::new("q", vec![]));
                    new_ops.push(Operation::new(
                        "rg",
                        vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                    ));
                    new_ops.push(Operation::new("BT", vec![]));
                    new_ops.push(Operation::new(
                        "Tf",
                        vec![Object::Name(res_name.into_bytes()), Object::Real(te.font_size)],
                    ));
                    new_ops.push(Operation::new(
                        "Tm",
                        vec![
                            Object::Real(1.0),
                            Object::Real(0.0),
                            Object::Real(0.0),
                            Object::Real(1.0),
                            Object::Real(te.x),
                            Object::Real(baseline_y),
                        ],
                    ));
                    new_ops.push(Operation::new(
                        "Tj",
                        vec![Object::String(gid_bytes, StringFormat::Hexadecimal)],
                    ));
                    new_ops.push(Operation::new("ET", vec![]));
                    new_ops.push(Operation::new("Q", vec![]));
                } else {
                    let res_name = ensure_page_helvetica(&mut doc, page_id)?;
                    let baseline_y = te.y + te.font_size * 0.22;
                    new_ops.push(Operation::new("q", vec![]));
                    new_ops.push(Operation::new(
                        "rg",
                        vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                    ));
                    new_ops.push(Operation::new("BT", vec![]));
                    new_ops.push(Operation::new(
                        "Tf",
                        vec![Object::Name(res_name.into_bytes()), Object::Real(te.font_size)],
                    ));
                    new_ops.push(Operation::new(
                        "Tm",
                        vec![
                            Object::Real(1.0),
                            Object::Real(0.0),
                            Object::Real(0.0),
                            Object::Real(1.0),
                            Object::Real(te.x),
                            Object::Real(baseline_y),
                        ],
                    ));
                    new_ops.push(Operation::new(
                        "Tj",
                        vec![Object::String(
                            te.new_text.as_bytes().to_vec(),
                            StringFormat::Literal,
                        )],
                    ));
                    new_ops.push(Operation::new("ET", vec![]));
                    new_ops.push(Operation::new("Q", vec![]));
                }
            }

            // 3. Append added vector shapes
            if let Some(shapes) = page_added_shapes {
                for sh in shapes {
                    append_shape_ops(&mut new_ops, sh);
                }
            }

            // 4. Append added images
            if let Some(imgs) = page_added_images {
                for (idx, img) in imgs.iter().enumerate() {
                    let xobj_name = format!("EdImg{page_num}_{idx}");
                    let ct = img.crop_top.clamp(0.0, 0.9);
                    let cb = img.crop_bottom.clamp(0.0, 0.9 - ct);
                    let cl = img.crop_left.clamp(0.0, 0.9);
                    let cr = img.crop_right.clamp(0.0, 0.9 - cl);
                    let xobj_id = embed_image_xobject(
                        &mut doc,
                        Path::new(&img.source_path),
                        [ct, cr, cb, cl],
                    )?;
                    register_page_xobject(&mut doc, page_id, &xobj_name, xobj_id)?;
                    let draw_x = img.x + img.width * cl;
                    let draw_y = img.y + img.height * cb;
                    let draw_w = (img.width * (1.0 - cl - cr)).max(1.0);
                    let draw_h = (img.height * (1.0 - ct - cb)).max(1.0);
                    new_ops.push(Operation::new("q", vec![]));
                    push_rotation_cm(
                        &mut new_ops,
                        img.x + img.width / 2.0,
                        img.y + img.height / 2.0,
                        img.rotation,
                    );
                    new_ops.push(Operation::new(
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
                    new_ops.push(Operation::new(
                        "Do",
                        vec![Object::Name(xobj_name.into_bytes())],
                    ));
                    new_ops.push(Operation::new("Q", vec![]));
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

                    if let Some(fp) = tb.font_path.as_deref() {
                        let (res_name, parsed) = ensure_page_embedded_font(
                            &mut doc,
                            page_id,
                            fp,
                            &mut font_cache,
                            &mut embedded_font_ids,
                        )?;
                        let missing = parsed.missing_chars(&tb.text);
                        if !missing.is_empty() {
                            warnings.push(format!(
                                "第 {page_num} 頁新增文字時，字型「{}」缺少部分字元（例如：{}）。",
                                parsed.family,
                                missing.iter().take(3).collect::<String>()
                            ));
                        }
                        new_ops.push(Operation::new("q", vec![]));
                        push_rotation_cm(
                            &mut new_ops,
                            tb.x + tb.width / 2.0,
                            tb.y + tb.height / 2.0,
                            tb.rotation,
                        );
                        new_ops.push(Operation::new(
                            "rg",
                            vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                        ));
                        new_ops.push(Operation::new("BT", vec![]));
                        new_ops.push(Operation::new(
                            "Tf",
                            vec![Object::Name(res_name.into_bytes()), Object::Real(tb.font_size)],
                        ));
                        for (line_idx, line) in lines.iter().enumerate() {
                            let line_w = parsed.measure_text_width(line, tb.font_size);
                            let line_x = match tb.align.as_str() {
                                "center" => tb.x + (tb.width - line_w).max(0.0) / 2.0,
                                "right" => tb.x + (tb.width - line_w).max(0.0),
                                _ => tb.x,
                            };
                            let line_y = tb.y + tb.height - tb.font_size - (line_idx as f32) * line_height;
                            new_ops.push(Operation::new(
                                "Tm",
                                vec![
                                    Object::Real(1.0),
                                    Object::Real(0.0),
                                    Object::Real(0.0),
                                    Object::Real(1.0),
                                    Object::Real(line_x),
                                    Object::Real(line_y),
                                ],
                            ));
                            let gid_bytes = encode_text_as_gid_bytes(line, &parsed);
                            new_ops.push(Operation::new(
                                "Tj",
                                vec![Object::String(gid_bytes, StringFormat::Hexadecimal)],
                            ));
                        }
                        new_ops.push(Operation::new("ET", vec![]));
                        new_ops.push(Operation::new("Q", vec![]));
                    } else {
                        // Standard 14 Helvetica fallback for pure ASCII
                        let res_name = ensure_page_helvetica(&mut doc, page_id)?;
                        new_ops.push(Operation::new("q", vec![]));
                        push_rotation_cm(
                            &mut new_ops,
                            tb.x + tb.width / 2.0,
                            tb.y + tb.height / 2.0,
                            tb.rotation,
                        );
                        new_ops.push(Operation::new(
                            "rg",
                            vec![Object::Real(r), Object::Real(g), Object::Real(b)],
                        ));
                        new_ops.push(Operation::new("BT", vec![]));
                        new_ops.push(Operation::new(
                            "Tf",
                            vec![Object::Name(res_name.into_bytes()), Object::Real(tb.font_size)],
                        ));
                        for (line_idx, line) in lines.iter().enumerate() {
                            let line_y = tb.y + tb.height - tb.font_size - (line_idx as f32) * line_height;
                            new_ops.push(Operation::new(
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
                            new_ops.push(Operation::new(
                                "Tj",
                                vec![Object::String(
                                    line.as_bytes().to_vec(),
                                    StringFormat::Literal,
                                )],
                            ));
                        }
                        new_ops.push(Operation::new("ET", vec![]));
                        new_ops.push(Operation::new("Q", vec![]));
                    }
                }
            }

            let encoded = Content { operations: new_ops }
                .encode()
                .map_err(|e| format!("無法編碼第 {page_num} 頁內容串流：{e}"))?;
            doc.change_page_content(page_id, encoded)
                .map_err(|e| format!("無法更新第 {page_num} 頁內容：{e}"))?;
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
    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法取得頁面字典以加入註解：{e}"))?;

    if let Ok(existing) = page_dict.get_mut(b"Annots") {
        if let Ok(arr) = existing.as_array_mut() {
            arr.push(Object::Reference(annot_id));
            return Ok(());
        }
    }
    page_dict.set("Annots", Object::Array(vec![Object::Reference(annot_id)]));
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
        // Composite RGBA over white background and compress with FlateDecode
        let rgba = img.to_rgba8();
        let mut rgb_buf = Vec::with_capacity((w * h * 3) as usize);
        for px in rgba.pixels() {
            let a = px[3] as u32;
            let inv = 255 - a;
            rgb_buf.push(((px[0] as u32 * a + 255 * inv) / 255) as u8);
            rgb_buf.push(((px[1] as u32 * a + 255 * inv) / 255) as u8);
            rgb_buf.push(((px[2] as u32 * a + 255 * inv) / 255) as u8);
        }
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&rgb_buf)
            .map_err(|e| format!("圖片壓縮失敗：{e}"))?;
        let compressed = encoder
            .finish()
            .map_err(|e| format!("圖片壓縮失敗：{e}"))?;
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

        // Build /ToUnicode CMap mapping GID -> Unicode (uncompressed for maximum reader compatibility)
        let tounicode_bytes = build_tounicode_cmap(&parsed);
        let tounicode_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! {},
            tounicode_bytes,
        )));

        // Build /W array for common glyphs (ASCII + CJK mapped glyphs)
        let w_array = build_cid_widths_array(&parsed);

        let cid_font_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Font",
            "Subtype" => "CIDFontType2",
            "BaseFont" => parsed.postscript_name.as_str(),
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::String(b"Adobe".to_vec(), StringFormat::Literal),
                "Ordering" => Object::String(b"Identity".to_vec(), StringFormat::Literal),
                "Supplement" => 0,
            },
            "FontDescriptor" => Object::Reference(descriptor_id),
            "DW" => 1000,
            "W" => Object::Array(w_array),
            "CIDToGIDMap" => "Identity",
        }));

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

    let res_name = format!("EdF{}", type0_id.0);
    register_page_font(doc, page_id, &res_name, type0_id)?;
    Ok((res_name, parsed))
}

fn ensure_page_helvetica(doc: &mut Document, page_id: ObjectId) -> Result<String, String> {
    let font_id = doc.add_object(Object::Dictionary(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    }));
    let res_name = format!("EdHelv{}", font_id.0);
    register_page_font(doc, page_id, &res_name, font_id)?;
    Ok(res_name)
}

fn register_page_font(
    doc: &mut Document,
    page_id: ObjectId,
    res_name: &str,
    font_id: ObjectId,
) -> Result<(), String> {
    let resources_id_opt = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .ok()
        .and_then(|d| d.get(b"Resources").ok())
        .and_then(|r| r.as_reference().ok());

    if let Some(res_id) = resources_id_opt {
        let font_dict_ref = doc
            .get_object(res_id)
            .and_then(Object::as_dict)
            .ok()
            .and_then(|d| d.get(b"Font").ok())
            .and_then(|f| f.as_reference().ok());

        if let Some(fd_id) = font_dict_ref {
            if let Ok(fd) = doc.get_object_mut(fd_id).and_then(Object::as_dict_mut) {
                fd.set(res_name, Object::Reference(font_id));
                return Ok(());
            }
        }
        if let Ok(res_dict) = doc.get_object_mut(res_id).and_then(Object::as_dict_mut) {
            if let Ok(fd) = res_dict.get_mut(b"Font").and_then(Object::as_dict_mut) {
                fd.set(res_name, Object::Reference(font_id));
            } else {
                res_dict.set("Font", dictionary! { res_name => Object::Reference(font_id) });
            }
            return Ok(());
        }
    }

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法更新頁面字型資源：{e}"))?;
    if !page_dict.has(b"Resources") {
        page_dict.set(
            "Resources",
            dictionary! { "Font" => dictionary! { res_name => Object::Reference(font_id) } },
        );
        return Ok(());
    }
    if let Ok(res_dict) = page_dict.get_mut(b"Resources").and_then(Object::as_dict_mut) {
        if let Ok(fd) = res_dict.get_mut(b"Font").and_then(Object::as_dict_mut) {
            fd.set(res_name, Object::Reference(font_id));
        } else {
            res_dict.set("Font", dictionary! { res_name => Object::Reference(font_id) });
        }
    }
    Ok(())
}

fn register_page_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    res_name: &str,
    xobj_id: ObjectId,
) -> Result<(), String> {
    let resources_id_opt = doc
        .get_object(page_id)
        .and_then(Object::as_dict)
        .ok()
        .and_then(|d| d.get(b"Resources").ok())
        .and_then(|r| r.as_reference().ok());

    if let Some(res_id) = resources_id_opt {
        if let Ok(res_dict) = doc.get_object_mut(res_id).and_then(Object::as_dict_mut) {
            if let Ok(xd) = res_dict.get_mut(b"XObject").and_then(Object::as_dict_mut) {
                xd.set(res_name, Object::Reference(xobj_id));
            } else {
                res_dict.set("XObject", dictionary! { res_name => Object::Reference(xobj_id) });
            }
            return Ok(());
        }
    }

    let page_dict = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|e| format!("無法更新頁面圖片資源：{e}"))?;
    if let Ok(res_dict) = page_dict.get_mut(b"Resources").and_then(Object::as_dict_mut) {
        if let Ok(xd) = res_dict.get_mut(b"XObject").and_then(Object::as_dict_mut) {
            xd.set(res_name, Object::Reference(xobj_id));
        } else {
            res_dict.set("XObject", dictionary! { res_name => Object::Reference(xobj_id) });
        }
    } else {
        page_dict.set(
            "Resources",
            dictionary! { "XObject" => dictionary! { res_name => Object::Reference(xobj_id) } },
        );
    }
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

fn build_tounicode_cmap(parsed: &ParsedSfnt) -> Vec<u8> {
    // Invert cmap: GID -> Unicode (BMP entries for compact CMap)
    let mut gid_to_uni: BTreeMap<u16, u16> = BTreeMap::new();
    for (&cp, &gid) in &parsed.cmap {
        if cp <= 0xFFFF && gid != 0 {
            gid_to_uni.entry(gid).or_insert(cp as u16);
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

    let entries: Vec<(u16, u16)> = gid_to_uni.into_iter().collect();
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, uni) in chunk {
            out.push_str(&format!("<{gid:04X}> <{uni:04X}>\n"));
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

        out.insert(
            res_name,
            PdfFontMeta {
                base_font,
                is_subset,
                is_embedded,
                is_identity_h,
                to_unicode,
            },
        );
    }
    out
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
}
