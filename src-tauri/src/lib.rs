mod commands;
mod connect;
mod crypto;
mod db;
mod errcode;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod live_tests_pg;
mod policy;
mod ssh;
mod state;
mod storage;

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
            let policy = policy::load(&dir);
            app.manage(AppState::new(dir, key, connections, policy));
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
            list_columns,
            execute_query,
            fetch_table_page,
            export_table,
            import_table,
            dump_database,
            restore_database,
            get_policy,
            list_objects,
            count_objects,
            show_definition,
            drop_object,
            list_users,
            show_grants,
            create_user,
            drop_user,
            grant_privileges,
            revoke_privileges,
            set_policy,
            insert_row,
            update_row,
            delete_row,
            drop_table,
            truncate_table,
        ])
        .run(tauri::generate_context!())
        .expect("error while running okzRdb");
}
