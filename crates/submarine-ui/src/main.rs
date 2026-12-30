//! Submarine tray application skeleton (issue #7).
//!
//! Pure-Rust egui interface — deliberately no Electron or embedded webview,
//! because the legacy-hardware target cannot afford a browser runtime. The UI
//! drives the `submarine-live` engine as a child process and parses its
//! machine-readable output lines for status.

use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui;

mod capture;
mod devices_ui;
mod driver_install;
mod engine;
mod engine_control;
mod enrollment;
mod render_main;
mod render_sections;
mod settings;
mod testpanel;
mod testpanel_ui;
mod tray;
mod widgets;
mod wizard;

use capture::{Capture, start_capture, start_enrollment_recording, start_parec_recording};
use devices_ui::{enumerate_output_devices, enumerate_selectable_inputs, virtual_mic_device_name};
use engine::{Engine, EngineEvent};
use enrollment::{
    enrollment_members, enrollment_path, enrollment_path_for, enrollment_quality_failure,
    enrollment_write_path, friendly_input_warning, model_files_missing, resample_to_16k,
    write_wav16,
};
use settings::{IsolationMode, Profile, Settings, private_config_dir};
use testpanel::{Playback, TestCapture, TestPhase, start_playback};
use widgets::level_bar;

use tray::{TrayCommand, TrayState, spawn_tray};

struct SubmarineApp {
    pub(crate) settings: Settings,
    pub(crate) engine: Option<Engine>,
    /// Mode the running engine was started with — the settings dropdown can
    /// change afterwards, and deletion decisions must follow the engine.
    pub(crate) engine_mode: Option<IsolationMode>,
    /// The enrollment file the running engine actually loaded at start.
    /// Tracked because the effective enrollment path can change after
    /// start (a device slot appearing or disappearing) — deletion-restart
    /// decisions must compare against what the engine uses, not what it
    /// would use if started now.
    pub(crate) engine_enrollment_file: Option<PathBuf>,
    pub(crate) engine_log: Vec<String>,
    pub(crate) device_state: String,
    pub(crate) input_warnings: String,
    /// Latest input level reported by the running engine, dBFS — feeds the
    /// live meter that proves audio is actually flowing mid-call.
    pub(crate) engine_input_dbfs: Option<f32>,
    pub(crate) engine_output_dbfs: Option<f32>,
    /// Smoothed processing load as a percent of the frame budget, live
    /// from the engine — the visible performance-honesty indicator.
    pub(crate) engine_load_pct: Option<f32>,
    pub(crate) engine_output_meter_level: f32,
    /// Smoothed display value for the engine input meter.
    pub(crate) engine_meter_level: f32,
    pub(crate) devices: Vec<(String, String)>,
    /// Output device names cached alongside the inputs. Enumeration must
    /// never run inside a render pass: on Windows a WASAPI device scan can
    /// block for seconds, and doing it per frame freezes the UI solid
    /// (the "hanging" reported in user testing).
    pub(crate) output_devices: Vec<String>,
    /// In-flight driver install result channel — the download+launch runs
    /// on a worker thread because it blocks for seconds (network) and the
    /// render thread must never wait on it.
    pub(crate) driver_install_rx: Option<Receiver<Result<String, String>>>,
    /// Outcome line shown under the install button once the worker reports.
    pub(crate) driver_install_msg: String,
    pub(crate) enrollment_status: String,
    pub(crate) recorder: Option<Capture>,
    /// Input device the active recording was started with. Captured at
    /// recording start because the take belongs to that microphone even if
    /// the user changes the picker mid-take — saving under the newly
    /// selected device would file one mic's voiceprint in another's slot.
    pub(crate) recording_device: Option<String>,
    pub(crate) meter_level: f32,
    pub(crate) restart_attempts: u32,
    pub(crate) next_restart_at: Option<std::time::Instant>,
    pub(crate) user_stopped: bool,
    /// Last time the adaptive logic stepped the profile down on overload;
    /// drives the 5-minute cooldown that prevents restart thrash.
    pub(crate) last_stepdown_at: Option<std::time::Instant>,
    /// Overload was reported while the cooldown was active. The engine
    /// warns only once per process, so the intent must be remembered and
    /// acted on when the cooldown expires — otherwise sustained overload
    /// at the lower profile never triggers the next stepdown.
    pub(crate) stepdown_pending: bool,
    /// True when no model files exist at any resolution candidate — the
    /// engine cannot start, so the UI says so plainly instead of surfacing
    /// an opaque engine-exit error.
    pub(crate) model_missing: bool,
    /// Some(step) while the first-run onboarding wizard is active.
    pub(crate) wizard_step: Option<u8>,
    pub(crate) tray_commands: Receiver<TrayCommand>,
    pub(crate) tray_state: Option<Arc<Mutex<TrayState>>>,
    pub(crate) tray_handle: Option<ksni::blocking::Handle<tray::SubmarineTray>>,
    pub(crate) window_visible: bool,
    /// Set by the tray Quit command so the close interceptor does not
    /// swallow the shutdown it itself requested.
    pub(crate) quitting: bool,
    /// Last state pushed to the tray, so `update` only fires on change.
    pub(crate) tray_synced: (bool, bool),
    /// When the diagnostics bundle was last copied — drives the transient
    /// "copied" confirmation next to the button.
    pub(crate) diagnostics_copied_at: Option<std::time::Instant>,
    pub(crate) test_phase: TestPhase,
    pub(crate) test_capture: Option<TestCapture>,
    /// Captured pairs as (mono samples, source rate), raw mic and virtual
    /// mic recording the same moment.
    pub(crate) test_raw: Option<(Vec<f32>, usize)>,
    pub(crate) test_isolated: Option<(Vec<f32>, usize)>,
    pub(crate) test_status: String,
    pub(crate) playback: Option<Playback>,
}

