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

use eframe::egui;

mod devices_ui;
mod engine;
mod enrollment;
mod settings;
mod testpanel;
mod tray;
mod widgets;

use devices_ui::{enumerate_output_devices, enumerate_selectable_inputs, virtual_mic_device_name};
use engine::{Engine, EngineEvent};
use enrollment::{
    Capture, enrollment_members, enrollment_path, enrollment_quality_failure,
    friendly_input_warning, resample_to_16k, start_enrollment_recording, start_parec_recording,
    write_wav16,
};
use settings::{IsolationMode, Profile, Settings, private_config_dir};
use testpanel::{Playback, TestCapture, TestPhase, start_playback};
use widgets::level_bar;

use tray::{TrayCommand, TrayState, spawn_tray};

struct SubmarineApp {
    settings: Settings,
    engine: Option<Engine>,
    /// Mode the running engine was started with — the settings dropdown can
    /// change afterwards, and deletion decisions must follow the engine.
    engine_mode: Option<IsolationMode>,
    engine_log: Vec<String>,
    device_state: String,
    input_warnings: String,
    /// Latest input level reported by the running engine, dBFS — feeds the
    /// live meter that proves audio is actually flowing mid-call.
    engine_input_dbfs: Option<f32>,
    engine_output_dbfs: Option<f32>,
    engine_output_meter_level: f32,
    /// Smoothed display value for the engine input meter.
    engine_meter_level: f32,
    devices: Vec<(String, String)>,
    enrollment_status: String,
    recorder: Option<Capture>,
    meter_level: f32,
    restart_attempts: u32,
    next_restart_at: Option<std::time::Instant>,
    user_stopped: bool,
    /// Last time the adaptive logic stepped the profile down on overload;
    /// drives the 5-minute cooldown that prevents restart thrash.
    last_stepdown_at: Option<std::time::Instant>,
    /// Overload was reported while the cooldown was active. The engine
    /// warns only once per process, so the intent must be remembered and
    /// acted on when the cooldown expires — otherwise sustained overload
    /// at the lower profile never triggers the next stepdown.
    stepdown_pending: bool,
    /// True when no model files exist at any resolution candidate — the
    /// engine cannot start, so the UI says so plainly instead of surfacing
    /// an opaque engine-exit error.
    model_missing: bool,
    /// Some(step) while the first-run onboarding wizard is active.
    wizard_step: Option<u8>,
    tray_commands: Receiver<TrayCommand>,
    tray_state: Option<Arc<Mutex<TrayState>>>,
    tray_handle: Option<ksni::blocking::Handle<tray::SubmarineTray>>,
    window_visible: bool,
    /// Set by the tray Quit command so the close interceptor does not
    /// swallow the shutdown it itself requested.
    quitting: bool,
    /// Last state pushed to the tray, so `update` only fires on change.
    tray_synced: (bool, bool),
    /// When the diagnostics bundle was last copied — drives the transient
    /// "copied" confirmation next to the button.
    diagnostics_copied_at: Option<std::time::Instant>,
    test_phase: TestPhase,
    test_capture: Option<TestCapture>,
    /// Captured pairs as (mono samples, source rate), raw mic and virtual
    /// mic recording the same moment.
    test_raw: Option<(Vec<f32>, usize)>,
    test_isolated: Option<(Vec<f32>, usize)>,
    test_status: String,
    playback: Option<Playback>,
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

    /// Settings that shape the engine command line — input device, profile,
    /// isolation mode — cannot hot-apply to a running engine: the capture
    /// route, model plan and stream topology are fixed at spawn. Restarting
    /// is nearly seamless for the meeting app because the virtual microphone
    /// survives engine restarts by design, so apply the change immediately
    /// rather than leaving the user wondering why nothing happened.
    fn engine_setting_changed(&mut self) {
        self.settings.save();
        if self.engine.is_some() {
            self.stop_engine();
            self.start_engine();
        }
    }

    fn start_engine(&mut self) {
        // The user may have downloaded the models since launch precisely
        // because the banner told them to — re-evaluate rather than trust
        // the startup snapshot.
        self.model_missing = model_files_missing();
        self.user_stopped = false;
        self.restart_attempts = 0;
        self.settings.save();
        self.start_engine_with_mode(self.settings.mode);
    }

