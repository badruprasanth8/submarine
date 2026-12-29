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

mod devices_ui;
mod engine;
mod engine_control;
mod enrollment;
mod settings;
mod testpanel;
mod testpanel_ui;
mod tray;
mod widgets;
mod wizard;

use devices_ui::{enumerate_output_devices, enumerate_selectable_inputs, virtual_mic_device_name};
use engine::{Engine, EngineEvent};
use enrollment::{
    Capture, enrollment_members, enrollment_path, enrollment_quality_failure,
    friendly_input_warning, model_files_missing, resample_to_16k, start_capture,
    start_enrollment_recording, start_parec_recording, write_wav16,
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
    pub(crate) engine_log: Vec<String>,
    pub(crate) device_state: String,
    pub(crate) input_warnings: String,
    /// Latest input level reported by the running engine, dBFS — feeds the
    /// live meter that proves audio is actually flowing mid-call.
    pub(crate) engine_input_dbfs: Option<f32>,
    pub(crate) engine_output_dbfs: Option<f32>,
    pub(crate) engine_output_meter_level: f32,
    /// Smoothed display value for the engine input meter.
    pub(crate) engine_meter_level: f32,
    pub(crate) devices: Vec<(String, String)>,
    pub(crate) enrollment_status: String,
    pub(crate) recorder: Option<Capture>,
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
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(14.0, 7.0);
        style.spacing.indent = 20.0;
        // Krisp-grade calm: generous rounding, a blue accent for everything
        // interactive, and restrained widget fills so the status elements
        // (traffic light, meters) carry the color meaning.
        let corner = egui::CornerRadius::same(8);
        style.visuals.widgets.inactive.corner_radius = corner;
        style.visuals.widgets.hovered.corner_radius = corner;
        style.visuals.widgets.active.corner_radius = corner;
        style.visuals.widgets.open.corner_radius = corner;
        style.visuals.window_corner_radius = egui::CornerRadius::same(10);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(35, 90, 160);
        style.visuals.hyperlink_color = egui::Color32::from_rgb(88, 166, 255);
        let accent = egui::Color32::from_rgb(45, 110, 190);
        style.visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(38, 44, 54);
        style.visuals.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(48, 56, 68);
        style.visuals.widgets.active.weak_bg_fill = accent;
        cc.egui_ctx.set_style(style);

        let mut app = Self {
            settings: Settings::load(),
            engine: None,
            engine_mode: None,
            engine_log: Vec::new(),
            device_state: "stopped".to_string(),
            input_warnings: "none".to_string(),
            engine_input_dbfs: None,
            engine_output_dbfs: None,
            engine_output_meter_level: 0.0,
            engine_meter_level: 0.0,
            devices: enumerate_selectable_inputs(),
            enrollment_status: if enrollment_path().exists() {
                "enrolled".to_string()
            } else {
                "not enrolled — record at least 3 s of your voice".to_string()
            },
            recorder: None,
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
        if self.settings.mode != IsolationMode::Group || !enrollment_path().exists() {
            return Some(enrollment_path());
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

impl eframe::App for SubmarineApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Krisp-style close behavior: the window close button hides to the
        // tray instead of quitting — the engine keeps running and the tray
        // menu's Quit is the real exit. Without a tray watcher the close
        // falls through to a normal quit, otherwise the app would become
        // unreachable.
        let tray_present = self
            .tray_state
            .as_ref()
            .and_then(|state| state.lock().ok())
            .map(|state| state.available.load(Ordering::Acquire))
            .unwrap_or(false);
        if !self.quitting && tray_present && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.window_visible = false;
            // Minimized works on both X11 and native Wayland; Visible(false)
            // is a no-op on Wayland, which would cancel the close without
            // hiding anything.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        self.pump_engine_events();
        self.handle_tray_commands(ctx);
        self.sync_tray_state();
        ctx.request_repaint_after(std::time::Duration::from_millis(250));

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.wizard_step.is_some() {
                self.render_wizard(ui);
                return;
            }
            // The full member list plus settings can exceed the default
            // window height; the whole panel scrolls so nothing becomes
            // unreachable without resizing.
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading(egui::RichText::new("Submarine").size(26.0));
                ui.label(
                    egui::RichText::new("Real-time voice isolation for calls")
                        .color(egui::Color32::GRAY),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    let running = self.engine.is_some();
                    let (button, fill) = if running {
                        (
                            "Stop engine",
                            egui::Color32::from_rgb(140, 42, 42),
                        )
                    } else {
                        (
                            "Start engine",
                            egui::Color32::from_rgb(36, 110, 56),
                        )
                    };
                    if ui
                        .add(egui::Button::new(button).fill(fill).min_size(egui::vec2(110.0, 30.0)))
                        .clicked()
                    {
                        if running {
                            self.stop_engine();
                        } else {
                            self.start_engine();
                        }
                    }
                    // Traffic-light status: green while audio is flowing,
                    // amber for transitional states, red for failure, gray
                    // when stopped — readable across the room mid-call.
                    let state = self.device_state.as_str();
                    let dot_color = if state == "active" {
                        egui::Color32::from_rgb(64, 200, 100)
                    } else if state.contains("failed") || state.contains("error") {
                        egui::Color32::from_rgb(220, 80, 70)
                    } else if state == "stopped" {
                        egui::Color32::GRAY
                    } else {
                        egui::Color32::from_rgb(230, 180, 60)
                    };
                    // Drawn circle rather than a unicode bullet: egui's
                    // default font has no ● glyph and renders tofu.
                    let (dot_rect, _) = ui.allocate_exact_size(
                        egui::vec2(14.0, 14.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().circle_filled(dot_rect.center(), 6.0, dot_color);
                    ui.label(egui::RichText::new(state).strong());
                });

                // Live input level while the engine runs: the mid-call proof
                // that the microphone is actually reaching the pipeline —
                // a frozen bar at zero means a dead or wrong input long
                // before anyone says "you are muted".
                if self.engine.is_some() {
                    ui.horizontal(|ui| {
                        ui.label("Input");
                        // -60..0 dBFS spans digital silence to full scale.
                        let level = self
                            .engine_input_dbfs
                            .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                            .unwrap_or(0.0);
                        level_bar(ui, &mut self.engine_meter_level, level);
                    });
                    // Output is the proof the pipeline is rendering, not just
                    // hearing: input can move while inference silently stalls.
                    ui.horizontal(|ui| {
                        ui.label("Output");
                        let level = self
                            .engine_output_dbfs
                            .map(|dbfs| ((dbfs + 60.0) / 60.0).clamp(0.0, 1.0))
                            .unwrap_or(0.0);
                        level_bar(ui, &mut self.engine_output_meter_level, level);
                    });
                    // Stats arrive about once a second; the decay animation
                    // between updates needs its own repaint clock.
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(500));

                    // Actionable warnings in plain language, right where the
                    // user is looking mid-call — the debug token form stays
                    // in the engine log for diagnosis.
                    if self.input_warnings != "none" {
                        for token in self.input_warnings.clone().split(',') {
                            if let Some(message) = friendly_input_warning(token) {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("warning:")
                                            .strong()
                                            .color(egui::Color32::from_rgb(230, 180, 60)),
                                    );
                                    // Sentences exceed the default window
                                    // width; wrap instead of clipping the
                                    // action the user needs to read.
                                    ui.add(egui::Label::new(message).wrap());
                                });
                            }
                        }
                    }
                }

                // Passthrough mode (group, no voice filter) never loads the
                // model — warning there would be wrong while the microphone
                // works fine.
                if self.model_missing && self.settings.mode != IsolationMode::GroupNoFilter {
                    ui.add_space(6.0);
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 80, 70),
                        egui::RichText::new(
                            "Voice model not found — the engine cannot start. \
                             Run scripts/download-models.sh in your checkout, \
                             or use a release archive (models are bundled).",
                        )
                        .strong(),
                    );
                }

                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new("Performance profile").strong().size(16.0));
                ui.horizontal(|ui| {
                    for (profile, label, hint) in [
                        (Profile::Low, "Low", "oldest hardware, least CPU"),
                        (Profile::Balanced, "Balanced", "default"),
                        (Profile::Strong, "Strong", "best quality, more CPU"),
                    ] {
                        if ui
                            .radio_value(&mut self.settings.profile, profile, label)
                            .on_hover_text(hint)
                            .changed()
                        {
                            self.engine_setting_changed();
                        }
                    }
                });

                ui.add_space(4.0);
                ui.label(egui::RichText::new("Isolation mode").strong().size(16.0));
                let previous_mode = self.settings.mode;
                egui::ComboBox::from_id_salt("mode")
                    .selected_text(self.settings.mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [
                            IsolationMode::Individual,
                            IsolationMode::Group,
                            IsolationMode::GroupNoFilter,
                        ] {
                            ui.selectable_value(&mut self.settings.mode, mode, mode.label());
                        }
                    });
                if self.settings.mode != previous_mode {
                    self.engine_setting_changed();
                }

                ui.add_space(4.0);
                ui.label(egui::RichText::new("Input device").strong().size(16.0));
                let selected = self
                    .settings
                    .input_device
                    .as_deref()
                    .and_then(|value| {
                        self.devices
                            .iter()
                            .find(|(_, candidate)| candidate == value)
                            .map(|(label, _)| label.clone())
                    })
                    // A saved device missing from the current enumeration —
                    // unplugged — still displays its raw value so the user
                    // can see what the engine is being asked for.
                    .or_else(|| self.settings.input_device.clone())
                    .unwrap_or_else(|| "system default".to_string());
                egui::ComboBox::from_id_salt("device")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.settings.input_device.is_none(),
                                "system default",
                            )
                            .clicked()
                        {
                            self.settings.input_device = None;
                            self.engine_setting_changed();
                        }
                        for (label, value) in self.devices.clone() {
                            if ui
                                .selectable_label(
                                    self.settings.input_device.as_deref() == Some(value.as_str()),
                                    &label,
                                )
                                .clicked()
                            {
                                self.settings.input_device = Some(value);
                                self.engine_setting_changed();
                            }
                        }
                    });
                if ui.button("Refresh devices").clicked() {
                    self.devices = enumerate_selectable_inputs();
                }

                // Linux routes through the automatic user-session virtual
                // microphone; explicit output selection only makes sense on
                // Windows/macOS, where cpal device names are not PulseAudio
                // sink names and the engine's named-route lookup applies.
                if cfg!(not(target_os = "linux")) {
                    ui.add_space(4.0);
                    ui.label("Output device");
                let output_selected = self
                    .settings
                    .output_device
                    .clone()
                    .unwrap_or_else(|| "virtual microphone (auto)".to_string());
                egui::ComboBox::from_id_salt("output_device")
                    .selected_text(output_selected)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.settings.output_device.is_none(),
                                "virtual microphone (auto)",
                            )
                            .clicked()
                        {
                            self.settings.output_device = None;
                            self.settings.save();
                        }
                        for device in enumerate_output_devices() {
                            if ui
                                .selectable_label(
                                    self.settings.output_device.as_deref()
                                        == Some(device.as_str()),
                                    &device,
                                )
                                .clicked()
                            {
                                self.settings.output_device = Some(device);
                                self.settings.save();
                            }
                        }
                    });
                    ui.label(
                        "Pick your virtual cable's playback device (for example 'CABLE Input' on Windows)",
                    );
                }

                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new("Voice enrollment").strong().size(16.0));
                ui.label(
                    egui::RichText::new(
                        "best results in a quiet moment — noise in the recording weakens the isolation",
                    )
                    .small()
                    .color(egui::Color32::from_rgb(230, 180, 60)),
                );
                ui.horizontal(|ui| {
                    let recording = self.recorder.is_some();
                    let label = if recording {
                        "Stop and save"
                    } else {
                        "Record enrollment"
                    };
                    if ui.button(label).clicked() {
                        if recording {
                            if let Some(recorder) = self.recorder.take() {
                                let recorded = recorder.take_samples();
                                let source_rate = recorder.source_rate();
                                let (clipped, total) = recorder.clip_counters();
                                drop(recorder);
                                let seconds = recorded.len() as f32 / source_rate as f32;
                                let clip_ratio = if total > 0 {
                                    clipped as f32 / total as f32
                                } else {
                                    0.0
                                };
                                self.enrollment_status = if let Some(reason) =
                                    enrollment_quality_failure(&recorded, source_rate, clip_ratio)
                                {
                                    reason
                                } else {
                                    let samples = resample_to_16k(&recorded, source_rate);
                                    let Some(target) = self.next_enrollment_slot() else {
                                        self.enrollment_status =
                                            "group full (8 members) — delete a member file first"
                                                .to_string();
                                        return;
                                    };
                                    match write_wav16(&target, &samples) {
                                        Ok(()) => format!(
                                            "enrolled ({seconds:.1}s) as {}",
                                            target
                                                .file_name()
                                                .map(|n| n.to_string_lossy().to_string())
                                                .unwrap_or_default()
                                        ),
                                        Err(error) => format!("save failed: {error}"),
                                    }
                                };
                            }
                        } else if self.recorder.is_none() && self.next_enrollment_slot().is_none() {
                            self.enrollment_status =
                                "group full (8 members) — delete a member file first".to_string();
                        } else {
                            match start_capture(self.settings.input_device.as_deref())
                            {
                                Ok(recorder) => {
                                    self.recorder = Some(recorder);
                                    self.enrollment_status =
                                        "recording… speak naturally".to_string();
                                }
                                Err(error) => {
                                    self.enrollment_status = format!("record failed: {error}");
                                }
                            }
                        }
                    }
                    ui.label(&self.enrollment_status);
                });
                self.render_meter(ui);

                // Group member management: enrolled voices are biometric data the
                // user must be able to inspect and delete individually.
                let members = enrollment_members();
                if !members.is_empty() {
                    ui.add_space(4.0);
                    ui.label("Enrolled voices");
                    let mut remove: Option<PathBuf> = None;
                    for (index, path) in &members {
                        ui.horizontal(|ui| {
                            let role = if *index == 1 { "you" } else { "member" };
                            ui.label(format!(
                                "{role} — {}",
                                path.file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_default()
                            ));
                            if ui.small_button("delete").clicked() {
                                remove = Some(path.clone());
                            }
                        });
                    }
                    if let Some(path) = remove {
                        match std::fs::remove_file(&path) {
                            Ok(()) => {
                                self.enrollment_status = format!(
                                    "removed {}",
                                    path.file_name()
                                        .map(|n| n.to_string_lossy().to_string())
                                        .unwrap_or_default()
                                );
                                // A running engine still carries the deleted
                                // voice's isolation stream: without a restart it
                                // keeps passing that voice after the UI reported
                                // it removed. Restart so deletion takes effect —
                                // but only when the voice is actually loaded:
                                // passthrough mode runs no isolation streams at
                                // all, and Individual mode only loads the primary
                                // enrollment, so restarting there would interrupt
                                // the call's virtual microphone for nothing.
                                // The running engine's mode decides, not the
                                // dropdown: switching modes does not reconfigure
                                // a live engine, so a Group engine keeps passing
                                // deleted secondaries even after the user selects
                                // Individual in the UI.
                                let active_mode = self.engine_mode.unwrap_or(self.settings.mode);
                                let in_use = match active_mode {
                                    IsolationMode::GroupNoFilter => false,
                                    IsolationMode::Group => true,
                                    IsolationMode::Individual => path == enrollment_path(),
                                };
                                if in_use && self.engine.is_some() {
                                    let resume_mode = active_mode;
                                    self.kill_engine();
                                    // Restarting applies the settings dropdown's
                                    // current mode — but the user only touched
                                    // enrollment, so resume what was running. A
                                    // mode switch the user actually wants is
                                    // applied by pressing start/stop or is already
                                    // pending for the next manual start.
                                    // No isolation mode can start without at
                                    // least one enrolled voice — restarting with
                                    // an empty enrollment list would just fail
                                    // into the auto-recovery retry loop.
                                    let can_restart = match resume_mode {
                                        IsolationMode::GroupNoFilter => true,
                                        IsolationMode::Individual => enrollment_path().exists(),
                                        IsolationMode::Group => !enrollment_members().is_empty(),
                                    };
                                    if can_restart {
                                        self.start_engine_with_mode(resume_mode);
                                        // kill_engine() above marked this a manual
                                        // stop, but the deletion restart is part of
                                        // normal operation — re-arm auto-recovery
                                        // or the next unexpected exit leaves the
                                        // virtual microphone offline.
                                        self.user_stopped = false;
                                        self.restart_attempts = 0;
                                        self.enrollment_status
                                            .push_str(" — engine restarted to apply");
                                    } else {
                                        // Deleting the only voice Individual mode
                                        // can use leaves nothing to restart into.
                                        self.enrollment_status
                                            .push_str(" — engine stopped; enroll again to restart");
                                    }
                                }
                            }
                            Err(error) => {
                                self.enrollment_status = format!("delete failed: {error}");
                            }
                        }
                    }
                }

                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new("Test your isolation").strong().size(16.0));
                ui.add_space(4.0);
                self.render_test_panel(ui);

                ui.add_space(8.0);
                ui.separator();
                if ui
                    .checkbox(
                        &mut self.settings.start_with_computer,
                        "Start with computer",
                    )
                    .changed()
                {
                    apply_autostart(self.settings.start_with_computer);
                    self.settings.save();
                }
                if ui
                    .checkbox(&mut self.settings.minimize_to_tray, "Minimize to tray")
                    .changed()
                {
                    self.settings.save();
                }
                if ui
                    .checkbox(&mut self.settings.enrichment, "Voice enrichment")
                    .on_hover_text("high-pass, presence EQ and compressor on the isolated voice")
                    .changed()
                {
                    self.settings.save();
                }

                ui.add_space(8.0);
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Copy diagnostics")
                        .on_hover_text(
                            "copies versions, settings, device state and the recent engine log — paste it into a bug report",
                        )
                        .clicked()
                    {
                        let report = self.diagnostics_report();
                        ui.ctx().copy_text(report);
                        self.diagnostics_copied_at = Some(std::time::Instant::now());
                    }
                    if let Some(copied) = self.diagnostics_copied_at {
                        if copied.elapsed() < std::time::Duration::from_secs(2) {
                            ui.label(
                                egui::RichText::new("copied")
                                    .color(egui::Color32::from_rgb(80, 200, 120)),
                            );
                            // The confirmation expires on a timer — drive the
                            // repaint clock or it would linger until the next
                            // interaction.
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(300));
                        } else {
                            self.diagnostics_copied_at = None;
                        }
                    }
                });
                ui.label("Engine log");
                egui::ScrollArea::vertical()
                    .max_height(160.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.engine_log {
                            ui.monospace(line);
                        }
                    });
            });
        });
    }
}

/// freedesktop autostart: user-session only, no admin rights required.
fn apply_autostart(enable: bool) {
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
            .with_inner_size([480.0, 640.0])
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