impl SubmarineApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        tray_commands: Receiver<TrayCommand>,
        tray_state: Option<Arc<Mutex<TrayState>>>,
        tray_handle: Option<ksni::blocking::Handle<tray::SubmarineTray>>,
    ) -> Self {
        // Readable-at-a-glance defaults: the engine's audience is on a call,
        // not reading a terminal. egui's 12-14px defaults are too small for
        // a desktop utility at typical viewing distances.
        let mut style = (*cc.egui_ctx.style()).clone();
        for text_style in style.text_styles.values_mut() {
            text_style.size *= 1.35;
        }
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.indent = 20.0;
        cc.egui_ctx.set_style(style);

        let mut app = Self {
            settings: Settings::load(),
            engine: None,
            engine_mode: None,
            engine_enrollment_file: None,
            engine_log: Vec::new(),
            device_state: "stopped".to_string(),
            input_warnings: "none".to_string(),
            engine_input_dbfs: None,
            engine_load_pct: None,
            engine_output_dbfs: None,
            engine_output_meter_level: 0.0,
            engine_meter_level: 0.0,
            devices: enumerate_selectable_inputs(),
            output_devices: enumerate_output_devices(),
            driver_install_rx: None,
            driver_install_msg: String::new(),
            enrollment_status: if enrollment_path().exists() {
                "enrolled".to_string()
            } else {
                "not enrolled — record at least 3 s of your voice".to_string()
            },
            recorder: None,
            recording_device: None,
            meter_level: 0.0,
            restart_attempts: 0,
            next_restart_at: None,
            user_stopped: true,
            last_stepdown_at: None,
            stepdown_pending: false,
            model_missing: model_files_missing(),
            // First run = no enrollment recording yet: guide the user through
            // device choice and voice enrollment before anything else.
            wizard_step: if enrollment_path().exists() {
                None
            } else {
                Some(0)
            },
            tray_commands,
            tray_state,
            tray_handle,
            window_visible: true,
            quitting: false,
            tray_synced: (false, true),
            diagnostics_copied_at: None,
            test_phase: TestPhase::Idle,
            test_capture: None,
            test_raw: None,
            test_isolated: None,
            test_status: String::new(),
            playback: None,
        };
        // Restore the engine state the user left the app in: with
        // start-with-computer enabled this is what makes the microphone
        // actually live after a reboot, Krisp-style, with no click needed.
        if app.settings.engine_enabled {
            app.start_engine();
        }
        app
    }

    /// Everything needed to reproduce a support report without asking the
    /// user command-line questions: versions, platform, settings, engine
    /// state and the recent engine log. Audio content is never included —
    /// device names and file presence only.
    fn diagnostics_report(&self) -> String {
        let mut report = String::new();
        report.push_str(&format!("submarine-ui {}\n", env!("CARGO_PKG_VERSION")));
        report.push_str(&format!(
            "platform: {} {}\n",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        report.push_str(&format!(
            "engine: {} device_state={} restart_attempts={}\n",
            if self.engine.is_some() {
                "running"
            } else {
                "not running"
            },
            self.device_state,
            self.restart_attempts
        ));
        // The running engine can lag the settings dropdown: the report must
        // name the configuration the problem actually happened with, not
        // only the pending one.
        if let Some(mode) = self.engine_mode {
            report.push_str(&format!("engine started with mode: {mode:?}\n"));
        }
        report.push_str(&format!(
            "settings: profile={:?} mode={:?} enrichment={} start_with_computer={} engine_enabled={}\n",
            self.settings.profile,
            self.settings.mode,
            self.settings.enrichment,
            self.settings.start_with_computer,
            self.settings.engine_enabled
        ));
        report.push_str(&format!(
            "input device: {}\n",
            self.settings
                .input_device
                .as_deref()
                .unwrap_or("system default")
        ));
        if let Some(output) = &self.settings.output_device {
            report.push_str(&format!("output device: {output}\n"));
        }
        report.push_str(&format!(
            "input devices seen: {}\n",
            if self.devices.is_empty() {
                "none".to_string()
            } else {
                self.devices
                    .iter()
                    .map(|(label, _)| label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
        // Windows remote-diagnosis needs both picker contents: an empty
        // output list points at WASAPI enumeration failure just as an empty
        // input list does, and the two have different root causes.
        report.push_str(&format!(
            "output devices seen: {}\n",
            if self.output_devices.is_empty() {
                "none".to_string()
            } else {
                self.output_devices.join(", ")
            }
        ));
        // Per-device enrollment slots (#111) are the real enrollment state
        // on machines where the user switches microphones — the legacy
        // single-file check alone misreports them as unenrolled.
        let slot_count = std::fs::read_dir(private_config_dir())
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .filter(|e| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with("enrollment_dev_")
                    })
                    .count()
            })
            .unwrap_or(0);
        report.push_str(format!("per-device enrollment slots: {slot_count}\n").as_str());
        // Group mode keeps working on member recordings after the primary
        // is deleted — count them or the report misreads a working setup as
        // unenrolled. Model presence is re-checked live: users download the
        // models with the app open, and the cached flag only refreshes at
        // launch or manual engine start.
        let member_count = (2..=8)
            .filter(|index| {
                private_config_dir()
                    .join(format!("enrollment_{index}.wav"))
                    .exists()
            })
            .count();
        report.push_str(&format!(
            "enrollment: {} (group members: {}) model files: {}\n",
            if enrollment_path().exists() {
                "present"
            } else {
                "missing"
            },
            member_count,
            if model_files_missing() {
                "missing"
            } else {
                "present"
            }
        ));
        report.push_str(&format!("input warnings: {}\n", self.input_warnings));
        report.push_str("recent engine log:\n");
        for line in self.engine_log.iter().rev().take(60).rev() {
            report.push_str("  ");
            report.push_str(line);
            report.push('\n');
        }
        report
    }

    /// Live microphone level while enrolling: the user must see their voice
    /// move the bar before trusting that the enrollment captured anything.
    fn render_meter(&mut self, ui: &mut egui::Ui) {
        if self.recorder.is_some() {
            // egui repaints on demand; a live meter must drive its own
            // clock or the bar freezes between interactions.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        if let Some(recorder) = &self.recorder {
            let peak = recorder.swap_level();
            level_bar(ui, &mut self.meter_level, peak);
            if self.meter_level < 0.005 {
                ui.label(
                    egui::RichText::new("no signal — check the microphone selection")
                        .small()
                        .color(egui::Color32::from_rgb(230, 180, 60)),
                );
            }
        } else {
            self.meter_level = 0.0;
        }
    }

    /// In group mode with an existing primary enrollment, recordings append
    /// to member slots; otherwise they (over)write the primary enrollment.
    /// Returns None when every group slot is occupied — no silent overwrites.
    fn next_enrollment_slot(&self) -> Option<PathBuf> {
        // The recording's start-time device wins while it is set — the take
        // belongs to the microphone that captured it, not whatever the
        // picker says now. Cleared after the save completes.
        let device = self
            .recording_device
            .as_deref()
            .or(self.settings.input_device.as_deref());
        if self.settings.mode != IsolationMode::Group || !enrollment_path_for(device).exists() {
            return Some(enrollment_write_path(device));
        }
        let dir = private_config_dir();
        for index in 2..=8 {
            let candidate = dir.join(format!("enrollment_{index}.wav"));
            if !candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }
}

impl SubmarineApp {}

/// freedesktop autostart: user-session only, no admin rights required.
pub(crate) fn apply_autostart(enable: bool) {
    if cfg!(target_os = "windows") {
        apply_autostart_windows(enable);
    } else if cfg!(target_os = "macos") {
        apply_autostart_macos(enable);
    } else {
        apply_autostart_linux(enable);
    }
}

/// Linux/XDG autostart: a .desktop entry in ~/.config/autostart.
fn apply_autostart_linux(enable: bool) {
    let mut dir = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    dir.push(".config/autostart");
    let path = dir.join("submarine.desktop");
    if enable {
        let _ = std::fs::create_dir_all(&dir);
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "submarine-ui".to_string());
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Submarine\nExec={exe}\nX-GNOME-Autostart-enabled=true\n"
        );
        let _ = std::fs::write(path, entry);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// Windows autostart is the per-user Run registry key — no admin needed.
/// The previous implementation wrote the Linux .desktop file on every
/// platform: a no-op on Windows that also littered a junk
/// .config/autostart directory wherever the exe happened to run from.
#[cfg(target_os = "windows")]
fn apply_autostart_windows(enable: bool) {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "submarine-ui.exe".to_string());
    if enable {
        let _ = std::process::Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Submarine",
                "/t",
                "REG_SZ",
                "/d",
                &exe,
                "/f",
            ])
            .output();
    } else {
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Submarine",
                "/f",
            ])
            .output();
    }
}