    fn start_engine_with_mode(&mut self, mode: IsolationMode) {
        let mut start_settings = self.settings.clone();
        start_settings.mode = mode;
        match Engine::start(&start_settings) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.engine_mode = Some(mode);
                self.device_state = "starting".to_string();
            }
            Err(error) => {
                self.engine_log.push(format!("start failed: {error}"));
            }
        }
    }

    fn schedule_restart(&mut self, reason: String) {
        // Exponential backoff capped at 30 s and 6 attempts; afterwards the
        // user must restart manually so a permanently missing device does not
        // loop forever.
        if self.restart_attempts >= 6 {
            self.device_state = "failed — restart manually".to_string();
            self.engine_log
                .push("giving up after 6 restart attempts".to_string());
            self.user_stopped = true;
            return;
        }
        let backoff_secs = 2u64.pow(self.restart_attempts).min(30);
        self.next_restart_at =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(backoff_secs));
        self.engine_log
            .push(format!("{reason}; restarting in {backoff_secs}s"));
    }

    /// Stops the engine process without touching the persisted
    /// engine_enabled intent — used by quit, stepdown and enrollment
    /// restarts, where the user never asked for silence.
    fn kill_engine(&mut self) {
        self.user_stopped = true;
        self.next_restart_at = None;
        // Abandoning the run abandons the overload warning with it;
        // carrying the pending stepdown into a future engine would restart
        // and downgrade it without any fresh evidence of overload.
        self.stepdown_pending = false;
        if let Some(mut engine) = self.engine.take() {
            engine.stop();
        }
        self.engine_mode = None;
        self.device_state = "stopped".to_string();
        self.engine_input_dbfs = None;
        self.engine_output_dbfs = None;
        self.engine_output_meter_level = 0.0;
        self.engine_meter_level = 0.0;
    }

    /// An explicit user stop: the only path that may persist the intent to
    /// keep the microphone off across launches.
    fn stop_engine(&mut self) {
        if self.settings.engine_enabled {
            self.settings.engine_enabled = false;
            self.settings.save();
        }
        self.kill_engine();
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

    /// Tray menu clicks arrive on a channel because the ksni service runs
    /// on its own thread; applying them here keeps all engine/window state
    /// on the UI thread.
    fn handle_tray_commands(&mut self, ctx: &egui::Context) {
        while let Ok(command) = self.tray_commands.try_recv() {
            match command {
                TrayCommand::ToggleWindow => {
                    self.window_visible = !self.window_visible;
                    if self.window_visible {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                }
                TrayCommand::ToggleEngine => {
                    if self.engine.is_some() {
                        self.stop_engine();
                    } else {
                        self.start_engine();
                    }
                }
                TrayCommand::Quit => {
                    // Quitting the app is not a request to silence the
                    // microphone forever: with start-with-computer the next
                    // login relaunches the app and must restore the engine.
                    self.kill_engine();
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// Pushes engine/window state into the tray so menu labels and the
    /// tooltip reflect reality; `handle.update` re-queries the menu only
    /// when something actually changed.
    fn sync_tray_state(&mut self) {
        let running = self.engine.is_some();
        let visible = self.window_visible;
        if (running, visible) == self.tray_synced {
            return;
        }
        self.tray_synced = (running, visible);
        if let Some(state) = &self.tray_state {
            if let Ok(mut guard) = state.lock() {
                guard.engine_running = running;
                guard.window_visible = visible;
            }
        }
        if let Some(handle) = &self.tray_handle {
            handle.update(|_| {});
        }
    }

    fn pump_engine_events(&mut self) {
        // Scheduled restart after an unexpected exit (device loss recovery).
        if self.engine.is_none()
            && !self.user_stopped
            && let Some(instant) = self.next_restart_at
            && std::time::Instant::now() >= instant
        {
            self.next_restart_at = None;
            self.restart_attempts += 1;
            // Resume the mode the lost engine was running, not whatever the
            // dropdown shows now.
            let resume_mode = self.engine_mode.unwrap_or(self.settings.mode);
            let mut start_settings = self.settings.clone();
            start_settings.mode = resume_mode;
            match Engine::start(&start_settings) {
                Ok(engine) => {
                    self.engine = Some(engine);
                    self.device_state = "restarting".to_string();
                    self.engine_log.push(format!(
                        "engine restarted automatically (attempt {})",
                        self.restart_attempts
                    ));
                }
                Err(error) => {
                    self.schedule_restart(format!("restart failed: {error}"));
                }
            }
        }
        // Detect unexpected child exit.
        let exited = self
            .engine
            .as_mut()
            .map(|engine| engine.exited().unwrap_or(false))
            .unwrap_or(false);
        if exited {
            self.engine = None;
            if !self.user_stopped {
                self.device_state = "reconnecting".to_string();
                self.schedule_restart("engine exited unexpectedly".to_string());
            } else {
                self.device_state = "stopped".to_string();
            }
        }
        let Some(engine) = &self.engine else { return };
        let mut overload_seen = false;
        while let Ok(event) = engine.events.try_recv() {
            match event {
                EngineEvent::Line(line) => {
                    if line.contains("processing load is at") {
                        overload_seen = true;
                    }
                    if let Some(state) = line.strip_prefix("device_state=") {
                        self.device_state = state.to_string();
                        // Persist the intent only once the engine proves it
                        // can run: a spawn that exits immediately (missing
                        // enrollment, missing model) must not be retried
                        // forever on every future launch.
                        if state == "active" && !self.settings.engine_enabled {
                            self.settings.engine_enabled = true;
                            self.settings.save();
                        }
                    }
                    if let Some(warnings) = line.strip_prefix("input_warnings=") {
                        self.input_warnings = warnings.to_string();
                    }
                    if let Some(rest) = line.strip_prefix("input_rms_dbfs=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_input_dbfs = number.parse::<f32>().ok();
                    }
                    if let Some(rest) = line.strip_prefix("output_rms_dbfs=")
                        && let Some(number) = rest.split_whitespace().next()
                    {
                        self.engine_output_dbfs = number.parse::<f32>().ok();
                    }
                    self.engine_log.push(line);
                    if self.engine_log.len() > 200 {
                        self.engine_log.remove(0);
                    }
                }
            }
        }
        if overload_seen {
            self.stepdown_pending = true;
        }
        if self.stepdown_pending && self.settings.profile != Profile::Low && self.engine.is_some() {
            // Automatic stepdown: sustained overload means the machine cannot
            // sustain the current profile, so drop one level and restart the
            // engine. A 5-minute cooldown prevents restart thrash if the machine is
            // borderline at the lower profile too; warnings arriving during the
            // cooldown stay pending and are acted on when it expires.
            let cooling = self
                .last_stepdown_at
                .map(|instant| instant.elapsed() < std::time::Duration::from_secs(300))
                .unwrap_or(false);
            if !cooling {
                self.stepdown_pending = false;
                self.last_stepdown_at = Some(std::time::Instant::now());
                let next = match self.settings.profile {
                    Profile::Strong => Profile::Balanced,
                    _ => Profile::Low,
                };
                self.settings.profile = next;
                self.settings.save();
                self.engine_log.push(format!(
                    "processing overload: stepping profile down to {next:?}"
                ));
                self.device_state = "overloaded — switching profile".to_string();
                // Resume the mode the engine is actually running, not the
                // dropdown value: the user may have edited settings mid-call
                // without restarting, and a stepdown must not silently apply
                // those pending changes.
                let resume_mode = self.engine_mode.unwrap_or(self.settings.mode);
                self.kill_engine();
                self.start_engine_with_mode(resume_mode);
                // kill_engine marks the run as user-stopped; undo that so
                // the replacement engine still auto-recovers on device loss,
                // exactly like the enrollment-deletion restart path.
                if self.engine.is_some() {
                    self.user_stopped = false;
                    self.restart_attempts = 0;
                }
            }
        }
    }
}

/// Mirrors the engine's model-dir resolution (submarine_core::runtime::
/// resolve_model_dir): MODEL_DIR wins, then the exe-adjacent release layout,
/// then the development relative path. The engine executable sits next to
/// this one in both target/ and release archives, so current_exe() here is
/// the right anchor. Returns true when no enrollment model file exists at
/// any candidate.
fn model_files_missing() -> bool {
    // Mirror the engine resolver exactly: a nonempty MODEL_DIR wins
    // outright — the engine never falls back from it, so neither may the
    // check, or a broken override would be masked by a fallback copy.
    if let Ok(explicit) = std::env::var("MODEL_DIR") {
        if !explicit.is_empty() {
            return !PathBuf::from(explicit).join("enroll_fp16.onnx").exists();
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && dir.join("models/x7-longcall/enroll_fp16.onnx").exists()
    {
        return false;
    }
    !PathBuf::from("models/x7-longcall/enroll_fp16.onnx").exists()
}

// ---- enrollment recording ----

use std::sync::{Arc, Mutex};

use cpal::traits::HostTrait;

/// Start microphone capture for enrollment or the test panel. On Linux the
/// device picker values are PulseAudio source names, which cpal cannot
/// resolve — it only enumerates "default"/"pulse" — so a named route must
/// go through parec. Without a selection the cpal default input is correct
/// everywhere and keeps the native-rate resampling path.
fn start_capture(device_name: Option<&str>) -> anyhow::Result<Capture> {
    if cfg!(target_os = "linux") {
        if let Some(name) = device_name {
            if name != "default" && !name.is_empty() {
                return start_parec_recording(name).map(Capture::Parec);
            }
        }
    }
    start_enrollment_recording(device_name).map(Capture::Cpal)
}

impl SubmarineApp {
    /// Hear-the-difference test: record the raw microphone and the virtual
    /// microphone at the same moment, then play them back A/B. This is the
    /// honest proof of the product — the contrast is the pipeline itself,
    /// not a demo recording.
    fn render_test_panel(&mut self, ui: &mut egui::Ui) {
        // Phase transitions driven by time or engine state, evaluated every
        // repaint while the test is active.
        match self.test_phase {
            TestPhase::WaitingEngine(since) => {
                if self.device_state == "active" {
                    self.begin_test_capture();
                } else if since.elapsed() > std::time::Duration::from_secs(15) {
                    self.test_phase = TestPhase::Idle;
                    self.test_status =
                        "engine did not become active — check the engine log".to_string();
                }
            }
            TestPhase::Recording => {
                let elapsed = self
                    .test_capture
                    .as_ref()
                    .map(|capture| capture.started.elapsed().as_secs())
                    .unwrap_or(0);
                if elapsed >= 8 {
                    self.finish_test_capture();
                }
            }
            TestPhase::PlayingOriginal | TestPhase::PlayingIsolated => {
                let finished = self
                    .playback
                    .as_ref()
                    .map(|playback| playback.done.load(std::sync::atomic::Ordering::Relaxed))
                    .unwrap_or(true);
                if finished {
                    self.playback = None;
                    self.test_phase = TestPhase::Ready;
                }
            }
            _ => {}
        }
        if self.test_phase != TestPhase::Idle {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }

        match self.test_phase {
            TestPhase::Idle => {
                ui.label(
                    "Record a few seconds of yourself speaking — ideally with                      office noise or other voices around — then hear the raw                      microphone against what meetings actually receive.",
                );
                ui.add_space(4.0);
                if ui.button("Start test").clicked() {
                    self.test_status.clear();
                    if self.device_state != "active" {
                        // The test needs the virtual microphone carrying
                        // processed audio; start the engine rather than
                        // failing with instructions.
                        self.start_engine();
                        self.test_phase = TestPhase::WaitingEngine(std::time::Instant::now());
                    } else {
                        self.begin_test_capture();
                    }
                }
            }
            TestPhase::WaitingEngine(_) => {
                ui.label("starting the engine…");
            }
            TestPhase::Recording => {
                let elapsed = self
                    .test_capture
                    .as_ref()
                    .map(|capture| capture.started.elapsed().as_secs())
                    .unwrap_or(0);
                ui.label(format!(
                    "recording {} of 8 s — speak naturally, and let the noise happen",
                    elapsed + 1
                ));
                if ui.button("Stop now").clicked() {
                    self.finish_test_capture();
                }
            }
            TestPhase::Ready | TestPhase::PlayingOriginal | TestPhase::PlayingIsolated => {
                ui.label("Listen to the difference:");
                ui.horizontal(|ui| {
                    let original_label = if self.test_phase == TestPhase::PlayingOriginal {
                        "⏸ original mic"
                    } else {
                        "▶ original mic"
                    };
                    let isolated_label = if self.test_phase == TestPhase::PlayingIsolated {
                        "⏸ what meetings hear"
                    } else {
                        "▶ what meetings hear"
                    };
                    if ui.button(original_label).clicked() {
                        self.play_test_side(true);
                    }
                    if ui.button(isolated_label).clicked() {
                        self.play_test_side(false);
                    }
                    if ui.button("record again").clicked() {
                        self.playback = None;
                        self.begin_test_capture();
                    }
                });
            }
        }
        if !self.test_status.is_empty() {
            ui.label(&self.test_status);
        }
    }

    fn begin_test_capture(&mut self) {
        self.playback = None;
        let isolated: anyhow::Result<Capture> = match virtual_mic_device_name() {
            Some(name) => start_enrollment_recording(Some(&name)).map(Capture::Cpal),
            // cpal cannot enumerate individual PulseAudio sources, so on
            // Linux the virtual microphone is reached through parec by
            // its well-known source name instead.
            None if cfg!(target_os = "linux") => {
                start_parec_recording("clearvoice_microphone").map(Capture::Parec)
            }
            None => {
                self.test_phase = TestPhase::Idle;
                self.test_status =
                    "virtual microphone not found — is the engine running?".to_string();
                return;
            }
        };
        let raw = start_capture(self.settings.input_device.as_deref());
        match (raw, isolated) {
            (Ok(raw), Ok(isolated)) => {
                self.test_capture = Some(TestCapture {
                    raw,
                    isolated,
                    started: std::time::Instant::now(),
                });
                self.test_phase = TestPhase::Recording;
                self.test_status.clear();
            }
            (raw_result, isolated_result) => {
                let error = raw_result
                    .err()
                    .or_else(|| isolated_result.err())
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "unknown capture error".to_string());
                self.test_phase = TestPhase::Idle;
                self.test_status = format!("capture failed: {error}");
            }
        }
    }

    fn finish_test_capture(&mut self) {
        let Some(capture) = self.test_capture.take() else {
            self.test_phase = TestPhase::Idle;
            return;
        };
        let raw_samples = capture.raw.take_samples();
        let isolated_samples = capture.isolated.take_samples();
        let raw_rate = capture.raw.source_rate();
        let isolated_rate = capture.isolated.source_rate();
        // Dropping the capture stops both streams/subprocesses before the
        // copies below are used for playback.
        drop(capture);
        // The virtual microphone carries pipeline latency and prefill, so
        // its first fraction of a second is silence or partial frames —
        // trimming nothing would put a dead half-second at the start of
        // every isolated playback. The raw side needs no trim: it is the
        // microphone directly.
        if isolated_samples.len() < isolated_rate {
            self.test_phase = TestPhase::Idle;
            self.test_status =
                "no isolated audio captured — the engine may not be processing".to_string();
            return;
        }
        let trim = isolated_rate / 3; // ~330 ms of pipeline prefill
        let isolated_trimmed = isolated_samples[trim.min(isolated_samples.len())..].to_vec();
        self.test_raw = Some((raw_samples, raw_rate));
        self.test_isolated = Some((isolated_trimmed, isolated_rate));
        self.test_phase = TestPhase::Ready;
        self.test_status.clear();
    }

    fn play_test_side(&mut self, original: bool) {
        self.playback = None;
        let pair = if original {
            self.test_raw.clone()
        } else {
            self.test_isolated.clone()
        };
        let Some((samples, rate)) = pair else {
            self.test_status = "nothing recorded yet".to_string();
            return;
        };
        match start_playback(&samples, rate) {
            Ok(playback) => {
                self.playback = Some(playback);
                self.test_phase = if original {
                    TestPhase::PlayingOriginal
                } else {
                    TestPhase::PlayingIsolated
                };
                self.test_status.clear();
            }
            Err(error) => {
                self.test_status = format!("playback failed: {error}");
            }
        }
    }

    /// First-run onboarding: welcome → input device → voice enrollment → done.
    /// Deliberately linear and minimal, like the face-enrollment flow on
    /// phones: one decision per screen.
    fn render_wizard(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| self.render_wizard_body(ui));
    }

    fn render_wizard_body(&mut self, ui: &mut egui::Ui) {
        let step = self.wizard_step.unwrap_or(0);
        ui.add_space(30.0);
        ui.heading(match step {
            0 => "Welcome to Submarine",
            1 => "Choose your microphone",
            2 => "Enroll your voice",
            3 => "Hear the difference",
            _ => "You're all set",
        });
        ui.add_space(12.0);
        match step {
            0 => {
                ui.label(
                    "Submarine isolates your voice from office noise and other \
                     people's voices in real time, and gives meeting apps a clean \
                     virtual microphone.",
                );
                ui.add_space(8.0);
                ui.label("Setup takes about a minute.");
                ui.add_space(16.0);
                if ui.button("Get started").clicked() {
                    self.wizard_step = Some(1);
                }
                if ui.button("Skip setup").clicked() {
                    self.wizard_step = None;
                }
            }
            1 => {
                ui.label("Pick the microphone you use for calls:");
                ui.add_space(6.0);
                let mut selection = self.settings.input_device.clone();
                for (label, value) in self.devices.clone() {
                    let selected = selection.as_deref() == Some(value.as_str());
                    if ui.selectable_label(selected, &label).clicked() {
                        selection = Some(value);
                    }
                }
                if ui
                    .selectable_label(selection.is_none(), "system default")
                    .clicked()
                {
                    selection = None;
                }
                if selection != self.settings.input_device {
                    self.settings.input_device = selection;
                    self.settings.save();
                }
                ui.add_space(16.0);
                if ui.button("Continue").clicked() {
                    self.wizard_step = Some(2);
                }
            }
            2 => {
                ui.label(
                    "Record about 5 seconds of your natural speaking voice. \
                     Submarine learns what you sound like — like face unlock, \
                     but for your voice. The recording never leaves this device.",
                );
                ui.add_space(6.0);
                // Measured in docs/office-babble.md: noise baked into the
                // enrollment costs ~4 dB of suppression on the interferers
                // the model otherwise handles, and spectral cleanup of the
                // recording makes it worse, so the quiet moment matters.
                ui.label(
                    egui::RichText::new(
                        "Best results in a quiet moment — noise in the recording \
                         weakens the isolation learned from it.",
                    )
                    .color(egui::Color32::from_rgb(230, 180, 60)),
                );
                ui.add_space(10.0);
                let recording = self.recorder.is_some();
                let label = if recording {
                    "Stop and save"
                } else {
                    "Start recording"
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
                                match write_wav16(&enrollment_path(), &samples) {
                                    Ok(()) => {
                                        self.wizard_step = Some(3);
                                        format!("enrolled ({seconds:.1}s)")
                                    }
                                    Err(error) => format!("save failed: {error}"),
                                }
                            };
                        }
                    } else {
                        match start_capture(self.settings.input_device.as_deref()) {
                            Ok(recorder) => {
                                self.recorder = Some(recorder);
                                self.enrollment_status = "recording… speak naturally".to_string();
                            }
                            Err(error) => {
                                self.enrollment_status = format!("record failed: {error}");
                            }
                        }
                    }
                }
                self.render_meter(ui);
                ui.label(&self.enrollment_status);
                ui.add_space(8.0);
                if ui.button("Skip for now").clicked() {
                    // Dropping the recorder stops the microphone stream —
                    // skipping must not leave audio buffering in the background.
                    self.recorder = None;
                    self.wizard_step = None;
                }
            }
            3 => {
                ui.label(
                    "Optional but recommended: hear what the isolation \
                     actually does with your own voice and room.",
                );
                ui.add_space(8.0);
                self.render_test_panel(ui);
                ui.add_space(12.0);
                if ui.button("Continue").clicked() {
                    self.playback = None;
                    self.test_capture = None;
                    self.test_phase = TestPhase::Idle;
                    self.wizard_step = Some(4);
                }
            }
            _ => {
                ui.label(
                    "Voice enrolled. Start the engine and select \
                     'Submarine Microphone' as your mic in Zoom or Teams.",
                );
                ui.add_space(16.0);
                if ui.button("Finish and start engine").clicked() {
                    self.wizard_step = None;
                    self.start_engine();
                }
                if ui.button("Finish").clicked() {
                    self.wizard_step = None;
                }
            }
        }
    }
}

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
