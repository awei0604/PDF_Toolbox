use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

/// Metadata about an available font (Windows system font or user-imported font).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontInfo {
    pub id: String,
    pub family: String,
    pub family_en: Option<String>,
    pub postscript_name: String,
    pub path: String,
    pub source: FontSource,
    pub format: String,
    pub embedding_allowed: bool,
    pub embedding_note: Option<String>,
    pub supports_cjk: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontSource {
    System,
    Imported,
}

/// Parsed SFNT (TrueType / OpenType) font metrics & cmap for PDF Type0/CIDFontType2 embedding.
#[derive(Debug, Clone)]
pub struct ParsedSfnt {
    pub family: String,
    pub family_en: Option<String>,
    pub postscript_name: String,
    pub format: String, // "ttf" or "otf"
    pub is_truetype_outlines: bool,
    pub embedding_allowed: bool,
    pub embedding_note: Option<String>,
    pub units_per_em: u16,
    pub ascent: i16,
    pub descent: i16,
    pub bbox: [i16; 4],
    pub num_glyphs: u16,
    pub num_h_metrics: u16,
    /// Unicode code point -> Glyph ID (GID)
    pub cmap: HashMap<u32, u16>,
    /// Advance width per GID (in font units)
    pub advance_widths: Vec<u16>,
    pub supports_cjk: bool,
}

impl ParsedSfnt {
    /// Returns the glyph ID for a Unicode char, or 0 (.notdef) if missing.
    pub fn glyph_id(&self, ch: char) -> u16 {
        self.cmap.get(&(ch as u32)).copied().unwrap_or(0)
    }

    /// Checks whether all non-whitespace characters in `text` have glyphs in this font.
    pub fn missing_chars(&self, text: &str) -> Vec<char> {
        let mut missing = Vec::new();
        for ch in text.chars() {
            if ch.is_control() || ch == '\n' || ch == '\r' || ch == '\t' {
                continue;
            }
            if self.glyph_id(ch) == 0 && ch != ' ' && !missing.contains(&ch) {
                missing.push(ch);
            }
        }
        missing
    }

    /// Advance width in 1000-unit PDF glyph space for a given GID.
    pub fn pdf_width(&self, gid: u16) -> u16 {
        let upm = self.units_per_em.max(1) as u32;
        let raw = if (gid as usize) < self.advance_widths.len() {
            self.advance_widths[gid as usize]
        } else {
            self.advance_widths.last().copied().unwrap_or(self.units_per_em / 2)
        };
        ((raw as u32 * 1000 + upm / 2) / upm) as u16
    }

    /// Measures text width in PDF points at `font_size`.
    pub fn measure_text_width(&self, text: &str, font_size: f32) -> f32 {
        let mut total_thousandths: f32 = 0.0;
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let gid = self.glyph_id(ch);
            total_thousandths += self.pdf_width(gid) as f32;
        }
        (total_thousandths / 1000.0) * font_size
    }
}

