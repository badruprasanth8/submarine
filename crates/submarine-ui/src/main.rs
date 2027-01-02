//! Submarine tray application skeleton (issue #7).
//!
//! Pure-Rust egui interface — deliberately no Electron or embedded webview,
//! because the legacy-hardware target cannot afford a browser runtime. The UI
//! drives the `submarine-live` engine as a child process and parses its
//! machine-readable output lines for status.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui;

mod anim;
mod autostart;
mod capture;
mod device_setup;
mod devices_ui;
mod diagnostics;
mod driver_install;
mod engine;
mod engine_control;
mod engine_events;
mod enrollment;
mod render_enrollment;
mod render_main;
mod render_sections;
mod render_status;
mod render_studio;
mod settings;
mod studio;
mod testpanel;
mod testpanel_ui;
mod theme;
mod tray;
#[cfg(windows)]
mod tray_native;
mod widgets;
mod wizard;

use capture::Capture;
use devices_ui::{enumerate_output_devices, enumerate_selectable_inputs};
use engine::Engine;
use enrollment::{
    enrollment_path, enrollment_path_for, enrollment_write_path, model_files_missing,
};
use settings::{IsolationMode, Settings, private_config_dir};
use testpanel::{Playback, TestCapture, TestPhase};
use widgets::level_bar;

