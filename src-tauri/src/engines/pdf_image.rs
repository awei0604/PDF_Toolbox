use super::{
    qpdf::QpdfAdapter, CancellationToken, EngineError, EngineStatus, PdfEngineAdapter,
    VersionRequirement,
};
use crate::fs_safe::{cleanup_temp_file, create_temp_pdf_path};
use image::{
    codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ExtendedColorType, GrayImage,
    ImageFormat, RgbImage,
};
use lopdf::{content::Content, Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImageCompressParams {
    pub target_dpi: u32,
    pub jpeg_quality: u8,
}

impl ImageCompressParams {
    pub const fn light() -> Self {
        Self {
            target_dpi: 150,
            jpeg_quality: 85,
        }
    }

    pub const fn standard() -> Self {
        Self {
            target_dpi: 120,
            jpeg_quality: 75,
        }
    }

    pub const fn strong() -> Self {
        Self {
            target_dpi: 72,
            jpeg_quality: 55,
        }
    }

    pub fn custom(dpi: u32, jpeg_quality: u32) -> Self {
        Self {
            target_dpi: dpi.clamp(50, 300),
            jpeg_quality: jpeg_quality.clamp(30, 95) as u8,
        }
    }
}

pub type ImageProgressCallback = Arc<dyn Fn(usize, usize) + Send + Sync>;

#[derive(Clone)]
pub struct NativeImageCompressInput {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub params: ImageCompressParams,
    pub on_progress: Option<ImageProgressCallback>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeImageCompressOutput {
    pub total_images: usize,
    pub recompressed_images: usize,
    pub downsampled_images: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageColorKind {
    Gray,
    Rgb,
    CmykToRgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageFilterKind {
    Dct,
    Deflated,
}

/// Built-in pure-Rust PDF embedded image downsampling & JPEG re-encoding engine (`lopdf` + `image`),
/// paired with `qpdf` for pre-normalization fallback and post-pass object-stream optimization.
pub struct NativePdfImageAdapter {
    resource_dir: Option<PathBuf>,
}

impl NativePdfImageAdapter {
    pub fn new(resource_dir: Option<PathBuf>) -> Self {
        Self { resource_dir }
    }
}

impl PdfEngineAdapter for NativePdfImageAdapter {
    type Input = NativeImageCompressInput;
    type Output = NativeImageCompressOutput;

    fn id(&self) -> &'static str {
        "native-image"
    }

    fn name(&self) -> &'static str {
        "內建圖片壓縮引擎"
    }

    fn min_version(&self) -> VersionRequirement {
        VersionRequirement::new(0, 1, 0)
    }

    fn locate_executable(&self) -> Option<PathBuf> {
        std::env::current_exe().ok()
    }

    async fn inspect(&self) -> EngineStatus {
        EngineStatus {
            id: self.id().to_string(),
            name: self.name().to_string(),
            available: true,
            version: Some("lopdf 0.34 + image 0.25".to_string()),
            executable_path: None,
            license: "MIT / Apache-2.0".to_string(),
            bundled: true,
            note: Some("內建於主程式，支援圖片 DPI 降採樣與 JPEG 重編碼，保留文字與向量圖。".to_string()),
        }
    }

    async fn execute(
        &self,
        input: Self::Input,
        cancel: CancellationToken,
    ) -> Result<Self::Output, EngineError> {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled {
                engine: self.id().to_string(),
            });
        }

        let qpdf = QpdfAdapter::new(self.resource_dir.clone());
        let stage_id = format!("imgstage_{}", uuid::Uuid::new_v4());
        let stage_path = create_temp_pdf_path(&stage_id).map_err(EngineError::InvalidInput)?;

        // Try loading directly; if xref/object-stream quirk trips lopdf, normalize once with qpdf.
        let input_for_load = input.input_path.clone();
        let norm_id = format!("imgnorm_{}", uuid::Uuid::new_v4());
        let norm_path = create_temp_pdf_path(&norm_id).map_err(EngineError::InvalidInput)?;

        let direct_check_path = input_for_load.clone();
        let can_load_direct = tokio::task::spawn_blocking(move || Document::load(&direct_check_path))
            .await
            .map_err(|e| EngineError::SpawnFailed {
                engine: self.id().to_string(),
                reason: e.to_string(),
            })?;

        let (mut doc, used_norm_temp) = match can_load_direct {
            Ok(d) => (d, false),
            Err(_) => {
                if let Some(exe) = qpdf.locate_executable() {
                    let mut cmd = tokio::process::Command::new(exe);
                    cmd.args([
                        OsString::from("--object-streams=disable"),
                        input_for_load.into_os_string(),
                        norm_path.clone().into_os_string(),
                    ])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped());

                    #[cfg(windows)]
                    {
                        cmd.creation_flags(0x0800_0000);
                    }

                    let out = cmd.output().await.map_err(|e| EngineError::SpawnFailed {
                        engine: "qpdf".to_string(),
                        reason: e.to_string(),
                    })?;

                    if !matches!(out.status.code(), Some(0) | Some(3)) {
                        cleanup_temp_file(&norm_path);
                        return Err(EngineError::ExecutionFailed {
                            engine: self.id().to_string(),
                            code: out.status.code(),
                            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
                        });
                    }

                    let norm_clone = norm_path.clone();
                    let loaded = tokio::task::spawn_blocking(move || Document::load(&norm_clone))
                        .await
                        .map_err(|e| EngineError::SpawnFailed {
                            engine: self.id().to_string(),
                            reason: e.to_string(),
                        })?
                        .map_err(|e| {
                            cleanup_temp_file(&norm_path);
                            EngineError::ExecutionFailed {
                                engine: self.id().to_string(),
                                code: None,
                                stderr: format!("無法解析 PDF 結構：{e}"),
                            }
                        })?;
                    (loaded, true)
                } else {
                    return Err(EngineError::NotFound {
                        engine: "qpdf".to_string(),
                    });
                }
            }
        };

        let cancel_for_worker = cancel.clone();
        let stage_for_worker = stage_path.clone();
        let params = input.params;
        let progress_cb = input.on_progress.clone();
        let engine_id = self.id().to_string();

        let stats_res = tokio::task::spawn_blocking(move || {
            let res = rewrite_document_images(
                &mut doc,
                params,
                &cancel_for_worker,
                progress_cb.as_ref(),
            )?;
            if cancel_for_worker.is_cancelled() {
                return Err(EngineError::Cancelled {
                    engine: engine_id.clone(),
                });
            }
            doc.save(&stage_for_worker).map_err(|e| EngineError::ExecutionFailed {
                engine: engine_id,
                code: None,
                stderr: format!("寫入重編碼暫存檔失敗：{e}"),
            })?;
            // Drop `doc` explicitly inside worker before qpdf runs so large buffers are freed immediately.
            drop(doc);
            Ok(res)
        })
        .await
        .map_err(|e| EngineError::SpawnFailed {
            engine: self.id().to_string(),
            reason: e.to_string(),
        })?;

        if used_norm_temp {
            cleanup_temp_file(&norm_path);
        }

        let stats = match stats_res {
            Ok(s) => s,
            Err(err) => {
                cleanup_temp_file(&stage_path);
                return Err(err);
            }
        };

        // Final qpdf pass rebuilds compact object streams and clean xref table.
        let qpdf_res = qpdf
            .execute(
                super::qpdf::QpdfInput::OptimizeStructure {
                    input_path: stage_path.clone(),
                    output_path: input.output_path,
                },
                cancel,
            )
            .await;

        cleanup_temp_file(&stage_path);
        qpdf_res?;

        Ok(stats)
    }
}

