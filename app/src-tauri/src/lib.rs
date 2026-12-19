// WhoUsedMyData network backend (MVP).
pub mod capture;
pub mod commands;
pub mod db;
pub mod devices;
pub mod grpc;
pub mod hpack;
pub mod net;
pub mod oui;
pub mod proto;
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            // Background live-rate ticker: every 2 s the last scan's MACs
            // are re-sampled and `rates-tick` is emitted (no-op before the
            // first scan). The 2 s remote-counter cache inside makes this
            // cheap; the frontend keeps polling as fallback.
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("wumd-rates-ticker".to_string())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    crate::commands::emit_live_tick(&handle);
                })
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::list_devices,
            commands::rescan_devices,
            commands::list_interfaces,
            commands::get_gateway,
            commands::device_rollups,
            commands::block_card,
            commands::router_probe_note,
            commands::router_probe,
            commands::capture_status,
            commands::capture_sample,
            commands::get_device,
            commands::set_nickname,
            commands::get_totals,
            commands::get_history,
            commands::get_block_info,
            commands::export_usage,
            commands::get_settings,
            commands::set_settings,
            commands::list_alerts,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