#[cfg(target_os = "linux")]
use tray::spawn_tray;
use tray::{TrayCommand, TrayState};
#[cfg(windows)]
use tray_native::spawn_native_tray;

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
    /// Set when a noisy enrollment was saved in the wizard — the warning
    /// renders on the hear-the-difference step so first-time users see it.
    pub(crate) enrollment_noise_warning: bool,
    /// Set when a wizard enrollment's voice-to-room ratio collapsed below
    /// 15 dB — the measured extraction failure mode, escalated past the
    /// milder noise warning in the completion step.
    pub(crate) enrollment_room_competes: bool,
    /// Studio file-cleaning job in flight, if any — progress atomics and
    /// the result channel the update loop polls.
    pub(crate) studio_job: Option<crate::studio::StudioJob>,
    /// Last studio outcome shown under the card — output path or reason.
    pub(crate) studio_status: String,
    /// Path of the last successfully cleaned recording, for in-app playback.
    pub(crate) studio_output: Option<std::path::PathBuf>,
    /// Path of the original recording the last studio job cleaned — the
    /// other half of the before/after comparison.
    pub(crate) studio_input: Option<std::path::PathBuf>,
    /// True while the cleaned recording is playing back.
    pub(crate) studio_playing: bool,
    /// True when the playing studio audio is the ORIGINAL, false when it
    /// is the cleaned output. Meaningless while studio_playing is false.
    pub(crate) studio_playing_original: bool,
    pub(crate) strength_drag_dirty: bool,
    pub(crate) active_tab: crate::widgets::Tab,
    /// Animation clock epoch — all motion is a pure function of time
    /// since this instant, so animations never drift with frame rate.
    pub(crate) anim_epoch: std::time::Instant,
    /// When the active enrollment recording started — drives the
    /// circular progress ring toward the 15 s recommendation.
    pub(crate) recorder_started_at: Option<std::time::Instant>,
    /// Tab switch tracking for the content fade-in transition.
    pub(crate) last_tab: crate::widgets::Tab,
    pub(crate) tab_switched_at: std::time::Instant,
    /// Latest input level reported by the running engine, dBFS — feeds the
    /// live meter that proves audio is actually flowing mid-call.
    pub(crate) engine_input_dbfs: Option<f32>,
    /// Live voice-to-room ratio of the input feed in dB, computed inside
    /// the engine over its rolling window-RMS distribution — the measured
    /// dominant variable for whether extraction can work at all
    /// (docs/office-babble.md). Surfaced as the mid-call proximity warning.
    pub(crate) engine_voice_to_room_db: Option<f32>,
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
    pub(crate) input_device_names: Vec<String>,
    /// In-flight driver install result channel — the download+launch runs
    /// on a worker thread because it blocks for seconds (network) and the
    /// render thread must never wait on it.
    pub(crate) driver_install_rx: Option<Receiver<Result<String, String>>>,
    /// Outcome line shown under the install button once the worker reports.
    pub(crate) driver_install_msg: String,
    pub(crate) enrollment_status: String,
    pub(crate) recorder: Option<Capture>,
    pub(crate) enrollment_saved_at: Option<std::time::Instant>,
    pub(crate) studio_finished_at: Option<std::time::Instant>,
    pub(crate) wizard_last_step: i32,
    pub(crate) wizard_step_switched_at: std::time::Instant,
    pub(crate) room_competing_since: Option<std::time::Instant>,
    pub(crate) room_warned_at: Option<std::time::Instant>,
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
    /// The input device as it was when the wizard opened — re-entry
    /// restarts a running engine only when this actually changed, so a
    /// look-but-don't-touch pass through the wizard never interrupts
    /// call audio.
    pub(crate) wizard_entry_device: Option<Option<String>>,
    /// enrollment_saved_at as it was when the wizard opened — a re-save
    /// during the pass means the running engine holds a stale voiceprint
    /// and must restart even when the input device never changed.
    pub(crate) wizard_entry_enrollment_at: Option<Option<std::time::Instant>>,
    pub(crate) tray_commands: Receiver<TrayCommand>,
    pub(crate) tray_state: Option<Arc<Mutex<TrayState>>>,
    #[cfg(target_os = "linux")]
    pub(crate) tray_handle: Option<ksni::blocking::Handle<tray::SubmarineTray>>,
    // The native tray lives inside its pump thread for the process lifetime
    // (muda menu items cannot cross threads) — the handle is a unit token
    // keeping the wiring shape identical across platforms.
    #[cfg(not(target_os = "linux"))]
    pub(crate) tray_handle: Option<()>,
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
        #[cfg(target_os = "linux")] tray_handle: Option<
            ksni::blocking::Handle<tray::SubmarineTray>,
        >,
        #[cfg(not(target_os = "linux"))] tray_handle: Option<()>,
    ) -> Self {
        let initial_settings = Settings::load();
        theme::set_dark_mode(initial_settings.dark_mode);
        theme::apply(&cc.egui_ctx);

        let mut app = Self {
            settings: initial_settings,
            engine: None,
            engine_mode: None,
            engine_enrollment_file: None,
            engine_log: Vec::new(),
            device_state: "stopped".to_string(),
            input_warnings: "none".to_string(),
            enrollment_noise_warning: false,
            enrollment_room_competes: false,
            studio_job: None,
            studio_status: String::new(),
            studio_output: None,
            studio_input: None,
            studio_playing: false,
            studio_playing_original: false,
            strength_drag_dirty: false,
            active_tab: crate::widgets::Tab::Home,
            anim_epoch: std::time::Instant::now(),
            recorder_started_at: None,
            last_tab: crate::widgets::Tab::Home,
            tab_switched_at: std::time::Instant::now(),
            engine_input_dbfs: None,
            engine_voice_to_room_db: None,
            engine_load_pct: None,
            engine_output_dbfs: None,
            engine_output_meter_level: 0.0,
            engine_meter_level: 0.0,
            devices: enumerate_selectable_inputs(),
            output_devices: enumerate_output_devices(),
            input_device_names: crate::devices_ui::enumerate_input_devices(),
            driver_install_rx: None,
            driver_install_msg: String::new(),
            enrollment_status: if enrollment_path().exists() {
                "enrolled".to_string()
            } else {
                "not enrolled — record at least 3 s of your voice".to_string()
            },
            recorder: None,
            enrollment_saved_at: None,
            studio_finished_at: None,
            wizard_last_step: -1,
            wizard_entry_device: None,
            wizard_entry_enrollment_at: None,
            wizard_step_switched_at: std::time::Instant::now(),
            room_competing_since: None,
            room_warned_at: None,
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

    // Everything needed to reproduce a support report without asking the
    // user command-line questions: versions, platform, settings, engine
    // state and the recent engine log. Audio content is never included —
    // device names and file presence only.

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
            } else {
                let rate = recorder.source_rate();
                let samples = recorder.take_samples();
                if rate > 0 && samples.len() >= rate * 2 {
                    if crate::enrollment::enrollment_voice_to_room_db(&samples, rate) < 15.0
                        && samples.len() >= rate * 3
                    {
                        // The measured extraction failure mode (docs/
                        // office-babble.md fullband listening pass): the
                        // room bed nearly as loud as the voice. No
                        // processing rescues this — only distance does.
                        ui.label(
                            egui::RichText::new(
                                "the room is nearly as loud as you — bring the mic much closer to your mouth",
                            )
                            .small()
                            .color(egui::Color32::from_rgb(230, 100, 80)),
                        );
                    } else if crate::enrollment::enrollment_noise_floor_db(&samples, rate) > -40.0 {
                        // Measured cost of a noisy enrollment: 8.6 dB of
                        // isolation lost (docs/office-babble.md). Save-time
                        // warnings arrive after the user already invested
                        // the recording — live feedback is what changes
                        // behavior in the moment.
                        ui.label(
                            egui::RichText::new(
                                "noisy — hold the mic close to your mouth, distance beats office noise",
                            )
                            .small()
                            .color(egui::Color32::from_rgb(230, 180, 60)),
                        );
                    }
                }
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

// Resolves the enrollment argument for the engine from the isolation mode:
// individual uses the single enrollment, group comma-joins every enrolled
// member recording, group-no-filter uses the engine's passthrough mode.

/// The egui context published on the first frame so the instance-raise
/// thread can wake the event loop even while the window sits hidden.
/// Set by the instance-guard accept thread when a second launch asks
/// this instance to un-hide its window; consumed by the update loop.
pub(crate) fn raise_flag() -> &'static std::sync::atomic::AtomicBool {
    static FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &FLAG
}

pub(crate) fn raise_context() -> &'static std::sync::OnceLock<egui::Context> {
    static CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();
    &CTX
}

