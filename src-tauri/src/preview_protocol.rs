use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::http::{header, Method, Request, Response, StatusCode};

const MAX_SINGLE_READ_BYTES: u64 = 16 * 1024 * 1024;

/// Whitelist of user-opened PDF files authorized for WebView preview via `pdfpreview://`.
#[derive(Default)]
pub struct PreviewRegistry {
    by_id: Mutex<HashMap<String, PathBuf>>,
}

impl PreviewRegistry {
    pub fn register_file(&self, path: PathBuf) -> String {
        let canonical = std::fs::canonicalize(&path).unwrap_or(path);
        if let Ok(mut map) = self.by_id.lock() {
            if let Some((existing_id, _)) = map.iter().find(|(_, p)| *p == &canonical) {
                return existing_id.clone();
            }
            let id = uuid::Uuid::new_v4().to_string();
            map.insert(id.clone(), canonical);
            id
        } else {
            uuid::Uuid::new_v4().to_string()
        }
    }

    pub fn get_path(&self, doc_id: &str) -> Option<PathBuf> {
        self.by_id
            .lock()
            .ok()
            .and_then(|map| map.get(doc_id).cloned())
    }

    pub fn unregister(&self, doc_id: &str) {
        if let Ok(mut map) = self.by_id.lock() {
            map.remove(doc_id);
        }
    }
}

fn with_cors(builder: tauri::http::response::Builder) -> tauri::http::response::Builder {
    builder
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range, Content-Type")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Length, Content-Range, Accept-Ranges",
        )
        .header(header::ACCEPT_RANGES, "bytes")
}

/// Parses an HTTP `Range: bytes=start-end` header against `total_len`.
pub fn parse_byte_range(range_header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    // Handle first range only
    let first = spec.split(',').next()?.trim();
    let (start_str, end_str) = first.split_once('-')?;

    if start_str.is_empty() {
        // Suffix range `bytes=-N`
        let suffix_len = end_str.parse::<u64>().ok()?;
        if suffix_len == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix_len);
        Some((start, total_len - 1))
    } else {
        let start = start_str.parse::<u64>().ok()?;
        if start >= total_len {
            return None;
        }
        let end = if end_str.is_empty() {
            (start + MAX_SINGLE_READ_BYTES - 1).min(total_len - 1)
        } else {
            end_str.parse::<u64>().ok()?.min(total_len - 1)
        };
        if start > end {
            return None;
        }
        let capped_end = end.min(start + MAX_SINGLE_READ_BYTES - 1);
        Some((start, capped_end))
    }
}

pub fn serve_preview_request(
    registry: &PreviewRegistry,
    request: &Request<Vec<u8>>,
) -> Response<Vec<u8>> {
    if request.method() == Method::OPTIONS {
        return with_cors(Response::builder().status(StatusCode::NO_CONTENT))
            .body(Vec::new())
            .unwrap();
    }

    let doc_id = request.uri().path().trim_matches('/');
    let Some(path) = registry.get_path(doc_id) else {
        return with_cors(Response::builder().status(StatusCode::NOT_FOUND))
            .body(b"Not Found".to_vec())
            .unwrap();
    };

    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(_) => {
            return with_cors(Response::builder().status(StatusCode::NOT_FOUND))
                .body(b"File Unavailable".to_vec())
                .unwrap();
        }
    };

    let total_len = match file.metadata() {
        Ok(m) => m.len(),
        Err(_) => {
            return with_cors(Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR))
                .body(Vec::new())
                .unwrap();
        }
    };

    if request.method() == Method::HEAD {
        return with_cors(
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/pdf")
                .header(header::CONTENT_LENGTH, total_len.to_string()),
        )
        .body(Vec::new())
        .unwrap();
    }

    if let Some(range_val) = request
        .headers()
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
    {
        let Some((start, end)) = parse_byte_range(range_val, total_len) else {
            return with_cors(
                Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}")),
            )
            .body(Vec::new())
            .unwrap();
        };

        let chunk_len = (end - start + 1) as usize;
        let mut buf = Vec::with_capacity(chunk_len);
        if file.seek(SeekFrom::Start(start)).is_err()
            || file.take(chunk_len as u64).read_to_end(&mut buf).is_err()
        {
            return with_cors(Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR))
                .body(Vec::new())
                .unwrap();
        }

        return with_cors(
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, "application/pdf")
                .header(header::CONTENT_LENGTH, buf.len().to_string())
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {start}-{end}/{total_len}"),
                ),
        )
        .body(buf)
        .unwrap();
    }

    // Non-range GET fallback (capped to avoid unbounded memory allocation on huge files).
    let read_len = total_len.min(MAX_SINGLE_READ_BYTES) as usize;
    let mut buf = Vec::with_capacity(read_len);
    if file.take(read_len as u64).read_to_end(&mut buf).is_err() {
        return with_cors(Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR))
            .body(Vec::new())
            .unwrap();
    }

    with_cors(
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/pdf")
            .header(header::CONTENT_LENGTH, buf.len().to_string()),
    )
    .body(buf)
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_suffix_byte_ranges() {
        assert_eq!(parse_byte_range("bytes=0-65535", 200_000), Some((0, 65535)));
        assert_eq!(
            parse_byte_range("bytes=190000-250000", 200_000),
            Some((190_000, 199_999))
        );
        assert_eq!(
            parse_byte_range("bytes=-1024", 200_000),
            Some((198_976, 199_999))
        );
        assert_eq!(parse_byte_range("bytes=200000-200010", 200_000), None);
        assert_eq!(parse_byte_range("bytes=50-20", 200_000), None);
    }

    #[test]
    fn serves_partial_content_only_for_whitelisted_doc_ids() {
        let dir = crate::fs_safe::app_temp_dir()
            .unwrap()
            .join(format!("preview_proto_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("sample.pdf");
        std::fs::write(&pdf_path, b"0123456789ABCDEF").unwrap();

        let registry = PreviewRegistry::default();

        // Unregistered ID must return 404.
        let unauth_req = Request::builder()
            .method(Method::GET)
            .uri("http://pdfpreview.localhost/not-registered")
            .body(Vec::new())
            .unwrap();
        let unauth_res = serve_preview_request(&registry, &unauth_req);
        assert_eq!(unauth_res.status(), StatusCode::NOT_FOUND);

        // Registered ID with Range header must return 206 and exact slice.
        let doc_id = registry.register_file(pdf_path);
        let range_req = Request::builder()
            .method(Method::GET)
            .uri(format!("http://pdfpreview.localhost/{doc_id}"))
            .header(header::RANGE, "bytes=4-9")
            .body(Vec::new())
            .unwrap();
        let range_res = serve_preview_request(&registry, &range_req);
        assert_eq!(range_res.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(range_res.body().as_slice(), b"456789");

        registry.unregister(&doc_id);
        let after_release = serve_preview_request(&registry, &range_req);
        assert_eq!(after_release.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
