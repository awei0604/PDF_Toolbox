//! Reading and writing editable PDF properties (Info dictionary, catalog, viewer preferences).
//!
//! The qpdf JSON dump (`--json=2`) is the single source of truth: current values are read from
//! it and edits are written back with `qpdf --update-from-json`, which keeps every other object
//! (including encryption) untouched. Dictionaries are replaced as a whole, so each patch starts
//! from the dumped dictionary and only changes the managed keys.

use super::security::{dict_of, json_text, parse_encryption, read_pdf_info, PdfInfoResult};
use crate::engines::{
    qpdf::{QpdfAdapter, QpdfInput, Secret},
    CancellationToken, EngineError, PdfEngineAdapter,
};
use crate::fs_safe::{
    cleanup_temp_file, create_temp_file_with_ext, create_temp_pdf_path, replace_file_with_temp,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

const INFO_TITLE: &str = "/Title";
const INFO_AUTHOR: &str = "/Author";
const INFO_SUBJECT: &str = "/Subject";
const INFO_KEYWORDS: &str = "/Keywords";
const INFO_CREATOR: &str = "/Creator";
const INFO_PRODUCER: &str = "/Producer";
const INFO_COPYRIGHT: &str = "/Copyright";
const INFO_CREATED: &str = "/CreationDate";
const INFO_MODIFIED: &str = "/ModDate";

/// Info keys that have their own form field (never shown as custom properties).
const MANAGED_INFO_KEYS: [&str; 9] = [
    INFO_TITLE,
    INFO_AUTHOR,
    INFO_SUBJECT,
    INFO_KEYWORDS,
    INFO_CREATOR,
    INFO_PRODUCER,
    INFO_COPYRIGHT,
    INFO_CREATED,
    INFO_MODIFIED,
];

const MAX_TEXT_CHARS: usize = 8192;
const MAX_CUSTOM_KEY_CHARS: usize = 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DateValue {
    /// `YYYY-MM-DDTHH:mm:ss` (local wall-clock time, as a datetime-local input expects).
    pub local: String,
    /// `""` (unknown), `Z`, or `+HH:MM` / `-HH:MM`.
    pub tz: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProperty {
    pub key: String,
    pub value: String,
}

/// Current values of the editable fields that are not already part of `PdfInfoResult`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditableMetadata {
    pub keywords: String,
    pub copyright: String,
    pub creation_date: Option<DateValue>,
    pub mod_date: Option<DateValue>,
    /// `default`, `singlePage`, `oneColumn`, `twoColumnLeft`, `twoPageLeft` or `custom` (left untouched).
    pub page_layout: String,
    /// `useNone`, `useOutlines`, `useThumbs` or `custom` (left untouched).
    pub page_mode: String,
    /// `default`, `fitPage`, `fitWidth`, `actual` or `custom` (left untouched).
    pub zoom: String,
    pub display_doc_title: bool,
    pub lang: String,
    /// `default`, `l2r` or `r2l`.
    pub direction: String,
    pub custom: Vec<CustomProperty>,
    /// Info keys that exist but cannot be edited here (binary values, `/Trapped`, ...).
    pub reserved_keys: Vec<String>,
    /// A separate XMP packet exists; it is not rewritten, so other tools may show its older values.
    pub has_xmp: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataEdit {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub creator: String,
    pub producer: String,
    pub copyright: String,
    /// `None` keeps the stored value.
    pub creation_date: Option<DateValue>,
    /// `None` keeps the stored value.
    pub mod_date: Option<DateValue>,
    pub page_layout: String,
    pub page_mode: String,
    pub zoom: String,
    pub display_doc_title: bool,
    pub lang: String,
    pub direction: String,
    pub custom: Vec<CustomProperty>,
}

// ---------------------------------------------------------------------------
// Dates
// ---------------------------------------------------------------------------

/// Parses `D:YYYYMMDDHHmmSS+08'00'` into a picker-friendly value.
pub(crate) fn parse_pdf_date(raw: &str) -> Option<DateValue> {
    let body = raw.strip_prefix("D:").unwrap_or(raw);
    let digit_count = body.chars().take_while(char::is_ascii_digit).count();
    if digit_count < 4 {
        return None;
    }
    let digits = &body[..digit_count];
    let part = |from: usize, len: usize, default: &str| -> String {
        if digits.len() >= from + len {
            digits[from..from + len].to_string()
        } else {
            default.to_string()
        }
    };
    let local = format!(
        "{}-{}-{}T{}:{}:{}",
        &digits[..4],
        part(4, 2, "01"),
        part(6, 2, "01"),
        part(8, 2, "00"),
        part(10, 2, "00"),
        part(12, 2, "00")
    );

    let rest = &body[digit_count..];
    let tz = if rest.starts_with('Z') {
        "Z".to_string()
    } else if let Some(sign) = rest.chars().next().filter(|c| *c == '+' || *c == '-') {
        let nums: String = rest.chars().skip(1).filter(char::is_ascii_digit).collect();
        if nums.len() >= 2 {
            let mm = if nums.len() >= 4 { &nums[2..4] } else { "00" };
            format!("{sign}{}:{mm}", &nums[..2])
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    Some(DateValue { local, tz })
}

/// Builds a PDF date string from a picker value; rejects malformed input.
pub(crate) fn format_pdf_date_value(value: &DateValue) -> Result<String, String> {
    let bad = || format!("日期格式不正確：{}", value.local);
    let local = value.local.trim();
    let (date, time) = local.split_once('T').ok_or_else(bad)?;
    let d: Vec<&str> = date.split('-').collect();
    let t: Vec<&str> = time.split(':').collect();
    if d.len() != 3 || !(2..=3).contains(&t.len()) {
        return Err(bad());
    }
    let nums: Vec<u32> = d
        .iter()
        .chain(t.iter())
        .map(|p| p.parse::<u32>().map_err(|_| bad()))
        .collect::<Result<_, _>>()?;
    let (year, month, day, hour, minute) = (nums[0], nums[1], nums[2], nums[3], nums[4]);
    let second = nums.get(5).copied().unwrap_or(0);
    if d[0].len() != 4
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(bad());
    }

    let mut out = format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}");
    let tz = value.tz.trim();
    if tz == "Z" {
        out.push('Z');
    } else if !tz.is_empty() {
        let b = tz.as_bytes();
        let ok = tz.len() == 6
            && (b[0] == b'+' || b[0] == b'-')
            && b[3] == b':'
            && tz[1..3].chars().all(|c| c.is_ascii_digit())
            && tz[4..6].chars().all(|c| c.is_ascii_digit());
        if !ok {
            return Err(format!("時區格式不正確：{tz}"));
        }
        out.push_str(&format!("{}{}'{}'", &tz[..1], &tz[1..3], &tz[4..6]));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

fn name_of(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| s.starts_with('/'))
}

struct Locations<'a> {
    objects: &'a Value,
    catalog: Option<&'a Map<String, Value>>,
    info: Option<&'a Map<String, Value>>,
}

fn locate<'a>(root: &'a Value) -> Locations<'a> {
    let objects = &root["qpdf"][1];
    let trailer = &objects["trailer"]["value"];
    let catalog = trailer["/Root"]
        .as_str()
        .and_then(|r| dict_of(objects, r))
        .and_then(Value::as_object);
    let info = match &trailer["/Info"] {
        Value::String(r) => dict_of(objects, r).and_then(Value::as_object),
        Value::Object(o) => Some(o),
        _ => None,
    };
    Locations {
        objects,
        catalog,
        info,
    }
}

