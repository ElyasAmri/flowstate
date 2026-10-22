mod commands;
use commands::{channels, flows, run};
#[cfg(target_os = "windows")]
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Restore each window's last size and position on launch, and save them
        // on exit. Registered first so it applies as windows are created.
        // Deliberately NOT restoring MAXIMIZED/FULLSCREEN: on macOS a fullscreen
        // window is its own Space, so restoring that flag onto a second monitor
        // switches that monitor's desktop. Size + position alone is what we want.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::POSITION,
                )
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .setup(|_app| {
            #[cfg(target_os = "windows")]
            _app.get_webview_window("main")
                .expect("main window")
                .set_decorations(false)?;

            // Dev builds advertise in the launch main worktree. The first
            // Maestro tauri call claims the app and opens the owner's bridge.
            // Release builds omit this remote-control surface.
            #[cfg(debug_assertions)]
            maestro_tauri_connect::attach(_app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            flows::project_dir,
            flows::list_flows,
            flows::read_flow,
            flows::write_flow,
            flows::write_maestro_flow,
            flows::delete_flow,
            flows::delete_maestro_flow,
            channels::list_channels,
            channels::read_channel,
            channels::write_channel,
            channels::delete_channel,
            run::run_shell,
            run::list_agent_backends,
            run::run_agent
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
