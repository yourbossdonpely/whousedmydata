// WhoUsedMyData network backend (MVP).
pub mod commands;
pub mod db;
pub mod devices;
pub mod net;
pub mod rates;
pub mod starlink;

#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::list_devices,
            commands::rescan_devices,
            commands::list_interfaces,
            commands::get_gateway,
            commands::device_rollups,
            commands::block_card,
            commands::router_probe_note,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
