mod commands;
mod config;
mod error;
mod models;
mod util;

use std::sync::Arc;

use commands::fs::OpState;
use commands::phone_share::PhoneShareState;
use commands::terminal::TerminalState;
use commands::search::SearchState;
use commands::watcher::WatchState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_drag::init())
        .manage(OpState::default())
        .manage(PhoneShareState::default())
        .manage(SearchState::default())
        .manage(WatchState::default())
        .manage(Arc::new(TerminalState::default()))
        .invoke_handler(tauri::generate_handler![
            commands::system::home_dir,
            commands::system::get_system_dirs,
            commands::system::list_drives,
            commands::system::disk_space,
            commands::system::get_file_info,
            commands::system::dir_stats,
            commands::system::properties_info,
            commands::system::begin_properties_stats,
            commands::system::end_properties_stats,
            commands::system::properties_stats,
            commands::clipboard::write_file_clipboard,
            commands::clipboard::read_file_clipboard,
            commands::clipboard::inspect_file_clipboard,
            commands::clipboard::paste_virtual_clipboard,
            commands::shell_menu::show_windows_shell_menu,
            commands::compare::compare_files,
            commands::fs::list_dir,
            commands::fs::perf_log,
            commands::fs::mkdir,
            commands::fs::create_file,
            commands::fs::rename,
            commands::fs::delete_to_trash,
            commands::fs::delete_permanent,
            commands::fs::check_conflicts,
            commands::fs::copy_files,
            commands::fs::move_files,
            commands::fs::default_transfer_kind,
            commands::fs::cancel_operation,
            commands::fs::set_file_permissions,
            commands::file_users::find_file_users,
            commands::file_users::terminate_file_user,
            commands::phone_share::start_phone_share,
            commands::phone_share::stop_phone_share,
            commands::phone_share::phone_share_status,
            commands::phone_share::phone_share_qr,
            commands::search::search_files,
            commands::search::cancel_search,
            commands::launchers::list_launchers,
            commands::launchers::save_launcher,
            commands::launchers::delete_launcher,
            commands::launchers::open_with_launcher,
            commands::launchers::open_default,
            commands::launchers::print_file,
            commands::launchers::reveal_in_file_manager,
            commands::network::list_network_locations,
            commands::network::save_network_location,
            commands::network::delete_network_location,
            commands::network::mount_network_location,
            commands::network::unmount_network_location,
            commands::sftp::sftp_save_password,
            commands::sftp::sftp_load_password,
            commands::sftp::sftp_delete_password,
            commands::preview::read_preview,
            commands::preview::read_file_range,
            commands::preview::get_thumbnail,
            commands::watcher::watch_dir,
            commands::watcher::unwatch_dir,
            commands::terminal::terminal_list_shell_profiles,
            commands::terminal::terminal_spawn_shell,
            commands::terminal::terminal_open_elevated,
            commands::terminal::terminal_list_serial_ports,
            commands::terminal::terminal_spawn_serial,
            commands::terminal::terminal_serial_set_log,
            commands::terminal::terminal_serial_set_control,
            commands::terminal::terminal_serial_send_file,
            commands::terminal::terminal_serial_cancel_send,
            commands::terminal::terminal_write,
            commands::terminal::terminal_resize,
            commands::terminal::terminal_kill,
            config::load_settings,
            config::save_settings,
            config::load_demo_scene,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // app 結束時終止全部 shell process 並關閉 serial port
            if let tauri::RunEvent::Exit = event {
                // 把 OLE 剪貼簿的 HGLOBAL 格式落地，app 關閉後 Explorer 仍可貼上
                commands::clipboard::flush_clipboard();
                use tauri::Manager;
                if let Some(state) = app_handle.try_state::<Arc<TerminalState>>() {
                    state.kill_all();
                }
                if let Some(state) = app_handle.try_state::<PhoneShareState>() {
                    state.stop();
                }
            }
        });
}