fn rewrite_document_images(
    doc: &mut Document,
    params: ImageCompressParams,
    cancel: &CancellationToken,
    progress_cb: Option<&ImageProgressCallback>,
) -> Result<NativeImageCompressOutput, EngineError> {
    let protected_masks = collect_mask_object_ids(doc);
    let rendered_inches = scan_image_rendered_inches(doc);

    // Pre-resolve ColorSpace kinds while we have immutable access to `doc`.
    let candidate_ids: Vec<(ObjectId, ImageColorKind, ImageFilterKind)> = doc
        .objects
        .iter()
        .filter_map(|(&obj_id, obj)| {
            if protected_masks.contains(&obj_id) {
                return None;
            }
            let stream = obj.as_stream().ok()?;
            classify_candidate_image(doc, &stream.dict).map(|(ck, fk)| (obj_id, ck, fk))
        })
        .collect();

    let total_images = candidate_ids.len();
    let mut recompressed_images = 0usize;
    let mut downsampled_images = 0usize;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    for (idx, (obj_id, color_kind, filter_kind)) in candidate_ids.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(EngineError::Cancelled {
                engine: "native-image".to_string(),
            });
        }

        if let Some(cb) = progress_cb {
            let now = Instant::now();
            if idx == 0 || idx + 1 == total_images || now.duration_since(last_emit) >= Duration::from_millis(120) {
                cb(idx + 1, total_images);
                last_emit = now;
            }
        }

        let phys_inches = rendered_inches
            .get(&obj_id)
            .copied()
            .unwrap_or((8.27, 11.69));

        if let Some(Object::Stream(ref mut stream)) = doc.objects.get_mut(&obj_id) {
            if let Some(was_downsampled) =
                try_recompress_single_stream(stream, color_kind, filter_kind, phys_inches, params)
            {
                recompressed_images += 1;
                if was_downsampled {
                    downsampled_images += 1;
                }
            }
        }
    }

    Ok(NativeImageCompressOutput {
        total_images,
        recompressed_images,
        downsampled_images,
    })
}

