mod commands;
use commands::{channels, flows, run};
#[cfg(target_os = "windows")]
use tauri::Manager;

#[tauri::command]
fn shell_ready(window: tauri::WebviewWindow) -> tauri::Result<()> {
    if cfg!(windows) && window.label() == "main" {
        window.show()?;
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(windows)]
    {
        // Match the fixed #18181b canvas before WebView2 paints its first frame.
        std::env::set_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR", "FF18181B");
        let main = &mut context.config_mut().app.windows[0];
        main.background_color = Some(tauri::window::Color(24, 24, 27, 255));
        main.visible = false;
    }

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
            shell_ready,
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
        .run(context)
        .expect("error while running tauri application");
}