fn read_u16_be(data: &[u8], offset: usize) -> Option<u16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_i16_be(data: &[u8], offset: usize) -> Option<i16> {
    let bytes = data.get(offset..offset + 2)?;
    Some(i16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32_be(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Extracts face 0 from a TrueType Collection (.ttc) into a standalone valid .ttf byte buffer.
pub fn extract_ttf_from_ttc(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 16 || &data[0..4] != b"ttcf" {
        return Err("不是有效的 .ttc 字型集合。".to_string());
    }
    let num_fonts = read_u32_be(data, 8).unwrap_or(0);
    if num_fonts == 0 {
        return Err(".ttc 字型集合內沒有任何字型。".to_string());
    }
    let face_off = read_u32_be(data, 12).ok_or("無法讀取 .ttc 字型偏移。")? as usize;
    if face_off + 12 > data.len() {
        return Err(".ttc 字型偏移超出範圍。".to_string());
    }
    let sfnt_ver = read_u32_be(data, face_off).ok_or("無法讀取字型標頭。")?;
    if sfnt_ver != 0x0001_0000 && sfnt_ver != 0x7472_7565 {
        return Err("此 .ttc 內含非 TrueType 輪廓，無法直接嵌入。".to_string());
    }
    let num_tables = read_u16_be(data, face_off + 4).unwrap_or(0) as usize;
    if num_tables == 0 || face_off + 12 + num_tables * 16 > data.len() {
        return Err(".ttc 資料表目錄不完整。".to_string());
    }

    let header_size = 12 + num_tables * 16;
    let mut out = Vec::with_capacity(header_size + 65536);
    // Copy 12-byte offset table
    out.extend_from_slice(&data[face_off..face_off + 12]);
    // Reserve table records
    out.resize(header_size, 0);

    for i in 0..num_tables {
        let rec_in = face_off + 12 + i * 16;
        let rec_out = 12 + i * 16;
        let tag = &data[rec_in..rec_in + 4];
        let checksum = &data[rec_in + 4..rec_in + 8];
        let old_off = read_u32_be(data, rec_in + 8).unwrap_or(0) as usize;
        let length = read_u32_be(data, rec_in + 12).unwrap_or(0) as usize;
        if old_off + length > data.len() {
            return Err(".ttc 資料表內容超出檔案範圍。".to_string());
        }
        // 4-byte align table data
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let new_off = out.len() as u32;
        out.extend_from_slice(&data[old_off..old_off + length]);

        out[rec_out..rec_out + 4].copy_from_slice(tag);
        out[rec_out + 4..rec_out + 8].copy_from_slice(checksum);
        out[rec_out + 8..rec_out + 12].copy_from_slice(&new_off.to_be_bytes());
        out[rec_out + 12..rec_out + 16].copy_from_slice(&(length as u32).to_be_bytes());
    }
    Ok(out)
}

/// Parses an SFNT (.ttf / .otf) byte buffer.
pub fn parse_sfnt(data: &[u8]) -> Result<ParsedSfnt, String> {
    if data.len() < 12 {
        return Err("字型檔案過小或格式不正確。".to_string());
    }
    let sfnt_version = read_u32_be(data, 0).ok_or("無法讀取字型標頭。")?;
    let (format, is_truetype_outlines) = match sfnt_version {
        0x0001_0000 | 0x7472_7565 => ("ttf".to_string(), true),
        0x4F54_544F => ("otf".to_string(), false), // 'OTTO'
        0x7474_6366 => {
            return Err("目前不支援 .ttc 字型集合，請匯入單一 .ttf 或 .otf 字型檔案。".to_string())
        }
        _ => return Err("不支援的字型格式，僅支援 TrueType (.ttf) 與 OpenType (.otf)。".to_string()),
    };

    let num_tables = read_u16_be(data, 4).ok_or("無法讀取字型資料表數量。")? as usize;
    let mut tables: HashMap<[u8; 4], (usize, usize)> = HashMap::new();
    for i in 0..num_tables {
        let entry = 12 + i * 16;
        if entry + 16 > data.len() {
            break;
        }
        let tag: [u8; 4] = [
            data[entry],
            data[entry + 1],
            data[entry + 2],
            data[entry + 3],
        ];
        let offset = read_u32_be(data, entry + 8).unwrap_or(0) as usize;
        let length = read_u32_be(data, entry + 12).unwrap_or(0) as usize;
        if offset + length <= data.len() {
            tables.insert(tag, (offset, length));
        }
    }

    // Reject OpenType Variable Fonts (fvar table) for PDF CIDFontType2 embedding
    // because standard PDF readers cannot render raw variable font outlines properly.
    if tables.contains_key(b"fvar") {
        return Err("不支援可變字型 (Variable Font) 嵌入 PDF。".to_string());
    }

    // 1. head table
    let (head_off, head_len) = tables
        .get(b"head")
        .copied()
        .ok_or("字型缺少 head 資料表。")?;
    if head_len < 54 {
        return Err("字型 head 資料表不完整。".to_string());
    }
    let units_per_em = read_u16_be(data, head_off + 18).unwrap_or(1000).max(1);
    let x_min = read_i16_be(data, head_off + 36).unwrap_or(0);
    let y_min = read_i16_be(data, head_off + 38).unwrap_or(-200);
    let x_max = read_i16_be(data, head_off + 40).unwrap_or(units_per_em as i16);
    let y_max = read_i16_be(data, head_off + 42).unwrap_or(units_per_em as i16);

    // 2. hhea table
    let (ascent, descent, num_h_metrics) = if let Some(&(off, len)) = tables.get(b"hhea") {
        if len >= 36 {
            (
                read_i16_be(data, off + 4).unwrap_or(800),
                read_i16_be(data, off + 6).unwrap_or(-200),
                read_u16_be(data, off + 34).unwrap_or(1),
            )
        } else {
            (800, -200, 1)
        }
    } else {
        (800, -200, 1)
    };

    // 3. maxp table
    let num_glyphs = if let Some(&(off, len)) = tables.get(b"maxp") {
        if len >= 6 {
            read_u16_be(data, off + 4).unwrap_or(1)
        } else {
            1
        }
    } else {
        1
    };

    // 4. OS/2 table -> fsType embedding permissions
    let (embedding_allowed, embedding_note) = if let Some(&(off, len)) = tables.get(b"OS/2") {
        if len >= 10 {
            let fs_type = read_u16_be(data, off + 8).unwrap_or(0);
            let restricted = (fs_type & 0x0002) != 0;
            let bitmap_only = (fs_type & 0x0200) != 0;
            if restricted {
                (
                    false,
                    Some("此字型授權標記為禁止嵌入 PDF (Restricted License)。".to_string()),
                )
            } else if bitmap_only {
                (
                    false,
                    Some("此字型僅允許點陣圖嵌入，不支援向量嵌入 PDF。".to_string()),
                )
            } else if (fs_type & 0x0004) != 0 {
                (
                    true,
                    Some("僅限預覽與列印嵌入 (Preview & Print)。".to_string()),
                )
            } else if (fs_type & 0x0008) != 0 {
                (true, Some("允許編輯嵌入 (Editable)。".to_string()))
            } else {
                (true, None)
            }
        } else {
            (true, None)
        }
    } else {
        (true, None)
    };

    // 5. name table
    let (family, family_en, postscript_name) = parse_name_table(data, tables.get(b"name").copied());

    // 6. cmap table
    let cmap = if let Some(&(off, len)) = tables.get(b"cmap") {
        parse_cmap_table(data, off, len)
    } else {
        HashMap::new()
    };

    // 7. hmtx table
    let advance_widths = if let Some(&(off, len)) = tables.get(b"hmtx") {
        parse_hmtx_table(data, off, len, num_h_metrics)
    } else {
        vec![units_per_em / 2]
    };

    // Check full Traditional Chinese + ASCII support so Korean/Ext-only fonts are not misclassified
    let supports_cjk = cmap.contains_key(&('繁' as u32))
        && cmap.contains_key(&('體' as u32))
        && cmap.contains_key(&('中' as u32))
        && cmap.contains_key(&('文' as u32))
        && cmap.contains_key(&('A' as u32))
        && cmap.contains_key(&('0' as u32));

    Ok(ParsedSfnt {
        family,
        family_en,
        postscript_name,
        format,
        is_truetype_outlines,
        embedding_allowed,
        embedding_note,
        units_per_em,
        ascent,
        descent,
        bbox: [x_min, y_min, x_max, y_max],
        num_glyphs,
        num_h_metrics,
        cmap,
        advance_widths,
        supports_cjk,
    })
}

fn parse_name_table(data: &[u8], table: Option<(usize, usize)>) -> (String, Option<String>, String) {
    let Some((off, len)) = table else {
        return ("Unknown".to_string(), None, "Unknown".to_string());
    };
    if len < 6 {
        return ("Unknown".to_string(), None, "Unknown".to_string());
    }
    let count = read_u16_be(data, off + 2).unwrap_or(0) as usize;
    let string_offset = read_u16_be(data, off + 4).unwrap_or(0) as usize;

    let mut family_zh_tw: Option<String> = None;
    let mut family_en: Option<String> = None;
    let mut family_any: Option<String> = None;
    let mut ps_name: Option<String> = None;

    for i in 0..count {
        let rec = off + 6 + i * 12;
        if rec + 12 > off + len {
            break;
        }
        let platform_id = read_u16_be(data, rec).unwrap_or(0);
        let encoding_id = read_u16_be(data, rec + 2).unwrap_or(0);
        let language_id = read_u16_be(data, rec + 4).unwrap_or(0);
        let name_id = read_u16_be(data, rec + 6).unwrap_or(0);
        let str_len = read_u16_be(data, rec + 8).unwrap_or(0) as usize;
        let str_off = read_u16_be(data, rec + 10).unwrap_or(0) as usize;

        if name_id != 1 && name_id != 6 {
            continue;
        }
        let abs_start = off + string_offset + str_off;
        let abs_end = abs_start + str_len;
        if abs_end > data.len() {
            continue;
        }
        let raw = &data[abs_start..abs_end];
        let decoded = if platform_id == 3 || platform_id == 0 {
            // UTF-16BE
            let u16s: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&u16s).trim().to_string()
        } else if platform_id == 1 && encoding_id == 0 {
            String::from_utf8_lossy(raw).trim().to_string()
        } else {
            continue;
        };

        if decoded.is_empty() {
            continue;
        }

        if name_id == 1 {
            if platform_id == 3 && language_id == 0x0404 {
                family_zh_tw = Some(decoded);
            } else if platform_id == 3 && language_id == 0x0409 {
                family_en = Some(decoded);
            } else if family_any.is_none() {
                family_any = Some(decoded);
            }
        } else if name_id == 6 && ps_name.is_none() {
            ps_name = Some(decoded);
        }
    }

    let family_en_clone = family_en.clone();
    let family = family_zh_tw
        .or(family_en)
        .or(family_any)
        .unwrap_or_else(|| "Unknown".to_string());
    let ps = ps_name
        .unwrap_or_else(|| family.replace(' ', ""))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect::<String>();
    let ps = if ps.is_empty() {
        "EmbeddedFont".to_string()
    } else {
        ps
    };
    (family, family_en_clone, ps)
}

fn parse_cmap_table(data: &[u8], off: usize, len: usize) -> HashMap<u32, u16> {
    let mut map = HashMap::new();
    if len < 4 {
        return map;
    }
    let num_tables = read_u16_be(data, off + 2).unwrap_or(0) as usize;
    let mut best_format12: Option<usize> = None;
    let mut best_format4: Option<usize> = None;

    for i in 0..num_tables {
        let rec = off + 4 + i * 8;
        if rec + 8 > off + len {
            break;
        }
        let platform_id = read_u16_be(data, rec).unwrap_or(0);
        let encoding_id = read_u16_be(data, rec + 2).unwrap_or(0);
        let sub_off = read_u32_be(data, rec + 4).unwrap_or(0) as usize;
        let abs = off + sub_off;
        if abs + 2 > data.len() {
            continue;
        }
        let format = read_u16_be(data, abs).unwrap_or(0);
        let is_unicode = platform_id == 0 || (platform_id == 3 && (encoding_id == 1 || encoding_id == 10));
        if !is_unicode {
            continue;
        }
        if format == 12 {
            best_format12 = Some(abs);
        } else if format == 4 && best_format4.is_none() {
            best_format4 = Some(abs);
        }
    }

    if let Some(abs) = best_format12 {
        if abs + 16 <= data.len() {
            let num_groups = read_u32_be(data, abs + 12).unwrap_or(0) as usize;
            for g in 0..num_groups {
                let g_off = abs + 16 + g * 12;
                if g_off + 12 > data.len() {
                    break;
                }
                let start_char = read_u32_be(data, g_off).unwrap_or(0);
                let end_char = read_u32_be(data, g_off + 4).unwrap_or(0);
                let start_gid = read_u32_be(data, g_off + 8).unwrap_or(0);
                let count = end_char.saturating_sub(start_char).min(65535);
                for delta in 0..=count {
                    let cp = start_char + delta;
                    let gid = (start_gid + delta) as u16;
                    if gid != 0 {
                        map.insert(cp, gid);
                    }
                }
            }
        }
    } else if let Some(abs) = best_format4 {
        if abs + 14 <= data.len() {
            let seg_count_x2 = read_u16_be(data, abs + 6).unwrap_or(0) as usize;
            let seg_count = seg_count_x2 / 2;
            let end_codes_off = abs + 14;
            let start_codes_off = end_codes_off + seg_count_x2 + 2;
            let id_delta_off = start_codes_off + seg_count_x2;
            let id_range_off = id_delta_off + seg_count_x2;

            for seg in 0..seg_count {
                let end_code = read_u16_be(data, end_codes_off + seg * 2).unwrap_or(0xFFFF);
                let start_code = read_u16_be(data, start_codes_off + seg * 2).unwrap_or(0xFFFF);
                if start_code == 0xFFFF && end_code == 0xFFFF {
                    break;
                }
                let id_delta = read_i16_be(data, id_delta_off + seg * 2).unwrap_or(0);
                let range_offset_pos = id_range_off + seg * 2;
                let id_range_offset = read_u16_be(data, range_offset_pos).unwrap_or(0);

                for cp in start_code..=end_code {
                    let gid = if id_range_offset == 0 {
                        (cp as i32 + id_delta as i32) as u16
                    } else {
                        let glyph_addr = range_offset_pos
                            + id_range_offset as usize
                            + ((cp - start_code) as usize) * 2;
                        let g = read_u16_be(data, glyph_addr).unwrap_or(0);
                        if g == 0 {
                            0
                        } else {
                            (g as i32 + id_delta as i32) as u16
                        }
                    };
                    if gid != 0 {
                        map.insert(cp as u32, gid);
                    }
                }
            }
        }
    }

    map
}

fn parse_hmtx_table(data: &[u8], off: usize, len: usize, num_h_metrics: u16) -> Vec<u16> {
    let mut widths = Vec::with_capacity(num_h_metrics as usize);
    for i in 0..num_h_metrics as usize {
        let entry = off + i * 4;
        if entry + 2 > off + len {
            break;
        }
        widths.push(read_u16_be(data, entry).unwrap_or(500));
    }
    widths
}

/// Returns the app-managed directory for user-imported fonts (never touches Windows system fonts).
pub fn imported_fonts_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("PDFToolbox").join("fonts")
}

/// Lists available Windows system fonts + user-imported fonts.
pub fn list_available_fonts() -> Vec<FontInfo> {
    let mut by_key: BTreeMap<String, FontInfo> = BTreeMap::new();

    // 1. User-imported fonts first
    let imp_dir = imported_fonts_dir();
    if imp_dir.is_dir() {
        scan_font_directory(&imp_dir, FontSource::Imported, &mut by_key);
    }

    // 2. Windows system fonts
    let mut system_dirs = Vec::new();
    if let Some(windir) = std::env::var_os("WINDIR") {
        system_dirs.push(PathBuf::from(windir).join("Fonts"));
    } else {
        system_dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        system_dirs.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("Windows")
                .join("Fonts"),
        );
    }

    for dir in system_dirs {
        if dir.is_dir() {
            scan_font_directory(&dir, FontSource::System, &mut by_key);
        }
    }

    let mut list: Vec<FontInfo> = by_key.into_values().collect();
    // Sort: imported first, then Traditional Chinese system fonts (msjh/mingliu/kaiu),
    // then other CJK-capable fonts, then alphabetical.
    fn font_priority(f: &FontInfo) -> u8 {
        if matches!(f.source, FontSource::Imported) {
            return 0;
        }
        let lower_path = f.path.to_ascii_lowercase();
        if lower_path.ends_with("\\msjh.ttc") || lower_path.ends_with("/msjh.ttc") {
            return 1;
        }
        if lower_path.ends_with("\\mingliu.ttc") || lower_path.ends_with("/mingliu.ttc") {
            return 2;
        }
        if lower_path.ends_with("\\kaiu.ttf") || lower_path.ends_with("/kaiu.ttf") {
            return 3;
        }
        if f.supports_cjk {
            return 4;
        }
        5
    }
    list.sort_by(|a, b| {
        font_priority(a)
            .cmp(&font_priority(b))
            .then_with(|| a.family.to_lowercase().cmp(&b.family.to_lowercase()))
    });
    list
}