fn main() -> eframe::Result<()> {
    // Single-instance guard: a second engine would write to the same
    // virtual microphone feed and the streams would mix — and with
    // engine auto-restore, merely reopening the executable would spawn
    // one. A bound loopback port is the simplest cross-platform mutex:
    // the OS releases it on crash or exit, so there is no stale lockfile.
    // Single-instance guard: a second engine would write to the same
    // virtual microphone feed and the streams would mix — and with
    // engine auto-restore, merely reopening the executable would spawn
    // one. A bound loopback port is the simplest cross-platform mutex:
    // the OS releases it on crash or exit, so there is no stale lockfile.
    // The port doubles as the raise channel: the second instance connects
    // instead of binding, the first instance un-hides its window — vital
    // on Windows/macOS where closing minimizes and there is no tray icon
    // to bring the window back with.
    match std::net::TcpListener::bind("127.0.0.1:48271") {
        Ok(listener) => {
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stream.is_ok() {
                        raise_flag().store(true, std::sync::atomic::Ordering::Relaxed);
                        if let Some(ctx) = raise_context().get() {
                            ctx.request_repaint();
                        }
                    }
                }
            });
        }
        Err(_) => {
            let _ = std::net::TcpStream::connect("127.0.0.1:48271");
            eprintln!("Submarine is already running — the existing window has been raised");
            std::process::exit(0);
        }
    }
    let (tray_tx, tray_rx) = mpsc::channel();
    #[cfg(target_os = "linux")]
    let tray_parts = spawn_tray(tray_tx);
    #[cfg(windows)]
    let tray_parts = spawn_native_tray(tray_tx).map(|state| (state, ()));
    #[cfg(not(any(target_os = "linux", windows)))]
    let tray_parts: Option<(std::sync::Arc<std::sync::Mutex<tray::TrayState>>, ())> = None;
    // macOS stays trayless for now — the tray-icon crate can build there but
    // the validation story is unwritten, and a tray without a virtual mic
    // behind it is decoration.
    let (tray_state, tray_handle) = match tray_parts {
        Some((state, handle)) => (Some(state), Some(handle)),
        None => (None, None),
    };
    // The brand ring as the window icon — titlebar, taskbar, alt-tab.
    // Without it every platform shows the generic missing-icon glyph,
    // which reads as unfinished no matter how polished the content is.
    let icon = {
        let bytes = include_bytes!("../assets/icon.png");
        let decoded = image::load_from_memory(bytes).expect("embedded icon decodes");
        let rgba = decoded.to_rgba8();
        let (width, height) = rgba.dimensions();
        egui::IconData {
            rgba: rgba.into_raw(),
            width,
            height,
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([560.0, 620.0])
            .with_title("Submarine")
            .with_icon(std::sync::Arc::new(icon)),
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
    use crate::enrollment::enrollment_quality_failure;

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
