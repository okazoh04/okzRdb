mod commands;
mod db;
mod state;

use commands::*;
use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            test_connection,
            connect,
            disconnect,
            list_databases,
            list_tables,
            execute_query,
        ])
        .run(tauri::generate_context!())
        .expect("error while running okzRdb");
}