fn collect_mask_object_ids(doc: &Document) -> HashSet<ObjectId> {
    let mut masks = HashSet::new();
    for obj in doc.objects.values() {
        if let Ok(stream) = obj.as_stream() {
            if let Ok(id) = stream.dict.get(b"SMask").and_then(Object::as_reference) {
                masks.insert(id);
            }
            if let Ok(id) = stream.dict.get(b"Mask").and_then(Object::as_reference) {
                masks.insert(id);
            }
        }
    }
    masks
}

fn classify_candidate_image(
    doc: &Document,
    dict: &Dictionary,
) -> Option<(ImageColorKind, ImageFilterKind)> {
    let subtype = dict.get(b"Subtype").and_then(Object::as_name_str).ok()?;
    if subtype != "Image" {
        return None;
    }

    if dict
        .get(b"ImageMask")
        .and_then(Object::as_bool)
        .unwrap_or(false)
    {
        return None;
    }

    let width = dict.get(b"Width").and_then(Object::as_i64).ok()?;
    let height = dict.get(b"Height").and_then(Object::as_i64).ok()?;
    if width <= 8 || height <= 8 {
        return None;
    }

    let filter_kind = extract_single_filter(doc, dict)?;

    let bpc = dict
        .get(b"BitsPerComponent")
        .and_then(Object::as_i64)
        .unwrap_or(8);
    if bpc != 8 {
        return None;
    }

    let color_obj = dict.get(b"ColorSpace").ok()?;
    let color_kind = resolve_color_kind(doc, color_obj, filter_kind)?;

    Some((color_kind, filter_kind))
}

fn extract_single_filter(doc: &Document, dict: &Dictionary) -> Option<ImageFilterKind> {
    let raw = dict.get(b"Filter").ok()?;
    let resolved = match raw {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };

    let filter_name = match resolved {
        Object::Name(n) => std::str::from_utf8(n).ok()?,
        Object::Array(arr) if arr.len() == 1 => arr[0].as_name_str().ok()?,
        _ => return None,
    };

    match filter_name {
        "DCTDecode" => Some(ImageFilterKind::Dct),
        "FlateDecode" | "LZWDecode" => Some(ImageFilterKind::Deflated),
        _ => None,
    }
}