#[cfg(not(target_os = "windows"))]
fn apply_autostart_windows(_enable: bool) {}

/// macOS autostart: a per-user LaunchAgent plist.
#[cfg(target_os = "macos")]
fn apply_autostart_macos(enable: bool) {
    let mut dir = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    dir.push("Library/LaunchAgents");
    let path = dir.join("ai.submarine.autostart.plist");
    if enable {
        let _ = std::fs::create_dir_all(&dir);
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "submarine-ui".to_string());
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>Label</key><string>ai.submarine.autostart</string>\n\
             <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
             <key>RunAtLoad</key><true/>\n\
             </dict></plist>\n"
        );
        let _ = std::fs::write(path, plist);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_autostart_macos(_enable: bool) {}

/// Resolves the enrollment argument for the engine from the isolation mode:
/// individual uses the single enrollment, group comma-joins every enrolled
/// member recording, group-no-filter uses the engine's passthrough mode.

fn main() -> eframe::Result<()> {
    // Single-instance guard: a second engine would write to the same
    // virtual microphone feed and the streams would mix — and with
    // engine auto-restore, merely reopening the executable would spawn
    // one. A bound loopback port is the simplest cross-platform mutex:
    // the OS releases it on crash or exit, so there is no stale lockfile.
    let _instance_lock = match std::net::TcpListener::bind("127.0.0.1:48271") {
        Ok(listener) => listener,
        Err(_) => {
            eprintln!("Submarine is already running — use the tray icon");
            std::process::exit(0);
        }
    };
    let (tray_tx, tray_rx) = mpsc::channel();
    let tray_parts = spawn_tray(tray_tx);
    let (tray_state, tray_handle) = match tray_parts {
        Some((state, handle)) => (Some(state), Some(handle)),
        None => (None, None),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 720.0])
            .with_title("Submarine"),
        ..Default::default()
    };
    eframe::run_native(
        "submarine",
        options,
        Box::new(|cc| {
            Ok(Box::new(SubmarineApp::new(
                cc,
                tray_rx,
                tray_state,
                tray_handle,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::enrollment_quality_failure;

    fn tone(seconds: f32, amplitude: f32, rate: usize) -> Vec<f32> {
        (0..(seconds * rate as f32) as usize)
            .map(|i| amplitude * (i as f32 * 0.05).sin())
            .collect()
    }

    #[test]
    fn clean_speech_like_recording_passes() {
        let samples = tone(4.0, 0.3, 48_000);
        assert_eq!(enrollment_quality_failure(&samples, 48_000, 0.0), None);
    }

    #[test]
    fn short_recording_fails() {
        let samples = tone(1.5, 0.3, 48_000);
        let failure = enrollment_quality_failure(&samples, 48_000, 0.0).unwrap();
        assert!(failure.contains("too short"), "{failure}");
    }

    #[test]
    fn quiet_recording_fails() {
        let samples = tone(4.0, 0.001, 48_000);
        let failure = enrollment_quality_failure(&samples, 48_000, 0.0).unwrap();
        assert!(failure.contains("too quiet"), "{failure}");
    }

    #[test]
    fn clipped_recording_fails() {
        // The clip ratio arrives pre-mix from the recording callback; the
        // stored samples can look clean even when one channel distorted.
        let samples = tone(4.0, 0.3, 48_000);
        let failure = enrollment_quality_failure(&samples, 48_000, 0.02).unwrap();
        assert!(failure.contains("clipping"), "{failure}");
    }

    #[test]
    fn mostly_silence_fails() {
        let mut samples = vec![0.0f32; 48_000 * 4];
        // One second of voice in four seconds of dead air.
        for (index, sample) in samples.iter_mut().enumerate().take(48_000) {
            *sample = 0.3 * (index as f32 * 0.05).sin();
        }
        let failure = enrollment_quality_failure(&samples, 48_000, 0.0).unwrap();
        assert!(failure.contains("mostly silence"), "{failure}");
    }

    #[test]
    fn speech_with_pauses_passes() {
        // Alternating 200 ms voice / 100 ms gaps — natural speech rhythm,
        // well under the half-dead-air gate.
        let rate = 48_000usize;
        let mut samples = Vec::new();
        for block in 0..40 {
            let voiced = block % 3 != 2;
            for index in 0..rate / 10 {
                samples.push(if voiced {
                    0.3 * (index as f32 * 0.05).sin()
                } else {
                    0.0
                });
            }
        }
        assert_eq!(enrollment_quality_failure(&samples, rate, 0.0), None);
    }
}
