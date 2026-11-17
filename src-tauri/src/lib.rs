mod commands;
mod crypto;
mod db;
mod ssh;
mod state;
mod storage;
mod transfer;

use commands::*;
use state::AppState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let key = crypto::load_or_create_key(&dir)?;
            let connections = storage::load(&dir, &key)?;
            app.manage(AppState::new(dir, key, connections));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_connections,
            save_connection,
            remove_connection,
            test_connection,
            connect,
            disconnect,
            list_databases,
            list_tables,
            execute_query,
            fetch_table_page,
            export_table,
            import_table,
            dump_database,
            restore_database,
            insert_row,
            update_row,
            delete_row,
        ])
        .run(tauri::generate_context!())
        .expect("error while running okzRdb");
}
