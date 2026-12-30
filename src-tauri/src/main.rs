#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod updater;
mod workspaces;
use anyhow::Context;
use docketed_core::{evidence, model};
use docketed_mcp as mcp;
use docketed_sqlite::SqliteStore;
use docketed_storage::Service;
use std::{fs, io::Write, net::SocketAddr, sync::Arc};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, State,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
async fn ticket(
    state: State<'_, workspaces::Registry>,
    workspace: String,
    operation: model::Operation,
) -> Result<serde_json::Value, String> {
    #[cfg(debug_assertions)]
    if matches!(&operation, model::Operation::SearchTickets(_)) {
        if let Some(path) = std::env::var_os("DOCKETED_TEST_DIR") {
            let _ = fs::write(
                std::path::PathBuf::from(path).join("ready"),
                std::process::id().to_string(),
            );
        }
    }
    let edit = matches!(&operation, model::Operation::UpdateTicket(_));
    state
        .client(&workspace)?
        .run(operation)
        .await
        .map_err(|e| match e {
            docketed_client::Error::Conflict(_) if edit => {
                "This ticket has changed since you opened it. Reopen the ticket and try again."
                    .into()
            }
            _ => e.to_string(),
        })
}
#[tauri::command]
fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    evidence(&url).map_err(|e| e.to_string())?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}
#[tauri::command]
async fn archive(
    app: AppHandle,
    store: State<'_, Arc<Service>>,
    restore: bool,
) -> Result<bool, String> {
    let file = app.dialog().file().add_filter("docketed JSON", &["json"]);
    let path = if restore {
        file.blocking_pick_file()
    } else {
        file.set_file_name("docketed.json").blocking_save_file()
    };
    let Some(path) = path else { return Ok(false) };
    let path = path.into_path().map_err(|e| e.to_string())?;
    (|| -> anyhow::Result<bool> {
        if restore {
            let archive=serde_json::from_reader(fs::File::open(path)?).context(
                "Could not decode archive. Keep the file intact and use a compatible docketed release or restore an earlier backup. See docs/recovery.md."
            )?;
            store.restore(archive)?;
        } else {
            let bytes = serde_json::to_vec_pretty(&store.export()?)?;
            let mut output = fs::File::create_new(path)?;
            output.write_all(&bytes)?;
            output.sync_all()?;
        }
        Ok(true)
    })()
    .map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.emit("window-visibility", true);
        // Automated webview checks should not steal keyboard input from the desktop.
        if !cfg!(debug_assertions) || std::env::var_os("DOCKETED_TEST_DIR").is_none() {
            let _ = w.set_focus();
        }
    }
}
fn request_quit(app: &AppHandle) {
    show(app);
    let _ = app.emit("request-quit", ());
}
struct HasTray(bool);
struct Endpoint {
    address: SocketAddr,
    task: Option<tokio::task::JoinHandle<()>>,
    error: Option<String>,
}
#[tauri::command]
fn connection(endpoint: State<Endpoint>, store: State<Arc<Service>>) -> serde_json::Value {
    serde_json::json!({"mac":cfg!(target_os="macos"),"version":env!("CARGO_PKG_VERSION"),"url":format!("http://{}/mcp",endpoint.address),"error":endpoint.error,"running":endpoint.task.as_ref().is_some_and(|t|!t.is_finished()),"reviews":store.reviews().ok()})
}
#[tauri::command]
fn set_appearance(app: AppHandle, mode: &str) {
    app.set_theme(match mode {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    });
}
#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0)
}
#[tauri::command]
fn login_start(app: AppHandle, enabled: Option<bool>) -> Result<bool, String> {
    let manager = app.autolaunch();
    if let Some(enabled) = enabled {
        let result = if enabled {
            manager.enable()
        } else {
            manager.disable()
        };
        result.map_err(|e| e.to_string())?;
    }
    manager.is_enabled().map_err(|e| e.to_string())
}
fn endpoint_address() -> SocketAddr {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("DOCKETED_TEST_DIR") {
        assert_eq!(
            std::env::var("DOCKETED_DISPOSABLE_VM").as_deref(),
            Ok("1"),
            "Native smoke requires a disposable VM"
        );
        assert!(
            std::path::Path::new(&path).is_absolute(),
            "Expected an absolute smoke test directory"
        );
        let port: u16 = std::env::var("DOCKETED_TEST_PORT")
            .expect("Expected a test port")
            .parse()
            .expect("Invalid test port");
        assert!(
            port > 1023 && port != 47831,
            "Use a separate unprivileged test port"
        );
        return ([127, 0, 0, 1], port).into();
    }
    mcp::ADDRESS.parse().expect("Static loopback address")
}
fn main() {
    let address = endpoint_address();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|a| a == "--hidden") {
                show(app)
            }
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--hidden")
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            ticket,
            workspaces::workspace_list,
            workspaces::workspace_open,
            workspaces::workspace_sign_in_start,
            workspaces::workspace_sign_in_finish,
            workspaces::workspace_sign_in_cancel,
            workspaces::workspace_sign_out,
            workspaces::workspace_remove,
            workspaces::workspace_manage,
            workspaces::workspace_pair,
            workspaces::workspace_unpair,
            updater::update_status,
            updater::update_check,
            updater::update_install,
            updater::update_cancel,
            archive,
            open_link,
            connection,
            set_appearance,
            quit_app,
            login_start
        ])
        .setup(move |app| {
            updater::setup(app.handle());
            let dir = app.path().app_local_data_dir()?;
            #[cfg(debug_assertions)]
            let dir = if let Some(smoke) = std::env::var_os("DOCKETED_TEST_DIR") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    for line in std::io::stdin().lines() {
                        if line.as_deref().ok() == Some("close") {
                            handle.get_webview_window("main").unwrap().close().unwrap();
                            continue;
                        }
                        if line.as_deref().ok() == Some("appearance") {
                            handle
                                .get_webview_window("main")
                                .unwrap()
                                .eval(include_str!("../../tests/appearance.js"))
                                .unwrap();
                            continue;
                        }
                        if line.as_deref().ok() == Some("login") {
                            handle
                                .get_webview_window("main")
                                .unwrap()
                                .eval(include_str!("../../tests/login.js"))
                                .unwrap();
                            continue;
                        }
                        if line.as_deref().ok() == Some("offline") {
                            let window = handle.get_webview_window("main").unwrap();
                            if window.is_visible().unwrap() {
                                window.eval(include_str!("../../tests/offline.js")).unwrap();
                            }
                            continue;
                        }
                        if let Ok(phase @ ("edit" | "stale-save")) = line.as_deref() {
                            show(&handle);
                            let script = include_str!("../../tests/native-edit.js")
                                .replace("__PHASE__", phase);
                            handle
                                .get_webview_window("main")
                                .unwrap()
                                .eval(script)
                                .unwrap();
                            continue;
                        }
                        if line.as_deref().ok() != Some("review") {
                            break;
                        }
                        show(&handle);
                        let _ = handle.emit("reviews", ());
                        handle
                            .get_webview_window("main")
                            .unwrap()
                            .eval(include_str!("../../tests/review.js"))
                            .unwrap();
                    }
                    handle.exit(0);
                });
                std::path::PathBuf::from(smoke)
            } else {
                dir
            };
            fs::create_dir_all(&dir)?;
            let review = MenuItem::with_id(app, "reviews", "In review", true, None::<&str>)?;
            let open = MenuItem::with_id(app, "open", "Open docketed", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit docketed", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &review, &quit])?;
            let handle = app.handle().clone();
            let item = review.clone();
            let provider = SqliteStore::open(&dir.join("tickets.sqlite3"))?;
            if docketed_storage::auth::AuthStore::enrolled(&provider)? {
                return Err("Open an enrolled workspace through its authenticated server".into());
            }
            let store = Arc::new(Service::new(Box::new(provider), move |event| {
                let _ = item.set_text(format!("In review ({})", event.reviews));
                let _ = handle.emit("ticket-changed", event);
            }));
            review.set_text(format!("In review ({})", store.reviews()?))?;
            let registry = workspaces::Registry::new(
                dir.join("workspaces.json"),
                docketed_client::Client::embedded(store.clone()),
            );
            let result = tauri::async_runtime::block_on(mcp::start_desktop(
                store.clone(),
                address,
                registry.bridge.clone(),
            ));
            let failed = result.is_err();
            let (task, error) = match result {
                Ok(t) => (Some(t), None),
                Err(e) => (None, Some(e.to_string())),
            };
            #[cfg(debug_assertions)]
            if !failed && std::env::var_os("DOCKETED_TEST_DIR").is_some() {
                fs::write(dir.join("listening"), std::process::id().to_string())?;
            }
            app.manage(Endpoint {
                address,
                task,
                error,
            });
            app.manage(registry);
            app.manage(store);
            let tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => request_quit(app),
                    "reviews" => {
                        show(app);
                        let _ = app.emit("reviews", ());
                    }
                    "open" => show(app),
                    _ => {}
                })
                .build(app);
            app.manage(HasTray(tray.is_ok()));
            if failed || tray.is_err() || !std::env::args().any(|a| a == "--hidden") {
                show(app.handle());
            } else {
                #[cfg(target_os = "macos")]
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if !window.try_state::<HasTray>().is_some_and(|tray| tray.0) {
                    request_quit(window.app_handle());
                } else if window.hide().is_ok() {
                    let _ = window.emit("window-visibility", false);
                    #[cfg(target_os = "macos")]
                    let _ = window
                        .app_handle()
                        .set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Failed to start docketed")
        .run(|_app, _event| {
            // User-initiated exits (including Command-Q) go through the same
            // draft guard. Programmatic exits after confirmation have a code.
            if let tauri::RunEvent::ExitRequested {
                code: None,
                ref api,
                ..
            } = _event
            {
                api.prevent_exit();
                request_quit(_app);
            }
            if matches!(_event, tauri::RunEvent::Exit) {
                if let Some(task) = &_app.state::<Endpoint>().task {
                    task.abort();
                }
            }
            #[cfg(target_os = "macos")]
            if matches!(_event, tauri::RunEvent::Reopen { .. }) {
                show(_app);
            }
        });
}
