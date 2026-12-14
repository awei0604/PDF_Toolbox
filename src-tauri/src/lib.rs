pub mod commands;
pub mod engines;
pub mod fs_safe;
pub mod page_range;
pub mod tasks;

use tasks::TaskRegistry;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(TaskRegistry::default())
        .invoke_handler(tauri::generate_handler![
            commands::system::inspect_system_health,
            commands::system::get_temp_dir_stats,
            commands::system::clear_temp_files,
            commands::system::reveal_in_explorer,
            commands::compress::inspect_pdf_files,
            commands::compress::start_compression_batch,
            commands::compress::cancel_compression_batch,
            commands::merge_split::start_merge_job,
            commands::merge_split::start_split_job,
            commands::merge_split::cancel_task,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PDF Toolbox application");
}