fn viewer_prefs<'a>(loc: &Locations<'a>) -> Option<&'a Map<String, Value>> {
    match loc.catalog?.get("/ViewerPreferences")? {
        Value::Object(o) => Some(o),
        Value::String(r) => dict_of(loc.objects, r).and_then(Value::as_object),
        _ => None,
    }
}

fn read_zoom(catalog: Option<&Map<String, Value>>) -> String {
    let Some(action) = catalog.and_then(|c| c.get("/OpenAction")) else {
        return "default".to_string();
    };
    let Some(arr) = action.as_array() else {
        return "custom".to_string();
    };
    match arr.get(1).and_then(name_of) {
        Some("/Fit") => "fitPage".to_string(),
        Some("/FitH") => "fitWidth".to_string(),
        Some("/XYZ") => match arr.get(4) {
            None | Some(Value::Null) => "default".to_string(),
            Some(z) if z.as_f64() == Some(0.0) => "default".to_string(),
            Some(z) if z.as_f64() == Some(1.0) => "actual".to_string(),
            _ => "custom".to_string(),
        },
        _ => "custom".to_string(),
    }
}

pub(crate) fn read_editable(root: &Value) -> EditableMetadata {
    let loc = locate(root);
    let info_text = |key: &str| {
        loc.info
            .and_then(|i| i.get(key))
            .and_then(json_text)
            .unwrap_or_default()
    };
    let info_date = |key: &str| {
        loc.info
            .and_then(|i| i.get(key))
            .and_then(json_text)
            .and_then(|raw| parse_pdf_date(&raw))
    };

    let mut custom = Vec::new();
    let mut reserved_keys = Vec::new();
    if let Some(info) = loc.info {
        for (key, value) in info {
            if MANAGED_INFO_KEYS.contains(&key.as_str()) {
                continue;
            }
            let clean_key = key.trim_start_matches('/').to_string();
            match value.as_str().and_then(|s| s.strip_prefix("u:")) {
                Some(text) => custom.push(CustomProperty {
                    key: clean_key,
                    value: text.trim().to_string(),
                }),
                None => reserved_keys.push(clean_key),
            }
        }
    }

    let page_layout = match loc.catalog.and_then(|c| c.get("/PageLayout")) {
        None => "default",
        Some(v) => match name_of(v) {
            Some("/SinglePage") => "singlePage",
            Some("/OneColumn") => "oneColumn",
            Some("/TwoColumnLeft") => "twoColumnLeft",
            Some("/TwoPageLeft") => "twoPageLeft",
            Some("/NoLayout") | None => "default",
            _ => "custom",
        },
    };
    let page_mode = match loc.catalog.and_then(|c| c.get("/PageMode")) {
        None => "useNone",
        Some(v) => match name_of(v) {
            Some("/UseNone") => "useNone",
            Some("/UseOutlines") => "useOutlines",
            Some("/UseThumbs") => "useThumbs",
            _ => "custom",
        },
    };
    let prefs = viewer_prefs(&loc);
    let direction = match prefs.and_then(|p| p.get("/Direction")).and_then(name_of) {
        Some("/R2L") => "r2l",
        Some("/L2R") => "l2r",
        _ => "default",
    };

    EditableMetadata {
        keywords: info_text(INFO_KEYWORDS),
        copyright: info_text(INFO_COPYRIGHT),
        creation_date: info_date(INFO_CREATED),
        mod_date: info_date(INFO_MODIFIED),
        page_layout: page_layout.to_string(),
        page_mode: page_mode.to_string(),
        zoom: read_zoom(loc.catalog),
        display_doc_title: prefs
            .and_then(|p| p.get("/DisplayDocTitle"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        lang: loc
            .catalog
            .and_then(|c| c.get("/Lang"))
            .and_then(json_text)
            .unwrap_or_default(),
        direction: direction.to_string(),
        custom,
        reserved_keys,
        has_xmp: loc.catalog.is_some_and(|c| c.contains_key("/Metadata")),
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn set_text(dict: &mut Map<String, Value>, key: &str, text: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.chars().count() > MAX_TEXT_CHARS {
        return Err(format!(
            "「{}」內容過長（上限 {MAX_TEXT_CHARS} 字元）。",
            key.trim_start_matches('/')
        ));
    }
    if trimmed.is_empty() {
        dict.remove(key);
    } else {
        dict.insert(key.to_string(), Value::String(format!("u:{trimmed}")));
    }
    Ok(())
}

fn validate_custom_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("自訂欄位名稱不可為空白。".to_string());
    }
    if key.chars().count() > MAX_CUSTOM_KEY_CHARS {
        return Err(format!("自訂欄位名稱「{key}」過長（上限 {MAX_CUSTOM_KEY_CHARS} 字元）。"));
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(format!(
            "自訂欄位名稱「{key}」只能使用英文字母、數字、底線、連字號與句點。"
        ));
    }
    Ok(())
}

fn is_valid_lang(lang: &str) -> bool {
    let mut parts = lang.split('-');
    let primary_ok = parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic()));
    primary_ok
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn layout_name(key: &str) -> Result<Option<&'static str>, String> {
    Ok(match key {
        "default" => None,
        "singlePage" => Some("/SinglePage"),
        "oneColumn" => Some("/OneColumn"),
        "twoColumnLeft" => Some("/TwoColumnLeft"),
        "twoPageLeft" => Some("/TwoPageLeft"),
        other => return Err(format!("不支援的頁面版面：{other}")),
    })
}

