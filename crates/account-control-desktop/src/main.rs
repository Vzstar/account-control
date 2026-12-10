#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use account_control_desktop::activation::DesktopLaunch;
use account_control_desktop::runtime::{
    init_desktop_tracing, DesktopBootstrapPayload, DesktopRuntime, DesktopRuntimeConfig,
};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewWindowBuilder, WindowEvent};
use tracing::{error, info};

const MAIN_WINDOW_LABEL: &str = "main";
const TRAY_ID: &str = "account-control-tray";
const MENU_STATUS_ID: &str = "status";
const MENU_OPEN_ID: &str = "open";
const MENU_QUIT_ID: &str = "quit";
const SHUTDOWN_GRACE_SECS: u64 = 10;

struct DesktopState {
    runtime: Arc<DesktopRuntime>,
}

#[tauri::command]
fn get_desktop_bootstrap(state: tauri::State<'_, DesktopState>) -> DesktopBootstrapPayload {
    state.runtime.bootstrap_payload()
}

fn reveal_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn trigger_graceful_exit(app: AppHandle, runtime: Arc<DesktopRuntime>, exiting: Arc<AtomicBool>) {
    if exiting.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        info!("tray exit requested; starting graceful desktop shutdown");
        match runtime
            .graceful_shutdown(Duration::from_secs(SHUTDOWN_GRACE_SECS))
            .await
        {
            Ok(report) => info!(?report, "desktop graceful shutdown complete"),
            Err(err) => error!(%err, "desktop graceful shutdown encountered error"),
        }
        app.exit(0);
    });
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir().ok();
            let resource_dir = app.path().resource_dir().ok();
            let config =
                DesktopRuntimeConfig::from_desktop_paths(app_data_dir.as_deref(), resource_dir);
            let DesktopLaunch::Primary(data_dir_lock, activation) =
                DesktopLaunch::claim(&config.data_dir)?
            else {
                app.handle().exit(0);
                return Ok(());
            };
            if let Some(log_path) = init_desktop_tracing(&config.data_dir) {
                info!(log_file = %log_path.display(), "desktop file logging initialized");
            }

            let runtime = tauri::async_runtime::block_on(DesktopRuntime::start_locked(
                data_dir_lock,
                config.resource_dir,
                config.scheduler_tick_interval,
            ))?;
            let runtime = Arc::new(runtime);
            let exiting = Arc::new(AtomicBool::new(false));

            app.manage(DesktopState {
                runtime: Arc::clone(&runtime),
            });

            let status_item = MenuItem::with_id(
                app,
                MENU_STATUS_ID,
                "账号矩阵控制台 · 后台运行中",
                false,
                None::<&str>,
            )?;
            let open_item =
                MenuItem::with_id(app, MENU_OPEN_ID, "打开主界面", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, MENU_QUIT_ID, "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&status_item, &open_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
                .tooltip("账号矩阵控制台")
                .menu(&menu)
                .show_menu_on_left_click(false);

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }

            let runtime_for_menu = Arc::clone(&runtime);
            let exiting_for_menu = Arc::clone(&exiting);
            tray_builder
                .on_menu_event(move |app_handle, event| match event.id().as_ref() {
                    MENU_OPEN_ID => reveal_main_window(app_handle),
                    MENU_QUIT_ID => trigger_graceful_exit(
                        app_handle.clone(),
                        Arc::clone(&runtime_for_menu),
                        Arc::clone(&exiting_for_menu),
                    ),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        reveal_main_window(tray.app_handle());
                    }
                })
                .build(app)?;

            let window_config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == MAIN_WINDOW_LABEL)
                .expect("main window configuration");
            let window = WebviewWindowBuilder::from_config(app, window_config)?
                .visible(false)
                .build()?;

            let activation_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(err) = activation
                    .serve(move || {
                        if exiting.load(Ordering::Acquire) {
                            return false;
                        }
                        let app = activation_app.clone();
                        activation_app
                            .run_on_main_thread(move || reveal_main_window(&app))
                            .is_ok()
                    })
                    .await
                {
                    error!(%err, "desktop activation listener stopped");
                }
            });

            window.show()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![get_desktop_bootstrap])
        .run(tauri::generate_context!())
        .expect("error while running AccountControl desktop application");
}