fn scan_font_directory(dir: &Path, source: FontSource, out: &mut BTreeMap<String, FontInfo>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "ttf" && ext != "otf" && ext != "ttc" {
            continue;
        }
        // Only inspect reasonable-sized font files (< 48 MiB)
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.len() > 48 * 1024 * 1024 {
            continue;
        }
        let Ok(raw_bytes) = fs::read(&path) else {
            continue;
        };
        let bytes = if ext == "ttc" {
            match extract_ttf_from_ttc(&raw_bytes) {
                Ok(b) => b,
                Err(_) => continue,
            }
        } else {
            raw_bytes
        };
        let Ok(parsed) = parse_sfnt(&bytes) else {
            continue;
        };
        // Only expose TrueType outlines for PDF Type0/CIDFontType2 embedding, or note OTF
        let key = format!(
            "{}::{}",
            if matches!(source, FontSource::Imported) {
                "imp"
            } else {
                "sys"
            },
            parsed.postscript_name.to_lowercase()
        );
        if out.contains_key(&key) {
            continue;
        }
        let id = format!(
            "{}:{}",
            if matches!(source, FontSource::Imported) {
                "imp"
            } else {
                "sys"
            },
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&parsed.postscript_name)
        );
        out.insert(
            key,
            FontInfo {
                id,
                family: parsed.family,
                family_en: parsed.family_en,
                postscript_name: parsed.postscript_name,
                path: path.to_string_lossy().to_string(),
                source,
                format: parsed.format,
                embedding_allowed: parsed.embedding_allowed,
                embedding_note: parsed.embedding_note,
                supports_cjk: parsed.supports_cjk,
            },
        );
    }
}

