pub mod commands;
pub mod engines;
pub mod fs_safe;
pub mod page_range;
pub mod preview_protocol;
pub mod tasks;

use preview_protocol::{serve_preview_request, PreviewRegistry};
use tauri::Manager;
use tasks::TaskRegistry;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(TaskRegistry::default())
        .manage(PreviewRegistry::default())
        .register_asynchronous_uri_scheme_protocol("pdfpreview", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let registry = app.state::<PreviewRegistry>();
                let response = serve_preview_request(&registry, &request);
                responder.respond(response);
            });
        })
        .invoke_handler(tauri::generate_handler![
            commands::system::inspect_system_health,
            commands::system::get_temp_dir_stats,
            commands::system::clear_temp_files,
            commands::system::reveal_in_explorer,
            commands::system::open_external_url,
            commands::compress::inspect_pdf_files,
            commands::compress::start_compression_batch,
            commands::merge_split::start_merge_job,
            commands::merge_split::start_split_job,
            commands::merge_split::cancel_task,
            commands::page_manage::open_preview_pdf,
            commands::page_manage::release_preview_pdfs,
            commands::page_manage::start_page_compose_job,
            commands::convert::inspect_image_files,
            commands::convert::save_rendered_page_image,
            commands::convert::save_extracted_text,
            commands::convert::start_images_to_pdf_job,
            commands::security::inspect_pdf_info,
            commands::pdf_metadata::save_pdf_metadata,
            commands::security::start_security_job,
            commands::editor::editor_inspect_document,
            commands::editor::editor_inspect_page,
            commands::editor::editor_list_fonts,
            commands::editor::editor_import_font,
            commands::editor::editor_read_font_data,
            commands::editor::editor_build_clean_page_pdf,
            commands::editor::editor_extract_native_image_preview,
            commands::editor::editor_save_document,
            commands::office_convert::inspect_office_engine,
            commands::office_convert::inspect_office_files,
            commands::office_convert::start_office_to_pdf_batch,
            commands::editor::editor_read_image_preview,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PDF Toolbox application");
}