fn resolve_color_kind(
    doc: &Document,
    obj: &Object,
    filter_kind: ImageFilterKind,
) -> Option<ImageColorKind> {
    let resolved = match obj {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };

    match resolved {
        Object::Name(name) => match name.as_slice() {
            b"DeviceGray" | b"CalGray" => Some(ImageColorKind::Gray),
            b"DeviceRGB" | b"CalRGB" => Some(ImageColorKind::Rgb),
            b"DeviceCMYK" if filter_kind == ImageFilterKind::Dct => Some(ImageColorKind::CmykToRgb),
            _ => None,
        },
        Object::Array(arr) if !arr.is_empty() => {
            let cs_type = match &arr[0] {
                Object::Reference(id) => doc.get_object(*id).ok()?.as_name_str().ok()?,
                other => other.as_name_str().ok()?,
            };
            match cs_type {
                "CalGray" => Some(ImageColorKind::Gray),
                "CalRGB" => Some(ImageColorKind::Rgb),
                "ICCBased" if arr.len() >= 2 => {
                    let profile_stream = match &arr[1] {
                        Object::Reference(id) => doc.get_object(*id).ok()?.as_stream().ok()?,
                        Object::Stream(s) => s,
                        _ => return None,
                    };
                    let n = profile_stream.dict.get(b"N").and_then(Object::as_i64).ok()?;
                    match n {
                        1 => Some(ImageColorKind::Gray),
                        3 => Some(ImageColorKind::Rgb),
                        4 if filter_kind == ImageFilterKind::Dct => Some(ImageColorKind::CmykToRgb),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn try_recompress_single_stream(
    stream: &mut Stream,
    color_kind: ImageColorKind,
    filter_kind: ImageFilterKind,
    phys_inches: (f64, f64),
    params: ImageCompressParams,
) -> Option<bool> {
    let orig_w = stream.dict.get(b"Width").and_then(Object::as_i64).ok()? as u32;
    let orig_h = stream.dict.get(b"Height").and_then(Object::as_i64).ok()? as u32;
    if orig_w == 0 || orig_h == 0 {
        return None;
    }

    let old_compressed_len = stream.content.len();
    if old_compressed_len < 1024 {
        return None;
    }

    let dyn_img: DynamicImage = match filter_kind {
        ImageFilterKind::Dct => {
            image::load_from_memory_with_format(&stream.content, ImageFormat::Jpeg).ok()?
        }
        ImageFilterKind::Deflated => {
            // Temporarily clear `/Subtype /Image` so lopdf runs its full zlib/LZW + PNG Predictor decoder.
            let saved_subtype = stream.dict.remove(b"Subtype");
            let decompressed_res = stream.decompressed_content();
            if let Some(sub) = saved_subtype {
                stream.dict.set("Subtype", sub);
            }
            let raw_pixels = decompressed_res.ok()?;

            match color_kind {
                ImageColorKind::Gray => {
                    let expected = (orig_w as usize).checked_mul(orig_h as usize)?;
                    if raw_pixels.len() != expected {
                        return None;
                    }
                    DynamicImage::ImageLuma8(GrayImage::from_raw(orig_w, orig_h, raw_pixels)?)
                }
                ImageColorKind::Rgb => {
                    let expected = (orig_w as usize)
                        .checked_mul(orig_h as usize)?
                        .checked_mul(3)?;
                    if raw_pixels.len() != expected {
                        return None;
                    }
                    DynamicImage::ImageRgb8(RgbImage::from_raw(orig_w, orig_h, raw_pixels)?)
                }
                ImageColorKind::CmykToRgb => return None,
            }
        }
    };

    let w_in = phys_inches.0.max(0.25);
    let h_in = phys_inches.1.max(0.25);
    let current_dpi = ((orig_w as f64) / w_in).max((orig_h as f64) / h_in);
    let threshold_dpi = (params.target_dpi as f64) * 1.08;

    let (final_img, was_downsampled) = if current_dpi > threshold_dpi {
        let scale = ((params.target_dpi as f64) / current_dpi).clamp(0.04, 1.0);
        let new_w = ((orig_w as f64 * scale).round() as u32).max(1);
        let new_h = ((orig_h as f64 * scale).round() as u32).max(1);
        if new_w < orig_w || new_h < orig_h {
            (
                dyn_img.resize_exact(new_w, new_h, FilterType::CatmullRom),
                true,
            )
        } else {
            (dyn_img, false)
        }
    } else {
        (dyn_img, false)
    };

    let final_w = final_img.width();
    let final_h = final_img.height();

    let mut jpeg_buf = Vec::with_capacity(old_compressed_len / 2);
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg_buf, params.jpeg_quality);

    let encode_ok = match color_kind {
        ImageColorKind::Gray => {
            let gray = final_img.into_luma8();
            encoder
                .encode(gray.as_raw(), final_w, final_h, ExtendedColorType::L8)
                .is_ok()
        }
        ImageColorKind::Rgb | ImageColorKind::CmykToRgb => {
            let rgb = final_img.into_rgb8();
            encoder
                .encode(rgb.as_raw(), final_w, final_h, ExtendedColorType::Rgb8)
                .is_ok()
        }
    };

    if !encode_ok || jpeg_buf.is_empty() || jpeg_buf.len() >= old_compressed_len {
        return None;
    }

    stream.set_content(jpeg_buf);
    stream
        .dict
        .set("Filter", Object::Name(b"DCTDecode".to_vec()));
    stream.dict.remove(b"DecodeParms");
    stream.dict.set("Width", Object::Integer(final_w as i64));
    stream.dict.set("Height", Object::Integer(final_h as i64));
    stream.dict.set("BitsPerComponent", Object::Integer(8));

    if color_kind == ImageColorKind::CmykToRgb {
        stream
            .dict
            .set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        stream.dict.remove(b"Decode");
    }

    Some(was_downsampled)
}

/* Physical rendered dimensions scanner (`cm` + `Do` CTM tracking) */

type Matrix2D = [f64; 6];

fn multiply_matrix(m1: Matrix2D, m2: Matrix2D) -> Matrix2D {
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

fn obj_as_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Real(r) => Some(*r as f64),
        Object::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn scan_image_rendered_inches(doc: &Document) -> HashMap<ObjectId, (f64, f64)> {
    let mut exact_inches: HashMap<ObjectId, (f64, f64)> = HashMap::new();
    let mut fallback_page_inches: HashMap<ObjectId, (f64, f64)> = HashMap::new();

    for &page_id in doc.get_pages().values() {
        let page_inches = resolve_page_mediabox_inches(doc, page_id).unwrap_or((8.27, 11.69));
        let xobjects = collect_page_xobjects(doc, page_id);

        for &xobj_id in xobjects.values() {
            let entry = fallback_page_inches.entry(xobj_id).or_insert((0.0, 0.0));
            entry.0 = entry.0.max(page_inches.0);
            entry.1 = entry.1.max(page_inches.1);
        }

        if let Ok(content_bytes) = doc.get_page_content(page_id) {
            walk_content_stream(
                doc,
                &content_bytes,
                &xobjects,
                [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                0,
                &mut exact_inches,
            );
        }
    }

    for (obj_id, fb) in fallback_page_inches {
        exact_inches.entry(obj_id).or_insert(fb);
    }

    exact_inches
}

fn walk_content_stream(
    doc: &Document,
    content_bytes: &[u8],
    xobjects: &HashMap<Vec<u8>, ObjectId>,
    initial_ctm: Matrix2D,
    depth: u8,
    exact_inches: &mut HashMap<ObjectId, (f64, f64)>,
) {
    if depth > 4 {
        return;
    }
    let Ok(content) = Content::decode(content_bytes) else {
        return;
    };

    let mut ctm = initial_ctm;
    let mut stack: Vec<Matrix2D> = Vec::new();

    for op in &content.operations {
        match op.operator.as_str() {
            "q" => stack.push(ctm),
            "Q" => {
                if let Some(prev) = stack.pop() {
                    ctm = prev;
                }
            }
            "cm" if op.operands.len() == 6 => {
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    obj_as_f64(&op.operands[0]),
                    obj_as_f64(&op.operands[1]),
                    obj_as_f64(&op.operands[2]),
                    obj_as_f64(&op.operands[3]),
                    obj_as_f64(&op.operands[4]),
                    obj_as_f64(&op.operands[5]),
                ) {
                    ctm = multiply_matrix([a, b, c, d, e, f], ctm);
                }
            }
            "Do" if op.operands.len() == 1 => {
                if let Ok(name) = op.operands[0].as_name() {
                    if let Some(&target_id) = xobjects.get(name) {
                        if let Ok(stream) = doc.get_object(target_id).and_then(Object::as_stream) {
                            let subtype = stream
                                .dict
                                .get(b"Subtype")
                                .and_then(Object::as_name_str)
                                .unwrap_or("");
                            if subtype == "Image" {
                                let w_in = (ctm[0].hypot(ctm[1]) / 72.0).abs();
                                let h_in = (ctm[2].hypot(ctm[3]) / 72.0).abs();
                                if w_in > 0.01 && h_in > 0.01 {
                                    let entry = exact_inches.entry(target_id).or_insert((0.0, 0.0));
                                    entry.0 = entry.0.max(w_in);
                                    entry.1 = entry.1.max(h_in);
                                }
                            } else if subtype == "Form" {
                                let form_matrix = extract_form_matrix(&stream.dict);
                                let next_ctm = multiply_matrix(form_matrix, ctm);
                                let form_xobjs = extract_resources_xobjects(doc, &stream.dict)
                                    .unwrap_or_else(|| xobjects.clone());
                                if let Ok(form_bytes) = stream.decompressed_content() {
                                    walk_content_stream(
                                        doc,
                                        &form_bytes,
                                        &form_xobjs,
                                        next_ctm,
                                        depth + 1,
                                        exact_inches,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_form_matrix(dict: &Dictionary) -> Matrix2D {
    let Ok(arr) = dict.get(b"Matrix").and_then(Object::as_array) else {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    };
    if arr.len() != 6 {
        return [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    }
    match (
        obj_as_f64(&arr[0]),
        obj_as_f64(&arr[1]),
        obj_as_f64(&arr[2]),
        obj_as_f64(&arr[3]),
        obj_as_f64(&arr[4]),
        obj_as_f64(&arr[5]),
    ) {
        (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) => [a, b, c, d, e, f],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

fn resolve_page_mediabox_inches(doc: &Document, mut node_id: ObjectId) -> Option<(f64, f64)> {
    for _ in 0..8 {
        let dict = doc.get_object(node_id).and_then(Object::as_dict).ok()?;
        if let Ok(mb_obj) = dict.get(b"MediaBox") {
            let arr = match mb_obj {
                Object::Reference(id) => doc.get_object(*id).ok()?.as_array().ok()?,
                other => other.as_array().ok()?,
            };
            if arr.len() == 4 {
                let x0 = obj_as_f64(&arr[0])?;
                let y0 = obj_as_f64(&arr[1])?;
                let x1 = obj_as_f64(&arr[2])?;
                let y1 = obj_as_f64(&arr[3])?;
                let w = ((x1 - x0).abs() / 72.0).max(0.5);
                let h = ((y1 - y0).abs() / 72.0).max(0.5);
                return Some((w, h));
            }
        }
        match dict.get(b"Parent").and_then(Object::as_reference) {
            Ok(parent_id) => node_id = parent_id,
            Err(_) => break,
        }
    }
    None
}

fn collect_page_xobjects(doc: &Document, mut node_id: ObjectId) -> HashMap<Vec<u8>, ObjectId> {
    for _ in 0..8 {
        let Ok(dict) = doc.get_object(node_id).and_then(Object::as_dict) else {
            break;
        };
        if let Some(map) = extract_resources_xobjects(doc, dict) {
            return map;
        }
        match dict.get(b"Parent").and_then(Object::as_reference) {
            Ok(parent_id) => node_id = parent_id,
            Err(_) => break,
        }
    }
    HashMap::new()
}

fn extract_resources_xobjects(
    doc: &Document,
    owner_dict: &Dictionary,
) -> Option<HashMap<Vec<u8>, ObjectId>> {
    let res_obj = owner_dict.get(b"Resources").ok()?;
    let res_dict = match res_obj {
        Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok()?,
        other => other.as_dict().ok()?,
    };
    let xobj_entry = res_dict.get(b"XObject").ok()?;
    let xobj_dict = match xobj_entry {
        Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok()?,
        other => other.as_dict().ok()?,
    };

    let mut map = HashMap::new();
    for (name, val) in xobj_dict.iter() {
        if let Ok(target_id) = val.as_reference() {
            map.insert(name.clone(), target_id);
        }
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::qpdf::QpdfInput;
    use crate::fs_safe::app_temp_dir;
    use lopdf::dictionary;
    use std::path::Path;

    /// Generates a real A4 PDF (`595 x 842 pt`) containing a high-resolution `1800 x 2400`
    /// RGB JPEG XObject (~217 DPI) encoded at high quality (Q96).
    fn create_high_res_image_pdf(path: &Path) {
        let width = 1800u32;
        let height = 2400u32;
        let mut img = RgbImage::new(width, height);
        for y in 0..height {
            for x in 0..width {
                let r = ((x * 255) / width) as u8;
                let g = ((y * 255) / height) as u8;
                let b = (((x ^ y) * 17) & 0xff) as u8;
                img.put_pixel(x, y, image::Rgb([r, g, b]));
            }
        }

        let mut jpeg_bytes = Vec::new();
        let mut enc = JpegEncoder::new_with_quality(&mut jpeg_bytes, 96);
        enc.encode(img.as_raw(), width, height, ExtendedColorType::Rgb8)
            .unwrap();

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();

        let img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => width as i64,
                "Height" => height as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            jpeg_bytes,
        );
        let img_id = doc.add_object(img_stream);

        let content_stream = Stream::new(
            dictionary! {},
            b"q 595 0 0 842 0 0 cm /Im0 Do Q".to_vec(),
        );
        let content_id = doc.add_object(content_stream);

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {
                "XObject" => dictionary! {
                    "Im0" => img_id,
                }
            },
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
    async fn downsamples_high_dpi_embedded_images_with_progressive_mode_savings() {
        let dir = app_temp_dir()
            .unwrap()
            .join(format!("native_img_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let src = dir.join("高解析圖片.pdf");
        create_high_res_image_pdf(&src);
        let orig_size = std::fs::metadata(&src).unwrap().len();

        let adapter = NativePdfImageAdapter::new(None);
        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        let out_light = dir.join("out_light.pdf");
        let stats_light = adapter
            .execute(
                NativeImageCompressInput {
                    input_path: src.clone(),
                    output_path: out_light.clone(),
                    params: ImageCompressParams::light(),
                    on_progress: None,
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        assert_eq!(stats_light.downsampled_images, 1);

        let out_std = dir.join("out_std.pdf");
        let stats_std = adapter
            .execute(
                NativeImageCompressInput {
                    input_path: src.clone(),
                    output_path: out_std.clone(),
                    params: ImageCompressParams::standard(),
                    on_progress: None,
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        assert_eq!(stats_std.downsampled_images, 1);

        let out_strong = dir.join("out_strong.pdf");
        let stats_strong = adapter
            .execute(
                NativeImageCompressInput {
                    input_path: src.clone(),
                    output_path: out_strong.clone(),
                    params: ImageCompressParams::strong(),
                    on_progress: None,
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        assert_eq!(stats_strong.downsampled_images, 1);

        let light_size = std::fs::metadata(&out_light).unwrap().len();
        let std_size = std::fs::metadata(&out_std).unwrap().len();
        let strong_size = std::fs::metadata(&out_strong).unwrap().len();

        assert!(
            strong_size < std_size && std_size < light_size && light_size < orig_size,
            "expected progressive savings: strong({strong_size}) < std({std_size}) < light({light_size}) < orig({orig_size})"
        );

        // Verify outputs are spec-valid PDFs according to qpdf --check.
        for out in [&out_light, &out_std, &out_strong] {
            qpdf.execute(
                QpdfInput::Check {
                    input_path: out.clone(),
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
