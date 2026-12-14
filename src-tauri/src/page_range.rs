use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum SplitMode {
    /// Output every single page as an independent PDF.
    EachPage,
    /// Split into multiple PDFs, one per comma/semicolon-separated range (e.g. "1-3, 4-6, 7").
    Ranges { spec: String },
    /// Split every N pages (e.g. N=2 on 5 pages -> 1-2, 3-4, 5).
    EveryNPages { every: u32 },
    /// Extract specified pages/ranges into a single PDF (e.g. "1, 3, 5-7").
    ExtractPages { spec: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitChunk {
    /// Suffix appended to source file stem, e.g. "_p01" or "_p1-3" or "_extracted".
    pub suffix: String,
    /// Validated qpdf page range string, e.g. "1", "1-3", or "1,3,5-7".
    pub qpdf_range: String,
    /// Exact expected page count in this output file.
    pub expected_pages: u32,
}

/// Parses a single range token like `"3"` or `"2-5"` against `1..=total_pages`.
fn parse_single_range_token(token: &str, total_pages: u32) -> Result<(u32, u32), String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("頁碼範圍不可包含空白項目。".to_string());
    }

    if let Some((left, right)) = trimmed.split_once('-') {
        let start_str = left.trim();
        let end_str = right.trim();
        if start_str.is_empty() || end_str.is_empty() || end_str.contains('-') {
            return Err(format!("頁碼格式錯誤：「{trimmed}」。請使用如 1-3 的格式。"));
        }
        let start = start_str
            .parse::<u32>()
            .map_err(|_| format!("無效的起始頁碼：「{start_str}」。"))?;
        let end = end_str
            .parse::<u32>()
            .map_err(|_| format!("無效的結束頁碼：「{end_str}」。"))?;

        validate_bounds(start, end, total_pages, trimmed)?;
        Ok((start, end))
    } else {
        let page = trimmed
            .parse::<u32>()
            .map_err(|_| format!("無效的頁碼：「{trimmed}」。請輸入正整數。"))?;
        validate_bounds(page, page, total_pages, trimmed)?;
        Ok((page, page))
    }
}

fn validate_bounds(start: u32, end: u32, total_pages: u32, raw: &str) -> Result<(), String> {
    if start == 0 || end == 0 {
        return Err(format!("頁碼必須從 1 開始：「{raw}」。"));
    }
    if start > total_pages || end > total_pages {
        return Err(format!(
            "頁碼「{raw}」超出文件總頁數 {total_pages} 頁。"
        ));
    }
    if start > end {
        return Err(format!(
            "起始頁碼不可大於結束頁碼：「{raw}」。"
        ));
    }
    Ok(())
}