/// Imports a user-selected .ttf or .otf font into the app's managed font directory.
/// Checks embedding permissions and rejects fonts that prohibit PDF embedding.
pub fn import_user_font(source_path: &Path) -> Result<FontInfo, String> {
    if !source_path.is_file() {
        return Err("找不到選取的字型檔案。".to_string());
    }
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ext == "ttc" {
        return Err("目前不支援 .ttc 字型集合，請選擇單一 .ttf 或 .otf 字型檔案。".to_string());
    }
    if ext != "ttf" && ext != "otf" {
        return Err("僅支援匯入 .ttf 或 .otf 字型檔案。".to_string());
    }

    let bytes = fs::read(source_path).map_err(|e| format!("無法讀取字型檔案：{e}"))?;
    let parsed = parse_sfnt(&bytes)?;

    if !parsed.embedding_allowed {
        return Err(parsed.embedding_note.unwrap_or_else(|| {
            "此字型的授權限制禁止嵌入 PDF，無法匯入使用。".to_string()
        }));
    }

    let dest_dir = imported_fonts_dir();
    fs::create_dir_all(&dest_dir).map_err(|e| format!("無法建立字型目錄：{e}"))?;

    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("無效的字型檔名。")?;
    let dest_path = dest_dir.join(file_name);
    fs::write(&dest_path, &bytes).map_err(|e| format!("無法複製字型至應用程式目錄：{e}"))?;

    Ok(FontInfo {
        id: format!("imp:{file_name}"),
        family: parsed.family,
        family_en: parsed.family_en,
        postscript_name: parsed.postscript_name,
        path: dest_path.to_string_lossy().to_string(),
        source: FontSource::Imported,
        format: parsed.format,
        embedding_allowed: parsed.embedding_allowed,
        embedding_note: parsed.embedding_note,
        supports_cjk: parsed.supports_cjk,
    })
}

