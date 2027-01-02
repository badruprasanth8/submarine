//! Native system tray for Windows through the tray-icon crate — the ksni
//! StatusNotifierItem backend is Linux-only, so without this the close-to-tray
//! flow the setting promises simply does not exist on the platform where most
//! users run the app. Same TrayCommand channel contract as the Linux backend:
//! the egui loop never knows which tray is attached.
//!
//! Everything tray-related lives inside the pump thread: muda menu items are
//! Rc-based and cannot cross threads, and the thread living for the process
//! lifetime is what keeps the tray registration alive.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIconBuilder, TrayIconEvent};

use crate::tray::{TrayCommand, TrayState};

fn load_icon() -> Option<tray_icon::Icon> {
    let bytes = include_bytes!("../assets/icon.png");
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    tray_icon::Icon::from_rgba(rgba.into_raw(), width, height).ok()
}

/// Spawns the tray thread. Returns the shared state mirror, or None when the
/// thread could not be spawned at all — the app then runs window-only exactly
/// like the Linux trayless path. Tray creation failure inside the thread is
/// logged and the thread exits; the state stays available=false.
pub fn spawn_native_tray(commands: Sender<TrayCommand>) -> Option<Arc<Mutex<TrayState>>> {
    let state = Arc::new(Mutex::new(TrayState {
        engine_running: false,
        window_visible: true,
        available: AtomicBool::new(false),
    }));
    let pump_state = state.clone();
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            let menu = Menu::new();
            let status_item = MenuItem::new("Off — the engine is not running", false, None);
            let window_item = MenuItem::new("Hide window", true, None);
            let engine_item = MenuItem::new("Start engine", true, None);
            let quit_item = MenuItem::new("Quit", true, None);
            let _ = menu.append(&status_item);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&window_item);
            let _ = menu.append(&engine_item);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&quit_item);

            let mut builder = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_tooltip("Submarine voice isolation")
                .with_menu_on_left_click(false);
            if let Some(icon) = load_icon() {
                builder = builder.with_icon(icon);
            }
            // The binding must outlive the loop — dropping unregisters the icon.
            let _tray = match builder.build() {
                Ok(tray) => {
                    if let Ok(guard) = pump_state.lock() {
                        guard
                            .available
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    tray
                }
                Err(error) => {
                    eprintln!("system tray unavailable, running window-only: {error}");
                    return;
                }
            };

            let window_id = window_item.id().clone();
            let engine_id = engine_item.id().clone();
            let quit_id = quit_item.id().clone();
            loop {
                // tray-icon's own contract: on Windows an event loop must
                // run on the thread that owns the tray — without message
                // dispatch the shell icon and tooltip still draw (Windows
                // renders those itself) but no click ever reaches the
                // window procedure, which is exactly the "right-click does
                // nothing" the first Windows field report hit.
                #[cfg(target_os = "windows")]
                unsafe {
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
                    };
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                // Menu activations → tray commands. The channels are global
                // statics in tray-icon; draining them here keeps the egui
                // loop free of platform event plumbing.
                while let Ok(event) = MenuEvent::receiver().try_recv() {
                    if event.id == window_id {
                        let _ = commands.send(TrayCommand::ToggleWindow);
                    } else if event.id == engine_id {
                        let _ = commands.send(TrayCommand::ToggleEngine);
                    } else if event.id == quit_id {
                        let _ = commands.send(TrayCommand::Quit);
                    }
                }
                // A plain click on the icon raises the window — the grammar
                // every tray app user expects; the menu stays on right-click.
                while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                    if let TrayIconEvent::Click {
                        button: tray_icon::MouseButton::Left,
                        button_state: tray_icon::MouseButtonState::Down,
                        ..
                    } = event
                    {
                        let _ = commands.send(TrayCommand::ToggleWindow);
                    }
                }
                // Menu labels mirror the shared state so the menu itself
                // reads as the status surface, same as the Linux backend.
                if let Ok(guard) = pump_state.lock() {
                    let (running, visible) = (guard.engine_running, guard.window_visible);
                    drop(guard);
                    status_item.set_text(if running {
                        "Isolating — your voice is protected"
                    } else {
                        "Off — the engine is not running"
                    });
                    window_item.set_text(if visible {
                        "Hide window"
                    } else {
                        "Show window"
                    });
                    engine_item.set_text(if running {
                        "Stop engine"
                    } else {
                        "Start engine"
                    });
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        })
        .ok()?;
    Some(state)
}