/// Builds validated split/extraction chunks for a document with `total_pages`.
pub fn build_split_chunks(mode: &SplitMode, total_pages: u32) -> Result<Vec<SplitChunk>, String> {
    if total_pages == 0 {
        return Err("文件沒有可分割的頁面。".to_string());
    }

    match mode {
        SplitMode::EachPage => {
            let width = total_pages.to_string().len().max(2);
            let mut chunks = Vec::with_capacity(total_pages as usize);
            for p in 1..=total_pages {
                chunks.push(SplitChunk {
                    suffix: format!("_p{p:0width$}"),
                    qpdf_range: p.to_string(),
                    expected_pages: 1,
                });
            }
            Ok(chunks)
        }

        SplitMode::EveryNPages { every } => {
            if *every == 0 {
                return Err("每份頁數必須至少為 1 頁。".to_string());
            }
            let mut chunks = Vec::new();
            let mut start = 1u32;
            while start <= total_pages {
                let end = (start.saturating_add(*every - 1)).min(total_pages);
                let suffix = if start == end {
                    format!("_p{start}")
                } else {
                    format!("_p{start}-{end}")
                };
                let qpdf_range = if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                };
                chunks.push(SplitChunk {
                    suffix,
                    qpdf_range,
                    expected_pages: end - start + 1,
                });
                start = end + 1;
            }
            Ok(chunks)
        }

        SplitMode::Ranges { spec } => {
            let trimmed = spec.trim();
            if trimmed.is_empty() {
                return Err("請輸入頁碼範圍，例如 1-3, 4-6。".to_string());
            }

            let tokens: Vec<&str> = trimmed
                .split([',', ';', '，', '；', '\n'])
                .collect();
            let mut chunks = Vec::with_capacity(tokens.len());

            for token in tokens {
                let (start, end) = parse_single_range_token(token, total_pages)?;
                let suffix = if start == end {
                    format!("_p{start}")
                } else {
                    format!("_p{start}-{end}")
                };
                let qpdf_range = if start == end {
                    start.to_string()
                } else {
                    format!("{start}-{end}")
                };
                chunks.push(SplitChunk {
                    suffix,
                    qpdf_range,
                    expected_pages: end - start + 1,
                });
            }

            if chunks.is_empty() {
                return Err("請輸入至少一組有效的頁碼範圍。".to_string());
            }
            Ok(chunks)
        }

        SplitMode::ExtractPages { spec } => {
            let trimmed = spec.trim();
            if trimmed.is_empty() {
                return Err("請輸入要擷取的頁碼，例如 1, 3, 5-7。".to_string());
            }

            let tokens: Vec<&str> = trimmed
                .split([',', ';', '，', '；', '\n'])
                .collect();
            let mut normalized_parts = Vec::with_capacity(tokens.len());
            let mut total_expected = 0u32;

            for token in tokens {
                let (start, end) = parse_single_range_token(token, total_pages)?;
                if start == end {
                    normalized_parts.push(start.to_string());
                } else {
                    normalized_parts.push(format!("{start}-{end}"));
                }
                total_expected += end - start + 1;
            }

            if normalized_parts.is_empty() {
                return Err("請輸入至少一個有效的頁碼。".to_string());
            }

            Ok(vec![SplitChunk {
                suffix: "_extracted".to_string(),
                qpdf_range: normalized_parts.join(","),
                expected_pages: total_expected,
            }])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_each_page_and_every_n_chunks() {
        let each = build_split_chunks(&SplitMode::EachPage, 3).unwrap();
        assert_eq!(each.len(), 3);
        assert_eq!(each[0].suffix, "_p01");
        assert_eq!(each[2].qpdf_range, "3");

        let every = build_split_chunks(&SplitMode::EveryNPages { every: 2 }, 5).unwrap();
        assert_eq!(every.len(), 3);
        assert_eq!(every[0].qpdf_range, "1-2");
        assert_eq!(every[0].expected_pages, 2);
        assert_eq!(every[2].qpdf_range, "5");
        assert_eq!(every[2].expected_pages, 1);
    }

    #[test]
    fn builds_ranges_and_extract_pages_and_rejects_invalid_specs() {
        let ranges = build_split_chunks(
            &SplitMode::Ranges {
                spec: "1-2, 4, 5-6".to_string(),
            },
            6,
        )
        .unwrap();
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[1].qpdf_range, "4");
        assert_eq!(ranges[2].expected_pages, 2);

        let extracted = build_split_chunks(
            &SplitMode::ExtractPages {
                spec: "1, 3-5, 2".to_string(),
            },
            6,
        )
        .unwrap();
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].qpdf_range, "1,3-5,2");
        assert_eq!(extracted[0].expected_pages, 5);

        // Out of bounds
        assert!(build_split_chunks(
            &SplitMode::Ranges {
                spec: "1-7".to_string()
            },
            6
        )
        .is_err());

        // Zero page
        assert!(build_split_chunks(
            &SplitMode::Ranges {
                spec: "0-2".to_string()
            },
            6
        )
        .is_err());

        // Reversed range
        assert!(build_split_chunks(
            &SplitMode::Ranges {
                spec: "4-2".to_string()
            },
            6
        )
        .is_err());

        // Empty token
        assert!(build_split_chunks(
            &SplitMode::ExtractPages {
                spec: "1,,3".to_string()
            },
            6
        )
        .is_err());
    }
}