/// Loads and parses a font file from disk (automatically extracting face 0 for .ttc collections).
pub fn load_font_bytes_and_parse(path: &Path) -> Result<(Vec<u8>, ParsedSfnt), String> {
    let raw_bytes = fs::read(path).map_err(|e| format!("無法讀取字型檔案：{e}"))?;
    let bytes = if raw_bytes.len() >= 4 && &raw_bytes[0..4] == b"ttcf" {
        extract_ttf_from_ttc(&raw_bytes)?
    } else {
        raw_bytes
    };
    let parsed = parse_sfnt(&bytes)?;
    if !parsed.embedding_allowed {
        return Err(parsed.embedding_note.unwrap_or_else(|| {
            "此字型禁止嵌入 PDF。".to_string()
        }));
    }
    Ok((bytes, parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_and_ttc_headers() {
        assert!(parse_sfnt(&[0, 1, 2]).is_err());
        let ttc = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01";
        let err = parse_sfnt(ttc).unwrap_err();
        assert!(err.contains(".ttc"));
    }

    #[test]
    fn lists_windows_system_fonts_without_panicking() {
        let fonts = list_available_fonts();
        // On Windows, C:\Windows\Fonts should have at least one TTF/OTF font
        assert!(!fonts.is_empty());
    }
}
