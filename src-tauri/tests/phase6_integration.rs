use lopdf::content::{Content, Operation};
use lopdf::{dictionary, Document, Object, Stream};
use pdf_toolbox_lib::engines::qpdf::{QpdfAdapter, QpdfInput};
use pdf_toolbox_lib::engines::{CancellationToken, EngineError, PdfEngineAdapter};
use pdf_toolbox_lib::fs_safe;
use pdf_toolbox_lib::preview_protocol::{serve_preview_request, PreviewRegistry};
use std::fs;
use std::path::{Path, PathBuf};

fn create_multipage_pdf(path: &Path, page_count: u32) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! {
            "F1" => font_id,
        },
    });

    let mut kids = Vec::with_capacity(page_count as usize);
    for idx in 1..=page_count {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 14.into()]),
                Operation::new("Td", vec![72.into(), 720.into()]),
                Operation::new(
                    "Tj",
                    vec![Object::string_literal(format!("Phase 6 Integration Test Page {idx}"))],
                ),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        kids.push(page_id.into());
    }

    let pages = dictionary! {
        "Type" => "Pages",
        "Kids" => kids,
        "Count" => page_count as i64,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(path).unwrap();
}

fn make_test_dir(tag: &str) -> PathBuf {
    let dir = fs_safe::app_temp_dir()
        .unwrap()
        .join(format!("phase6_{tag}_{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn large_pdf_120_pages_optimize_extract_and_range_preview() {
    let dir = make_test_dir("large_pdf");
    let src = dir.join("large_120_pages.pdf");
    create_multipage_pdf(&src, 120);
    let original_bytes = fs::read(&src).unwrap();

    let adapter = QpdfAdapter::new(None);
    let (_tx, cancel) = CancellationToken::pair();

    let count_out = adapter
        .execute(
            QpdfInput::ShowPageCount {
                input_path: src.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();
    assert_eq!(count_out.stdout.trim(), "120");

    let optimized = dir.join("large_120_pages_optimized.pdf");
    adapter
        .execute(
            QpdfInput::OptimizeStructure {
                input_path: src.clone(),
                output_path: optimized.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();
    adapter
        .execute(
            QpdfInput::Check {
                input_path: optimized.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();
    let opt_count = adapter
        .execute(
            QpdfInput::ShowPageCount {
                input_path: optimized.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();
    assert_eq!(opt_count.stdout.trim(), "120");

    let extracted = dir.join("large_subset.pdf");
    adapter
        .execute(
            QpdfInput::ExtractPages {
                input_path: src.clone(),
                page_spec: "1-5,116-120".to_string(),
                output_path: extracted.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();
    let ext_count = adapter
        .execute(
            QpdfInput::ShowPageCount {
                input_path: extracted.clone(),
            },
            cancel,
        )
        .await
        .unwrap();
    assert_eq!(ext_count.stdout.trim(), "10");

    // Verify independent preview registrations get distinct session docIds
    let registry = PreviewRegistry::default();
    let doc_id_a = registry.register_file(src.clone());
    let doc_id_b = registry.register_file(src.clone());
    assert_ne!(doc_id_a, doc_id_b);

    registry.unregister(&doc_id_b);
    let req = tauri::http::Request::builder()
        .uri(format!("http://pdfpreview.localhost/{doc_id_a}"))
        .header("range", "bytes=0-1023")
        .body(Vec::new())
        .unwrap();
    let resp = serve_preview_request(&registry, &req);
    assert_eq!(resp.status(), 206);
    assert_eq!(resp.body().len(), 1024);

    assert_eq!(fs::read(&src).unwrap(), original_bytes);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn corrupt_pdf_rejected_across_operations() {
    let dir = make_test_dir("corrupt");
    let corrupt = dir.join("broken.pdf");
    fs::write(&corrupt, b"%PDF-1.7\nthis is not valid pdf content\n%%EOF").unwrap();

    let adapter = QpdfAdapter::new(None);
    let (_tx, cancel) = CancellationToken::pair();

    assert!(adapter
        .execute(
            QpdfInput::Check {
                input_path: corrupt.clone(),
            },
            cancel.clone(),
        )
        .await
        .is_err());

    assert!(adapter
        .execute(
            QpdfInput::ShowPageCount {
                input_path: corrupt.clone(),
            },
            cancel.clone(),
        )
        .await
        .is_err());

    let out = dir.join("should_not_succeed.pdf");
    assert!(adapter
        .execute(
            QpdfInput::OptimizeStructure {
                input_path: corrupt.clone(),
                output_path: out,
            },
            cancel,
        )
        .await
        .is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn chinese_and_special_character_paths_work_end_to_end() {
    let base = make_test_dir("special_chars");
    let nested = base.join("中文資料夾 (Phase 6) [v1] #1 & % + '檔案'");
    fs::create_dir_all(&nested).unwrap();

    let pdf_a = nested.join("第一份 文件 (A) [2026].pdf");
    let pdf_b = nested.join("第二份_文件 & 測試 #2.pdf");
    create_multipage_pdf(&pdf_a, 2);
    create_multipage_pdf(&pdf_b, 3);

    let merged = nested.join("合併結果 (完整) #1.pdf");
    let adapter = QpdfAdapter::new(None);
    let (_tx, cancel) = CancellationToken::pair();

    adapter
        .execute(
            QpdfInput::MergeFiles {
                input_paths: vec![pdf_a.clone(), pdf_b.clone()],
                output_path: merged.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();

    adapter
        .execute(
            QpdfInput::Check {
                input_path: merged.clone(),
            },
            cancel.clone(),
        )
        .await
        .unwrap();

    let count = adapter
        .execute(
            QpdfInput::ShowPageCount {
                input_path: merged,
            },
            cancel,
        )
        .await
        .unwrap();
    assert_eq!(count.stdout.trim(), "5");

    let _ = fs::remove_dir_all(&base);
}

#[tokio::test]
async fn cancellation_and_temp_cleanup_only_remove_app_temp_files() {
    let dir = make_test_dir("cancel_cleanup");
    let src = dir.join("source.pdf");
    create_multipage_pdf(&src, 5);
    let out = dir.join("cancelled_out.pdf");

    let adapter = QpdfAdapter::new(None);
    let (tx, cancel) = CancellationToken::pair();
    let _ = tx.send(true);

    let res = adapter
        .execute(
            QpdfInput::OptimizeStructure {
                input_path: src,
                output_path: out.clone(),
            },
            cancel,
        )
        .await;
    assert!(matches!(res, Err(EngineError::Cancelled { .. })));
    assert!(!out.exists());

    let temp_file = fs_safe::create_temp_pdf_path("phase6_cleanup_test").unwrap();
    fs::write(&temp_file, b"temp").unwrap();
    assert!(temp_file.is_file());
    fs_safe::cleanup_temp_file(&temp_file);
    assert!(!temp_file.exists());

    let _ = fs::remove_dir_all(&dir);
}
