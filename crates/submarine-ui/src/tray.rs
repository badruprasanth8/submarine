//! System tray integration through ksni — a pure-Rust StatusNotifierItem
//! implementation that talks D-Bus directly. No GTK or libappindicator system
//! dependency, which keeps the no-admin, portable-binary story intact on
//! Linux. On desktops without a StatusNotifierItem watcher the tray simply
//! never appears and the windowed app keeps working.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "linux")]
use ksni::blocking::TrayMethods;
#[cfg(target_os = "linux")]
use ksni::menu::{MenuItem, StandardItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Actions the tray menu sends to the egui loop over a channel — the tray
/// runs on its own thread and must never touch UI state directly.
pub enum TrayCommand {
    ToggleWindow,
    ToggleEngine,
    Quit,
}

/// Shared state the menu reads to label its entries. The egui side owns
/// writes; the tray side reads when the host asks for the menu layout.
pub struct TrayState {
    pub engine_running: bool,
    pub window_visible: bool,
    /// Whether a StatusNotifierItem host actually presents the tray. Close-
    /// to-tray is only safe while this is true — `assume_sni_available`
    /// means the handle exists even when nothing displays the icon.
    pub available: AtomicBool,
}

#[cfg(target_os = "linux")]
/// The system-tray icon instance: owns the ksni blocking service handle so
/// menu updates and shutdown ordering stay in one place.
pub struct SubmarineTray {
    commands: Sender<TrayCommand>,
    state: Arc<Mutex<TrayState>>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for SubmarineTray {
    fn id(&self) -> String {
        "submarine".into()
    }

    fn title(&self) -> String {
        "Submarine".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        // The brand mark in the tray itself — recognition at a glance beats
        // the generic microphone glyph every other audio app uses. ksni
        // wants raw ARGB; the embedded PNG is RGBA with premultiplication
        // not required at these alpha extremes.
        let bytes = include_bytes!("../assets/icon.png");
        if let Ok(decoded) = image::load_from_memory(bytes) {
            let rgba = decoded.to_rgba8();
            let (width, height) = rgba.dimensions();
            let raw = rgba.into_raw();
            // ksni expects network-byte-order ARGB per pixel.
            let mut argb = Vec::with_capacity((width * height) as usize * 4);
            for px in raw.as_chunks::<4>().0 {
                argb.push(px[3]);
                argb.push(px[0]);
                argb.push(px[1]);
                argb.push(px[2]);
            }
            return vec![ksni::Icon {
                width: width as i32,
                height: height as i32,
                data: argb,
            }];
        }
        Vec::new()
    }

    fn icon_name(&self) -> String {
        // Fallback only — icon_pixmap above takes precedence where the
        // status-notifier host supports pixmaps.
        "audio-input-microphone".into()
    }

    fn tray_available(&self) {
        if let Ok(state) = self.state.lock() {
            state.available.store(true, Ordering::Release);
        }
    }

    fn tray_unavailable(&self, _reason: ksni::Error) -> bool {
        if let Ok(state) = self.state.lock() {
            state.available.store(false, Ordering::Release);
        }
        // Keep the service alive: the watcher may appear later (login
        // ordering), and the windowed app is the primary interface anyway.
        true
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let running = self.state.lock().map(|s| s.engine_running).unwrap_or(false);
        ksni::ToolTip {
            title: "Submarine voice isolation".into(),
            description: if running {
                "Engine running".to_string()
            } else {
                "Engine stopped".to_string()
            },
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let (running, visible) = self
            .state
            .lock()
            .map(|s| (s.engine_running, s.window_visible))
            .unwrap_or((false, true));
        vec![
            // Status first — the consumer-security tray grammar: one glance
            // at the menu answers "am I protected" before any action item.
            MenuItem::Standard(StandardItem {
                label: if running {
                    "Isolating — your voice is protected".into()
                } else {
                    "Off — the engine is not running".into()
                },
                enabled: false,
                activate: Box::new(|_: &mut Self, _| {}),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: if visible {
                    "Hide window".into()
                } else {
                    "Show window".into()
                },
                activate: Box::new(move |this: &mut Self, _| {
                    let _ = this.commands.send(TrayCommand::ToggleWindow);
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: if running {
                    "Stop engine".into()
                } else {
                    "Start engine".into()
                },
                activate: Box::new(move |this: &mut Self, _| {
                    let _ = this.commands.send(TrayCommand::ToggleEngine);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Quit".into(),
                activate: Box::new(move |this: &mut Self, _| {
                    let _ = this.commands.send(TrayCommand::Quit);
                }),
                ..Default::default()
            }),
        ]
    }
}

/// Spawns the tray service in its background thread. Returns the shared state
/// the app mutates plus the service handle; `None` when the desktop has no
/// tray watcher — the app then runs window-only without failing.
#[cfg(target_os = "linux")]
pub fn spawn_tray(
    commands: Sender<TrayCommand>,
) -> Option<(Arc<Mutex<TrayState>>, ksni::blocking::Handle<SubmarineTray>)> {
    let state = Arc::new(Mutex::new(TrayState {
        engine_running: false,
        window_visible: true,
        // Optimistic initial state: ksni reports genuinely hostless systems
        // through tray_unavailable promptly, but only calls tray_available on
        // recovery — starting false would disable close-to-tray everywhere.
        available: AtomicBool::new(true),
    }));
    let tray = SubmarineTray {
        commands,
        state: state.clone(),
    };
    // assume_sni_available: the app may autostart before the desktop shell's
    // tray watcher does; waiting costs nothing when SNI truly never comes.
    match tray.assume_sni_available(true).spawn() {
        Ok(handle) => Some((state, handle)),
        Err(error) => {
            eprintln!("system tray unavailable, running window-only: {error}");
            None
        }
    }
}