/// Builds the `--update-from-json` document for `edit` from a full qpdf JSON dump.
pub(crate) fn build_update_json(root: &Value, edit: &MetadataEdit) -> Result<Value, String> {
    let objects = &root["qpdf"][1];
    let max_id = root["qpdf"][0]["maxobjectid"].as_u64().unwrap_or(0);
    let next_id = max_id + 1;

    let mut trailer = objects["trailer"]["value"]
        .as_object()
        .cloned()
        .ok_or("無法讀取文件結構（trailer）。")?;
    let root_ref = trailer
        .get("/Root")
        .and_then(Value::as_str)
        .ok_or("無法讀取文件目錄（Root）。")?
        .to_string();
    let mut catalog = dict_of(objects, &root_ref)
        .and_then(Value::as_object)
        .cloned()
        .ok_or("無法讀取文件目錄（Catalog）。")?;

    let mut patch = Map::new();
    let mut trailer_changed = false;

    // ----- Info dictionary -----
    let (mut info, info_ref, info_is_new) = match trailer.get("/Info") {
        Some(Value::String(r)) => (
            dict_of(objects, r)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            Some(r.clone()),
            false,
        ),
        Some(Value::Object(o)) => (o.clone(), None, false),
        _ => {
            let r = format!("{next_id} 0 R");
            (Map::new(), Some(r), true)
        }
    };

    set_text(&mut info, INFO_TITLE, &edit.title)?;
    set_text(&mut info, INFO_AUTHOR, &edit.author)?;
    set_text(&mut info, INFO_SUBJECT, &edit.subject)?;
    set_text(&mut info, INFO_KEYWORDS, &edit.keywords)?;
    set_text(&mut info, INFO_CREATOR, &edit.creator)?;
    set_text(&mut info, INFO_PRODUCER, &edit.producer)?;
    set_text(&mut info, INFO_COPYRIGHT, &edit.copyright)?;
    if let Some(d) = &edit.creation_date {
        info.insert(
            INFO_CREATED.to_string(),
            Value::String(format!("u:{}", format_pdf_date_value(d)?)),
        );
    }
    if let Some(d) = &edit.mod_date {
        info.insert(
            INFO_MODIFIED.to_string(),
            Value::String(format!("u:{}", format_pdf_date_value(d)?)),
        );
    }

    // Custom properties: only text (`u:`) entries are managed; everything else is preserved.
    let editable_existing: Vec<String> = info
        .iter()
        .filter(|(k, v)| {
            !MANAGED_INFO_KEYS.contains(&k.as_str())
                && v.as_str().is_some_and(|s| s.starts_with("u:"))
        })
        .map(|(k, _)| k.clone())
        .collect();
    for key in &editable_existing {
        info.remove(key);
    }
    let mut seen: Vec<String> = Vec::new();
    for prop in &edit.custom {
        let key = prop.key.trim();
        validate_custom_key(key)?;
        let lowered = key.to_ascii_lowercase();
        let pdf_key = format!("/{key}");
        if MANAGED_INFO_KEYS
            .iter()
            .any(|m| m.trim_start_matches('/').eq_ignore_ascii_case(key))
            || info.keys().any(|k| k.eq_ignore_ascii_case(&pdf_key))
        {
            return Err(format!("自訂欄位名稱「{key}」與既有的文件屬性重複，請改用其他名稱。"));
        }
        if seen.contains(&lowered) {
            return Err(format!("自訂欄位名稱「{key}」重複。"));
        }
        seen.push(lowered);
        set_text(&mut info, &pdf_key, &prop.value)?;
        // An empty value is allowed for custom keys: keep the key with an empty string.
        info.entry(pdf_key)
            .or_insert_with(|| Value::String("u:".to_string()));
    }

    match (info_ref, info_is_new) {
        (Some(r), true) => {
            if !info.is_empty() {
                patch.insert(format!("obj:{r}"), json!({ "value": Value::Object(info) }));
                trailer.insert("/Info".to_string(), Value::String(r));
                trailer_changed = true;
            }
        }
        (Some(r), false) => {
            patch.insert(format!("obj:{r}"), json!({ "value": Value::Object(info) }));
        }
        (None, _) => {
            trailer.insert("/Info".to_string(), Value::Object(info));
            trailer_changed = true;
        }
    }

    // ----- Catalog -----
    let lang = edit.lang.trim();
    if lang.is_empty() {
        catalog.remove("/Lang");
    } else if is_valid_lang(lang) {
        catalog.insert("/Lang".to_string(), Value::String(format!("u:{lang}")));
    } else {
        return Err(format!("文件語言代碼「{lang}」格式不正確，例如 zh-TW、en-US、ja-JP。"));
    }

    if edit.page_layout != "custom" {
        match layout_name(&edit.page_layout)? {
            Some(name) => {
                catalog.insert("/PageLayout".to_string(), Value::String(name.to_string()));
            }
            None => {
                catalog.remove("/PageLayout");
            }
        }
    }

    if edit.page_mode != "custom" {
        let name = match edit.page_mode.as_str() {
            "useNone" => Some("/UseNone"),
            "useOutlines" => Some("/UseOutlines"),
            "useThumbs" => Some("/UseThumbs"),
            other => return Err(format!("不支援的導覽面板設定：{other}")),
        };
        // `/UseNone` is the default: do not add the key to files that never had it.
        if name == Some("/UseNone") && !catalog.contains_key("/PageMode") {
            // nothing to write
        } else if let Some(n) = name {
            catalog.insert("/PageMode".to_string(), Value::String(n.to_string()));
        }
    }

    if edit.zoom != "custom" {
        let first_page = root["pages"][0]["object"]
            .as_str()
            .ok_or("文件沒有任何頁面，無法設定預設縮放。")?
            .to_string();
        let action = match edit.zoom.as_str() {
            "default" => None,
            "fitPage" => Some(json!([first_page, "/Fit"])),
            "fitWidth" => Some(json!([first_page, "/FitH", null])),
            "actual" => Some(json!([first_page, "/XYZ", null, null, 1])),
            other => return Err(format!("不支援的預設縮放設定：{other}")),
        };
        match action {
            Some(a) => {
                catalog.insert("/OpenAction".to_string(), a);
            }
            None => {
                // Only drop destinations; never delete a script/action the user did not edit.
                if catalog
                    .get("/OpenAction")
                    .is_some_and(|v| v.is_array())
                {
                    catalog.remove("/OpenAction");
                }
            }
        }
    }

    let (mut prefs, prefs_ref) = match catalog.get("/ViewerPreferences") {
        Some(Value::String(r)) => (
            dict_of(objects, r)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            Some(r.clone()),
        ),
        Some(Value::Object(o)) => (o.clone(), None),
        _ => (Map::new(), None),
    };
    if edit.display_doc_title {
        prefs.insert("/DisplayDocTitle".to_string(), Value::Bool(true));
    } else if prefs.contains_key("/DisplayDocTitle") {
        prefs.insert("/DisplayDocTitle".to_string(), Value::Bool(false));
    }
    match edit.direction.as_str() {
        "default" => {
            prefs.remove("/Direction");
        }
        "l2r" => {
            prefs.insert("/Direction".to_string(), Value::String("/L2R".to_string()));
        }
        "r2l" => {
            prefs.insert("/Direction".to_string(), Value::String("/R2L".to_string()));
        }
        other => return Err(format!("不支援的閱讀方向：{other}")),
    }
    match prefs_ref {
        Some(r) => {
            patch.insert(format!("obj:{r}"), json!({ "value": Value::Object(prefs) }));
        }
        None if prefs.is_empty() => {
            catalog.remove("/ViewerPreferences");
        }
        None => {
            catalog.insert("/ViewerPreferences".to_string(), Value::Object(prefs));
        }
    }

    patch.insert(
        format!("obj:{root_ref}"),
        json!({ "value": Value::Object(catalog) }),
    );
    if trailer_changed {
        patch.insert("trailer".to_string(), json!({ "value": Value::Object(trailer) }));
    }

    Ok(json!({
        "version": 2,
        "qpdf": [
            { "jsonversion": 2, "pushedinheritedpageresources": false, "calledgetallpages": false },
            Value::Object(patch),
        ]
    }))
}

// ---------------------------------------------------------------------------
// Save
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveMetadataRequest {
    pub path: String,
    pub password: Option<Secret>,
    pub edit: MetadataEdit,
}

fn nonempty(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Confirms that what was read back from the written file equals what was requested.
fn verify_written(info: &PdfInfoResult, edit: &MetadataEdit) -> Result<(), String> {
    let meta = info
        .metadata
        .as_ref()
        .ok_or("輸出檔案驗證失敗：無法讀取屬性。")?;
    let mismatch = |name: &str| Err(format!("輸出檔案驗證失敗：「{name}」與預期不符，未覆蓋原始檔案。"));

    if info.title != nonempty(&edit.title) {
        return mismatch("標題");
    }
    if info.author != nonempty(&edit.author) {
        return mismatch("作者");
    }
    if info.subject != nonempty(&edit.subject) {
        return mismatch("主旨");
    }
    if info.creator != nonempty(&edit.creator) {
        return mismatch("應用程式");
    }
    if info.producer != nonempty(&edit.producer) {
        return mismatch("PDF 製作程式");
    }
    if nonempty(&meta.keywords).unwrap_or_default() != nonempty(&edit.keywords).unwrap_or_default() {
        return mismatch("關鍵字");
    }
    if nonempty(&meta.copyright).unwrap_or_default() != nonempty(&edit.copyright).unwrap_or_default() {
        return mismatch("版權聲明");
    }
    if meta.lang != edit.lang.trim() {
        return mismatch("文件語言");
    }
    if edit.page_layout != "custom" && meta.page_layout != edit.page_layout {
        return mismatch("頁面版面");
    }
    if edit.page_mode != "custom" && meta.page_mode != edit.page_mode {
        return mismatch("導覽面板");
    }
    if edit.zoom != "custom" && meta.zoom != edit.zoom {
        return mismatch("預設縮放");
    }
    if meta.display_doc_title != edit.display_doc_title {
        return mismatch("視窗標題顯示");
    }
    if meta.direction != edit.direction {
        return mismatch("閱讀方向");
    }
    let mut expected: Vec<(String, String)> = edit
        .custom
        .iter()
        .map(|c| (c.key.trim().to_string(), c.value.trim().to_string()))
        .collect();
    let mut actual: Vec<(String, String)> = meta
        .custom
        .iter()
        .map(|c| (c.key.clone(), c.value.trim().to_string()))
        .collect();
    expected.sort();
    actual.sort();
    if expected != actual {
        return mismatch("自訂欄位");
    }
    for (label, want, got) in [
        ("建立日期", &edit.creation_date, &meta.creation_date),
        ("修改日期", &edit.mod_date, &meta.mod_date),
    ] {
        if let Some(w) = want {
            let expected_raw = format_pdf_date_value(w)?;
            if got.as_ref().and_then(|g| format_pdf_date_value(g).ok()) != Some(expected_raw) {
                return mismatch(label);
            }
        }
    }
    Ok(())
}

fn engine_text(err: EngineError, context: &str) -> String {
    match err {
        EngineError::ExecutionFailed { stderr, .. } => {
            if stderr.to_lowercase().contains("invalid password") {
                "密碼不正確，請重新輸入。".to_string()
            } else {
                format!("{context}：{stderr}")
            }
        }
        other => other.to_string(),
    }
}

pub(crate) async fn execute_save_metadata(
    qpdf: &QpdfAdapter,
    path: &Path,
    password: Option<Secret>,
    edit: &MetadataEdit,
    cancel: CancellationToken,
) -> Result<PdfInfoResult, String> {
    // 1. Dump the current structure.
    let dump = qpdf
        .execute(
            QpdfInput::InspectJson {
                input_path: path.to_path_buf(),
                password: password.clone(),
                full: true,
            },
            cancel.clone(),
        )
        .await
        .map_err(|e| engine_text(e, "讀取文件失敗"))?;
    let root: Value =
        serde_json::from_str(&dump.stdout).map_err(|_| "無法解析文件結構，檔案可能已損壞。".to_string())?;

    // 2. Respect document permissions.
    let enc = parse_encryption(&root);
    if enc.encrypted {
        let unrestricted = enc
            .permissions
            .as_ref()
            .is_some_and(|p| p.is_unrestricted());
        if !enc.owner_password_matched && !unrestricted {
            return Err(
                "此文件設有使用限制，需要輸入「擁有者密碼」才能修改屬性。為遵守文件權限，已拒絕儲存。"
                    .to_string(),
            );
        }
    }
    let expected_pages = root["pages"].as_array().map(|p| p.len()).unwrap_or(0);

    // 3. Build and apply the patch into a temp file.
    let update = build_update_json(&root, edit)?;
    let job = uuid::Uuid::new_v4().to_string();
    let json_path: PathBuf = create_temp_file_with_ext(&job, "json")?;
    let temp_pdf = create_temp_pdf_path(&job)?;
    fs::write(&json_path, update.to_string()).map_err(|e| format!("無法寫入暫存檔：{e}"))?;

    let outcome = apply_and_verify(
        qpdf,
        path,
        &json_path,
        &temp_pdf,
        password.clone(),
        edit,
        expected_pages,
        cancel.clone(),
    )
    .await;
    let _ = fs::remove_file(&json_path);
    if let Err(e) = outcome {
        cleanup_temp_file(&temp_pdf);
        return Err(e);
    }

    // 4. Replace the document only after everything verified.
    if let Err(e) = replace_file_with_temp(&temp_pdf, path) {
        cleanup_temp_file(&temp_pdf);
        return Err(e);
    }

    // 5. Report what is now on disk.
    let fresh = read_pdf_info(qpdf, path, password, cancel).await;
    if fresh.status != "ok" {
        return Err(fresh.error.unwrap_or_else(|| "儲存後重新讀取失敗。".to_string()));
    }
    Ok(fresh)
}

#[allow(clippy::too_many_arguments)]
async fn apply_and_verify(
    qpdf: &QpdfAdapter,
    input: &Path,
    json_path: &Path,
    temp_pdf: &Path,
    password: Option<Secret>,
    edit: &MetadataEdit,
    expected_pages: usize,
    cancel: CancellationToken,
) -> Result<(), String> {
    qpdf.execute(
        QpdfInput::UpdateFromJson {
            input_path: input.to_path_buf(),
            output_path: temp_pdf.to_path_buf(),
            json_path: json_path.to_path_buf(),
            password: password.clone(),
        },
        cancel.clone(),
    )
    .await
    .map_err(|e| engine_text(e, "寫入屬性失敗"))?;

    qpdf.execute(
        QpdfInput::CheckWithPassword {
            input_path: temp_pdf.to_path_buf(),
            password: password.clone(),
        },
        cancel.clone(),
    )
    .await
    .map_err(|e| engine_text(e, "輸出檔案驗證失敗"))?;

    let written = read_pdf_info(qpdf, temp_pdf, password, cancel).await;
    if written.status != "ok" {
        return Err(written
            .error
            .unwrap_or_else(|| "輸出檔案驗證失敗。".to_string()));
    }
    if written.page_count.map(|p| p as usize) != Some(expected_pages) {
        return Err("輸出檔案驗證失敗：頁數與來源不一致，未覆蓋原始檔案。".to_string());
    }
    verify_written(&written, edit)
}

#[tauri::command]
pub async fn save_pdf_metadata(
    app: AppHandle,
    request: SaveMetadataRequest,
) -> Result<PdfInfoResult, String> {
    let path = PathBuf::from(&request.path);
    if !path.is_file() {
        return Err("來源檔案不存在或無法讀取。".to_string());
    }
    let qpdf = QpdfAdapter::new(app.path().resource_dir().ok());
    if !qpdf.inspect().await.available {
        return Err("找不到可用的 qpdf 引擎，請於設定頁檢查引擎狀態。".to_string());
    }
    let (_tx, cancel) = CancellationToken::pair();
    execute_save_metadata(&qpdf, &path, request.password, &request.edit, cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::security::tests::{test_dir, write_fixture};
    use crate::engines::qpdf::{EncryptPermissions, PrintPermission};

    fn blank_edit() -> MetadataEdit {
        MetadataEdit {
            title: String::new(),
            author: String::new(),
            subject: String::new(),
            keywords: String::new(),
            creator: String::new(),
            producer: String::new(),
            copyright: String::new(),
            creation_date: None,
            mod_date: None,
            page_layout: "default".to_string(),
            page_mode: "useNone".to_string(),
            zoom: "default".to_string(),
            display_doc_title: false,
            lang: String::new(),
            direction: "default".to_string(),
            custom: Vec::new(),
        }
    }

    fn full_edit() -> MetadataEdit {
        MetadataEdit {
            title: "新的標題".to_string(),
            author: "作者 A".to_string(),
            subject: "主旨".to_string(),
            keywords: "一, two, 三".to_string(),
            creator: "My Creator".to_string(),
            producer: "My Producer".to_string(),
            copyright: "© 2026 Me".to_string(),
            creation_date: Some(DateValue {
                local: "2025-03-04T05:06:07".to_string(),
                tz: "+08:00".to_string(),
            }),
            mod_date: Some(DateValue {
                local: "2026-12-15T01:02:03".to_string(),
                tz: "Z".to_string(),
            }),
            page_layout: "twoPageLeft".to_string(),
            page_mode: "useThumbs".to_string(),
            zoom: "fitWidth".to_string(),
            display_doc_title: true,
            lang: "zh-TW".to_string(),
            direction: "r2l".to_string(),
            custom: vec![
                CustomProperty { key: "Project".to_string(), value: "專案 X".to_string() },
                CustomProperty { key: "Owner.Id".to_string(), value: "42".to_string() },
            ],
        }
    }

    async fn info_of(qpdf: &QpdfAdapter, path: &Path, pw: Option<Secret>) -> PdfInfoResult {
        let (_tx, cancel) = CancellationToken::pair();
        read_pdf_info(qpdf, path, pw, cancel).await
    }

    #[test]
    fn pdf_dates_round_trip_through_picker_values() {
        let parsed = parse_pdf_date("D:20240102030405+08'00'").unwrap();
        assert_eq!(parsed.local, "2024-01-02T03:04:05");
        assert_eq!(parsed.tz, "+08:00");
        assert_eq!(format_pdf_date_value(&parsed).unwrap(), "D:20240102030405+08'00'");
        let z = parse_pdf_date("D:20240102").unwrap();
        assert_eq!(z.local, "2024-01-02T00:00:00");
        assert_eq!(z.tz, "");
        let picker = DateValue { local: "2025-03-04T05:06".to_string(), tz: "Z".to_string() };
        assert_eq!(format_pdf_date_value(&picker).unwrap(), "D:20250304050600Z");
        assert!(format_pdf_date_value(&DateValue { local: "2025-13-04T05:06".to_string(), tz: String::new() }).is_err());
        assert!(format_pdf_date_value(&DateValue { local: "bad".to_string(), tz: String::new() }).is_err());
        assert!(format_pdf_date_value(&DateValue { local: "2025-03-04T05:06".to_string(), tz: "+8".to_string() }).is_err());
    }

    #[tokio::test]
    async fn saves_every_field_and_reads_it_back_without_changing_pages() {
        let dir = test_dir("meta_all");
        let pdf = dir.join("屬性 測試.pdf");
        write_fixture(&pdf, 595, 842, false); // no Info dictionary at all

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let edit = full_edit();
        let info = execute_save_metadata(&qpdf, &pdf, None, &edit, cancel.clone())
            .await
            .unwrap_or_else(|e| panic!("save failed: {e}"));

        assert_eq!(info.title.as_deref(), Some("新的標題"));
        assert_eq!(info.author.as_deref(), Some("作者 A"));
        assert_eq!(info.page_count, Some(1));
        let meta = info.metadata.unwrap();
        assert_eq!(meta.keywords, "一, two, 三");
        assert_eq!(meta.copyright, "© 2026 Me");
        assert_eq!(meta.creation_date, edit.creation_date);
        assert_eq!(meta.mod_date, edit.mod_date);
        assert_eq!(meta.page_layout, "twoPageLeft");
        assert_eq!(meta.page_mode, "useThumbs");
        assert_eq!(meta.zoom, "fitWidth");
        assert!(meta.display_doc_title);
        assert_eq!(meta.lang, "zh-TW");
        assert_eq!(meta.direction, "r2l");
        assert_eq!(meta.custom.len(), 2);

        // Second save: edit custom fields, clear others, change zoom; keep dates.
        let mut second = blank_edit();
        second.title = "只剩標題".to_string();
        second.zoom = "actual".to_string();
        second.page_mode = "useOutlines".to_string();
        second.custom = vec![CustomProperty { key: "Project".to_string(), value: "改過".to_string() }];
        let info2 = execute_save_metadata(&qpdf, &pdf, None, &second, cancel)
            .await
            .unwrap_or_else(|e| panic!("second save failed: {e}"));
        let m2 = info2.metadata.unwrap();
        assert_eq!(info2.title.as_deref(), Some("只剩標題"));
        assert_eq!(info2.author, None);
        assert_eq!(m2.zoom, "actual");
        assert_eq!(m2.page_mode, "useOutlines");
        assert_eq!(m2.page_layout, "default");
        assert_eq!(m2.direction, "default");
        assert!(!m2.display_doc_title);
        assert_eq!(m2.lang, "");
        assert_eq!(m2.custom, vec![CustomProperty { key: "Project".to_string(), value: "改過".to_string() }]);
        // Dates were not part of the edit and must be preserved.
        assert_eq!(m2.creation_date, edit.creation_date);

        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".pdftoolbox-"))
            .count();
        assert_eq!(leftovers, 0, "no stray temp files next to the document");
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejects_invalid_custom_keys_language_and_dates_without_touching_file() {
        let dir = test_dir("meta_invalid");
        let pdf = dir.join("invalid.pdf");
        write_fixture(&pdf, 595, 842, true);
        let before = fs::read(&pdf).unwrap();
        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        type Mutator = Box<dyn Fn(&mut MetadataEdit)>;
        let attempts: Vec<(&str, Mutator)> = vec![
            ("empty key", Box::new(|e| e.custom = vec![CustomProperty { key: " ".into(), value: "x".into() }])),
            ("duplicate", Box::new(|e| e.custom = vec![
                CustomProperty { key: "A".into(), value: "1".into() },
                CustomProperty { key: "a".into(), value: "2".into() },
            ])),
            ("managed key", Box::new(|e| e.custom = vec![CustomProperty { key: "Title".into(), value: "x".into() }])),
            ("bad chars", Box::new(|e| e.custom = vec![CustomProperty { key: "a b/c".into(), value: "x".into() }])),
            ("bad lang", Box::new(|e| e.lang = "zh_TW!".into())),
            ("bad date", Box::new(|e| e.mod_date = Some(DateValue { local: "oops".into(), tz: String::new() }))),
        ];
        for (name, mutate) in attempts {
            let mut edit = blank_edit();
            mutate(&mut edit);
            let res = execute_save_metadata(&qpdf, &pdf, None, &edit, cancel.clone()).await;
            assert!(res.is_err(), "{name} should be rejected");
            assert_eq!(fs::read(&pdf).unwrap(), before, "{name}: file must be untouched");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn existing_info_is_edited_in_place_and_unknown_fields_survive() {
        let dir = test_dir("meta_existing");
        let pdf = dir.join("existing.pdf");
        write_fixture(&pdf, 595, 842, true); // Title / Author / CreationDate present

        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();
        let before = info_of(&qpdf, &pdf, None).await;
        assert_eq!(before.title.as_deref(), Some("Quarterly Report"));

        let mut edit = blank_edit();
        edit.title = before.title.clone().unwrap();
        edit.author = "Someone Else".to_string();
        let info = execute_save_metadata(&qpdf, &pdf, None, &edit, cancel)
            .await
            .unwrap_or_else(|e| panic!("save failed: {e}"));
        assert_eq!(info.author.as_deref(), Some("Someone Else"));
        assert_eq!(info.title.as_deref(), Some("Quarterly Report"));
        // CreationDate was not edited -> unchanged.
        assert_eq!(info.creation_date, before.creation_date);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn encrypted_documents_keep_their_encryption_and_respect_permissions() {
        use crate::commands::security::{execute_security, SecurityAction};
        let dir = test_dir("meta_encrypted");
        let src = dir.join("enc_src.pdf");
        write_fixture(&src, 595, 842, true);
        let qpdf = QpdfAdapter::new(None);
        let (_tx, cancel) = CancellationToken::pair();

        // User password only, no restrictions.
        let open_pw = Secret::new("開啟 pw");
        let enc = execute_security(
            &qpdf,
            &src,
            Some(&dir),
            None,
            &SecurityAction::Encrypt {
                user_password: open_pw.clone(),
                owner_password: Secret::new(""),
                permissions: EncryptPermissions::unrestricted(),
            },
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("encrypt failed: {e:?}"));

        let mut edit = blank_edit();
        edit.title = "加密後改標題".to_string();
        let info = execute_save_metadata(&qpdf, &enc.output_path, Some(open_pw.clone()), &edit, cancel.clone())
            .await
            .unwrap_or_else(|e| panic!("save on encrypted failed: {e}"));
        assert_eq!(info.title.as_deref(), Some("加密後改標題"));
        assert!(info.encryption.unwrap().encrypted, "encryption must be preserved");
        assert_eq!(info_of(&qpdf, &enc.output_path, None).await.status, "needsPassword");

        // Restricted document: the user password alone must not allow edits.
        let restricted = execute_security(
            &qpdf,
            &src,
            Some(&dir),
            None,
            &SecurityAction::Encrypt {
                user_password: Secret::new("u"),
                owner_password: Secret::new("o"),
                permissions: EncryptPermissions { modify: false, print: PrintPermission::Full, extract: true, annotate: true, assemble: true },
            },
            cancel.clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("encrypt failed: {e:?}"));
        let denied = execute_save_metadata(&qpdf, &restricted.output_path, Some(Secret::new("u")), &edit, cancel.clone()).await;
        assert!(denied.is_err());
        let allowed = execute_save_metadata(&qpdf, &restricted.output_path, Some(Secret::new("o")), &edit, cancel).await;
        assert!(allowed.is_ok(), "owner password may edit: {allowed:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}